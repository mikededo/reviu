use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use reviu_core::app::state::Ports;
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::guide::Guide;
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::settings::{DiffLayout, FileRules, Settings, ThemeChoice};
use reviu_core::domain::workspace::{ChangeId, CommitId, DiffRange, Repo, Revision, Workspace};
use reviu_core::ports::{GuideStore, PortError, ReviewStore, SettingsStore, Snapshot, Vcs};
use zgx::reactive::Signal;
use zgx::scene::{Color, NodeId, NodeKind};
use zgx::theme::{SystemPreferences, Themes};
use zgx_script::ScriptHost;
use zgx_script::testing::TestApp;

use crate::host::{Desktop, NoAnswers, NoPullRequests, NoThreads, install};

type DiffFn = Box<dyn Fn(&Workspace, Snapshot) -> Result<Diff, String> + Send + Sync>;

struct FakeVcs {
    diff: DiffFn,
}

impl Vcs for FakeVcs {
    fn repo(&self, cwd: &Path) -> Result<Repo, PortError> {
        Ok(Repo {
            root: cwd.to_path_buf(),
            name: "reviu".to_string(),
        })
    }

    fn workspaces(&self, _repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        Ok(vec![
            workspace("default", "bbbbbbbbbbbb2222"),
            workspace("a", "bbbbbbbbbbbb2222"),
            workspace("empty", "bbbbbbbbbbbb2222"),
        ])
    }

    fn diff(&self, _repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError> {
        (self.diff)(ws, snapshot).map_err(port_err)
    }
}

struct FakeReviews;

impl ReviewStore for FakeReviews {
    fn load(&self, _repo: &Repo, _workspace: &str) -> Result<WorkspaceReview, PortError> {
        Ok(WorkspaceReview::default())
    }

    fn save(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _review: &WorkspaceReview,
    ) -> Result<(), PortError> {
        Ok(())
    }
}

struct RecordingSettings {
    initial: Result<Settings, String>,
    saved: Mutex<Vec<Settings>>,
    saved_rules: Mutex<Vec<(PathBuf, String)>>,
}

impl SettingsStore for RecordingSettings {
    fn load(&self) -> Result<Settings, PortError> {
        self.initial.clone().map_err(port_err)
    }

    fn save(&self, settings: &Settings) -> Result<(), PortError> {
        self.saved
            .lock()
            .expect("saved lock")
            .push(settings.clone());
        Ok(())
    }

    fn guide_rules(&self, _repo: &Repo) -> Result<String, PortError> {
        Ok(String::new())
    }

    fn save_guide_rules(&self, repo: &Repo, rules: &str) -> Result<(), PortError> {
        self.saved_rules
            .lock()
            .expect("saved rules lock")
            .push((repo.root.clone(), rules.to_string()));
        Ok(())
    }
}

struct FakeGuides;

impl GuideStore for FakeGuides {
    fn load(&self, _repo: &Repo, _workspace: &str) -> Result<Option<Guide>, PortError> {
        Ok(None)
    }

    fn save(&self, _repo: &Repo, _workspace: &str, _guide: &Guide) -> Result<(), PortError> {
        Ok(())
    }

    fn images_dir(&self, _repo: &Repo, _workspace: &str) -> PathBuf {
        PathBuf::new()
    }

    fn settle(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _reviewed_head: Option<&reviu_core::domain::workspace::CommitId>,
        _days: u32,
        _verify: &dyn Fn(&reviu_core::domain::workspace::CommitId) -> Result<bool, PortError>,
    ) -> Result<bool, PortError> {
        Ok(false)
    }

    fn settle_gone(
        &self,
        _repo: &Repo,
        _live: &[String],
        _days: u32,
        _verify: &dyn Fn() -> Result<Vec<String>, PortError>,
    ) -> Result<(), PortError> {
        Ok(())
    }
}
struct Harness {
    vcs: Arc<FakeVcs>,
    reviews: Arc<FakeReviews>,
    settings: Arc<RecordingSettings>,
}

impl Harness {
    fn ports(&self) -> Ports {
        Ports {
            vcs: self.vcs.clone(),
            reviews: self.reviews.clone(),
            guides: Arc::new(FakeGuides) as Arc<dyn GuideStore>,
            answers: Arc::new(NoAnswers),
            threads: Arc::new(NoThreads) as Arc<dyn crate::host::Threads>,
            pull_requests: Arc::new(NoPullRequests),
            settings: self.settings.clone(),
            config: Arc::new(crate::project::MemoryConfig::with_projects(vec![
                PathBuf::from("/work/repo"),
            ])),
            launcher: Arc::new(crate::project::MacLauncher),
            vcs_for: Arc::new(crate::repository::PathVcs::default()),
        }
    }

    fn saved(&self) -> Vec<Settings> {
        self.settings.saved.lock().expect("saved lock").clone()
    }

    fn saved_rules(&self) -> Vec<(PathBuf, String)> {
        self.settings
            .saved_rules
            .lock()
            .expect("saved rules lock")
            .clone()
    }
}

fn port_err(message: String) -> PortError {
    PortError::Io(std::io::Error::other(message))
}

fn workspace(name: &str, head: &str) -> Workspace {
    Workspace {
        name: name.to_string(),
        path: PathBuf::from(format!("/repo/{name}")),
        head: Revision {
            commit: CommitId::new(head),
            change: ChangeId::new(format!("change-{name}")),
            description: format!("{name} description"),
        },
        is_default: name == "default",
        kind: Default::default(),
        active_at: None,
    }
}

fn added_patch(path: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/{path}\n\
@@ -0,0 +1 @@\n\
+x\n"
    )
}

fn diff_with(files: &[(&str, String)], head: &str) -> Diff {
    let patch: String = files.iter().map(|(_, patch)| patch.as_str()).collect();
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new(head),
        },
        files: parse_git_patch(&patch).expect("fixture patch parses"),
    }
}

fn diff_of(path: &str, head: &str) -> Diff {
    diff_with(&[(path, added_patch(path))], head)
}

fn empty_diff() -> Diff {
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: Vec::new(),
    }
}

fn settings_diff() -> Diff {
    let a = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,2 +1,3 @@ fn main()
 ctx
-old
+new
+added
";
    diff_with(
        &[
            ("Cargo.lock", added_patch("Cargo.lock")),
            ("src/a.rs", a.to_string()),
            ("dist/app.js", added_patch("dist/app.js")),
        ],
        "bbbbbbbbbbbb2222",
    )
}

fn harness_with(initial: Settings) -> Harness {
    Harness {
        vcs: Arc::new(FakeVcs {
            diff: Box::new(|ws, _| match ws.name.as_str() {
                "empty" => Ok(empty_diff()),
                "default" => Ok(diff_of("src/default.rs", "bbbbbbbbbbbb2222")),
                _ => Ok(settings_diff()),
            }),
        }),
        reviews: Arc::new(FakeReviews),
        settings: Arc::new(RecordingSettings {
            initial: Ok(initial),
            saved: Mutex::new(Vec::new()),
            saved_rules: Mutex::new(Vec::new()),
        }),
    }
}

fn harness() -> Harness {
    harness_with(Settings::default())
}

fn mount_real_shell_with(harness: &Harness, reduced_motion: bool) -> (Rc<Desktop>, TestApp) {
    let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/app.luau");
    let slot: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::new(RefCell::new(None));
    let set = slot.clone();
    let ports = harness.ports();
    let preferences = SystemPreferences {
        reduced_motion,
        increased_contrast: false,
        reduced_transparency: false,
    };
    let app = TestApp::new(move |runtime| {
        Themes::of(runtime).set_system_preferences(preferences);
        let host = ScriptHost::new(runtime, entry.clone());
        host.window_size(runtime.signal((1100., 720.)));
        let desktop = install(&host, runtime, ports, PathBuf::from("/work/repo"), || true);
        *set.borrow_mut() = Some(desktop);
        host
    });
    let desktop = slot.borrow().clone().expect("desktop installed");
    app.executor.borrow_mut().spawn(desktop.clone().run());
    desktop.start();
    app.host.window_state(&app.ui);
    app.frames(1);
    (desktop, app)
}

fn mount_real_shell(harness: &Harness) -> (Rc<Desktop>, TestApp) {
    mount_real_shell_with(harness, false)
}

fn set_reduced_motion(app: &mut TestApp, reduced: bool) {
    Themes::of(&app.ui.runtime).set_system_preferences(SystemPreferences {
        reduced_motion: reduced,
        increased_contrast: false,
        reduced_transparency: false,
    });
    app.frames(1);
}

fn ready_shell_with(harness: &Harness, reduced_motion: bool) -> (Rc<Desktop>, TestApp) {
    let (desktop, mut app) = mount_real_shell_with(harness, reduced_motion);
    app.ui.scene.borrow_mut().resize(1100., 720.);
    app.frames(2);
    let ready = app.wait_until(|app| {
        app.error().is_none()
            && app.find("workspace-a").is_some()
            && app.find("empty").is_none()
            && app.find("home").is_some()
    });
    assert!(ready, "real shell did not render home: {:?}", app.error());
    (desktop, app)
}

fn ready_shell(harness: &Harness) -> (Rc<Desktop>, TestApp) {
    ready_shell_with(harness, false)
}

fn open_workspace(app: &mut TestApp, id: &str, title: &str) {
    app.click(id);
    let ready = app.wait_until(|app| {
        app.error().is_none()
            && app.find("workspace").is_some()
            && app.find("workspace-title").is_some()
            && app.text("workspace-title") == title
            && app.find("code-ready").is_some()
    });
    assert!(
        ready,
        "workspace {title:?} did not render: {:?}",
        app.error()
    );
}

fn wait_settings_open(app: &mut TestApp) {
    let opened = app.wait_until(|app| {
        app.error().is_none()
            && app.shown("settings-modal")
            && app.find("settings-panel").is_some()
            && app.find("settings-close").is_some()
    });
    assert!(opened, "settings did not open: {}", app.tree());
}

fn wait_settings_closed(app: &mut TestApp) {
    let closed = app.wait_until(|app| app.error().is_none() && !app.shown("settings-modal"));
    assert!(closed, "settings stayed open: {}", app.tree());
}

fn ensure_visibility(app: &mut TestApp) {
    if app.find("settings-hidden-files").is_none() {
        app.click("settings-nav-visibility");
    }
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("settings-hidden-files").is_some()),
        "visibility section did not render: {}",
        app.tree()
    );
}

/// Visibilidad is taller than the test window: its Workspaces group sits below the fold.
fn scroll_to_workspaces(app: &mut TestApp) {
    app.scroll("settings-content", 600.);
    app.frames(2);
}

fn ensure_code(app: &mut TestApp) {
    if app.find("settings-layout").is_none() {
        app.click("settings-nav-code");
    }
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("settings-layout").is_some()),
        "code section did not render: {}",
        app.tree()
    );
}

fn scroll_card_into_view(app: &mut TestApp, row_id: &str) {
    let row = format!("settings-theme-row-{row_id}");
    let content = app.bounds("settings-content");
    let bounds = app.bounds(&row);
    let top = content.y;
    let bottom = content.y + content.height;
    if bounds.y + bounds.height > bottom {
        app.scroll("settings-content", bounds.y + bounds.height - bottom + 24.);
        app.frames(2);
    } else if bounds.y < top {
        app.scroll("settings-content", bounds.y - top - 24.);
        app.frames(2);
    }
}

fn reveal_theme_actions(app: &mut TestApp, row_id: &str) {
    scroll_card_into_view(app, row_id);
    let row = format!("settings-theme-row-{row_id}");
    let action = format!("settings-theme-duplicate-{row_id}");
    app.hover(&row);
    assert!(
        app.wait_until(|app| app.shown(&action)),
        "actions did not reveal for {row_id}"
    );
    app.frames(10);
}

fn click_theme_tile(app: &mut TestApp, row_id: &str) {
    scroll_card_into_view(app, row_id);
    app.click(&format!("settings-theme-use-{row_id}"));
}

fn theme_checked(app: &mut TestApp, row_id: &str) -> Option<bool> {
    let node = app
        .find(&format!("settings-theme-use-{row_id}"))
        .unwrap_or_else(|| panic!("missing theme card {row_id}"));
    app.ui
        .semantics
        .borrow()
        .get(node)
        .and_then(|node| node.checked)
}

fn wait_saved(app: &mut TestApp, harness: &Harness, check: impl Fn(&Settings) -> bool) {
    let ok = app.wait_until(|_| harness.saved().last().is_some_and(&check));
    assert!(
        ok,
        "settings were not saved as expected: {:?}",
        harness.saved()
    );
}

fn main_panel_fill(app: &mut TestApp) -> Color {
    let node = app.find("main-panel").expect("main panel");
    app.ui.scene.borrow_mut().flush();
    match app.ui.scene.borrow().kind(node) {
        NodeKind::Panel { quad, .. } => quad.fill,
        other => panic!("main panel is not a panel: {other:?}"),
    }
}

const MODEL_FIXTURE: &str = r#"
local store = ui.shared("app.model", nil :: any)
local model = ui.computed(function(): any
	return store:get()
end)

local function dispatch(kind: string, value: any)
	ui.invoke("app.dispatch", { kind = kind, value = value })
end

local function tree(): string
	local out = {}
	for _, row in model:get().code.tree do
		table.insert(out, tostring(row.depth) .. ":" .. row.path .. ":" .. tostring(row.file or ""))
	end
	return table.concat(out, ";")
end

local function action(id: string, kind: string, value: any)
	return ui.button {
		id = id,
		".",
		on_click = function()
			dispatch(kind, value)
		end,
	}
end

return ui.column {
	w_full = true,
	h_full = true,
	ui.row {
		action("open-a", "open_workspace", "a"),
		action("tab-guide", "set_tab", "guide"),
		action("tab-code", "set_tab", "code"),
		action("tab-bad", "set_tab", "settings"),
	},
	ui.row {
		action("compact-on", "set_compact_headers", true),
		action("compact-off", "set_compact_headers", false),
		action("compact-bad", "set_compact_headers", "yes"),
		action("gen-show", "set_file_hidden", { kind = "generated", hidden = false }),
		action("gen-apart", "set_file_hidden", { kind = "generated", hidden = true }),
		action("lock-show", "set_file_hidden", { kind = "lockfiles", hidden = false }),
		action("lock-apart", "set_file_hidden", { kind = "lockfiles", hidden = true }),
		action("hide-empty", "set_hide_empty", true),
	},
	ui.text { id = "repo_state", function() return model:get().repo_state end },
	ui.text { id = "tab", function() return model:get().tab end },
	ui.text { id = "layout", function() return model:get().code.layout end },
	ui.text { id = "compact", function() return tostring(model:get().code.compact_headers) end },
	ui.text { id = "hidden", function() return tostring(model:get().code.hidden_files) end },
	ui.text { id = "files", function() return tostring(model:get().code.files) end },
	ui.text { id = "tree", tree },
	ui.text { id = "sticky", function()
		local out = {}
		for _, row in model:get().code.sticky do
			table.insert(out, tostring(row))
		end
		return table.concat(out, ",")
	end },
	ui.text { id = "header_file", function()
		local _ = model:get().code.rows_version
		local row = ui.call_sync("diff.row", 1)
		if row == nil then
			return ""
		end
		return tostring(row.file or "")
	end },
	ui.text { id = "generated_rule", function() return tostring(model:get().file_rules.generated) end },
	ui.text { id = "lockfiles_rule", function() return tostring(model:get().file_rules.lockfiles) end },
	ui.text { id = "hide_empty", function() return tostring(model:get().hide_empty) end },
}
"#;

fn mount_fixture(harness: &Harness) -> TestApp {
    let slot: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::new(RefCell::new(None));
    let set = slot.clone();
    let ports = harness.ports();
    let app = TestApp::new(move |runtime| {
        let host = ScriptHost::inline(runtime, "fixture", MODEL_FIXTURE);
        let desktop = install(&host, runtime, ports, PathBuf::from("/work/repo"), || true);
        *set.borrow_mut() = Some(desktop);
        host
    });
    let desktop = slot.borrow().clone().expect("desktop installed");
    app.executor.borrow_mut().spawn(desktop.clone().run());
    desktop.start();
    app.frames(1);
    app
}

fn wait_text(app: &mut TestApp, id: &str, expected: &str) {
    let ok = app.wait_until(|app| app.text(id) == expected);
    assert!(ok, "`{id}` was {:?}, expected {expected:?}", app.text(id));
}

#[test]
fn model_publishes_tab_settings_hidden_counts_and_filtered_indices() {
    let harness = harness();
    let mut app = mount_fixture(&harness);
    wait_text(&mut app, "repo_state", "ready");
    assert_eq!(app.text("tab"), "code");
    assert_eq!(app.text("layout"), "unified");
    assert_eq!(app.text("compact"), "false");
    assert_eq!(app.text("hidden"), "0");
    assert_eq!(app.text("files"), "0");

    app.click("open-a");
    assert!(
        app.wait_until(|app| app.text("files") == "1" && app.text("tree").contains("src/a.rs"))
    );
    assert_eq!(app.text("header_file"), "1");

    app.click("tab-guide");
    wait_text(&mut app, "tab", "guide");
    app.click("tab-bad");
    assert_eq!(app.text("tab"), "guide");
    app.click("tab-code");
    wait_text(&mut app, "tab", "code");

    app.click("compact-on");
    wait_text(&mut app, "compact", "true");
    app.click("compact-bad");
    assert_eq!(app.text("compact"), "true");
    app.click("compact-off");
    wait_text(&mut app, "compact", "false");

    wait_text(&mut app, "hidden", "2");
    wait_text(&mut app, "files", "1");
    assert_eq!(app.text("generated_rule"), "true");
    assert_eq!(app.text("lockfiles_rule"), "true");
    app.click("gen-show");
    wait_text(&mut app, "hidden", "1");
    wait_text(&mut app, "files", "2");
    assert_eq!(app.text("generated_rule"), "false");
    app.click("lock-apart");
    assert_eq!(app.text("lockfiles_rule"), "true");
    app.click("lock-show");
    wait_text(&mut app, "hidden", "0");
    wait_text(&mut app, "files", "3");
    assert_eq!(app.text("lockfiles_rule"), "false");
    assert_eq!(
        app.text("tree"),
        "0:dist:;1:dist/app.js:2;0:src:;1:src/a.rs:1;0:Cargo.lock:0"
    );

    app.click("hide-empty");
    assert_eq!(app.text("hide_empty"), "true");
    wait_saved(&mut app, &harness, |settings| {
        !settings.files.generated
            && !settings.files.lockfiles
            && settings.hide_empty
            && !settings.compact_headers
    });
    assert_eq!(app.error(), None);
}

#[test]
fn settings_open_from_gear_and_cmd_comma_trap_focus_and_escape_restores_it() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    let gear = app.find("settings-btn").expect("gear button");

    app.click("settings-btn");
    wait_settings_open(&mut app);
    for _ in 0..12 {
        app.keys("Tab");
    }
    assert!(app.shown("settings-modal"));
    let focused = app.ui.input.focused().expect("focus stays trapped");
    assert_ne!(focused, gear, "focus left the modal");

    app.keys("Escape");
    wait_settings_closed(&mut app);
    let restored = app.wait_until(|app| app.ui.input.focused() == Some(gear));
    assert!(
        restored,
        "escape did not restore focus to the gear: {:?}",
        app.ui.input.focused()
    );

    app.keys("cmd+,");
    wait_settings_open(&mut app);
    app.click("settings-close");
    wait_settings_closed(&mut app);
    let restored = app.wait_until(|app| app.ui.input.focused() == Some(gear));
    assert!(restored, "close button did not restore focus");

    app.click("workspace-a");
    let ready = app.wait_until(|app| {
        app.error().is_none() && app.find("code-ready").is_some() && app.find("filter").is_some()
    });
    assert!(ready, "workspace did not render: {:?}", app.error());
    let filter = app.find("filter").expect("filter input");
    app.click("filter");
    assert!(app.wait_until(|app| app.ui.input.focused() == Some(filter)));
    app.keys("cmd+,");
    wait_settings_open(&mut app);
    app.keys("Escape");
    wait_settings_closed(&mut app);
    let restored = app.wait_until(|app| app.ui.input.focused() == Some(filter));
    assert!(restored, "escape did not restore focus to the filter");
    assert_eq!(app.error(), None);
}

#[test]
fn settings_modal_fits_minimum_and_standard_viewports_without_scrolling() {
    let harness = harness();
    let (_, mut app) = mount_real_shell(&harness);
    let viewport: Signal<(f32, f32)> = app.ui.runtime.signal((1100., 720.));
    app.host.window_size(viewport.clone());
    app.ui.scene.borrow_mut().resize(1100., 720.);
    app.frames(2);
    assert!(app.wait_until(|app| {
        app.error().is_none() && app.find("workspace-a").is_some() && app.find("home").is_some()
    }));

    app.click("settings-btn");
    wait_settings_open(&mut app);
    for (width, height) in [(760., 500.), (1100., 720.)] {
        viewport.set((width, height));
        app.ui.scene.borrow_mut().resize(width, height);
        app.frames(2);
        let panel = app.bounds("settings-panel");
        assert!(
            panel.x >= 0.
                && panel.y >= 0.
                && panel.x + panel.width <= width
                && panel.y + panel.height <= height,
            "settings panel {panel:?} does not fit {width}x{height}"
        );
        assert!(
            app.ui.input.focused().is_some(),
            "settings lost focus at {width}x{height}"
        );
    }
    assert_eq!(app.error(), None);
}

#[test]
fn settings_and_palette_never_overlap() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);

    app.keys("cmd+k");
    assert!(
        app.wait_until(|app| app.shown("command-palette") && app.find("palette-input").is_some())
    );
    app.keys("cmd+,");
    app.frames(2);
    assert!(
        app.shown("command-palette") && !app.shown("settings-modal"),
        "settings overlapped the open palette: {}",
        app.tree()
    );
    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("command-palette")));

    app.keys("cmd+,");
    wait_settings_open(&mut app);
    assert!(!app.shown("command-palette"));
    app.keys("cmd+k");
    let swapped =
        app.wait_until(|app| app.shown("command-palette") && !app.shown("settings-modal"));
    assert!(swapped, "palette did not replace settings: {}", app.tree());
    assert_eq!(app.error(), None);
}

#[test]
fn settings_controls_change_theme_layout_and_compact_headers_and_save() {
    let harness = harness_with(Settings {
        dark_theme: None,
        light_theme: None,
        files: FileRules {
            generated: false,
            lockfiles: false,
            ..FileRules::default()
        },
        ..Settings::default()
    });
    let (_, mut app) = ready_shell(&harness);
    let dark = Color(0x16, 0x16, 0x17, 255);
    let light = Color(0xff, 0xff, 0xff, 255);
    assert_eq!(main_panel_fill(&mut app), dark);

    open_workspace(&mut app, "workspace-a", "a");
    app.click("settings-btn");
    wait_settings_open(&mut app);

    {
        let id = r#"role:radio "Oscuro""#;
        let style = super::quad_style(&mut app, id).expect("selected option");
        let bounds = app.bounds(id);
        assert!(style.radius >= bounds.height / 2., "{id} {bounds:?}");
    }

    app.click(r#"role:radio "Claro""#);
    wait_saved(&mut app, &harness, |s| s.theme == ThemeChoice::Light);
    assert!(app.wait_until(|app| main_panel_fill(app) == light));
    app.click(r#"role:radio "Oscuro""#);
    wait_saved(&mut app, &harness, |s| s.theme == ThemeChoice::Dark);
    assert!(app.wait_until(|app| main_panel_fill(app) == dark));

    ensure_code(&mut app);
    {
        let id = r#"#settings-layout >> role:radio "Unificado""#;
        let style = super::quad_style(&mut app, id).expect("selected option");
        let bounds = app.bounds(id);
        assert!(style.radius >= bounds.height / 2., "{id} {bounds:?}");
    }

    app.click(r#"#settings-layout >> role:radio "Dividido""#);
    wait_saved(&mut app, &harness, |s| s.layout == DiffLayout::Split);
    assert!(
        app.wait_until(|app| {
            app.find(r#"#diff-list row 7 >> "old""#).is_some()
                && app.find(r#"#diff-list row 7 >> "new""#).is_some()
        }),
        "layout did not split: {}",
        app.tree()
    );

    let split = app
        .find(r#"#settings-layout >> role:radio "Dividido""#)
        .expect("split option");
    app.ui.input.focus(&app.ui.scene, Some(split));
    app.keys("Left");
    wait_saved(&mut app, &harness, |s| s.layout == DiffLayout::Unified);
    app.keys("Right");
    wait_saved(&mut app, &harness, |s| s.layout == DiffLayout::Split);

    app.click("settings-compact-headers");
    wait_saved(&mut app, &harness, |s| s.compact_headers);
    app.keys("Escape");
    wait_settings_closed(&mut app);
    assert!(
        app.wait_until(|app| app
            .find(r#"#diff-list row 1 >> role:button "Acciones del archivo""#)
            .is_some()),
        "compact file actions did not appear: {}",
        app.tree()
    );
    assert_eq!(app.error(), None);
}

#[test]
fn settings_file_rules_filter_tree_and_save_and_hide_empty_workspaces() {
    let harness = harness_with(Settings {
        files: FileRules {
            generated: false,
            lockfiles: false,
            ..FileRules::default()
        },
        ..Settings::default()
    });
    let (_, mut app) = ready_shell(&harness);
    open_workspace(&mut app, "workspace-a", "a");
    assert!(app.find(r#"role:treeitem "Cargo.lock""#).is_some());
    assert!(app.find(r#"role:treeitem "dist""#).is_some());

    app.click("settings-btn");
    wait_settings_open(&mut app);
    ensure_visibility(&mut app);
    wait_text(&mut app, "settings-hidden-files", "0 archivos ocultos");
    for label in [
        "Generados y compilación",
        "Lockfiles",
        "Código de terceros",
        "Configuración de agentes",
        "Tests",
    ] {
        assert!(
            app.find(&format!(r#"role:text "{label}""#)).is_some(),
            "missing file rule row {label}: {}",
            app.tree()
        );
    }

    app.click("settings-files-lockfiles-control");
    wait_saved(&mut app, &harness, |s| {
        s.files.lockfiles && !s.files.generated
    });
    wait_text(&mut app, "settings-hidden-files", "1 archivo oculto");
    app.click("settings-files-generated-control");
    wait_saved(&mut app, &harness, |s| s.files.generated);
    wait_text(&mut app, "settings-hidden-files", "2 archivos ocultos");

    app.keys("Escape");
    wait_settings_closed(&mut app);
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "Cargo.lock""#).is_none()));
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "dist""#).is_none()));
    assert!(app.find(r#"role:treeitem "a.rs""#).is_some());
    assert!(app.find(r#"#diff-list row 1 >> "a.rs""#).is_some());
    assert!(app.find(r#"#diff-list >> "Cargo.lock""#).is_none());
    assert!(app.find(r#"#diff-list >> "app.js""#).is_none());

    app.click("settings-btn");
    wait_settings_open(&mut app);
    ensure_visibility(&mut app);
    wait_text(&mut app, "settings-hidden-files", "2 archivos ocultos");
    app.click("settings-files-lockfiles-control");
    wait_saved(&mut app, &harness, |s| {
        !s.files.lockfiles && s.files.generated
    });
    wait_text(&mut app, "settings-hidden-files", "1 archivo oculto");
    scroll_to_workspaces(&mut app);
    app.click("settings-hide-empty");
    wait_saved(&mut app, &harness, |s| s.hide_empty);
    app.keys("Escape");
    wait_settings_closed(&mut app);
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "Cargo.lock""#).is_some()));
    assert!(app.find(r#"role:treeitem "dist""#).is_none());

    app.click("inicio");
    let home = app.wait_until(|app| {
        app.error().is_none() && app.find("home").is_some() && app.find("workspace").is_none()
    });
    assert!(home, "did not return home: {}", app.tree());
    assert!(app.find("workspace-empty").is_none());
    assert!(app.find("workspace-card-empty").is_none());
    assert!(app.find("workspace-a").is_some());
    assert_eq!(app.error(), None);
}

#[test]
fn tabs_navigate_via_shell_buttons_and_number_keys_outside_fields() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    open_workspace(&mut app, "workspace-a", "a");

    app.click("filter");
    assert!(app.wait_until(|app| app.ui.input.focused() == app.find("filter")));
    app.keys("2");
    app.frames(1);
    assert!(
        app.find("code-ready").is_some(),
        "2 switched tabs while filtering"
    );
    assert!(app.find("guide").is_none());
    app.fill("filter", "");
    app.frames(1);

    app.click("tab-guide");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("guide").is_some()
            && app.find("code-ready").is_none()
            && app.text("guide-title") == "Esta tarea no tiene guía"
            && app.find("guide-generate").is_some_and(|button| {
                app.ui
                    .semantics
                    .borrow()
                    .get(button)
                    .is_some_and(|node| !node.disabled)
            })
    }));
    app.click("tab-code");
    assert!(app.wait_until(|app| {
        app.error().is_none() && app.find("guide").is_none() && app.find("code-ready").is_some()
    }));

    app.click(r#"#diff-list >> "ctx""#);
    app.frames(1);
    app.keys("2");
    assert!(app.wait_until(|app| {
        app.error().is_none() && app.find("guide").is_some() && app.find("code-ready").is_none()
    }));
    app.keys("1");
    assert!(app.wait_until(|app| {
        app.error().is_none() && app.find("guide").is_none() && app.find("code-ready").is_some()
    }));
    assert_eq!(app.error(), None);
}

#[test]
fn loaded_settings_apply_to_the_shell_and_next_toggle_persists() {
    let initial = Settings {
        theme: ThemeChoice::Light,
        layout: DiffLayout::Split,
        compact_headers: true,
        hide_empty: false,
        files: FileRules {
            generated: true,
            lockfiles: true,
            ..FileRules::default()
        },
        ..Settings::default()
    };
    let harness = harness_with(initial);
    let (_, mut app) = ready_shell(&harness);
    let light = Color(0xff, 0xff, 0xff, 255);
    assert_eq!(main_panel_fill(&mut app), light);

    open_workspace(&mut app, "workspace-a", "a");
    assert!(app.find(r#"role:treeitem "Cargo.lock""#).is_none());
    assert!(app.find(r#"role:treeitem "dist""#).is_none());
    assert!(app.find(r#"role:treeitem "a.rs""#).is_some());
    assert!(app.find(r#"#diff-list row 4 >> "old""#).is_some());
    assert!(app.find(r#"#diff-list row 4 >> "new""#).is_some());
    assert!(
        app.find(r#"#diff-list row 1 >> role:button "Acciones del archivo""#)
            .is_some()
    );

    app.click("settings-btn");
    wait_settings_open(&mut app);
    ensure_visibility(&mut app);
    wait_text(&mut app, "settings-hidden-files", "2 archivos ocultos");
    app.click("settings-files-generated-control");
    wait_saved(&mut app, &harness, |s| {
        !s.files.generated
            && s.files.lockfiles
            && s.compact_headers
            && s.layout == DiffLayout::Split
    });
    wait_text(&mut app, "settings-hidden-files", "1 archivo oculto");
    app.keys("Escape");
    wait_settings_closed(&mut app);
    assert!(app.find(r#"role:treeitem "dist""#).is_some());
    assert!(app.find(r#"role:treeitem "Cargo.lock""#).is_none());
    assert_eq!(app.error(), None);
}

#[test]
fn reduced_motion_starts_shell_and_settings_and_sidebar_do_not_tween() {
    let harness = harness();
    let (_, mut app) = ready_shell_with(&harness, true);
    assert_eq!(app.error(), None);
    assert!(
        !app.clock.wants_frame(),
        "reduced-motion shell startup requested animation frames"
    );
    open_workspace(&mut app, "workspace-a", "a");

    app.keys("cmd+,");
    wait_settings_open(&mut app);
    assert_eq!(
        app.opacity("settings-panel"),
        1.,
        "reduced-motion settings entrance did not start at its final opacity"
    );
    assert!(
        !app.clock.wants_frame(),
        "reduced-motion settings entrance requested animation frames"
    );
    ensure_visibility(&mut app);
    wait_text(&mut app, "settings-hidden-files", "2 archivos ocultos");
    app.click("settings-files-lockfiles-control");
    wait_saved(&mut app, &harness, |s| !s.files.lockfiles);
    wait_text(&mut app, "settings-hidden-files", "1 archivo oculto");
    assert!(
        !app.clock.wants_frame(),
        "reduced-motion file rule change requested animation frames"
    );
    app.click("settings-files-lockfiles-control");
    wait_saved(&mut app, &harness, |s| s.files.lockfiles);
    wait_text(&mut app, "settings-hidden-files", "2 archivos ocultos");
    assert!(
        !app.clock.wants_frame(),
        "reduced-motion file rule restore requested animation frames"
    );
    app.keys("Escape");
    wait_settings_closed(&mut app);
    assert!(
        !app.clock.wants_frame(),
        "closing reduced-motion settings requested animation frames"
    );

    app.click("sidebar-collapse");
    let collapsed = app.wait_until(|app| {
        app.error().is_none()
            && app.bounds("sidebar").width == 46.
            && app.find("sidebar-reopen").is_some()
    });
    assert!(collapsed, "sidebar did not collapse: {}", app.tree());
    assert!(
        !app.clock.wants_frame(),
        "reduced-motion sidebar collapse requested animation frames"
    );
    app.click("sidebar-reopen");
    let reopened = app.wait_until(|app| {
        app.error().is_none()
            && app.bounds("sidebar").width > 0.
            && app.find("sidebar-reopen").is_none()
    });
    assert!(reopened, "sidebar did not reopen: {}", app.tree());
    assert!(
        !app.clock.wants_frame(),
        "reduced-motion sidebar reopen requested animation frames"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn resizing_across_the_mockup_breakpoint_recovers_space_for_the_diff() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    let viewport = app.ui.runtime.signal((1440., 720.));
    app.host.window_size(viewport.clone());
    open_workspace(&mut app, "workspace-a", "a");
    for (width, sidebar, files) in [(1260., 232., 264.), (760., 232., 264.), (1261., 288., 320.)] {
        viewport.set((width, 720.));
        app.ui.scene.borrow_mut().resize(width, 720.);
        app.frames(2);
        assert_eq!(app.bounds("sidebar").width, sidebar);
        assert_eq!(app.bounds("sidebar-search").width, sidebar - 16.);
        assert_eq!(app.bounds("role:tree").width, files);
        let diff = app.bounds("diff-list");
        assert!(
            diff.width >= 250. && diff.x + diff.width <= width,
            "{diff:?} at {width}"
        );
    }
    assert_eq!(app.error(), None);
}

#[test]
fn sidebar_search_fits_between_gutters_and_collapsed_controls_leave_tab_order() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    let sidebar = app.bounds("sidebar");
    let search = app.bounds("sidebar-search");
    let gutter = 8.;
    assert_eq!(sidebar.width, 232.);
    assert_eq!(search.x, sidebar.x + gutter);
    assert_eq!(search.width, sidebar.width - gutter * 2.);
    assert_eq!(search.x + search.width, sidebar.x + sidebar.width - gutter);
    let row = app.bounds("inicio").height;
    assert_eq!(row, 30.);
    assert_eq!(app.bounds("settings-btn").height, row);
    assert_eq!(app.bounds("settings-btn").width, row);
    // A workspace row's fill leaves 1 pt to the next row in the same pitch.
    assert_eq!(app.bounds("workspace-a").height, row - 1.);

    let hidden_ids = [
        "sidebar-search",
        "inicio",
        "settings-btn",
        "workspace-a",
        "workspace-default",
    ];
    let hidden: Vec<(NodeId, &str)> = hidden_ids
        .iter()
        .map(|id| {
            let node = app.find(id).unwrap_or_else(|| panic!("no `{id}`"));
            (node, *id)
        })
        .collect();
    for &(node, id) in &hidden {
        assert!(
            app.ui.scene.borrow().layout_visible(node),
            "`{id}` was hidden while the sidebar was expanded"
        );
    }

    app.click("sidebar-collapse");
    app.frames(3);
    let mid = app.bounds("sidebar");
    assert!(mid.width > 46. && mid.width < sidebar.width);
    let progress = (sidebar.width - mid.width) / (sidebar.width - 46.);
    assert!((app.bounds("titlebar").height - 44. * progress).abs() < 0.1);
    let collapsed = app.wait_until(|app| {
        app.error().is_none()
            && app.bounds("sidebar").width == 46.
            && app.find("sidebar-reopen").is_some()
    });
    assert!(collapsed, "sidebar did not collapse: {}", app.tree());
    for &(node, id) in &hidden {
        assert!(
            !app.ui.scene.borrow().layout_visible(node),
            "`{id}` stayed laid out while the sidebar was collapsed"
        );
    }
    for _ in 0..20 {
        app.keys("Tab");
        if let Some(focused) = app.ui.input.focused() {
            for &(node, id) in &hidden {
                assert_ne!(
                    focused, node,
                    "Tab reached `{id}` while the sidebar was collapsed"
                );
            }
        }
    }

    app.click("sidebar-reopen");
    let reopened = app.wait_until(|app| {
        app.error().is_none()
            && app.bounds("sidebar").width == sidebar.width
            && app.find("sidebar-reopen").is_none()
    });
    assert!(reopened, "sidebar did not reopen: {}", app.tree());
    for &(node, id) in &hidden {
        assert!(
            app.ui.scene.borrow().layout_visible(node),
            "`{id}` stayed hidden after reopening the sidebar"
        );
    }
    assert_eq!(app.error(), None);
}

#[test]
fn reduced_motion_toggled_after_mount_stops_existing_shell_and_settings_motion() {
    let initial = Settings {
        compact_headers: true,
        ..Settings::default()
    };
    let harness = harness_with(initial);
    let (_, mut app) = ready_shell_with(&harness, false);
    open_workspace(&mut app, "workspace-a", "a");

    app.keys("cmd+,");
    wait_settings_open(&mut app);
    assert!(
        app.clock.wants_frame(),
        "non-reduced settings entrance should be animating"
    );

    set_reduced_motion(&mut app, true);
    assert!(
        !app.clock.wants_frame(),
        "toggling reduced motion on did not stop the existing settings entrance animation"
    );
    ensure_visibility(&mut app);
    wait_text(&mut app, "settings-hidden-files", "2 archivos ocultos");
    app.click("settings-files-lockfiles-control");
    wait_saved(&mut app, &harness, |s| !s.files.lockfiles);
    wait_text(&mut app, "settings-hidden-files", "1 archivo oculto");
    assert!(
        !app.clock.wants_frame(),
        "file rule change requested frames after reduced motion was toggled on"
    );

    app.keys("Escape");
    wait_settings_closed(&mut app);
    assert!(
        !app.clock.wants_frame(),
        "closing settings requested frames after reduced motion was toggled on"
    );

    app.click(r#"#diff-list row 1 >> role:button "Acciones del archivo""#);
    app.frames(1);
    assert!(
        !app.clock.wants_frame(),
        "compact file actions requested frames after reduced motion was toggled on"
    );

    app.click("sidebar-collapse");
    let collapsed = app.wait_until(|app| {
        app.error().is_none()
            && app.bounds("sidebar").width == 46.
            && app.find("sidebar-reopen").is_some()
    });
    assert!(collapsed, "sidebar did not collapse: {}", app.tree());
    assert!(
        !app.clock.wants_frame(),
        "sidebar collapse requested frames after reduced motion was toggled on"
    );
    app.click("sidebar-reopen");
    let reopened = app.wait_until(|app| {
        app.error().is_none()
            && app.bounds("sidebar").width > 0.
            && app.find("sidebar-reopen").is_none()
    });
    assert!(reopened, "sidebar did not reopen: {}", app.tree());
    assert!(
        !app.clock.wants_frame(),
        "sidebar reopen requested frames after reduced motion was toggled on"
    );

    set_reduced_motion(&mut app, false);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    assert!(
        app.clock.wants_frame(),
        "settings entrance did not animate after reduced motion turned off"
    );
    app.frames(12);
    assert!(
        !app.clock.wants_frame(),
        "settings entrance did not settle: {}",
        app.tree()
    );
    ensure_visibility(&mut app);
    scroll_to_workspaces(&mut app);
    app.click("settings-hide-empty");
    wait_saved(&mut app, &harness, |s| s.hide_empty);
    assert!(
        app.clock.wants_frame(),
        "switch toggle did not animate after reduced motion turned off"
    );
    app.frames(10);
    assert!(
        !app.clock.wants_frame(),
        "switch toggle did not settle after reduced motion turned off"
    );
    app.ui
        .dispatch(zgx::input::InputEvent::PointerMove { x: 0., y: 0. });
    app.frames(10);
    app.keys("Escape");
    wait_settings_closed(&mut app);
    assert!(
        !app.clock.wants_frame(),
        "closing settings left frames requested"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn reduced_motion_compact_file_actions_reveal_without_animation_frames() {
    let initial = Settings {
        theme: ThemeChoice::System,
        layout: DiffLayout::Unified,
        compact_headers: true,
        hide_empty: false,
        files: FileRules {
            generated: false,
            lockfiles: false,
            ..FileRules::default()
        },
        ..Settings::default()
    };
    let harness = harness_with(initial);
    let (_, mut app) = ready_shell_with(&harness, true);
    open_workspace(&mut app, "workspace-a", "a");
    assert!(
        app.find(r#"#diff-list row 1 >> role:button "Acciones del archivo""#)
            .is_some(),
        "compact file actions did not render: {}",
        app.tree()
    );
    assert!(
        !app.clock.wants_frame(),
        "compact file actions waited for a reveal frame at rest"
    );
    app.click(r#"#diff-list row 1 >> role:button "Acciones del archivo""#);
    assert!(
        !app.clock.wants_frame(),
        "reduced-motion compact file actions requested animation frames"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn settings_fade_in_as_one_surface() {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let harness = harness_with(Settings {
            theme,
            ..Settings::default()
        });
        let (_, mut app) = ready_shell(&harness);
        app.keys("cmd+,");
        wait_settings_open(&mut app);
        let bounds = app.bounds("settings-panel");
        let panel = app.find("settings-panel").expect("settings surface");
        let scene = app.ui.scene.borrow();
        let NodeKind::Panel { quad, .. } = scene.kind(panel) else {
            panic!("settings surface must paint its own container");
        };
        assert_ne!(quad.fill.3, 0);
        assert_eq!(quad.border_width, 1.);
        assert!(!quad.shadows().is_empty());
        drop(scene);
        let mut previous = app.opacity("settings-panel");
        assert!(previous < 0.5, "opening opacity {previous}");
        for frame in 0..12 {
            app.frame();
            let opacity = app.opacity("settings-panel");
            assert_eq!(opacity, app.opacity("dialog-scrim"));
            assert!(opacity >= previous);
            if frame == 2 {
                assert!(opacity > previous && opacity < 1.);
            }
            assert_eq!(bounds, app.bounds("settings-panel"));
            previous = opacity;
        }
        assert_eq!(previous, 1.);
    }
}

#[test]
fn switch_knob_stays_centered_and_travels_between_equal_insets() {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let harness = harness_with(Settings {
            theme,
            ..Settings::default()
        });
        let (_, mut app) = ready_shell(&harness);
        app.keys("cmd+,");
        wait_settings_open(&mut app);
        ensure_visibility(&mut app);
        app.frames(12);
        scroll_to_workspaces(&mut app);
        let track = app.bounds("settings-hide-empty-track");
        let knob = app.find("settings-hide-empty-knob").expect("switch knob");
        let position = |app: &TestApp| {
            let rect = app.ui.scene.borrow().transformed_bounds(knob);
            assert_eq!(rect.y - track.y, 2.);
            assert_eq!(track.height - rect.height, 4.);
            rect.x - track.x
        };
        assert_eq!(position(&app), 2.);
        for target in [16., 2.] {
            app.click("settings-hide-empty");
            app.frames(2);
            let x = position(&app);
            assert!(x > 2. && x < 16., "intermediate position {x}");
            app.frames(10);
            assert_eq!(position(&app), target);
        }
    }
}

#[test]
fn both_dialogs_zoom_and_fade_out_before_unmounting() {
    use zgx::input::{InputEvent, PointerButton};
    for (shortcut, panel, dismissal) in [
        ("cmd+,", "settings-panel", "Escape"),
        ("cmd+,", "settings-panel", "settings-close"),
        ("cmd+,", "settings-panel", "backdrop"),
        ("cmd+k", "palette-panel", "Escape"),
        ("cmd+k", "palette-panel", "cmd+k"),
        ("cmd+k", "palette-panel", "backdrop"),
    ] {
        let harness = harness();
        let (_, mut app) = ready_shell(&harness);
        app.keys(shortcut);
        assert!(app.wait_until(|app| app.shown(panel)));
        let node = app.find(panel).expect("dialog panel");
        let bounds = app.bounds(panel);
        let width = |app: &TestApp| app.ui.scene.borrow().transformed_bounds(node).width;
        app.frames(2);
        assert!(width(&app) > bounds.width * 0.95 && width(&app) < bounds.width);
        app.frames(6);
        assert_eq!(app.opacity(panel), 1.);
        assert_eq!(app.bounds("dialog-scrim").width, 1100.);
        assert_eq!(app.bounds("dialog-scrim").height, 720.);
        match dismissal {
            "settings-close" => app.click(dismissal),
            "backdrop" => {
                let button = PointerButton::Primary;
                app.ui.dispatch(InputEvent::PointerDown {
                    x: 50.,
                    y: 50.,
                    button,
                });
                app.ui.dispatch(InputEvent::PointerUp {
                    x: 50.,
                    y: 50.,
                    button,
                });
            }
            _ => app.keys(dismissal),
        }
        app.frames(3);
        assert!(app.shown(panel), "{panel} unmounted on {dismissal}");
        let opacity = app.opacity(panel);
        assert!(
            opacity > 0. && opacity < 1.,
            "{panel} on {dismissal}: {opacity}"
        );
        assert_eq!(opacity, app.opacity("dialog-scrim"));
        assert!((width(&app) / bounds.width - (0.95 + 0.05 * opacity)).abs() < 0.001);
        assert_eq!(app.bounds(panel), bounds);
        app.frames(6);
        assert!(!app.shown(panel), "{panel} stayed open on {dismissal}");
        assert_eq!(app.error(), None);
    }
}

#[test]
fn sidebar_search_lines_up_with_projects_and_workspaces_are_indented_under_them() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    let search = app.bounds(r#"#sidebar-search >> "Buscar…""#);
    let project = app.bounds("project-name-/work/repo");
    let workspace = app.bounds(r#"#workspace-a >> "a""#);
    assert_eq!(search.x, project.x);
    assert!(
        workspace.x > project.x + 10.,
        "workspace labels sit one level under their project: {workspace:?} vs {project:?}"
    );
}

#[test]
fn theme_catalog_matches_tokens_declared_in_theme_luau() {
    let harness = harness();
    let (_desktop, app) = mount_real_shell(&harness);
    let themes = Themes::of(&app.ui.runtime);
    let registered = themes.theme("reviu-dark").expect("reviu-dark registered");
    let mut declared: std::collections::BTreeSet<String> = themes
        .token_names()
        .into_iter()
        .map(|name| name.to_string())
        .filter(|name| {
            name.starts_with("reviu.")
                && !matches!(
                    name.as_str(),
                    "reviu.size.unifiedGutter" | "reviu.stack.connector"
                )
        })
        .collect();
    for (id, source) in registered.tokens() {
        let name = id.name().to_string();
        if name.starts_with("reviu.")
            || matches!(name.as_str(), "scrollbar.track" | "backdrop")
            || source.contains("reviu.")
        {
            continue;
        }
        declared.insert(name);
    }
    let catalog: std::collections::BTreeSet<String> = reviu_core::domain::theme::catalog()
        .iter()
        .map(|spec| spec.name.to_string())
        .collect();
    let extra: Vec<&String> = declared.difference(&catalog).collect();
    let missing: Vec<&String> = catalog.difference(&declared).collect();
    assert!(
        extra.is_empty() && missing.is_empty(),
        "theme.luau and catalog disagree: extra in file {extra:?}, missing from file {missing:?}"
    );
}

#[test]
fn theme_editor_opens_with_name_filter_and_lazily_built_groups() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    assert!(app.find("settings-appearance").is_some());
    assert_eq!(app.bounds("settings-panel").width, 960.);
    app.click("settings-theme-new-dark");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.find("settings-editor").is_some()
                && app.find("settings-theme-name").is_some()
                && app.find("settings-theme-filter").is_some()
        }),
        "editor did not open: {:?}",
        app.error()
    );
    assert_eq!(app.text("settings-theme-name"), "Zeron Dark copia");
    assert!(app.texts().iter().any(|text| text == "Superficies"));
    assert!(
        app.find("settings-token-motion-ease-standard").is_none(),
        "offscreen token rows were mounted eagerly"
    );
    app.fill("settings-theme-filter", "acento");
    assert!(app.wait_until(|app| app.find("settings-section-accent").is_some()));
    assert!(app.find("settings-section-text").is_none());
    app.fill("settings-theme-filter", "no-existe-xyz");
    assert!(app.wait_until(|app| app.texts().iter().any(|text| text == "Sin resultados")));
    app.fill("settings-theme-filter", "");
    assert!(app.wait_until(|app| app.find("settings-section-surfaces").is_some()));
    assert_eq!(app.error(), None);
}

fn filter_tokens(app: &mut TestApp, text: &str) {
    app.fill("settings-theme-filter", text);
    app.frames(1);
}

#[test]
fn theme_create_change_colour_and_size_save_live_and_discard_restores() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    let initial = main_panel_fill(&mut app);
    let sidebar = app.bounds("sidebar").width;

    app.click("settings-btn");
    wait_settings_open(&mut app);
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));

    filter_tokens(&mut app, "Superficie base");
    assert!(
        app.wait_until(|app| app.find("settings-token-reviu-surface-hex").is_some()),
        "colour token row missing: {}",
        app.tree()
    );
    app.fill("settings-token-reviu-surface-hex", "#123456");
    assert!(
        app.wait_until(|app| main_panel_fill(app) == Color(0x12, 0x34, 0x56, 255)),
        "live colour did not apply: {:?}",
        main_panel_fill(&mut app)
    );

    filter_tokens(&mut app, "sidebarCompact");
    assert!(
        app.wait_until(|app| app
            .find("settings-token-reviu-size-sidebarCompact-value")
            .is_some()),
        "size token row missing: {}",
        app.tree()
    );
    app.fill("settings-token-reviu-size-sidebarCompact-value", "240");
    assert!(
        app.wait_until(|app| app.bounds("sidebar").width == 240.),
        "live size did not apply: {}",
        app.bounds("sidebar").width
    );

    // Discard restores the exact values and saves nothing.
    app.keys("Escape");
    assert!(
        app.wait_until(|app| app.find("settings-theme-discard").is_some()),
        "dirty draft did not prompt: {}",
        app.tree()
    );
    app.click("settings-theme-discard");
    wait_settings_closed(&mut app);
    assert_eq!(main_panel_fill(&mut app), initial);
    assert_eq!(app.bounds("sidebar").width, sidebar);
    assert!(
        harness.saved().is_empty(),
        "discard saved settings: {:?}",
        harness.saved()
    );

    // Create again and save.
    app.keys("cmd+,");
    wait_settings_open(&mut app);
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    filter_tokens(&mut app, "Superficie base");
    assert!(app.wait_until(|app| app.find("settings-token-reviu-surface-hex").is_some()));
    app.fill("settings-token-reviu-surface-hex", "#123456");
    assert!(app.wait_until(|app| main_panel_fill(app) == Color(0x12, 0x34, 0x56, 255)));
    filter_tokens(&mut app, "sidebarCompact");
    assert!(app.wait_until(|app| {
        app.find("settings-token-reviu-size-sidebarCompact-value")
            .is_some()
    }));
    app.fill("settings-token-reviu-size-sidebarCompact-value", "240");
    assert!(app.wait_until(|app| app.bounds("sidebar").width == 240.));
    app.click("settings-theme-save");
    assert!(app.wait_until(|app| {
        !harness.saved().is_empty()
            && app.find("settings-editor").is_none()
            && app.find("settings-appearance").is_some()
    }));
    let saved = harness.saved().last().cloned().expect("saved");
    assert_eq!(saved.themes.len(), 1);
    assert_eq!(saved.themes[0].tokens["reviu.surface"], "#123456");
    assert_eq!(saved.themes[0].tokens["reviu.size.sidebarCompact"], "240");
    assert_eq!(
        saved.dark_theme.as_ref().map(|id| id.as_str()),
        Some(saved.themes[0].id.as_str())
    );
    assert_eq!(main_panel_fill(&mut app), Color(0x12, 0x34, 0x56, 255));
    assert_eq!(app.bounds("sidebar").width, 240.);
    assert_eq!(app.error(), None);
}

fn create_dirty_draft(app: &mut TestApp) {
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    filter_tokens(app, "Superficie base");
    assert!(app.wait_until(|app| app.find("settings-token-reviu-surface-hex").is_some()));
    app.fill("settings-token-reviu-surface-hex", "#223344");
    assert!(app.wait_until(|app| main_panel_fill(app) == Color(0x22, 0x33, 0x44, 255)));
}

fn trigger_leave(app: &mut TestApp, path: &str) {
    match path {
        "escape" => app.keys("Escape"),
        "close" => app.click("settings-close"),
        "backdrop" => {
            use zgx::input::{InputEvent, PointerButton};
            let button = PointerButton::Primary;
            app.ui.dispatch(InputEvent::PointerDown {
                x: 50.,
                y: 50.,
                button,
            });
            app.ui.dispatch(InputEvent::PointerUp {
                x: 50.,
                y: 50.,
                button,
            });
            app.settle();
        }
        "cmd+k" => app.keys("cmd+k"),
        "back" => app.click("settings-theme-back"),
        _ => panic!("unknown path"),
    }
}

fn node_disabled(app: &mut TestApp, id: &str) -> bool {
    let node = app.find(id).unwrap_or_else(|| panic!("no node `{id}`"));
    let semantics = app.ui.semantics.borrow();
    semantics.get(node).is_some_and(|node| node.disabled)
}

fn wait_prompt(app: &mut TestApp) {
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.find("settings-theme-discard").is_some()
                && app.find("settings-theme-continue").is_some()
                && app.find("settings-theme-save").is_some()
                && app.find("settings-editor").is_some()
        }),
        "unsaved prompt did not appear: {}",
        app.tree()
    );
}

#[test]
fn every_dirty_leave_path_asks_then_finishes_after_discard_or_keep_editing() {
    let initial_dark = Color(0x16, 0x16, 0x17, 255);
    for path in ["escape", "close", "backdrop", "cmd+k", "back"] {
        let harness = harness_with(Settings {
            dark_theme: None,
            light_theme: None,
            ..Settings::default()
        });
        let (desktop, mut app) = ready_shell(&harness);
        app.click("settings-btn");
        wait_settings_open(&mut app);
        create_dirty_draft(&mut app);
        trigger_leave(&mut app, path);
        wait_prompt(&mut app);
        assert!(desktop.state.borrow().theme_draft.is_some());
        app.click("settings-theme-continue");
        assert!(
            app.wait_until(|app| {
                app.find("settings-theme-discard").is_none()
                    && app.find("settings-editor").is_some()
                    && app.find("settings-theme-cancel").is_some()
            }),
            "keep editing did not restore the editor on {path}: {}",
            app.tree()
        );
        assert_eq!(
            desktop
                .state
                .borrow()
                .theme_draft
                .as_ref()
                .map(|d| d.dirty()),
            Some(true)
        );
        trigger_leave(&mut app, path);
        wait_prompt(&mut app);
        app.click("settings-theme-discard");
        if path == "cmd+k" {
            assert!(
                app.wait_until(|app| {
                    app.shown("command-palette") && !app.shown("settings-modal")
                }),
                "cmd+k did not open palette after discard: {}",
                app.tree()
            );
        } else if path == "back" {
            assert!(
                app.wait_until(|app| {
                    app.shown("settings-modal") && app.find("settings-appearance").is_some()
                }),
                "going back did not reach the themes after discard: {}",
                app.tree()
            );
        } else {
            wait_settings_closed(&mut app);
        }
        assert!(harness.saved().is_empty(), "{path} saved on discard");
        assert!(app.wait_until(|app| main_panel_fill(app) == initial_dark));
        assert!(app.wait_until(|_| desktop.state.borrow().theme_draft.is_none()));
        assert_eq!(app.error(), None);
    }
}

#[test]
fn prompt_save_finishes_the_pending_exit_and_persists_the_theme() {
    for path in ["close", "escape", "back"] {
        let harness = harness();
        let (desktop, mut app) = ready_shell(&harness);
        app.click("settings-btn");
        wait_settings_open(&mut app);
        create_dirty_draft(&mut app);
        trigger_leave(&mut app, path);
        wait_prompt(&mut app);
        app.click("settings-theme-save");
        if path == "back" {
            assert!(app.wait_until(|app| app.find("settings-appearance").is_some()));
            assert!(app.shown("settings-modal"));
        } else {
            wait_settings_closed(&mut app);
        }
        assert!(app.wait_until(|_| !harness.saved().is_empty()));
        assert_eq!(harness.saved().last().unwrap().themes.len(), 1);
        assert!(desktop.state.borrow().theme_draft.is_none());
        assert_eq!(main_panel_fill(&mut app), Color(0x22, 0x33, 0x44, 255));
        assert_eq!(app.error(), None);
    }
}

#[test]
fn untouched_new_drafts_and_clean_existing_drafts_leave_without_asking() {
    for path in ["escape", "close", "backdrop", "cmd+k", "back"] {
        let harness = harness();
        let (desktop, mut app) = ready_shell(&harness);
        app.click("settings-btn");
        wait_settings_open(&mut app);
        app.click("settings-theme-new-dark");
        assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
        trigger_leave(&mut app, path);
        if path == "cmd+k" {
            assert!(
                app.wait_until(|app| app.shown("command-palette") && !app.shown("settings-modal"))
            );
        } else if path == "back" {
            assert!(app.wait_until(|app| {
                app.shown("settings-modal") && app.find("settings-appearance").is_some()
            }));
        } else {
            wait_settings_closed(&mut app);
        }
        assert!(app.wait_until(|_| desktop.state.borrow().theme_draft.is_none()));
        assert!(
            harness.saved().is_empty(),
            "{path} saved an untouched draft"
        );
        assert_eq!(app.error(), None);
    }

    // An existing custom theme opened unchanged does not ask either.
    let harness = harness();
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    app.click("settings-theme-save");
    assert!(app.wait_until(|_| !harness.saved().is_empty()));
    assert_eq!(app.bounds("settings-panel").width, 960.);
    let saved_id = harness.saved().last().unwrap().themes[0]
        .id
        .as_str()
        .to_string();
    assert!(app.wait_until(|app| {
        app.find(&format!("settings-theme-edit-{saved_id}"))
            .is_some()
    }));
    reveal_theme_actions(&mut app, &saved_id);
    app.click(&format!("settings-theme-edit-{saved_id}"));
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    assert!(
        node_disabled(&mut app, "settings-theme-save"),
        "nothing to save yet"
    );
    app.keys("Escape");
    wait_settings_closed(&mut app);
    assert!(app.wait_until(|_| desktop.state.borrow().theme_draft.is_none()));
    assert_eq!(harness.saved().len(), 1, "clean edit saved again on leave");
    assert_eq!(app.error(), None);
}

#[test]
fn themes_list_duplicates_edits_and_confirms_delete_in_place() {
    use reviu_core::domain::theme::Appearance;
    let harness = harness();
    let (desktop, mut app) = ready_shell(&harness);
    let default_fill = main_panel_fill(&mut app);
    app.click("settings-btn");
    wait_settings_open(&mut app);

    assert!(app.find("settings-theme-duplicate-base-dark").is_some());
    assert!(app.find("settings-theme-duplicate-base-light").is_some());
    assert!(app.find("settings-theme-edit-base-dark").is_none());
    assert!(app.find("settings-theme-delete-base-light").is_none());

    // Save a first custom theme with the default generated name.
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    app.click("settings-theme-save");
    assert!(app.wait_until(|app| {
        app.find("settings-theme-row-theme-1").is_some() && !harness.saved().is_empty()
    }));
    let saved = harness.saved().last().cloned().expect("saved");
    assert_eq!(saved.themes[0].name, "Zeron Dark copia");
    assert_eq!(
        saved.dark_theme.as_ref().map(|id| id.as_str()),
        Some("theme-1")
    );
    assert!(app.find("settings-theme-edit-theme-1").is_some());
    assert!(app.find("settings-theme-delete-theme-1").is_some());

    // Duplicate the base theme into a second custom theme and rename it.
    reveal_theme_actions(&mut app, "base-dark");
    app.click("settings-theme-duplicate-base-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    assert_eq!(app.text("settings-theme-name"), "Zeron Dark copia 2");
    app.fill("settings-theme-name", "Duplicado");
    app.click("settings-theme-save");
    assert!(app.wait_until(|app| {
        app.find("settings-theme-row-theme-2").is_some() && harness.saved().len() >= 2
    }));
    {
        let state = desktop.state.borrow();
        assert_eq!(state.settings.themes.len(), 2);
        assert_eq!(state.settings.themes[1].name, "Duplicado");
        assert_eq!(
            state.settings.dark_theme.as_ref().map(|id| id.as_str()),
            Some("theme-2")
        );
        assert_eq!(
            state.settings.light_theme,
            Some(Appearance::Light.default_theme())
        );
    }

    // Duplicating a custom theme copies its tokens and opens a new draft.
    reveal_theme_actions(&mut app, "theme-1");
    app.click("settings-theme-duplicate-theme-1");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    assert_eq!(app.text("settings-theme-name"), "Zeron Dark copia copia");
    app.keys("Escape");
    // Untouched copy has no overrides over its base, so it asks nothing.
    wait_settings_closed(&mut app);
    assert!(desktop.state.borrow().theme_draft.is_none());

    // Edit an existing theme: saving keeps assignments, updates its tokens
    // and moves its card to where the new name sorts.
    app.keys("cmd+,");
    wait_settings_open(&mut app);
    let first = app.bounds("settings-theme-row-catppuccin-mocha");
    let last = app.bounds("settings-theme-row-theme-1");
    assert!(
        last.y > first.y,
        "a copy of Zeron Dark sorts last: {last:?}"
    );
    reveal_theme_actions(&mut app, "theme-1");
    app.click("settings-theme-edit-theme-1");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    assert_eq!(app.text("settings-theme-name"), "Zeron Dark copia");
    app.fill("settings-theme-name", "Árbol");
    filter_tokens(&mut app, "Superficie base");
    assert!(app.wait_until(|app| app.find("settings-token-reviu-surface-hex").is_some()));
    app.fill("settings-token-reviu-surface-hex", "#010203");
    app.click("settings-theme-save");
    assert!(app.wait_until(|app| {
        app.find("settings-theme-row-theme-1").is_some() && harness.saved().len() >= 3
    }));
    assert!(
        app.wait_until(|app| {
            let renamed = app.bounds("settings-theme-row-theme-1");
            let next = app.bounds("settings-theme-row-catppuccin-mocha");
            (renamed.y - next.y).abs() < 0.01 && renamed.x < next.x
        }),
        "the renamed card does not lead its group"
    );
    {
        let state = desktop.state.borrow();
        assert_eq!(state.settings.themes[0].name, "Árbol");
        assert_eq!(state.settings.themes[0].tokens["reviu.surface"], "#010203");
        assert_eq!(
            state.settings.dark_theme.as_ref().map(|id| id.as_str()),
            Some("theme-2")
        );
        assert_eq!(main_panel_fill(&mut app), Color(0x16, 0x16, 0x17, 255));
    }

    // Delete confirms in place, and cancelling restores the normal actions.
    reveal_theme_actions(&mut app, "theme-2");
    app.click("settings-theme-delete-theme-2");
    assert!(app.wait_until(|app| app.find("settings-theme-confirm-theme-2").is_some()));
    assert!(app.find("settings-theme-cancel-delete-theme-2").is_some());
    assert!(app.find("settings-theme-row-theme-2").is_some());
    app.click("settings-theme-cancel-delete-theme-2");
    assert!(app.wait_until(|app| {
        app.find("settings-theme-confirm-theme-2").is_none()
            && app.find("settings-theme-delete-theme-2").is_some()
    }));
    reveal_theme_actions(&mut app, "theme-2");
    app.click("settings-theme-delete-theme-2");
    assert!(app.wait_until(|app| app.find("settings-theme-confirm-theme-2").is_some()));
    app.click("settings-theme-confirm-theme-2");
    assert!(app.wait_until(|app| {
        app.find("settings-theme-row-theme-2").is_none() && harness.saved().len() >= 4
    }));
    {
        let state = desktop.state.borrow();
        assert_eq!(state.settings.themes.len(), 1);
        assert_eq!(state.settings.themes[0].id.as_str(), "theme-1");
        assert_eq!(
            state.settings.dark_theme,
            Some(Appearance::Dark.default_theme())
        );
        assert_eq!(
            state.settings.light_theme,
            Some(Appearance::Light.default_theme())
        );
    }
    assert!(app.wait_until(|app| main_panel_fill(app) == default_fill));
    assert_eq!(app.error(), None);
}

#[test]
fn system_mode_uses_assigned_dark_and_light_themes_and_follows_appearance() {
    use zgx::theme::Appearance;
    let harness = harness();
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);

    // Dark custom theme with surface #112233.
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    filter_tokens(&mut app, "Superficie base");
    assert!(app.wait_until(|app| app.find("settings-token-reviu-surface-hex").is_some()));
    app.fill("settings-token-reviu-surface-hex", "#112233");
    app.click("settings-theme-save");
    assert!(app.wait_until(|app| {
        app.find("settings-appearance").is_some() && !harness.saved().is_empty()
    }));
    assert_eq!(main_panel_fill(&mut app), Color(0x11, 0x22, 0x33, 255));

    // Light custom theme from the base light theme, surface #445566.
    reveal_theme_actions(&mut app, "base-light");
    app.click("settings-theme-duplicate-base-light");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    filter_tokens(&mut app, "Superficie base");
    assert!(app.wait_until(|app| app.find("settings-token-reviu-surface-hex").is_some()));
    app.fill("settings-token-reviu-surface-hex", "#445566");
    app.click("settings-theme-save");
    assert!(app.wait_until(|app| {
        app.find("settings-theme-row-theme-2").is_some() && harness.saved().len() >= 2
    }));
    {
        let state = desktop.state.borrow();
        assert_eq!(
            state.settings.dark_theme.as_ref().map(|id| id.as_str()),
            Some("theme-1")
        );
        assert_eq!(
            state.settings.light_theme.as_ref().map(|id| id.as_str()),
            Some("theme-2")
        );
        assert_eq!(state.settings.theme, ThemeChoice::System);
    }
    assert_eq!(main_panel_fill(&mut app), Color(0x11, 0x22, 0x33, 255));

    app.ui.theme().set_system_appearance(Appearance::Light);
    app.frames(2);
    assert_eq!(main_panel_fill(&mut app), Color(0x44, 0x55, 0x66, 255));
    app.ui.theme().set_system_appearance(Appearance::Dark);
    app.frames(2);
    assert_eq!(main_panel_fill(&mut app), Color(0x11, 0x22, 0x33, 255));

    // Explicit dark stays dark when the system turns light; System follows again.
    app.click(r#"role:radio "Oscuro""#);
    wait_saved(&mut app, &harness, |s| s.theme == ThemeChoice::Dark);
    app.ui.theme().set_system_appearance(Appearance::Light);
    app.frames(2);
    assert_eq!(main_panel_fill(&mut app), Color(0x11, 0x22, 0x33, 255));
    app.click(r#"role:radio "Sistema""#);
    wait_saved(&mut app, &harness, |s| s.theme == ThemeChoice::System);
    assert!(app.wait_until(|app| main_panel_fill(app) == Color(0x44, 0x55, 0x66, 255)));
    app.ui.theme().set_system_appearance(Appearance::Dark);
    app.frames(2);
    assert_eq!(main_panel_fill(&mut app), Color(0x11, 0x22, 0x33, 255));
    assert_eq!(app.error(), None);
}

fn draft_surface(desktop: &Desktop) -> Option<String> {
    desktop
        .state
        .borrow()
        .theme_draft
        .as_ref()
        .and_then(|d| d.theme.tokens.get("reviu.surface").cloned())
}

fn pointer(app: &mut TestApp, event: zgx::input::InputEvent) {
    app.ui.dispatch(event);
    app.settle();
}

#[test]
fn colour_picker_drags_keys_closes_on_escape_and_coalesces_per_frame() {
    use zgx::input::{InputEvent, PointerButton};
    use zgx::semantics::Role;
    let harness = harness();
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    filter_tokens(&mut app, "Superficie base");
    assert!(app.wait_until(|app| app.find("settings-token-reviu-surface-hex").is_some()));

    // Focus and caret survive a valid hex edit, including a second edit after
    // the model echoed the canonical value back.
    let hex = app
        .find("settings-token-reviu-surface-hex")
        .expect("hex field");
    app.click("settings-token-reviu-surface-hex");
    app.keys("cmd+a");
    app.keys("Backspace");
    app.ui.dispatch(InputEvent::Text("#123456".into()));
    app.settle();
    assert!(app.wait_until(|_| draft_surface(&desktop).as_deref() == Some("#123456")));
    assert_eq!(app.ui.input.focused(), Some(hex));
    assert_eq!(app.text("settings-token-reviu-surface-hex"), "#123456");
    app.keys("Backspace");
    app.ui.dispatch(InputEvent::Text("7".into()));
    app.settle();
    assert!(app.wait_until(|_| draft_surface(&desktop).as_deref() == Some("#123457")));
    assert_eq!(app.ui.input.focused(), Some(hex));
    assert_eq!(app.text("settings-token-reviu-surface-hex"), "#123457");

    // Invalid hex stays in the field, does not dispatch, and blurring restores
    // the last valid value.
    let valid = draft_surface(&desktop).unwrap();
    app.fill("settings-token-reviu-surface-hex", "zzzz");
    assert_eq!(app.text("settings-token-reviu-surface-hex"), "zzzz");
    assert_eq!(draft_surface(&desktop).as_deref(), Some(valid.as_str()));
    assert_eq!(app.ui.input.focused(), Some(hex));
    app.click("settings-theme-filter");
    assert!(app.wait_until(|app| app.text("settings-token-reviu-surface-hex") == valid));
    assert_eq!(draft_surface(&desktop).as_deref(), Some(valid.as_str()));

    // Open the picker popover.
    app.click("settings-token-reviu-surface-swatch");
    assert!(
        app.wait_until(|app| app.shown("settings-token-reviu-surface-picker")),
        "picker did not open: {}",
        app.tree()
    );
    let picker = app.bounds("settings-token-reviu-surface-picker");
    assert!(
        picker.x >= 0.
            && picker.y >= 0.
            && picker.x + picker.width <= 1100.
            && picker.y + picker.height <= 720.
    );
    for (id, expected_role, expected_text) in [
        (
            "settings-token-reviu-surface-sv",
            Role::Slider,
            "Saturación",
        ),
        ("settings-token-reviu-surface-hue", Role::Slider, "Tono"),
        ("settings-token-reviu-surface-alpha", Role::Slider, "Alfa"),
    ] {
        let node = app
            .find(id)
            .unwrap_or_else(|| panic!("no picker control `{id}`"));
        let semantics = app.ui.semantics.borrow();
        let semantic = semantics.get(node).expect("picker semantics");
        assert_eq!(semantic.role, expected_role, "{id}");
        assert!(
            semantic
                .value
                .as_deref()
                .is_some_and(|text| text.contains(expected_text)),
            "{id} value text {:?}",
            semantic.value
        );
    }

    // Escape with the popover open only closes the popover, even with a dirty
    // draft and settings open.
    app.keys("Escape");
    assert!(app.wait_until(|app| {
        !app.shown("settings-token-reviu-surface-picker")
            && app.shown("settings-modal")
            && app.find("settings-editor").is_some()
            && app.find("settings-theme-discard").is_none()
    }));

    // Open again and drive hue with the pointer; set the SV area to black,
    // change hue while at zero, then drag to the bright corner and check the
    // hue was kept across the zero saturation/value state.
    app.click("settings-token-reviu-surface-swatch");
    assert!(app.wait_until(|app| app.shown("settings-token-reviu-surface-picker")));
    let hue_bounds = app.bounds("settings-token-reviu-surface-hue");
    let hue_x = hue_bounds.x + hue_bounds.width / 3.;
    let hue_y = hue_bounds.y + hue_bounds.height / 2.;
    let button = PointerButton::Primary;
    pointer(&mut app, InputEvent::PointerMove { x: hue_x, y: hue_y });
    pointer(
        &mut app,
        InputEvent::PointerDown {
            x: hue_x,
            y: hue_y,
            button,
        },
    );
    pointer(
        &mut app,
        InputEvent::PointerUp {
            x: hue_x,
            y: hue_y,
            button,
        },
    );
    app.frames(1);
    let sv_bounds = app.bounds("settings-token-reviu-surface-sv");
    let to_sv = |_app: &mut TestApp, fx: f32, fy: f32| {
        let x = sv_bounds.x + sv_bounds.width * fx;
        let y = sv_bounds.y + sv_bounds.height * fy;
        (x, y)
    };
    let (bx, by) = to_sv(&mut app, 0.001, 0.999);
    pointer(
        &mut app,
        InputEvent::PointerDown {
            x: bx,
            y: by,
            button,
        },
    );
    pointer(&mut app, InputEvent::PointerMove { x: bx, y: by });
    pointer(
        &mut app,
        InputEvent::PointerUp {
            x: bx,
            y: by,
            button,
        },
    );
    app.frames(1);
    assert_eq!(draft_surface(&desktop).as_deref(), Some("#000000"));

    // Hue at 240 while saturation/value are still zero.
    let hue_bounds = app.bounds("settings-token-reviu-surface-hue");
    let hue_x = hue_bounds.x + hue_bounds.width * 2. / 3.;
    let hue_y = hue_bounds.y + hue_bounds.height / 2.;
    pointer(&mut app, InputEvent::PointerMove { x: hue_x, y: hue_y });
    pointer(
        &mut app,
        InputEvent::PointerDown {
            x: hue_x,
            y: hue_y,
            button,
        },
    );
    pointer(
        &mut app,
        InputEvent::PointerUp {
            x: hue_x,
            y: hue_y,
            button,
        },
    );
    app.frames(1);
    assert_eq!(draft_surface(&desktop).as_deref(), Some("#000000"));

    // Drag from inside the SV area to far outside it (pointer capture).
    let (tx, ty) = to_sv(&mut app, 0.999, 0.001);
    pointer(
        &mut app,
        InputEvent::PointerDown {
            x: tx - 40.,
            y: ty + 40.,
            button,
        },
    );
    pointer(&mut app, InputEvent::PointerMove { x: tx, y: ty });
    pointer(&mut app, InputEvent::PointerMove { x: 1050., y: 700. });
    pointer(
        &mut app,
        InputEvent::PointerMove {
            x: tx - 2.,
            y: ty + 2.,
        },
    );
    pointer(
        &mut app,
        InputEvent::PointerUp {
            x: tx - 2.,
            y: ty + 2.,
            button,
        },
    );
    app.frames(1);
    let bright = draft_surface(&desktop).expect("bright colour");
    let r = u8::from_str_radix(&bright[1..3], 16).unwrap();
    let g = u8::from_str_radix(&bright[3..5], 16).unwrap();
    let b = u8::from_str_radix(&bright[5..7], 16).unwrap();
    assert!(
        b > 230 && r < 24 && g < 24,
        "hue was not kept through black: {bright}"
    );

    // Drag pointer moves coalesce to one theme_set_token per frame, and the
    // last value is sent on release even without another frame.
    let before = desktop.model_publisher.borrow().theme_build_counts().1;
    let (cx, cy) = to_sv(&mut app, 0.8, 0.2);
    pointer(
        &mut app,
        InputEvent::PointerDown {
            x: cx,
            y: cy,
            button,
        },
    );
    for step in 0..6 {
        pointer(
            &mut app,
            InputEvent::PointerMove {
                x: cx - 12. + step as f32 * 3.,
                y: cy + 4.,
            },
        );
    }
    assert_eq!(
        desktop.model_publisher.borrow().theme_build_counts().1,
        before,
        "drag dispatched before the frame"
    );
    app.frames(1);
    assert_eq!(
        desktop.model_publisher.borrow().theme_build_counts().1,
        before + 1,
        "drag did not coalesce to one dispatch per frame"
    );
    let before_release = desktop.model_publisher.borrow().theme_build_counts().1;
    pointer(
        &mut app,
        InputEvent::PointerMove {
            x: cx - 80.,
            y: cy + 18.,
        },
    );
    pointer(
        &mut app,
        InputEvent::PointerMove {
            x: cx - 70.,
            y: cy + 20.,
        },
    );
    let expected_before_release_text = app.text("settings-token-reviu-surface-picker-hex");
    pointer(
        &mut app,
        InputEvent::PointerUp {
            x: cx - 70.,
            y: cy + 20.,
            button,
        },
    );
    assert_eq!(
        desktop.model_publisher.borrow().theme_build_counts().1,
        before_release + 1,
        "release did not flush the last drag value once"
    );
    let released = draft_surface(&desktop).expect("released colour");
    assert_eq!(released, expected_before_release_text);

    // Arrow keys move each slider control, keeping focus and updating value text.
    let hue = app.find("settings-token-reviu-surface-hue").expect("hue");
    app.ui.input.focus(&app.ui.scene, Some(hue));
    assert_eq!(app.ui.input.focused(), Some(hue));
    let before_hue = draft_surface(&desktop).unwrap();
    app.keys("ArrowLeft");
    assert!(app.wait_until(|_| draft_surface(&desktop).as_deref() != Some(before_hue.as_str())));
    assert_eq!(app.ui.input.focused(), Some(hue));
    let alpha = app
        .find("settings-token-reviu-surface-alpha")
        .expect("alpha");
    app.ui.input.focus(&app.ui.scene, Some(alpha));
    let before_alpha = draft_surface(&desktop).unwrap();
    app.keys("ArrowLeft");
    assert!(app.wait_until(|_| draft_surface(&desktop).as_deref() != Some(before_alpha.as_str())));
    assert_eq!(app.ui.input.focused(), Some(alpha));
    let sv = app.find("settings-token-reviu-surface-sv").expect("sv");
    app.ui.input.focus(&app.ui.scene, Some(sv));
    let before_sv = draft_surface(&desktop).unwrap();
    app.keys("ArrowLeft");
    assert!(app.wait_until(|_| draft_surface(&desktop).as_deref() != Some(before_sv.as_str())));
    assert_eq!(app.ui.input.focused(), Some(sv));
    assert_eq!(app.error(), None);
}

#[test]
fn editor_token_controls_validate_keep_focus_caret_and_reset_space() {
    use zgx::input::InputEvent;
    let harness = harness();
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));

    // Name keeps focus and caret while the model echoes each edit back.
    let name = app.find("settings-theme-name").expect("name field");
    app.click("settings-theme-name");
    app.keys("cmd+a");
    app.keys("Backspace");
    app.ui.dispatch(InputEvent::Text("Tema".into()));
    app.settle();
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .map(|d| d.theme.name.clone())
            == Some("Tema".to_string())
    }));
    assert_eq!(app.ui.input.focused(), Some(name));
    assert_eq!(app.text("settings-theme-name"), "Tema");
    app.ui.dispatch(InputEvent::Text("!".into()));
    app.settle();
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .map(|d| d.theme.name.clone())
            == Some("Tema!".to_string())
    }));
    assert_eq!(app.ui.input.focused(), Some(name));
    assert_eq!(app.text("settings-theme-name"), "Tema!");

    // Editing one token keeps the nodes and focus of surrounding rows.
    filter_tokens(&mut app, "Superficie base");
    // Filtering changes the visible rows, so capture the row again and ensure
    // the edit itself preserves node identity and reset space.
    let surface_row = app
        .find("settings-token-reviu-surface")
        .expect("surface row");
    let surface_hex = app
        .find("settings-token-reviu-surface-hex")
        .expect("surface hex");
    let reset_before = app.bounds("settings-token-reviu-surface-reset");
    app.fill("settings-token-reviu-surface-hex", "#abcdef");
    assert!(app.wait_until(
        |app| app.bounds("settings-token-reviu-surface-reset").width == reset_before.width
    ));
    assert!(app.wait_until(|_| draft_surface(&desktop).as_deref() == Some("#abcdef")));
    assert_eq!(app.find("settings-token-reviu-surface"), Some(surface_row));
    assert_eq!(
        app.find("settings-token-reviu-surface-hex"),
        Some(surface_hex)
    );
    assert_eq!(app.ui.input.focused(), Some(surface_hex));
    assert_eq!(
        app.bounds("settings-token-reviu-surface-reset"),
        reset_before
    );

    // Reset is present but invisible/disabled until overridden, keeps its
    // slot, and clears the override.
    app.click("settings-token-reviu-surface-reset");
    assert!(app.wait_until(|_| draft_surface(&desktop).is_none()));
    assert_eq!(
        app.bounds("settings-token-reviu-surface-reset"),
        reset_before
    );
    assert_eq!(app.text("settings-token-reviu-surface-hex"), "#161617");

    // Slider-backed number: invalid text stays, is not dispatched, and blur
    // restores; valid text keeps focus and caret.
    filter_tokens(&mut app, "Altura de fila");
    assert!(app.wait_until(|app| app.find("settings-token-reviu-size-row-value").is_some()));
    let number = app
        .find("settings-token-reviu-size-row-value")
        .expect("row number");
    assert_eq!(app.text("settings-token-reviu-size-row-value"), "26");
    app.fill("settings-token-reviu-size-row-value", "nope");
    assert_eq!(app.text("settings-token-reviu-size-row-value"), "nope");
    assert_eq!(app.ui.input.focused(), Some(number));
    assert!(
        !desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .unwrap()
            .theme
            .tokens
            .contains_key("reviu.size.row")
    );
    app.click("settings-theme-filter");
    assert!(app.wait_until(|app| app.text("settings-token-reviu-size-row-value") == "26"));
    app.fill("settings-token-reviu-size-row-value", "30");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .unwrap()
            .theme
            .tokens
            .get("reviu.size.row")
            .map(String::as_str)
            == Some("30")
    }));
    assert_eq!(app.ui.input.focused(), Some(number));
    assert_eq!(app.text("settings-token-reviu-size-row-value"), "30");

    // A wide range validates too, and the arrow keys move the field.
    filter_tokens(&mut app, "sidebarCompact");
    assert!(app.wait_until(|app| {
        app.find("settings-token-reviu-size-sidebarCompact-value")
            .is_some()
    }));
    let compact = |desktop: &Desktop| {
        desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .and_then(|draft| draft.theme.tokens.get("reviu.size.sidebarCompact").cloned())
    };
    app.fill("settings-token-reviu-size-sidebarCompact-value", "999");
    assert_eq!(
        app.text("settings-token-reviu-size-sidebarCompact-value"),
        "999"
    );
    assert_eq!(compact(&desktop), None);
    app.click("settings-theme-filter");
    assert!(
        app.wait_until(|app| app.text("settings-token-reviu-size-sidebarCompact-value") == "232")
    );
    app.click("settings-token-reviu-size-sidebarCompact-value");
    app.keys("ArrowUp");
    assert!(app.wait_until(|_| compact(&desktop).as_deref() == Some("233")));

    // The slider follows the pointer past its ends and clamps there.
    let track = app.bounds("settings-token-reviu-size-sidebarCompact-slider");
    let button = zgx::input::PointerButton::Primary;
    let (middle, y) = (track.x + track.width / 2., track.y + track.height / 2.);
    pointer(
        &mut app,
        InputEvent::PointerDown {
            x: middle,
            y,
            button,
        },
    );
    pointer(
        &mut app,
        InputEvent::PointerMove {
            x: track.x + track.width + 200.,
            y,
        },
    );
    pointer(
        &mut app,
        InputEvent::PointerUp {
            x: track.x + track.width + 200.,
            y,
            button,
        },
    );
    let most = compact(&desktop).expect("dragged value");
    assert_eq!(
        app.text("settings-token-reviu-size-sidebarCompact-value"),
        most
    );
    app.click("settings-token-reviu-size-sidebarCompact-value");
    app.keys("ArrowUp");
    assert_eq!(
        compact(&desktop).as_deref(),
        Some(most.as_str()),
        "moved past the maximum"
    );

    // The window going away ends the drag, though no release is heard.
    pointer(
        &mut app,
        InputEvent::PointerDown {
            x: middle,
            y,
            button,
        },
    );
    let held = compact(&desktop);
    assert_ne!(held.as_deref(), Some(most.as_str()));
    app.ui.set_window_active(false);
    pointer(&mut app, InputEvent::PointerCancel);
    app.ui.set_window_active(true);
    app.frames(1);
    pointer(&mut app, InputEvent::PointerMove { x: track.x + 4., y });
    assert_eq!(compact(&desktop), held, "a cancelled drag kept editing");

    // Font field trims and rejects blank.
    filter_tokens(&mut app, "Fuente de interfaz");
    assert!(app.wait_until(|app| app.find("settings-token-font-sans-input").is_some()));
    app.fill("settings-token-font-sans-input", "   ");
    assert_eq!(app.text("settings-token-font-sans-input"), "   ");
    assert!(
        !desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .unwrap()
            .theme
            .tokens
            .contains_key("font.sans")
    );
    app.click("settings-theme-filter");
    assert!(app.wait_until(|app| app.text("settings-token-font-sans-input") == "Inter Variable"));
    app.fill("settings-token-font-sans-input", "  Inter Tight  ");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .unwrap()
            .theme
            .tokens
            .get("font.sans")
            .map(String::as_str)
            == Some("Inter Tight")
    }));

    // Shadow: four number fields and a colour.
    filter_tokens(&mut app, "Sombra de diálogo");
    assert!(app.wait_until(|app| app.find("settings-token-reviu-shadow-dialog-x").is_some()));
    for id in [
        "settings-token-reviu-shadow-dialog-x",
        "settings-token-reviu-shadow-dialog-y",
        "settings-token-reviu-shadow-dialog-blur",
        "settings-token-reviu-shadow-dialog-spread",
        "settings-token-reviu-shadow-dialog-color-hex",
    ] {
        assert!(app.find(id).is_some(), "missing shadow field {id}");
    }
    app.fill("settings-token-reviu-shadow-dialog-x", "1");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .unwrap()
            .theme
            .tokens
            .get("reviu.shadow.dialog")
            .is_some_and(|v| v.starts_with("1 24 64 0 #"))
    }));
    app.fill("settings-token-reviu-shadow-dialog-blur", "-1");
    let shadow_before = desktop
        .state
        .borrow()
        .theme_draft
        .as_ref()
        .unwrap()
        .theme
        .tokens
        .get("reviu.shadow.dialog")
        .cloned();
    assert_eq!(app.text("settings-token-reviu-shadow-dialog-blur"), "-1");
    assert_eq!(
        desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .unwrap()
            .theme
            .tokens
            .get("reviu.shadow.dialog"),
        shadow_before.as_ref()
    );
    app.click("settings-theme-filter");
    assert!(app.wait_until(|app| app.text("settings-token-reviu-shadow-dialog-blur") == "64"));
    app.fill("settings-token-reviu-shadow-dialog-color-hex", "#00000040");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .unwrap()
            .theme
            .tokens
            .get("reviu.shadow.dialog")
            .is_some_and(|v| v.ends_with("#00000040"))
    }));

    // Choice select shows Spanish easing labels and dispatches the canonical value.
    filter_tokens(&mut app, "Curva estándar");
    assert!(app.wait_until(|app| {
        app.find("settings-token-motion-ease-standard-select")
            .is_some()
    }));
    assert!(app.texts().iter().any(|text| text == "Salida 3"));
    let combo = app
        .find(r#"role:combobox "Curva estándar""#)
        .expect("choice select");
    app.ui.input.focus(&app.ui.scene, Some(combo));
    app.click("settings-token-motion-ease-standard-select");
    assert!(app.wait_until(|app| app.find(r#"role:menuitemradio "Lineal""#).is_some()));
    assert!(app.find(r#"role:menuitemradio "Salida 3""#).is_some());
    app.click(r#"role:menuitemradio "Lineal""#);
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .unwrap()
            .theme
            .tokens
            .get("motion.ease.standard")
            .map(String::as_str)
            == Some("linear")
    }));
    assert_eq!(app.error(), None);
}

#[test]
fn menu_use_default_works_while_settings_is_open_and_when_a_theme_is_unreadable() {
    use reviu_core::domain::theme::Appearance;
    let harness = harness();
    let (desktop, mut app) = ready_shell(&harness);
    let default_fill = main_panel_fill(&mut app);
    assert_eq!(
        default_fill,
        Color(0x12, 0x12, 0x13, 255),
        "a new reader wears Reviu Dark"
    );
    let default_dark = Appearance::Dark.default_theme();
    let default_light = Appearance::Light.default_theme();
    let commands = app.host.commands().get();
    let command = commands
        .iter()
        .find(|command| command.id == "theme_use_default")
        .expect("menu command missing");
    assert_eq!(command.title, "Usar temas por defecto");
    assert_eq!(command.menu, "Reviu");
    assert!(command.key.is_none());

    // A saved assigned theme and an open dirty draft; command runs while settings is open.
    app.click("settings-btn");
    wait_settings_open(&mut app);
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    filter_tokens(&mut app, "Superficie base");
    assert!(app.wait_until(|app| app.find("settings-token-reviu-surface-hex").is_some()));
    app.fill("settings-token-reviu-surface-hex", "#112233");
    app.click("settings-theme-save");
    assert!(app.wait_until(|app| {
        app.find("settings-theme-row-theme-1").is_some() && harness.saved().len() == 1
    }));
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    filter_tokens(&mut app, "Superficie base");
    assert!(app.wait_until(|app| app.find("settings-token-reviu-surface-hex").is_some()));
    app.fill("settings-token-reviu-surface-hex", "#223344");
    assert!(app.wait_until(|app| main_panel_fill(app) == Color(0x22, 0x33, 0x44, 255)));
    assert!(app.host.run_command("theme_use_default"));
    app.settle();
    app.frames(2);
    assert!(
        app.wait_until(|app| {
            desktop.state.borrow().theme_draft.is_none()
                && desktop.state.borrow().settings.dark_theme.as_ref() == Some(&default_dark)
                && desktop.state.borrow().settings.light_theme.as_ref() == Some(&default_light)
                && app.find("settings-appearance").is_some()
                && app.shown("settings-modal")
        }),
        "use default did not clear draft and reset assignments in settings: {}",
        app.tree()
    );
    {
        let state = desktop.state.borrow();
        assert_eq!(
            state.settings.themes.len(),
            1,
            "use default deleted saved themes"
        );
        assert_eq!(state.settings.themes[0].id.as_str(), "theme-1");
    }
    assert!(app.wait_until(|app| main_panel_fill(app) == default_fill));
    assert!(app.wait_until(|_| {
        harness.saved().last().is_some_and(|s| {
            s.dark_theme.as_ref() == Some(&default_dark)
                && s.light_theme.as_ref() == Some(&default_light)
        })
    }));
    assert_eq!(app.error(), None);

    // A saved value zgx cannot read is dropped without losing the rest of the
    // theme, and the command still resets the assignments to the defaults.
    let mut broken_tokens = std::collections::BTreeMap::new();
    broken_tokens.insert("font.sans".to_string(), "{}".to_string());
    broken_tokens.insert("reviu.surface".to_string(), "#102030".to_string());
    let initial = Settings {
        themes: vec![reviu_core::domain::theme::CustomTheme {
            id: reviu_core::domain::theme::ThemeId::new("theme-1"),
            name: "Tema roto".to_string(),
            base: reviu_core::domain::theme::Appearance::Dark,
            tokens: broken_tokens,
        }],
        dark_theme: Some(reviu_core::domain::theme::ThemeId::new("theme-1")),
        light_theme: Some(reviu_core::domain::theme::ThemeId::new("theme-1")),
        ..Settings::default()
    };
    let harness = harness_with(initial);
    let (desktop, mut app) = ready_shell(&harness);
    assert_eq!(app.error(), None);
    assert_eq!(main_panel_fill(&mut app), Color(0x10, 0x20, 0x30, 255));
    app.click("settings-btn");
    wait_settings_open(&mut app);
    assert!(app.host.run_command("theme_use_default"));
    app.settle();
    app.frames(2);
    assert!(app.wait_until(|_| {
        let state = desktop.state.borrow();
        state.settings.dark_theme.as_ref() == Some(&default_dark)
            && state.settings.light_theme.as_ref() == Some(&default_light)
    }));
    assert_eq!(app.error(), None);
    assert_eq!(app.bounds("settings-panel").width, 960.);
}

#[test]
fn sidebar_theme_tooltip_names_the_worn_theme_and_draft_button_is_inert() {
    use reviu_core::app::state::{Msg, ThemeMsg, ThemeSource};
    use reviu_core::domain::theme::Appearance;
    {
        let harness = harness();
        let (_, mut app) = ready_shell(&harness);
        app.hover("theme-btn");
        assert!(
            app.wait_until(|app| app.texts().iter().any(|text| text == "Tema: Reviu Dark")),
            "default theme tooltip missing: {:?}",
            app.texts()
        );
    }
    {
        let mut tokens = std::collections::BTreeMap::new();
        tokens.insert("reviu.surface".to_string(), "#123456".to_string());
        let initial = Settings {
            themes: vec![reviu_core::domain::theme::CustomTheme {
                id: reviu_core::domain::theme::ThemeId::new("theme-1"),
                name: "Tema propio".to_string(),
                base: reviu_core::domain::theme::Appearance::Dark,
                tokens,
            }],
            dark_theme: Some(reviu_core::domain::theme::ThemeId::new("theme-1")),
            ..Settings::default()
        };
        let harness = harness_with(initial);
        let (_, mut app) = ready_shell(&harness);
        assert_eq!(main_panel_fill(&mut app), Color(0x12, 0x34, 0x56, 255));
        app.hover("theme-btn");
        assert!(
            app.wait_until(|app| app.texts().iter().any(|text| text == "Tema: Tema propio")),
            "custom theme tooltip missing: {:?}",
            app.texts()
        );
    }

    let harness = harness();
    let (desktop, mut app) = ready_shell(&harness);
    desktop.apply(Msg::Theme(ThemeMsg::Create(ThemeSource::Base(
        Appearance::Dark,
    ))));
    app.frames(2);
    assert!(app.wait_until(|_| desktop.state.borrow().theme_draft.is_some()));
    app.hover("theme-btn");
    assert!(
        app.wait_until(|app| app
            .texts()
            .iter()
            .any(|text| text == "Tema: Zeron Dark copia")),
        "draft tooltip missing: {:?}",
        app.texts()
    );
    app.click("theme-btn");
    app.frames(2);
    assert!(
        harness.saved().is_empty(),
        "theme button changed settings while a draft is open"
    );
    assert_eq!(desktop.state.borrow().settings.theme, ThemeChoice::System);
    assert!(desktop.state.borrow().theme_draft.is_some());
    assert_eq!(app.error(), None);
}

#[test]
fn arrows_move_between_themes_and_never_reach_their_actions() {
    let custom = |id: &str, name: &str| reviu_core::domain::theme::CustomTheme {
        id: reviu_core::domain::theme::ThemeId::new(id),
        name: name.to_string(),
        base: reviu_core::domain::theme::Appearance::Dark,
        tokens: std::collections::BTreeMap::new(),
    };
    let harness = harness_with(Settings {
        themes: vec![custom("theme-1", "Uno"), custom("theme-2", "Zulú")],
        ..Settings::default()
    });
    let (desktop, mut app) = ready_shell(&harness);
    let assigned = |desktop: &Desktop| {
        let state = desktop.state.borrow();
        state
            .settings
            .dark_theme
            .as_ref()
            .map(|id| id.as_str().to_string())
    };
    app.click("settings-btn");
    wait_settings_open(&mut app);
    // The cards follow the names: Tokyo Night, Uno, Zeron Dark, Zulú.
    let included = app.find("settings-theme-use-tokyo-night").expect("row");
    app.ui.input.focus(&app.ui.scene, Some(included));
    app.keys("ArrowDown");
    assert_eq!(assigned(&desktop).as_deref(), Some("theme-1"));
    app.keys("ArrowDown");
    assert_eq!(assigned(&desktop), None, "the base theme sits among them");
    assert!(desktop.state.borrow().theme_draft.is_none());

    reveal_theme_actions(&mut app, "theme-2");
    app.click("settings-theme-delete-theme-2");
    assert!(app.wait_until(|app| app.find("settings-theme-confirm-theme-2").is_some()));
    let row = app.find("settings-theme-use-theme-1");
    app.ui.input.focus(&app.ui.scene, row);
    app.keys("End");
    assert_eq!(assigned(&desktop).as_deref(), Some("theme-2"));
    assert_eq!(desktop.state.borrow().settings.themes.len(), 2);
    assert_eq!(app.error(), None);
}

#[test]
fn themes_cannot_change_until_settings_load() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings")
        .initial = Err("unreadable".to_string());
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    for id in [
        "settings-theme-new-dark",
        "settings-theme-duplicate-base-light",
        "settings-theme-use-tokyo-night",
    ] {
        assert!(node_disabled(&mut app, id), "{id} is enabled");
        app.click(id);
    }
    app.click("settings-theme-name-tokyo-night");
    assert!(desktop.state.borrow().theme_draft.is_none());
    assert_eq!(
        desktop.state.borrow().settings.dark_theme,
        Some(reviu_core::domain::theme::Appearance::Dark.default_theme())
    );
    assert!(harness.saved().is_empty());
    assert_eq!(app.error(), None);
}

#[test]
fn choosing_a_theme_row_assigns_it_to_its_appearance() {
    let mut dark_tokens = std::collections::BTreeMap::new();
    dark_tokens.insert("reviu.surface".to_string(), "#112233".to_string());
    let initial = Settings {
        themes: vec![
            reviu_core::domain::theme::CustomTheme {
                id: reviu_core::domain::theme::ThemeId::new("theme-1"),
                name: "Oscuro propio".to_string(),
                base: reviu_core::domain::theme::Appearance::Dark,
                tokens: dark_tokens,
            },
            reviu_core::domain::theme::CustomTheme {
                id: reviu_core::domain::theme::ThemeId::new("theme-2"),
                name: "Claro propio".to_string(),
                base: reviu_core::domain::theme::Appearance::Light,
                tokens: std::collections::BTreeMap::from([(
                    "reviu.surface".to_string(),
                    "#445566".to_string(),
                )]),
            },
        ],
        dark_theme: None,
        light_theme: None,
        ..Settings::default()
    };
    let harness = harness_with(initial);
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    let checked = |app: &mut TestApp, id: &str| {
        let node = app
            .find(&format!("settings-theme-use-{id}"))
            .expect("theme row");
        app.ui
            .semantics
            .borrow()
            .get(node)
            .and_then(|node| node.checked)
    };
    assert_eq!(checked(&mut app, "base-dark"), Some(true));
    assert_eq!(checked(&mut app, "theme-1"), Some(false));

    click_theme_tile(&mut app, "theme-1");
    assert!(app.wait_until(|app| main_panel_fill(app) == Color(0x11, 0x22, 0x33, 255)));
    wait_saved(&mut app, &harness, |s| {
        s.dark_theme.as_ref().map(|id| id.as_str()) == Some("theme-1") && s.light_theme.is_none()
    });
    assert_eq!(checked(&mut app, "theme-1"), Some(true));
    assert_eq!(checked(&mut app, "base-dark"), Some(false));

    click_theme_tile(&mut app, "theme-2");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .settings
            .light_theme
            .as_ref()
            .map(|id| id.as_str())
            == Some("theme-2")
    }));

    click_theme_tile(&mut app, "base-dark");
    assert!(app.wait_until(|_| desktop.state.borrow().settings.dark_theme.is_none()));
    assert!(app.wait_until(|app| main_panel_fill(app) == Color(0x16, 0x16, 0x17, 255)));
    click_theme_tile(&mut app, "base-light");
    assert!(app.wait_until(|_| desktop.state.borrow().settings.light_theme.is_none()));
    assert_eq!(app.error(), None);
}

#[test]
fn editor_name_error_reserves_space_disables_save_and_cancelar_leaves_to_appearance() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    let filter_before = app.bounds("settings-theme-filter");
    let save_node = app.find("settings-theme-save").expect("save");
    assert!(
        !node_disabled(&mut app, "settings-theme-save"),
        "save disabled for a valid name"
    );
    let _ = save_node;

    app.fill("settings-theme-name", "");
    assert!(app.wait_until(
        |app| app.text("settings-theme-name-error") == "El nombre no puede estar vacío"
    ));
    assert_eq!(app.bounds("settings-theme-filter"), filter_before);
    assert!(node_disabled(&mut app, "settings-theme-save"));
    app.fill("settings-theme-name", "Zeron Dark");
    assert!(app.wait_until(
        |app| app.text("settings-theme-name-error") == "Ya existe un tema con ese nombre"
    ));
    assert_eq!(app.bounds("settings-theme-filter"), filter_before);
    assert!(node_disabled(&mut app, "settings-theme-save"));
    app.fill("settings-theme-name", "Nombre válido");
    assert!(app.wait_until(|app| app.text("settings-theme-name-error").is_empty()));
    assert_eq!(app.bounds("settings-theme-filter"), filter_before);
    assert!(!node_disabled(&mut app, "settings-theme-save"));

    // Cancelar asks with changes, then discard returns to the Apariencia page
    // without closing settings.
    app.click("settings-theme-cancel");
    wait_prompt(&mut app);
    app.click("settings-theme-discard");
    assert!(app.wait_until(|app| {
        app.shown("settings-modal")
            && app.find("settings-appearance").is_some()
            && app.find("settings-editor").is_none()
    }));
    assert_eq!(app.error(), None);

    // Cancelar on an untouched new draft leaves straight away.
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    app.click("settings-theme-cancel");
    assert!(app.wait_until(|app| {
        app.find("settings-appearance").is_some() && app.find("settings-editor").is_none()
    }));
    assert_eq!(app.find("settings-theme-discard"), None);
    assert_eq!(app.error(), None);
}

#[test]
fn editor_groups_keep_mounted_rows_count_changes_and_filter_focus() {
    let harness = harness();
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    app.click("settings-theme-new-dark");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));

    let filter_node = app.find("settings-theme-filter").expect("filter");
    let window_row = app.find("settings-token-reviu-window").expect("window row");
    let surface_row = app
        .find("settings-token-reviu-surface")
        .expect("surface row");
    let surface_hex = app
        .find("settings-token-reviu-surface-hex")
        .expect("surface hex");
    let window_bounds = app.bounds("settings-token-reviu-window");
    app.fill("settings-token-reviu-surface-hex", "#abcdef");
    assert!(app.wait_until(|_| draft_surface(&desktop).as_deref() == Some("#abcdef")));
    assert_eq!(app.find("settings-token-reviu-window"), Some(window_row));
    assert_eq!(app.find("settings-token-reviu-surface"), Some(surface_row));
    assert_eq!(
        app.find("settings-token-reviu-surface-hex"),
        Some(surface_hex)
    );
    assert_eq!(app.ui.input.focused(), Some(surface_hex));
    assert_eq!(app.bounds("settings-token-reviu-window"), window_bounds);

    // Typing in the filter keeps the same field, focus and caret while the
    // groups filter down.
    app.click("settings-theme-filter");
    assert_eq!(app.ui.input.focused(), Some(filter_node));
    for ch in ["S", "u", "p"] {
        app.ui.dispatch(zgx::input::InputEvent::Text(ch.into()));
        app.settle();
    }
    assert!(app.wait_until(|app| app.text("settings-theme-filter") == "Sup"));
    assert_eq!(app.find("settings-theme-filter"), Some(filter_node));
    assert_eq!(app.ui.input.focused(), Some(filter_node));
    app.keys("Backspace");
    assert!(app.wait_until(|app| app.text("settings-theme-filter") == "Su"));
    assert_eq!(app.ui.input.focused(), Some(filter_node));

    // Choosing a group clears the search and shows that group alone; the
    // column counts what each group changes.
    assert!(
        app.texts()
            .windows(2)
            .any(|texts| texts == ["Superficies", "1"])
    );
    app.click("settings-group-nav-surfaces");
    assert!(app.wait_until(|app| app.find("settings-group-nav-motion").is_some()));
    let top = app.bounds("settings-page").y;
    app.scroll("settings-content", 200.);
    app.frames(2);
    assert!(app.bounds("settings-page").y < top);
    app.click("settings-group-nav-motion");
    assert!(app.wait_until(|app| {
        app.find("settings-token-motion-ease-standard-select")
            .is_some()
    }));
    assert!(
        desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .is_some_and(|draft| draft.filter.is_empty())
    );
    assert!(app.find("settings-token-reviu-surface").is_none());
    app.frames(2);
    assert_eq!(
        app.bounds("settings-page").y,
        top,
        "a group opens at its top"
    );
    let row = app.find("settings-token-motion-ease-standard").unwrap();
    let bounds = app.bounds("settings-token-motion-ease-standard");
    let combo = app
        .find(r#"role:combobox "Curva estándar""#)
        .expect("choice select");
    app.ui.input.focus(&app.ui.scene, Some(combo));
    app.click("settings-token-motion-ease-standard-select");
    assert!(app.wait_until(|app| app.find(r#"role:menuitemradio "Lineal""#).is_some()));
    app.click(r#"role:menuitemradio "Lineal""#);
    app.settle();
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .theme_draft
            .as_ref()
            .unwrap()
            .theme
            .tokens
            .get("motion.ease.standard")
            .map(String::as_str)
            == Some("linear")
    }));
    assert_eq!(app.find("settings-token-motion-ease-standard"), Some(row));
    assert_eq!(app.bounds("settings-token-motion-ease-standard"), bounds);
    assert_eq!(app.error(), None);
}

fn semantic_checked(app: &mut TestApp, target: &str) -> Option<bool> {
    let node = app
        .find(target)
        .unwrap_or_else(|| panic!("no node `{target}`"));
    let semantics = app.ui.semantics.borrow();
    semantics.get(node).and_then(|node| node.checked)
}

fn ensure_guide(app: &mut TestApp) {
    if app.find("settings-guide-days").is_none() {
        app.click("settings-nav-guide");
    }
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.find("settings-guide-days").is_some()
                && app.find("settings-guide-rules").is_some()
                && app.find("settings-guide-repo-rules").is_some()
        }),
        "guide section did not render: {}",
        app.tree()
    );
}

#[test]
fn guide_page_saves_general_and_repo_rules_once_when_closing_and_grows_fields() {
    let harness = harness_with(Settings {
        theme: ThemeChoice::Dark,
        guide_days: 14,
        ..Settings::default()
    });
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    ensure_guide(&mut app);
    for text in [
        "Conservación",
        "Reglas",
        "Borrar guías terminadas",
        "Los días cuentan desde que marcas la tarea como revisada.",
        "En todos los repositorios",
        "Solo en reviu",
        "Nunca",
        "7 días",
        "14 días",
        "30 días",
        "90 días",
    ] {
        assert!(
            app.texts().iter().any(|shown| shown == text),
            "missing guide settings text {text:?}: {}",
            app.tree()
        );
    }
    assert_eq!(
        semantic_checked(&mut app, r#"#settings-guide-days >> role:radio "14 días""#),
        Some(true)
    );

    let short = app.bounds("settings-guide-rules").height;
    let long_text = "Primera línea\nSegunda línea\nTercera línea\nCuarta línea\nQuinta línea\nSexta línea\nSéptima línea\nOctava línea\nNovena línea";
    app.fill("settings-guide-rules", long_text);
    assert!(app.wait_until(|_| { desktop.state.borrow().guide_rules.general == long_text }));
    assert!(
        app.wait_until(|app| app.bounds("settings-guide-rules").height > short),
        "rules field did not grow with its text"
    );
    assert!(
        app.bounds("settings-guide-rules").height <= 14. * 18.2 + 2. * 6. + 2. + 0.5,
        "rules field grew past 14 lines"
    );
    app.keys("Escape");
    wait_settings_closed(&mut app);
    wait_saved(&mut app, &harness, |settings| {
        settings.guide_rules == long_text
            && settings.theme == ThemeChoice::Dark
            && settings.guide_days == 14
    });
    assert_eq!(
        harness.saved().len(),
        1,
        "general rules saved more than once"
    );

    app.click("settings-btn");
    wait_settings_open(&mut app);
    ensure_guide(&mut app);
    assert_eq!(desktop.state.borrow().guide_rules.general, long_text);
    assert!(
        app.text("settings-guide-rules").contains("Primera línea"),
        "saved rules were not shown again"
    );
    app.fill("settings-guide-repo-rules", "Solo español.");
    assert!(
        app.wait_until(|_| { desktop.state.borrow().guide_rules.repo_text == "Solo español." })
    );
    app.keys("Escape");
    wait_settings_closed(&mut app);
    assert!(app.wait_until(|_| {
        harness.saved_rules().last().is_some_and(|(root, rules)| {
            root == &PathBuf::from("/work/repo") && rules == "Solo español."
        })
    }));
    assert_eq!(harness.saved_rules().len(), 1);
    assert_eq!(app.error(), None);
}

#[test]
fn a_large_file_waits_behind_its_note_until_shown_and_the_limit_saves() {
    // src/a.rs changes three lines: above a limit of two it waits.
    let harness = harness_with(Settings {
        large_diff_lines: 2,
        ..Settings::default()
    });
    let (_, mut app) = ready_shell(&harness);
    open_workspace(&mut app, "workspace-a", "a");
    // The header says why and offers the button; the body is a short hatch.
    assert!(
        app.wait_until(|app| app.shown("held-large-1")),
        "{}",
        app.tree()
    );
    assert_eq!(app.text("held-large-1"), "No se muestra por su tamaño");
    assert!(app.find(r#"#diff-list >> "added""#).is_none());
    let text = app.bounds("held-large-1");
    let button = app.bounds("show-large-1");
    let seen = app.bounds(r#"#diff-list row 1 >> role:checkbox"#);
    assert!(text.x + text.width <= button.x, "{text:?} {button:?}");
    assert!(button.x + button.width < seen.x, "{button:?} {seen:?}");
    for bounds in [text, seen] {
        assert!(
            (button.y + button.height / 2. - (bounds.y + bounds.height / 2.)).abs() < 1.,
            "{bounds:?} {button:?}"
        );
    }
    let body = app.bounds("held-body-1");
    assert!(body.y >= button.y + button.height, "{body:?} {button:?}");
    assert!((body.height - 3. * 19.).abs() < 0.5, "{body:?}");

    app.click("show-large-1");
    assert!(app.wait_until(|app| app.shown(r#"#diff-list >> "added""#)));
    assert!(app.find("held-large-1").is_none());
    assert!(app.find("show-large-1").is_none());
    assert!(app.find("held-body-1").is_none());
    assert!(
        harness.saved().is_empty(),
        "showing one file is not a setting"
    );

    app.click("settings-btn");
    wait_settings_open(&mut app);
    ensure_visibility(&mut app);
    app.scroll("settings-content", 600.);
    app.frames(2);
    // 2 is no offered option: none reads as chosen.
    assert_eq!(
        semantic_checked(
            &mut app,
            r#"#settings-large-diff-lines >> role:radio "5.000""#
        ),
        Some(false)
    );
    app.click(r#"#settings-large-diff-lines >> role:radio "Sin límite""#);
    wait_saved(&mut app, &harness, |settings| {
        settings.large_diff_lines == 0
    });
    assert_eq!(
        semantic_checked(
            &mut app,
            r#"#settings-large-diff-lines >> role:radio "Sin límite""#
        ),
        Some(true)
    );
    assert_eq!(app.error(), None);
}

#[test]
fn a_custom_large_limit_is_its_own_option_and_keyboard_entry_keeps_it() {
    let harness = harness_with(Settings {
        large_diff_lines: 7_500,
        ..Settings::default()
    });
    let (_, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    ensure_visibility(&mut app);
    app.scroll("settings-content", 600.);
    app.frames(2);
    let options: Vec<String> = ["2.000", "5.000", "7.500", "10.000", "Sin límite"]
        .iter()
        .map(|label| format!(r#"#settings-large-diff-lines >> role:radio "{label}""#))
        .collect();
    let order: Vec<f32> = options.iter().map(|option| app.bounds(option).x).collect();
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
    assert_eq!(semantic_checked(&mut app, &options[2]), Some(true));
    // Tab enters the group on its checked option, which saves nothing.
    for _ in 0..40 {
        if app.ui.input.focused() == app.find(&options[2]) {
            break;
        }
        app.keys("Tab");
    }
    assert_eq!(app.ui.input.focused(), app.find(&options[2]));
    app.frames(4);
    assert!(harness.saved().is_empty(), "{:?}", harness.saved());
    assert_eq!(app.error(), None);
}

#[test]
fn guide_days_option_dispatches_and_keeps_other_settings() {
    let initial = Settings {
        theme: ThemeChoice::Dark,
        layout: DiffLayout::Split,
        compact_headers: true,
        guide_rules: "Regla previa.".into(),
        guide_days: 14,
        ..Settings::default()
    };
    let harness = harness_with(initial);
    let (_, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    ensure_guide(&mut app);
    app.click(r#"#settings-guide-days >> role:radio "30 días""#);
    wait_saved(&mut app, &harness, |settings| {
        settings.guide_days == 30
            && settings.theme == ThemeChoice::Dark
            && settings.layout == DiffLayout::Split
            && settings.compact_headers
            && settings.guide_rules == "Regla previa."
    });
    assert_eq!(
        semantic_checked(&mut app, r#"#settings-guide-days >> role:radio "30 días""#),
        Some(true)
    );
    assert_eq!(harness.saved().len(), 1);
    assert_eq!(app.error(), None);
}

#[test]
fn typing_guide_rules_saves_after_six_hundred_ms_of_pause() {
    let harness = harness_with(Settings::default());
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    ensure_guide(&mut app);
    app.fill("settings-guide-rules", "Regla nueva.");
    assert!(app.wait_until(|_| { desktop.state.borrow().guide_rules.general == "Regla nueva." }));
    app.frames(10);
    assert!(
        harness.saved().is_empty(),
        "rules saved before the pause ended"
    );
    app.frames(40);
    wait_saved(&mut app, &harness, |settings| {
        settings.guide_rules == "Regla nueva."
    });
    assert_eq!(harness.saved().len(), 1);
    assert_eq!(app.error(), None);
}

#[test]
fn unknown_stored_guide_days_selects_none_and_is_kept() {
    let harness = harness_with(Settings {
        guide_days: 10,
        ..Settings::default()
    });
    let (_, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    ensure_guide(&mut app);
    for option in ["Nunca", "7 días", "14 días", "30 días", "90 días"] {
        assert_eq!(
            semantic_checked(
                &mut app,
                &format!(r#"#settings-guide-days >> role:radio "{option}""#)
            ),
            Some(false),
            "{option} was selected for an unknown stored value"
        );
    }
    app.keys("Escape");
    wait_settings_closed(&mut app);
    assert!(harness.saved().is_empty());
    assert_eq!(app.error(), None);
}

/// The theme the window shows once the script has mounted, before
/// `Started`, any frame or any async reply: the first frame's.
fn first_frame_theme(theme: ThemeChoice) -> zgx::theme::ThemeKind {
    let harness = harness_with(Settings {
        theme,
        ..Settings::default()
    });
    let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/app.luau");
    let ports = harness.ports();
    let slot: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::new(RefCell::new(None));
    let set = slot.clone();
    let app = TestApp::new(move |runtime| {
        Themes::of(runtime).set_system_appearance(zgx::theme::Appearance::Light);
        let host = ScriptHost::new(runtime, entry.clone());
        host.window_size(runtime.signal((1100., 720.)));
        let desktop = install(&host, runtime, ports, PathBuf::from("/work/repo"), || false);
        *set.borrow_mut() = Some(desktop);
        host
    });
    assert_eq!(app.error(), None);
    assert!(slot.borrow().is_some(), "desktop installed");
    Themes::of(&app.ui.runtime).kind()
}

#[test]
fn the_first_frame_uses_the_saved_theme_not_the_system_appearance() {
    use zgx::theme::ThemeKind;
    assert_eq!(
        first_frame_theme(ThemeChoice::System),
        ThemeKind::Light,
        "the setup follows a light system"
    );
    assert_eq!(first_frame_theme(ThemeChoice::Dark), ThemeKind::Dark);
}

/// The header names only the section, at the size of the theme's name that takes its place
/// while a theme is edited: the dialog is already Ajustes.
#[test]
fn the_settings_title_is_the_section_name() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    assert!(
        app.find(r#"#settings-header >> "Ajustes""#).is_none(),
        "{}",
        app.tree()
    );
    let node = app
        .find(r#"#settings-header >> "Apariencia""#)
        .unwrap_or_else(|| panic!("no title: {}", app.tree()));
    let size = match app.ui.scene.borrow().kind(node) {
        zgx::scene::NodeKind::Text { font_size, .. } => *font_size,
        other => panic!("the title is not text: {other:?}"),
    };
    assert_eq!(size, 14.);
}

/// The sort header's labels sit on the test rows' columns: its sign over theirs, Test over
/// the titles.
#[test]
fn the_test_header_lines_up_with_the_test_rows() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).unwrap().diff = Box::new(|_, _| {
        let path = "a.test.ts";
        Ok(diff_with(
            &[(
                path,
                added_patch(path).replace("+x", "+it('reads a file', () => {})"),
            )],
            "bbbbbbbbbbbb2222",
        ))
    });
    let (_, mut app) = ready_shell(&harness);
    open_workspace(&mut app, "workspace-a", "a");
    let title = r#"#diff-list >> "reads a file""#;
    assert!(
        app.wait_until(|app| app.find(title).is_some()),
        "{:?}\n{}",
        app.error(),
        app.tree()
    );
    let centre = |r: zgx::scene::Rect| r.x + r.width / 2.;
    let header = app.bounds(r#"#diff-list >> "±""#);
    let row = app.bounds(r#"#diff-list >> "+""#);
    assert!(
        (centre(header) - centre(row)).abs() < 0.5,
        "{header:?} {row:?}"
    );
    let label = app.bounds(r#"#diff-list >> "Test""#);
    let name = app.bounds(r#"role:button "reads a file" >> "reads a file""#);
    assert!((label.x - name.x).abs() < 0.5, "{label:?} {name:?}");
}

#[test]
fn simplified_tests_toggle_between_the_list_and_the_patch() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).unwrap().diff = Box::new(|_, _| {
        let path = "a.test.ts";
        Ok(diff_with(
            &[(
                path,
                added_patch(path)
                    .replace("+1 @@", "+1,2 @@")
                    .replace("+x", "+import 'setup'\n+it('reads a file', () => {})"),
            )],
            "bbbbbbbbbbbb2222",
        ))
    });
    let (_, mut app) = ready_shell(&harness);
    open_workspace(&mut app, "workspace-a", "a");
    let title = r#"role:button "reads a file""#;
    assert!(
        app.wait_until(|app| app.find(title).is_some()),
        "{:?}\n{}",
        app.error(),
        app.tree()
    );
    assert!(app.find(r#"role:button "Fuera de los tests""#).is_some());
    app.click(title);
    assert!(
        app.wait_until(|app| app
            .find(r#"#diff-list >> "it('reads a file', () => {})""#)
            .is_some()),
        "{:?}\n{}",
        app.error(),
        app.tree()
    );
    let button = app.find(title).unwrap();
    app.ui.input.focus(&app.ui.scene, Some(button));
    for (key, visible) in [("Enter", false), ("Space", true)] {
        app.keys(key);
        assert!(
            app.wait_until(|app| app
                .find(r#"#diff-list >> "it('reads a file', () => {})""#)
                .is_some()
                == visible),
            "{key}: {}",
            app.tree()
        );
    }
    app.click("settings-btn");
    wait_settings_open(&mut app);
    ensure_visibility(&mut app);
    app.click("settings-simplified-tests");
    wait_saved(&mut app, &harness, |s| !s.simplified_tests);
    app.keys("Escape");
    wait_settings_closed(&mut app);
    assert!(app.find(title).is_none());
    assert!(
        app.find(r#"#diff-list >> "@@ −0,0 +1,2 @@""#).is_some(),
        "{}",
        app.tree()
    );
}

#[test]
fn a_mounted_solid_control_follows_reduced_motion_as_it_changes() {
    let (_, mut app) = ready_shell_with(&harness(), false);
    open_workspace(&mut app, "workspace-a", "a");
    let control = "workspace-range";
    let fill = |app: &mut TestApp| super::quad_style(app, control).expect("filled").fill;
    let idle = fill(&mut app);
    app.hover(control);
    app.frames(1);
    assert!(app.clock.wants_frame(), "the hover fades in");
    // Turned on mid-fade: the fill lands at once.
    set_reduced_motion(&mut app, true);
    assert!(
        !app.clock.wants_frame(),
        "the fade went on under reduced motion"
    );
    let hot = fill(&mut app);
    assert_ne!(hot, idle);
    app.hover("workspace-title");
    assert_eq!(fill(&mut app), idle, "the fill left at once");
    assert!(!app.clock.wants_frame());
    set_reduced_motion(&mut app, false);
    app.hover(control);
    app.frames(1);
    assert!(app.clock.wants_frame(), "the fade came back with motion");
    app.frames(16);
    assert_eq!(fill(&mut app), hot);
    assert_eq!(app.error(), None);
}

/// A switch row with a description keeps its text as far from the top and bottom as
/// from the side once the line's leading is counted, and the group's title starts on
/// the rows' labels. File patterns read in mono.
#[test]
fn settings_rows_keep_their_insets() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    ensure_visibility(&mut app);
    let row = app.bounds("settings-simplified-tests");
    let label = app.bounds(r#"settings-simplified-tests >> "Tests simplificados""#);
    let detail = app.bounds(r#"settings-simplified-tests >> ~"Cada test""#);
    assert_eq!(label.x - row.x, 12.);
    assert_eq!(label.y - row.y, 8.);
    assert_eq!(row.y + row.height - (detail.y + detail.height), 8.);
    let title = app.bounds(r#""Qué ocultar""#);
    let first = app.bounds(r#"settings-files-tests-control >> "Tests""#);
    assert_eq!(title.x, first.x);
    let patterns = app
        .find(r#"settings-files-tests-control >> ~"*.test.*""#)
        .unwrap_or_else(|| panic!("no patterns: {}", app.tree()));
    let scene = app.ui.scene.borrow();
    match scene.kind(patterns) {
        zgx::scene::NodeKind::Text { font_size, .. } => assert_eq!(*font_size, 12.),
        other => panic!("patterns are not text: {other:?}"),
    }
    let mono = format!("{:?}", scene.font(patterns).family);
    assert!(mono.contains("JetBrains"), "{mono}");
    assert_eq!(scene.font(patterns).weight, 300);
}

#[test]
fn appearance_grid_shows_base_included_and_custom_cards_for_each_appearance() {
    use reviu_core::domain::theme::{Appearance, CustomTheme, ThemeId, included_themes};
    let initial = Settings {
        themes: vec![
            CustomTheme {
                id: ThemeId::new("theme-1"),
                name: "Oscuro propio".to_string(),
                base: Appearance::Dark,
                tokens: std::collections::BTreeMap::new(),
            },
            CustomTheme {
                id: ThemeId::new("theme-2"),
                name: "Claro propio".to_string(),
                base: Appearance::Light,
                tokens: std::collections::BTreeMap::new(),
            },
        ],
        dark_theme: None,
        light_theme: None,
        ..Settings::default()
    };
    let harness = harness_with(initial);
    let (_, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    assert!(app.find("settings-themes-dark").is_some());
    assert!(app.find("settings-themes-light").is_some());
    assert!(app.find("settings-theme-row-base-dark").is_some());
    assert!(app.find("settings-theme-row-base-light").is_some());
    assert!(app.find("settings-theme-row-theme-1").is_some());
    assert!(app.find("settings-theme-row-theme-2").is_some());
    for theme in included_themes() {
        let row = format!("settings-theme-row-{}", theme.id);
        assert!(app.find(&row).is_some(), "missing {row}");
        assert!(
            app.find(&format!("settings-theme-duplicate-{}", theme.id))
                .is_some()
        );
        assert!(
            app.find(&format!("settings-theme-edit-{}", theme.id))
                .is_none()
        );
        assert!(
            app.find(&format!("settings-theme-delete-{}", theme.id))
                .is_none()
        );
    }
    assert!(app.find("settings-theme-duplicate-base-dark").is_some());
    assert!(app.find("settings-theme-edit-base-dark").is_none());
    assert!(app.find("settings-theme-edit-theme-1").is_some());
    assert!(app.find("settings-theme-delete-theme-1").is_some());
    assert!(app.find("settings-theme-edit-theme-2").is_some());
    assert!(app.find("settings-theme-delete-theme-2").is_some());
    assert_eq!(theme_checked(&mut app, "base-dark"), Some(true));
    assert_eq!(theme_checked(&mut app, "base-light"), Some(true));
    assert_eq!(app.error(), None);
}

#[test]
fn choosing_an_included_card_assigns_it_and_only_that_card_reads_checked() {
    use reviu_core::domain::theme::{Appearance, included_themes};
    let harness = harness_with(Settings {
        dark_theme: None,
        light_theme: None,
        ..Settings::default()
    });
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    assert_eq!(theme_checked(&mut app, "base-dark"), Some(true));
    assert_eq!(theme_checked(&mut app, "tokyo-night"), Some(false));

    click_theme_tile(&mut app, "tokyo-night");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .settings
            .dark_theme
            .as_ref()
            .map(|id| id.as_str())
            == Some("tokyo-night")
    }));
    wait_saved(&mut app, &harness, |s| {
        s.dark_theme.as_ref().map(|id| id.as_str()) == Some("tokyo-night")
            && s.light_theme.is_none()
    });
    assert!(app.wait_until(|app| theme_checked(app, "tokyo-night") == Some(true)));
    assert!(app.wait_until(|app| main_panel_fill(app) == Color(0x1a, 0x1b, 0x26, 255)));
    assert_eq!(theme_checked(&mut app, "base-dark"), Some(false));
    for theme in included_themes()
        .iter()
        .filter(|theme| theme.base == Appearance::Dark && theme.id.as_str() != "tokyo-night")
    {
        assert_eq!(
            theme_checked(&mut app, theme.id.as_str()),
            Some(false),
            "{} should be unchecked",
            theme.id
        );
    }
    assert_eq!(theme_checked(&mut app, "base-light"), Some(true));
    assert_eq!(app.error(), None);
}

#[test]
fn the_name_under_a_preview_chooses_the_theme_too() {
    let harness = harness_with(Settings {
        dark_theme: None,
        light_theme: None,
        ..Settings::default()
    });
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    scroll_card_into_view(&mut app, "tokyo-night");
    app.click("settings-theme-name-tokyo-night");
    wait_saved(&mut app, &harness, |s| {
        s.dark_theme.as_ref().map(|id| id.as_str()) == Some("tokyo-night")
    });
    assert!(app.wait_until(|app| theme_checked(app, "tokyo-night") == Some(true)));
    assert_eq!(
        desktop.state.borrow().settings.light_theme,
        None,
        "the name chose for the other appearance"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn a_custom_theme_holding_an_included_id_takes_its_place_in_the_grid() {
    use reviu_core::domain::theme::{Appearance, CustomTheme, ThemeId};
    let custom = |base: Appearance| CustomTheme {
        id: ThemeId::new("tokyo-night"),
        name: "Mío".to_string(),
        base,
        tokens: Default::default(),
    };
    let names =
        |app: &mut TestApp, name: &str| app.texts().iter().filter(|text| *text == name).count();

    // Same appearance: one card, the custom one, and choosing it wears it.
    let harness = harness_with(Settings {
        themes: vec![custom(Appearance::Dark)],
        dark_theme: None,
        light_theme: None,
        ..Settings::default()
    });
    let (_, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    assert_eq!(names(&mut app, "Mío"), 1);
    assert_eq!(names(&mut app, "Tokyo Night"), 0);
    assert!(app.find("settings-theme-edit-tokyo-night").is_some());
    click_theme_tile(&mut app, "tokyo-night");
    wait_saved(&mut app, &harness, |s| {
        s.dark_theme.as_ref().map(|id| id.as_str()) == Some("tokyo-night")
    });
    assert!(app.wait_until(|app| theme_checked(app, "tokyo-night") == Some(true)));
    assert_eq!(theme_checked(&mut app, "base-dark"), Some(false));
    assert_eq!(app.error(), None);

    // Other appearance: no dark card is left to save an id that would not
    // resolve, and the card sits among the light themes.
    let harness = harness_with(Settings {
        themes: vec![custom(Appearance::Light)],
        dark_theme: None,
        light_theme: None,
        ..Settings::default()
    });
    let (_, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    assert_eq!(names(&mut app, "Mío"), 1);
    assert_eq!(names(&mut app, "Tokyo Night"), 0);
    let light = app.bounds("settings-themes-light");
    let card = app.bounds("settings-theme-row-tokyo-night");
    assert!(
        card.y >= light.y - 0.01,
        "the card is not among the light themes: {card:?} vs {light:?}"
    );
    click_theme_tile(&mut app, "tokyo-night");
    wait_saved(&mut app, &harness, |s| {
        s.light_theme.as_ref().map(|id| id.as_str()) == Some("tokyo-night")
            && s.dark_theme.is_none()
    });
    assert_eq!(theme_checked(&mut app, "base-dark"), Some(true));
    assert_eq!(app.error(), None);
}

#[test]
fn a_delete_question_at_the_edge_of_the_page_is_answered_with_one_click() {
    use reviu_core::domain::theme::{Appearance, CustomTheme, ThemeId};
    let harness = harness_with(Settings {
        themes: vec![CustomTheme {
            id: ThemeId::new("theme-1"),
            name: "Uno".to_string(),
            base: Appearance::Dark,
            tokens: Default::default(),
        }],
        ..Settings::default()
    });
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    // The card's name sits 4 pt above the bottom of the scrolled page, where
    // focusing a button scrolls it into view.
    let content = app.bounds("settings-content");
    let row = app.bounds("settings-theme-row-theme-1");
    app.scroll(
        "settings-content",
        row.y + row.height - (content.y + content.height) + 4.,
    );
    app.frames(2);
    app.hover("settings-theme-row-theme-1");
    assert!(app.wait_until(|app| app.shown("settings-theme-delete-theme-1")));
    app.frames(10);
    app.click("settings-theme-delete-theme-1");
    assert!(app.wait_until(|app| app.find("settings-theme-confirm-theme-1").is_some()));
    let cancel = app.find("settings-theme-cancel-delete-theme-1");
    assert_eq!(
        app.ui.input.focused(),
        cancel,
        "focus did not move to the safe answer"
    );
    app.click("settings-theme-cancel-delete-theme-1");
    assert!(
        app.wait_until(|app| app.find("settings-theme-confirm-theme-1").is_none()),
        "one click did not close the question"
    );
    assert_eq!(desktop.state.borrow().settings.themes.len(), 1);

    // Cancelled from the keyboard with the pointer elsewhere, focus returns
    // to the button that asked.
    app.hover("settings-theme-row-theme-1");
    assert!(app.wait_until(|app| app.shown("settings-theme-delete-theme-1")));
    app.click("settings-theme-delete-theme-1");
    assert!(app.wait_until(|app| app.find("settings-theme-confirm-theme-1").is_some()));
    app.hover("settings-theme");
    app.frames(20);
    app.keys("Enter");
    assert!(app.wait_until(|app| app.find("settings-theme-confirm-theme-1").is_none()));
    assert_eq!(
        app.ui.input.focused(),
        app.find("settings-theme-delete-theme-1"),
        "focus did not return to the delete button"
    );
    assert!(app.wait_until(|app| app.shown("settings-theme-delete-theme-1")));
    assert_eq!(app.error(), None);
}

#[test]
fn duplicating_an_included_card_opens_the_editor_named_after_it() {
    use reviu_core::domain::theme::{Appearance, included_themes};
    let harness = harness();
    let (desktop, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    reveal_theme_actions(&mut app, "tokyo-night");
    app.click("settings-theme-duplicate-tokyo-night");
    assert!(app.wait_until(|app| app.find("settings-editor").is_some()));
    assert_eq!(app.text("settings-theme-name"), "Tokyo Night copia");
    {
        let state = desktop.state.borrow();
        let draft = state.theme_draft.as_ref().expect("draft");
        let included = included_themes()
            .iter()
            .find(|theme| theme.id.as_str() == "tokyo-night")
            .expect("tokyo-night included");
        assert_eq!(draft.theme.base, Appearance::Dark);
        assert_eq!(draft.theme.tokens, included.tokens);
    }
    assert_eq!(app.error(), None);
}

#[test]
fn appearance_grid_has_four_equal_cards_per_row_inside_the_page() {
    use reviu_core::domain::theme::{Appearance, included_themes};
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    app.click("settings-btn");
    wait_settings_open(&mut app);
    let page = app.bounds("settings-page");
    let first_row = ["reviu-dark", "catppuccin-mocha", "dracula", "github-dark"];
    let mut cards = Vec::new();
    for row_id in first_row {
        let row = app.bounds(&format!("settings-theme-row-{row_id}"));
        let tile = app.bounds(&format!("settings-theme-use-{row_id}"));
        cards.push((row, tile));
    }
    let y = cards[0].0.y;
    let width = cards[0].0.width;
    for (row, tile) in &cards {
        assert!((row.y - y).abs() < 0.01, "card {row:?} not on first row");
        assert!(
            (row.width - width).abs() < 0.01,
            "card widths differ: {} vs {width}",
            row.width
        );
        assert!(
            (tile.height - 84.).abs() < 0.01,
            "tile height is {}",
            tile.height
        );
    }
    assert!(
        (cards[0].1.x - page.x).abs() < 0.01,
        "tiles do not line up with the page"
    );
    let last = cards[3].1;
    assert!(
        ((last.x + last.width) - (page.x + page.width)).abs() < 0.01,
        "last tile does not reach the page edge"
    );
    for appearance in [Appearance::Dark, Appearance::Light] {
        let base = match appearance {
            Appearance::Dark => "base-dark",
            Appearance::Light => "base-light",
        };
        let ids = std::iter::once(base.to_string()).chain(
            included_themes()
                .iter()
                .filter(|theme| theme.base == appearance)
                .map(|theme| theme.id.to_string()),
        );
        for id in ids {
            let tile = app.bounds(&format!("settings-theme-use-{id}"));
            assert!(
                tile.x >= page.x - 0.01 && tile.x + tile.width <= page.x + page.width + 0.01,
                "{id} extends past the page horizontally: {tile:?} vs {page:?}"
            );
            assert!(
                tile.y >= page.y - 0.01 && tile.y + tile.height <= page.y + page.height + 0.01,
                "{id} extends past the page vertically: {tile:?} vs {page:?}"
            );
        }
    }
    assert_eq!(app.error(), None);
}
