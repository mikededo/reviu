use std::sync::Arc;

use zgx::input::{InputEvent, Key, Modifiers, PointerButton};
use zgx::reactive::Signal;
use zgx::scene::{Color, NodeKind};
use zgx::theme::Appearance;
use zgx_script::testing::TestApp;

use super::{Harness, code_diff, harness, mount_real_shell};

fn ready_shell_at(harness: &Harness, width: f32, height: f32) -> (TestApp, Signal<(f32, f32)>) {
    let mut app = mount_real_shell(harness);
    let viewport = app.ui.runtime.signal((width, height));
    app.host.window_size(viewport.clone());
    app.ui.scene.borrow_mut().resize(width, height);
    app.frames(2);
    let ready = app.wait_until(|app| {
        app.error().is_none() && app.find("workspace-a").is_some() && app.find("home").is_some()
    });
    assert!(ready, "real shell did not render home: {:?}", app.error());
    (app, viewport)
}

fn ready_shell(harness: &Harness) -> TestApp {
    ready_shell_at(harness, 1100., 720.).0
}

fn wait_palette_open(app: &mut TestApp) {
    let opened = app.wait_until(|app| {
        app.shown("command-palette")
            && app.find("palette-input").is_some()
            && app.ui.input.focused() == app.find("palette-input")
    });
    assert!(opened, "palette did not open focused: {}", app.tree());
}

fn wait_palette_closed(app: &mut TestApp) {
    let closed = app.wait_until(|app| !app.shown("command-palette"));
    assert!(closed, "palette stayed open: {}", app.tree());
}

fn wait_item(app: &mut TestApp, index: usize, title: &str) {
    let id = format!("palette-item-{index}");
    let ok = app.wait_until(|app| {
        if app.find(&id).is_none() {
            return false;
        }
        app.text(&id) == title
    });
    assert!(ok, "`{id}` did not show {title:?}: {}", app.tree());
}

fn primary_modifiers() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers {
            meta: true,
            ..Default::default()
        }
    } else {
        Modifiers {
            control: true,
            ..Default::default()
        }
    }
}

#[test]
fn sidebar_search_opens_the_palette_filters_and_escape_restores_focus() {
    let harness = harness();
    let mut app = ready_shell(&harness);
    let search = app.find("sidebar-search").expect("sidebar search button");

    app.click("sidebar-search");
    wait_palette_open(&mut app);
    wait_item(&mut app, 0, "a");
    wait_item(&mut app, 1, "default");

    app.fill("palette-input", "def");
    wait_item(&mut app, 0, "default");
    assert!(
        app.wait_until(|app| app.find("palette-item-1").is_none()),
        "the query kept a non-matching row: {}",
        app.tree()
    );

    app.fill("palette-input", "zzzz");
    let empty = app.wait_until(|app| {
        app.find("palette-empty").is_some()
            && app.shown("palette-empty")
            && app.text("palette-empty") == "Nada coincide con «zzzz»"
    });
    assert!(empty, "empty query state did not render: {}", app.tree());
    assert!(
        app.wait_until(|app| app.find("palette-item-0").is_none()),
        "empty query still mounted option rows: {}",
        app.tree()
    );

    app.keys("Escape");
    wait_palette_closed(&mut app);
    let restored = app.wait_until(|app| app.ui.input.focused() == Some(search));
    assert!(
        restored,
        "focus after escape was {:?}, expected sidebar search",
        app.ui.input.focused()
    );

    app.click("sidebar-search");
    wait_palette_open(&mut app);
    wait_item(&mut app, 0, "a");
    wait_item(&mut app, 1, "default");
    assert_eq!(app.error(), None);
}

#[test]
fn cmd_k_from_home_opens_the_palette_and_enter_opens_the_matching_workspace() {
    let harness = harness();
    let mut app = ready_shell(&harness);

    app.keys("cmd+k");
    wait_palette_open(&mut app);
    wait_item(&mut app, 0, "a");
    wait_item(&mut app, 1, "default");

    app.fill("palette-input", "default");
    wait_item(&mut app, 0, "default");
    app.keys("Enter");

    let opened = app.wait_until(|app| {
        app.error().is_none()
            && !app.shown("command-palette")
            && app.find("workspace").is_some()
            && app.find("workspace-title").is_some()
            && app.text("workspace-title") == "default"
            && app.find(r#"#diff-list row 1 >> "a.rs""#).is_some()
    });
    assert!(
        opened,
        "palette confirm did not open the default workspace: {}",
        app.tree()
    );
}

#[test]
fn palette_panel_fits_minimum_and_standard_viewports() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(|_, _| Ok(code_diff()));
    let (mut app, viewport) = ready_shell_at(&harness, 1100., 720.);

    app.click("workspace-a");
    let ready = app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.find(r#"#diff-list row 1 >> "a.rs""#).is_some()
    });
    assert!(ready, "workspace did not render: {:?}", app.error());
    app.keys("cmd+k");
    wait_palette_open(&mut app);

    let near = |a: f32, b: f32| (a - b).abs() < 0.51;
    for (width, height) in [(760., 500.), (1100., 720.)] {
        viewport.set((width, height));
        app.ui.scene.borrow_mut().resize(width, height);
        app.frames(2);
        let panel = app.bounds("command-palette");
        assert!(
            panel.x >= 0.
                && panel.y >= 0.
                && panel.x + panel.width <= width
                && panel.y + panel.height <= height,
            "palette {panel:?} does not fit {width}x{height}"
        );
        assert!(
            near(panel.y, (height * 0.12).floor()),
            "palette top {panel:?} does not follow {width}x{height}"
        );
        assert!(
            panel.height <= height * 0.76 + 0.51,
            "palette height {panel:?} exceeds {width}x{height}"
        );
        let input = app.find("palette-input").expect("palette input");
        assert_eq!(
            app.ui.input.focused(),
            Some(input),
            "palette lost focus at {width}x{height}"
        );
    }
    assert_eq!(app.error(), None);
}

#[test]
fn cmd_k_from_the_focused_filter_moves_and_confirms_an_action() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(|_, _| Ok(code_diff()));
    let mut app = ready_shell(&harness);

    app.click("workspace-a");
    let ready = app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.find("filter").is_some()
            && app.find(r#"#diff-list row 1 >> "a.rs""#).is_some()
    });
    assert!(ready, "workspace did not render: {:?}", app.error());
    let filter = app.find("filter").expect("filter input");
    app.click("filter");
    assert!(
        app.wait_until(|app| app.ui.input.focused() == Some(filter)),
        "filter did not take focus: {}",
        app.tree()
    );

    app.keys("cmd+k");
    wait_palette_open(&mut app);
    app.fill("palette-input", ">");
    let mode = app.wait_until(|app| {
        app.find("palette-mode").is_some()
            && app.shown("palette-mode")
            && app.text("palette-mode") == "Solo acciones"
    });
    assert!(mode, "actions mode chip did not show: {}", app.tree());
    wait_item(&mut app, 0, "Ir a Inicio");
    wait_item(&mut app, 3, "Vista: Dividido");

    for _ in 0..3 {
        app.keys("ArrowDown");
    }
    app.keys("Enter");

    let split = app.wait_until(|app| {
        app.error().is_none()
            && !app.shown("command-palette")
            && app.find(r#"#diff-list row 4 >> "old""#).is_some()
            && app.find(r#"#diff-list row 4 >> "new""#).is_some()
    });
    assert!(
        split,
        "confirming Vista: Dividido did not split the diff: {}",
        app.tree()
    );
    assert!(app.wait_until(|_| harness.log.contains("settings.save")));
    let restored = app.wait_until(|app| app.ui.input.focused() == Some(filter));
    assert!(
        restored,
        "focus after confirm was {:?}, expected the filter",
        app.ui.input.focused()
    );
    assert_eq!(app.error(), None);
}

#[test]
fn repeated_cmd_k_does_not_close_the_palette_but_a_new_press_does() {
    let harness = harness();
    let mut app = ready_shell(&harness);
    app.keys("cmd+k");
    wait_palette_open(&mut app);
    let input = app.find("palette-input").expect("palette input");
    app.ui.dispatch(InputEvent::KeyDown {
        key: Key::Character("k".into()),
        modifiers: primary_modifiers(),
        repeat: true,
    });
    app.frames(2);
    assert!(
        app.shown("command-palette"),
        "a repeated cmd+k closed the palette: {}",
        app.tree()
    );
    assert_eq!(
        app.ui.input.focused(),
        Some(input),
        "a repeated cmd+k moved focus out of the palette"
    );
    app.keys("cmd+k");
    wait_palette_closed(&mut app);
    assert_eq!(app.error(), None);
}

#[test]
fn going_home_through_the_palette_from_the_filter_focuses_inicio() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(|_, _| Ok(code_diff()));
    let mut app = ready_shell(&harness);
    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.error().is_none() && app.find("code-ready").is_some() && app.find("filter").is_some()
    }));
    let filter = app.find("filter").expect("filter input");
    app.click("filter");
    assert!(
        app.wait_until(|app| app.ui.input.focused() == Some(filter)),
        "filter did not take focus: {}",
        app.tree()
    );
    app.keys("cmd+k");
    wait_palette_open(&mut app);
    app.fill("palette-input", ">");
    wait_item(&mut app, 0, "Ir a Inicio");
    app.keys("Enter");
    let home = app.wait_until(|app| {
        app.error().is_none()
            && !app.shown("command-palette")
            && app.find("home").is_some()
            && app.find("filter").is_none()
            && app.ui.input.focused() == app.find("inicio")
    });
    assert!(
        home,
        "focus after going home through the palette was {:?}: {}",
        app.ui.input.focused(),
        app.tree()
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

#[test]
fn cmd_k_closes_the_modal_focused_palette_and_option_clicks_still_confirm() {
    let harness = harness();
    let mut app = ready_shell(&harness);
    app.keys("cmd+k");
    wait_palette_open(&mut app);
    app.fill("palette-input", ">");
    let mode = app.wait_until(|app| {
        app.find("palette-mode").is_some()
            && app.shown("palette-mode")
            && app.text("palette-mode") == "Solo acciones"
    });
    assert!(mode, "actions mode chip did not show: {}", app.tree());

    let header = app.bounds("palette-header");
    let x = header.x + 22.;
    let y = header.y + header.height / 2.;
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    app.frames(2);
    let panel = app.find("command-palette").expect("modal panel");
    assert!(
        app.wait_until(|app| app.ui.input.focused() == Some(panel)),
        "clicking the search icon focused {:?}, expected the modal panel",
        app.ui.input.focused()
    );
    assert!(
        app.shown("palette-mode") && app.text("palette-mode") == "Solo acciones",
        "clicking the search icon lost the palette query: {}",
        app.tree()
    );

    app.ui.dispatch(InputEvent::KeyDown {
        key: Key::Character("k".into()),
        modifiers: primary_modifiers(),
        repeat: true,
    });
    app.frames(2);
    assert!(
        app.shown("command-palette"),
        "a repeated cmd+k closed the panel-focused palette: {}",
        app.tree()
    );
    assert_eq!(
        app.ui.input.focused(),
        Some(panel),
        "a repeated cmd+k moved focus out of the modal panel"
    );

    app.keys("Tab");
    let input = app.find("palette-input").expect("palette input");
    assert!(
        app.wait_until(|app| app.ui.input.focused() == Some(input)),
        "Tab from the modal panel did not refocus the palette input: {:?}",
        app.ui.input.focused()
    );

    app.keys("cmd+k");
    wait_palette_closed(&mut app);

    app.keys("cmd+k");
    wait_palette_open(&mut app);
    app.fill("palette-input", "default");
    wait_item(&mut app, 0, "default");
    app.click("palette-item-0");
    let opened = app.wait_until(|app| {
        app.error().is_none()
            && !app.shown("command-palette")
            && app.find("workspace").is_some()
            && app.find("workspace-title").is_some()
            && app.text("workspace-title") == "default"
            && app.find(r#"#diff-list row 1 >> "a.rs""#).is_some()
    });
    assert!(
        opened,
        "clicking a palette option did not open the default workspace: {}",
        app.tree()
    );
    assert_eq!(app.error(), None);
}

#[test]
fn system_theme_follows_appearance_changes_and_explicit_choices_override() {
    let harness = harness();
    let mut app = ready_shell(&harness);
    let dark = Color(0x16, 0x16, 0x17, 255);
    let light = Color(0xff, 0xff, 0xff, 255);
    assert_eq!(main_panel_fill(&mut app), dark);

    app.ui.theme().set_system_appearance(Appearance::Light);
    app.frames(2);
    assert_eq!(
        main_panel_fill(&mut app),
        light,
        "system light did not restyle the shell"
    );
    app.ui.theme().set_system_appearance(Appearance::Dark);
    app.frames(2);
    assert_eq!(
        main_panel_fill(&mut app),
        dark,
        "system dark did not restyle the shell"
    );

    app.click("theme-btn");
    app.frames(2);
    assert_eq!(
        main_panel_fill(&mut app),
        light,
        "the theme button did not choose light"
    );
    app.ui.theme().set_system_appearance(Appearance::Light);
    app.frames(2);
    app.ui.theme().set_system_appearance(Appearance::Dark);
    app.frames(2);
    assert_eq!(
        main_panel_fill(&mut app),
        light,
        "a system appearance change overrode the explicit light choice"
    );

    app.click("theme-btn");
    app.frames(2);
    assert_eq!(
        main_panel_fill(&mut app),
        dark,
        "the theme button did not choose dark"
    );
    app.ui.theme().set_system_appearance(Appearance::Light);
    app.frames(2);
    assert_eq!(
        main_panel_fill(&mut app),
        dark,
        "a system appearance change overrode the explicit dark choice"
    );
    assert_eq!(app.error(), None);
}
