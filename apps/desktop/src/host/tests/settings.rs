use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use reviu_core::app::state::Ports;
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::guide::Guide;
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::settings::{DiffLayout, Settings, ThemeChoice};
use reviu_core::domain::workspace::{ChangeId, CommitId, DiffRange, Repo, Revision, Workspace};
use reviu_core::ports::{GuideStore, PortError, ReviewStore, SettingsStore, Snapshot, Vcs};
use zgx::reactive::Signal;
use zgx::scene::{Color, NodeId, NodeKind};
use zgx::theme::{SystemPreferences, Themes};
use zgx_script::ScriptHost;
use zgx_script::testing::TestApp;

use crate::host::{Desktop, NoThreads, install};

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
    initial: Settings,
    saved: Mutex<Vec<Settings>>,
}

impl SettingsStore for RecordingSettings {
    fn load(&self) -> Result<Settings, PortError> {
        Ok(self.initial.clone())
    }

    fn save(&self, settings: &Settings) -> Result<(), PortError> {
        self.saved
            .lock()
            .expect("saved lock")
            .push(settings.clone());
        Ok(())
    }
}

struct FakeGuides;

impl GuideStore for FakeGuides {
    fn latest(&self, _repo: &Repo, _workspace: &str) -> Result<Option<Guide>, PortError> {
        Ok(None)
    }

    fn path_for(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _head: &CommitId,
    ) -> Result<PathBuf, PortError> {
        Ok(PathBuf::new())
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
            threads: Arc::new(NoThreads) as Arc<dyn crate::host::Threads>,
            settings: self.settings.clone(),
        }
    }

    fn saved(&self) -> Vec<Settings> {
        self.settings.saved.lock().expect("saved lock").clone()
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
            initial,
            saved: Mutex::new(Vec::new()),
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
        let desktop = install(&host, ports, PathBuf::from("/work/repo"), || true);
        *set.borrow_mut() = Some(desktop);
        host
    });
    let desktop = slot.borrow().clone().expect("desktop installed");
    app.executor.borrow_mut().spawn(desktop.clone().run());
    desktop.start();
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
		action("hide-gen", "set_hide_generated", true),
		action("hide-lock", "set_hide_lockfiles", true),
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
	ui.text { id = "hide_generated", function() return tostring(model:get().hide_generated) end },
	ui.text { id = "hide_lockfiles", function() return tostring(model:get().hide_lockfiles) end },
	ui.text { id = "hide_empty", function() return tostring(model:get().hide_empty) end },
}
"#;

fn mount_fixture(harness: &Harness) -> TestApp {
    let slot: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::new(RefCell::new(None));
    let set = slot.clone();
    let ports = harness.ports();
    let app = TestApp::new(move |runtime| {
        let host = ScriptHost::inline(runtime, "fixture", MODEL_FIXTURE);
        let desktop = install(&host, ports, PathBuf::from("/work/repo"), || true);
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
        app.wait_until(|app| app.text("files") == "3" && app.text("tree").contains("src/a.rs"))
    );
    assert_eq!(app.text("header_file"), "2");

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

    app.click("hide-gen");
    wait_text(&mut app, "hidden", "1");
    wait_text(&mut app, "files", "2");
    assert_eq!(app.text("hide_generated"), "true");
    app.click("hide-lock");
    wait_text(&mut app, "hidden", "2");
    wait_text(&mut app, "files", "1");
    assert_eq!(app.text("hide_lockfiles"), "true");
    assert_eq!(app.text("tree"), "0:src:;1:src/a.rs:1");
    wait_text(&mut app, "sticky", "1");
    wait_text(&mut app, "header_file", "1");

    app.click("hide-empty");
    assert_eq!(app.text("hide_empty"), "true");
    wait_saved(&mut app, &harness, |settings| {
        settings.hide_generated
            && settings.hide_lockfiles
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
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    let dark = Color(0x16, 0x16, 0x17, 255);
    let light = Color(0xff, 0xff, 0xff, 255);
    assert_eq!(main_panel_fill(&mut app), dark);

    open_workspace(&mut app, "workspace-a", "a");
    app.click("settings-btn");
    wait_settings_open(&mut app);

    for option in ["Oscuro", "Unificado"] {
        let id = format!(r#"role:radio "{option}""#);
        let style = super::quad_style(&mut app, &id).expect("selected option");
        let bounds = app.bounds(&id);
        assert!(style.radius >= bounds.height / 2., "{id} {bounds:?}");
    }

    app.click(r#"role:radio "Claro""#);
    wait_saved(&mut app, &harness, |s| s.theme == ThemeChoice::Light);
    assert!(app.wait_until(|app| main_panel_fill(app) == light));
    app.click(r#"role:radio "Oscuro""#);
    wait_saved(&mut app, &harness, |s| s.theme == ThemeChoice::Dark);
    assert!(app.wait_until(|app| main_panel_fill(app) == dark));

    app.click(r#"role:radio "Dividido""#);
    wait_saved(&mut app, &harness, |s| s.layout == DiffLayout::Split);
    assert!(
        app.wait_until(|app| {
            app.find(r#"#diff-list row 7 >> "old""#).is_some()
                && app.find(r#"#diff-list row 7 >> "new""#).is_some()
        }),
        "layout did not split: {}",
        app.tree()
    );

    let split = app.find(r#"role:radio "Dividido""#).expect("split option");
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
fn settings_visibility_switches_filter_tree_and_save_and_hide_empty_workspaces() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    open_workspace(&mut app, "workspace-a", "a");
    assert!(app.find(r#"role:treeitem "Cargo.lock""#).is_some());
    assert!(app.find(r#"role:treeitem "dist""#).is_some());

    app.click("settings-btn");
    wait_settings_open(&mut app);
    wait_text(&mut app, "settings-hidden-files", "0 archivos ocultos");

    app.click("settings-hide-lockfiles");
    wait_saved(&mut app, &harness, |s| s.hide_lockfiles);
    wait_text(&mut app, "settings-hidden-files", "1 archivo oculto");
    app.click("settings-hide-generated");
    wait_saved(&mut app, &harness, |s| s.hide_generated);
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
    wait_text(&mut app, "settings-hidden-files", "2 archivos ocultos");
    app.click("settings-hide-lockfiles");
    wait_saved(&mut app, &harness, |s| {
        !s.hide_lockfiles && s.hide_generated
    });
    wait_text(&mut app, "settings-hidden-files", "1 archivo oculto");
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
                    .is_some_and(|node| node.disabled)
            })
    }));
    let unavailable = "Generar guía no está disponible";
    assert!(!app.texts().iter().any(|text| text == unavailable));
    app.hover("guide-generate");
    assert!(
        app.wait_until(|app| app.texts().iter().any(|text| text == unavailable)),
        "hovering the disabled action did not explain it"
    );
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
        hide_generated: true,
        hide_lockfiles: true,
        hide_empty: false,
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
    wait_text(&mut app, "settings-hidden-files", "2 archivos ocultos");
    app.click("settings-hide-generated");
    wait_saved(&mut app, &harness, |s| {
        !s.hide_generated && s.hide_lockfiles && s.compact_headers && s.layout == DiffLayout::Split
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
    wait_text(&mut app, "settings-hidden-files", "0 archivos ocultos");
    app.click("settings-hide-lockfiles");
    wait_saved(&mut app, &harness, |s| s.hide_lockfiles);
    wait_text(&mut app, "settings-hidden-files", "1 archivo oculto");
    assert!(
        !app.clock.wants_frame(),
        "reduced-motion switch toggle requested animation frames"
    );
    app.click("settings-hide-lockfiles");
    wait_saved(&mut app, &harness, |s| !s.hide_lockfiles);
    wait_text(&mut app, "settings-hidden-files", "0 archivos ocultos");
    assert!(
        !app.clock.wants_frame(),
        "reduced-motion switch untoggle requested animation frames"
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
            && app.bounds("sidebar").width == 0.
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
    assert_eq!(app.bounds("workspace-a").height, row);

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
    assert!(mid.width > 0. && mid.width < sidebar.width);
    let progress = 1. - mid.width / sidebar.width;
    assert!((app.bounds("collapsed-titlebar").height - 44. * progress).abs() < 0.1);
    let collapsed = app.wait_until(|app| {
        app.error().is_none()
            && app.bounds("sidebar").width == 0.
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
    wait_text(&mut app, "settings-hidden-files", "0 archivos ocultos");
    app.click("settings-hide-lockfiles");
    wait_saved(&mut app, &harness, |s| s.hide_lockfiles);
    wait_text(&mut app, "settings-hidden-files", "1 archivo oculto");
    assert!(
        !app.clock.wants_frame(),
        "switch toggle requested frames after reduced motion was toggled on"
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
            && app.bounds("sidebar").width == 0.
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
    app.click("settings-hide-lockfiles");
    wait_saved(&mut app, &harness, |s| !s.hide_lockfiles);
    wait_text(&mut app, "settings-hidden-files", "0 archivos ocultos");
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
        hide_generated: false,
        hide_lockfiles: false,
        hide_empty: false,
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
        app.frames(12);
        let track = app.bounds("settings-hide-lockfiles-track");
        let knob = app
            .find("settings-hide-lockfiles-knob")
            .expect("switch knob");
        let position = |app: &TestApp| {
            let rect = app.ui.scene.borrow().transformed_bounds(knob);
            assert_eq!(rect.y - track.y, 2.);
            assert_eq!(track.height - rect.height, 4.);
            rect.x - track.x
        };
        assert_eq!(position(&app), 2.);
        for target in [16., 2.] {
            app.click("settings-hide-lockfiles");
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
fn sidebar_search_and_workspace_labels_start_on_one_line() {
    let harness = harness();
    let (_, mut app) = ready_shell(&harness);
    let search = app.bounds(r#"#sidebar-search >> "Buscar…""#);
    let workspace = app.bounds(r#"#workspace-a >> "a""#);
    assert_eq!(search.x, workspace.x);
}
