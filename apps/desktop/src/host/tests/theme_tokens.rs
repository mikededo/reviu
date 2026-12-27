use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use reviu_core::domain::settings::{DiffLayout, Settings, ThemeChoice};
use zgx::scene::{NodeKind, Rect};
use zgx::theme::{Theme, Themes};
use zgx_script::ScriptHost;
use zgx_script::testing::TestApp;

use crate::host::{Desktop, install};

#[derive(Debug, PartialEq)]
struct Snapshot {
    sidebar: Rect,
    panel: Rect,
    tabs: Rect,
    sticky: Rect,
    filter: Rect,
    tree_a: Rect,
    tree_b: Rect,
    old: Rect,
    gutter: Rect,
    tab_code: Rect,
    mark_done: Rect,
    body_size: f32,
    code_size: f32,
    code_line: Option<f32>,
}

fn harness(mode: ThemeChoice) -> super::Harness {
    let mut harness = super::harness();
    {
        let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
        vcs.workspaces = Ok(vec![super::workspace("a", "bbbbbbbbbbbb2222")]);
        vcs.diff = Box::new(|_, _| Ok(super::code_diff()));
    }
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings")
        .load = Ok(Settings {
        theme: mode,
        layout: DiffLayout::Unified,
        ..Settings::default()
    });
    harness
}

fn mount(harness: &super::Harness) -> (Rc<Desktop>, TestApp) {
    let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/app.luau");
    let slot: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::new(RefCell::new(None));
    let set = slot.clone();
    let ports = harness.ports();
    let app = TestApp::new(move |runtime| {
        let host = ScriptHost::new(runtime, entry.clone());
        host.window_size(runtime.signal((1440., 720.)));
        let desktop = install(&host, runtime, ports, PathBuf::from("/work/repo"), || true);
        *set.borrow_mut() = Some(desktop);
        host
    });
    let desktop = slot.borrow().clone().expect("desktop installed");
    app.executor.borrow_mut().spawn(desktop.clone().run());
    desktop.start();
    app.frames(1);
    (desktop, app)
}

fn register_theme(themes: &Rc<Themes>, mode: &str, name: &str, tokens: &str) {
    let extends = if mode == "dark" {
        "reviu-dark"
    } else {
        "reviu-light"
    };
    let json =
        format!(r#"{{"name":"{name}","type":"{mode}","extends":"{extends}","tokens":{tokens}}}"#);
    let theme = Theme::from_json(&json).expect("valid theme");
    themes.register(theme);
}

fn snapshot(app: &mut TestApp) -> Snapshot {
    let sidebar = app.bounds("sidebar");
    let panel = app.bounds("main-panel");
    let tabs = app.bounds("workspace-tabs");
    let sticky = app.bounds("diff-sticky");
    let filter = app.bounds("filter");
    let tree_a = app.bounds(r#"role:treeitem "a.rs""#);
    let tree_b = app.bounds(r#"role:treeitem "b.rs""#);
    let gutter = app.bounds("line-gutter-old-4");
    let tab_code = app.bounds("tab-code");
    let mark_done = app.bounds("mark-done");
    let old = app
        .find(r##"#diff-list row 4 >> "old""##)
        .expect("old line");
    let inicio = app.find(r##"#inicio >> "Inicio""##).expect("Inicio label");
    let scene = app.ui.scene.borrow();
    let old_rect = scene.bounds(old);
    let code_line = scene.font(old).line_height.pixels();
    let code_size = match scene.kind(old) {
        NodeKind::Text { font_size, .. } => *font_size,
        other => panic!("old line is not text: {other:?}"),
    };
    let body_size = match scene.kind(inicio) {
        NodeKind::Text { font_size, .. } => *font_size,
        other => panic!("Inicio label is not text: {other:?}"),
    };
    drop(scene);
    Snapshot {
        sidebar,
        panel,
        tabs,
        sticky,
        filter,
        tree_a,
        tree_b,
        old: old_rect,
        gutter,
        tab_code,
        mark_done,
        body_size,
        code_size,
        code_line,
    }
}

fn wait_snapshot(app: &mut TestApp, expected: &Snapshot) {
    let ok = app.wait_until(|app| snapshot(app) == *expected);
    assert!(
        ok,
        "layout did not return to the original values:\nexpected {expected:?}\nactual {:?}",
        snapshot(app)
    );
}

const CHANGED_TOKENS: &str = r##"{
    "reviu.size.sidebar": 340,
    "reviu.size.bar": 48,
    "reviu.font.line.code": 28,
    "reviu.size.row": 34,
    "reviu.size.gutter": 44,
    "reviu.space.compact": 18,
    "reviu.font.size.12": 16,
    "motion.duration.fast": 170,
    "motion.ease.standard": "out(4)"
}"##;

#[test]
fn registering_the_applied_theme_again_updates_layout_and_type_then_restores_it() {
    for (mode, choice) in [("dark", ThemeChoice::Dark), ("light", ThemeChoice::Light)] {
        let harness = harness(choice);
        let (_, mut app) = mount(&harness);
        app.ui.scene.borrow_mut().resize(1440., 720.);
        app.frames(2);
        assert!(
            app.wait_until(|app| app.error().is_none() && app.find("workspace-a").is_some()),
            "home did not render: {:?}",
            app.error()
        );
        app.click("workspace-a");
        assert!(
            app.wait_until(|app| {
                app.error().is_none()
                    && app.find("code-ready").is_some()
                    && app.find(r##"#diff-list row 4 >> "old""##).is_some()
            }),
            "workspace did not render: {:?}",
            app.error()
        );
        app.frames(2);

        let themes = Themes::of(&app.ui.runtime);
        let name = format!("reviu-token-test-{mode}");
        register_theme(&themes, mode, &name, "{}");
        themes.set(&name).expect("theme applies");
        app.frames(3);

        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            if layout == DiffLayout::Split {
                app.click("view-split");
                assert!(
                    app.wait_until(|app| {
                        app.error().is_none()
                            && app.find(r##"#diff-list row 4 >> "old""##).is_some()
                            && app.find(r##"#diff-list row 4 >> "new""##).is_some()
                    }),
                    "split layout did not render: {:?}",
                    app.error()
                );
            }
            let baseline = snapshot(&mut app);
            assert_eq!(baseline.sidebar.width, 288., "{mode} {layout:?}");
            assert_eq!(baseline.tabs.height, 36., "{mode} {layout:?}");
            assert_eq!(baseline.tree_a.height, 26., "{mode} {layout:?}");
            assert_eq!(baseline.body_size, 12., "{mode} {layout:?}");
            assert_eq!(baseline.code_size, 12., "{mode} {layout:?}");
            assert_eq!(baseline.code_line, Some(19.), "{mode} {layout:?}");

            register_theme(&themes, mode, &name, CHANGED_TOKENS);
            app.frames(3);
            let changed = snapshot(&mut app);

            assert_eq!(changed.sidebar.width, 340., "{mode} {layout:?}");
            assert_ne!(changed.panel.x, baseline.panel.x, "{mode} {layout:?}");
            assert_eq!(changed.tabs.height, 48., "{mode} {layout:?}");
            assert_eq!(changed.filter.height, 48., "{mode} {layout:?}");
            assert_eq!(changed.sticky.height, 48., "{mode} {layout:?}");
            assert_eq!(changed.tree_a.height, 34., "{mode} {layout:?}");
            assert!(
                changed.tree_b.y - changed.tree_a.y > baseline.tree_b.y - baseline.tree_a.y,
                "{mode} {layout:?}: tree rows did not use the new height"
            );
            assert_eq!(changed.body_size, 16., "{mode} {layout:?}");
            assert_eq!(changed.code_size, 16., "{mode} {layout:?}");
            assert_eq!(changed.code_line, Some(28.), "{mode} {layout:?}");
            assert_eq!(changed.old.height, 28., "{mode} {layout:?}");
            assert!(
                changed.gutter.width > baseline.gutter.width,
                "{mode} {layout:?}: gutter did not widen: {} vs {}",
                changed.gutter.width,
                baseline.gutter.width
            );
            assert!(
                changed.tab_code.width > baseline.tab_code.width,
                "{mode} {layout:?}: compact spacing did not widen the tab"
            );
            assert!(
                changed.mark_done.width > baseline.mark_done.width,
                "{mode} {layout:?}: compact spacing did not widen the action"
            );

            register_theme(&themes, mode, &name, "{}");
            app.frames(3);
            wait_snapshot(&mut app, &baseline);
            assert_eq!(app.error(), None);
        }
    }
}

#[test]
fn theme_module_defaults_and_custom_registration_keep_one_entry_per_key() {
    let dir = std::env::temp_dir().join(format!("reviu-theme-tokens-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("ds")).expect("temp dir");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/ds/theme.luau"),
        dir.join("ds/theme.luau"),
    )
    .expect("copy theme module");
    std::fs::write(
        dir.join("probe.luau"),
        r#"
local Theme = require("./ds/theme")
local before = #ui.theme.names()
local first = Theme.register_custom("dark-probe", "dark", {
	["reviu.size.sidebar"] = "320",
	["reviu.size.gutter"] = "40",
	["reviu.size.sign"] = "20",
	["reviu.font.line.code"] = "24",
	["motion.duration.fast"] = "150",
	["motion.ease.standard"] = "out(4)",
})
local after_first = #ui.theme.names()
ui.theme.set(first)
local sidebar1 = ui.theme.get("reviu.size.sidebar")
local unified1 = ui.theme.get("reviu.size.unifiedGutter")
local line1 = ui.theme.get("reviu.font.line.code")
local duration1 = ui.theme.get("motion.duration.fast")
local again = Theme.register_custom("dark-probe", "dark", {
	["reviu.size.sidebar"] = "330",
})
local after_again = #ui.theme.names()
local sidebar2 = ui.theme.get("reviu.size.sidebar")
local unified2 = ui.theme.get("reviu.size.unifiedGutter")
local light = Theme.register_custom("light-probe", "light", {
	["reviu.size.gutter"] = "42",
	["reviu.font.size.12"] = "15.5",
})
local after_light = #ui.theme.names()
ui.theme.set(light)
local unified3 = ui.theme.get("reviu.size.unifiedGutter")
local fontSize = ui.theme.get("reviu.font.size.12")
return ui.column {
	ui.text { id = "defaults", table.concat({
		tostring(Theme.default("dark", "reviu.size.sidebar")),
		tostring(Theme.default("light", "background")),
		tostring(Theme.default("dark", "reviu.size.unifiedGutter")),
		tostring(Theme.default("light", "reviu.size.bar")),
		tostring(Theme.default("dark", "shadow.md")),
		tostring(Theme.default("dark", "motion.ease.standard")),
		tostring(Theme.default("dark", "font.sans")),
		tostring(ui.theme.get("font.sans")),
	}, "|") },
	ui.text { id = "registration", table.concat({
		first,
		tostring(first == again),
		tostring(first ~= light),
		tostring(before),
		tostring(after_first),
		tostring(after_again),
		tostring(after_light),
	}, "|") },
	ui.text { id = "values", table.concat({
		tostring(sidebar1),
		tostring(unified1),
		tostring(line1),
		tostring(duration1),
		tostring(sidebar2),
		tostring(unified2),
		tostring(unified3),
		tostring(fontSize),
	}, "|") },
}
"#,
    )
    .expect("write probe");

    let mut app = TestApp::new(|runtime| ScriptHost::new(runtime, dir.join("probe.luau")));
    app.frames(1);
    assert_eq!(app.error(), None);
    assert_eq!(
        app.text("defaults"),
        "288|#f6f8fa|88|36|0 42 56 -22 #00000052|out(3)|Inter Variable|Inter Variable"
    );
    assert_eq!(
        app.text("registration"),
        "reviu-custom-dark-probe|true|true|4|5|5|6"
    );
    assert_eq!(app.text("values"), "320|100|24|150|330|88|100|15.5");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_included_theme_registers_through_the_theme_module() {
    use reviu_core::domain::theme::{Appearance, included_themes};

    let dir = std::env::temp_dir().join(format!("reviu-included-themes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("ds")).expect("temp dir");
    let _cleanup = super::RemoveDir(&dir);
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/ds/theme.luau"),
        dir.join("ds/theme.luau"),
    )
    .expect("copy theme module");

    let mut cases = String::new();
    for theme in included_themes() {
        let base = match theme.base {
            Appearance::Dark => "dark",
            Appearance::Light => "light",
        };
        let mut tokens = String::new();
        for (name, value) in &theme.tokens {
            tokens.push_str(&format!("[{name:?}] = {value:?},"));
        }
        cases.push_str(&format!(
            "{{ id = {:?}, base = {:?}, tokens = {{ {tokens} }} }},\n",
            theme.id.as_str(),
            base
        ));
    }
    std::fs::write(
        dir.join("probe.luau"),
        format!(
            r#"
local Theme = require("./ds/theme")
local cases = {{
{cases}}}
local failed = {{}}
for _, case in cases do
	local ok = pcall(Theme.register_custom, case.id, case.base, case.tokens)
	if not ok then
		table.insert(failed, case.id)
	end
end
return ui.text {{ id = "failed", table.concat(failed, ",") }}
"#
        ),
    )
    .expect("write probe");

    let mut app = TestApp::new(|runtime| ScriptHost::new(runtime, dir.join("probe.luau")));
    app.frames(1);
    assert_eq!(app.error(), None);
    assert_eq!(app.text("failed"), "");
}
