use std::sync::Arc;

use zgx::input::{InputEvent, Key, Modifiers, PointerButton};
use zgx::reactive::Signal;
use zgx::scene::{Color, NodeKind, Rect};
use zgx::theme::{Appearance, SystemPreferences};
use zgx_script::testing::TestApp;

use reviu_core::domain::settings::Settings;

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

#[test]
fn palette_renders_a_bare_key_and_executes_its_command() {
    let harness = harness();
    let mut app = ready_shell(&harness);
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("code-ready")));
    app.keys("cmd+k");
    wait_palette_open(&mut app);
    app.fill("palette-input", ">Comentar la línea actual");
    assert!(app.wait_until(|app| app.shown("palette-key-0")));
    assert_eq!(app.text("palette-key-0"), "c");
    app.keys("Enter");
    assert!(
        app.wait_until(|app| app.shown("comment-composer-input")),
        "{}",
        app.tree()
    );
}

#[test]
fn cambios_tree_shortcuts_move_focus_without_moving_the_diff() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(|_, _| Ok(code_diff()));
    let mut app = ready_shell(&harness);
    app.click("workspace-a");
    let first = r#"role:treeitem "a.rs""#;
    let second = r#"role:treeitem "b.rs""#;
    assert!(app.wait_until(|app| app.shown(first) && app.shown(second)));
    app.click(first);
    app.frames(3);
    let reading_file = app.text("diff-sticky");
    for (key, target) in [("j", second), ("k", first), ("/", "filter")] {
        app.keys(key);
        assert!(
            app.wait_until(|app| app.ui.input.focused() == app.find(target)),
            "{key}: {}",
            app.tree()
        );
        assert_eq!(app.text("diff-sticky"), reading_file);
    }
}

#[test]
fn palette_range_commands_follow_the_open_composers_range() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(|_, _| Ok(code_diff()));
    let mut app = ready_shell(&harness);
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("line-gutter-new-5")));
    app.keys("cmd+k");
    wait_palette_open(&mut app);
    app.fill("palette-input", ">Ampliar el rango del comentario");
    assert!(app.wait_until(|app| app.shown("palette-empty")));
    app.keys("Escape");
    wait_palette_closed(&mut app);

    app.click("line-gutter-new-5");
    assert!(app.wait_until(|app| app.shown("comment-composer-input")));
    for (command, key, place) in [
        ("Ampliar el rango del comentario", "⇧J", "L2–L3"),
        ("Reducir el rango del comentario", "⇧K", "L2"),
    ] {
        app.keys("cmd+k");
        wait_palette_open(&mut app);
        app.fill("palette-input", &format!(">{command}"));
        wait_item(&mut app, 0, command);
        assert_eq!(app.text("palette-key-0"), key);
        app.keys("Enter");
        wait_palette_closed(&mut app);
        assert!(app.wait_until(|app| app.text("comment-composer-place").ends_with(place)));
    }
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

fn wait_palette_motion(app: &mut TestApp) {
    for _ in 0..30 {
        if !app.clock.wants_frame() {
            return;
        }
        app.frame();
    }
    assert!(
        !app.clock.wants_frame(),
        "palette motion did not settle: {}",
        app.tree()
    );
}

fn box_fill(app: &mut TestApp, id: &str) -> Color {
    let node = app.find(id).unwrap_or_else(|| panic!("no node `{id}`"));
    app.ui.prepare_frame();
    app.ui.scene.borrow_mut().flush();
    match app.ui.scene.borrow().kind(node) {
        NodeKind::Panel { quad, .. } | NodeKind::Quad(quad) => quad.fill,
        NodeKind::Container(_) => Color(0, 0, 0, 0),
        other => panic!("`{id}` is not a box: {other:?}"),
    }
}

fn first_text_color(app: &mut TestApp, id: &str) -> Color {
    let node = app.find(id).unwrap_or_else(|| panic!("no node `{id}`"));
    app.ui.prepare_frame();
    let scene = app.ui.scene.borrow();
    let mut stack = vec![node];
    while let Some(current) = stack.pop() {
        if let NodeKind::Text { color, .. } = scene.kind(current) {
            return *color;
        }
        stack.extend(scene.children(current).iter().rev());
    }
    panic!("no text in `{id}`");
}

fn move_pointer(app: &mut TestApp, x: f32, y: f32) {
    app.ui.dispatch(InputEvent::PointerMove { x, y });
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
fn search_hover_eases_in_and_out_without_moving_the_hit_area() {
    let harness = harness();
    let mut app = ready_shell(&harness);
    let id = "sidebar-search";
    let bounds = app.bounds(id);
    let rest = box_fill(&mut app, id);
    app.hover(id);
    app.frames(3);
    let entering = box_fill(&mut app, id);
    app.frames(10);
    let hot = box_fill(&mut app, id);
    assert!(
        rest.3 < entering.3 && entering.3 < hot.3,
        "{rest:?} → {entering:?} → {hot:?}"
    );
    assert_eq!(bounds, app.bounds(id));
    move_pointer(&mut app, 0., 0.);
    app.frames(3);
    let leaving = box_fill(&mut app, id);
    assert!(
        rest.3 < leaving.3 && leaving.3 < hot.3,
        "{hot:?} → {leaving:?} → {rest:?}"
    );
    app.frames(10);
    assert_eq!(box_fill(&mut app, id), rest);
    assert_eq!(app.error(), None);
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
        let panel = app.bounds("palette-panel");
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
    wait_item(&mut app, 4, "Enviar feedback");
    wait_item(&mut app, 5, "Vista: Dividido");

    for _ in 0..5 {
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
fn pointer_hover_covers_only_the_clickable_row_without_moving_selection_or_focus() {
    let harness = harness();
    let mut app = ready_shell(&harness);
    app.keys("cmd+k");
    wait_palette_open(&mut app);
    wait_item(&mut app, 0, "a");
    wait_item(&mut app, 1, "default");
    wait_palette_motion(&mut app);

    let input = app.find("palette-input").expect("palette input");
    let transparent = Color(0, 0, 0, 0);
    let selected_fill = box_fill(&mut app, "palette-item-0");
    assert_ne!(selected_fill, transparent);
    assert_eq!(box_fill(&mut app, "palette-item-1"), transparent);
    let title_color = first_text_color(&mut app, "palette-item-1");

    let row = app.bounds("palette-item-1");
    let middle_y = row.y + row.height / 2.;
    move_pointer(&mut app, row.x - 3., middle_y);
    assert_eq!(
        box_fill(&mut app, "palette-item-1"),
        transparent,
        "hover covered the row's outer padding instead of the clickable bounds"
    );

    move_pointer(&mut app, row.x + row.width / 2., middle_y);
    let hovered_fill = box_fill(&mut app, "palette-item-1");
    assert_ne!(
        hovered_fill, transparent,
        "pointer over the clickable row showed no hover"
    );
    assert_ne!(
        hovered_fill, selected_fill,
        "pointer hover was not distinct from keyboard selection"
    );
    assert_eq!(
        box_fill(&mut app, "palette-item-0"),
        selected_fill,
        "pointer hover moved keyboard selection"
    );
    assert_eq!(
        first_text_color(&mut app, "palette-item-1"),
        title_color,
        "pointer hover mutated the row's inherited text colour"
    );
    assert_eq!(
        app.ui.input.focused(),
        Some(input),
        "pointer hover moved focus out of the palette input"
    );

    move_pointer(&mut app, row.x - 3., middle_y);
    app.frames(8);
    assert_eq!(
        box_fill(&mut app, "palette-item-1"),
        transparent,
        "hover stayed after the pointer left the clickable row"
    );

    let selected_row = app.bounds("palette-item-0");
    move_pointer(
        &mut app,
        selected_row.x + selected_row.width / 2.,
        selected_row.y + selected_row.height / 2.,
    );
    assert_eq!(
        box_fill(&mut app, "palette-item-0"),
        selected_fill,
        "pointer hover restyled the keyboard-selected row"
    );

    app.click("palette-item-1");
    let opened = app.wait_until(|app| {
        app.error().is_none()
            && !app.shown("command-palette")
            && app.find("workspace-title").is_some()
            && app.text("workspace-title") == "default"
    });
    assert!(
        opened,
        "clicking an option after hovering another confirmed the wrong item: {}",
        app.tree()
    );
    assert_eq!(app.error(), None);
}

#[test]
fn scrolling_keeps_working_and_hovering_a_clipped_row_never_scrolls_it() {
    let harness = harness();
    let (mut app, viewport) = ready_shell_at(&harness, 1100., 720.);
    viewport.set((1100., 320.));
    app.ui.scene.borrow_mut().resize(1100., 320.);
    app.frames(2);
    assert!(app.wait_until(|app| {
        app.error().is_none() && app.find("workspace-a").is_some() && app.find("home").is_some()
    }));

    app.keys("cmd+k");
    wait_palette_open(&mut app);
    wait_item(&mut app, 0, "a");
    wait_palette_motion(&mut app);
    let input = app.find("palette-input").expect("palette input");
    let selected_fill = box_fill(&mut app, "palette-item-0");
    assert_ne!(selected_fill, Color(0, 0, 0, 0));

    let before = app.bounds("palette-item-0");
    app.scroll("palette-list", 30.);
    app.frames(3);
    let scrolled = app.bounds("palette-item-0");
    assert!(
        scrolled.y < before.y - 1.,
        "palette list did not scroll: {before:?} -> {scrolled:?}"
    );

    let list = app.bounds("palette-list");
    let bottom = list.y + list.height;
    let mut target: Option<(String, Rect)> = None;
    for _ in 0..12 {
        for index in 1..8 {
            let id = format!("palette-item-{index}");
            if app.find(&id).is_none() {
                continue;
            }
            let rect = app.bounds(&id);
            if rect.y + 4. < bottom && rect.y + rect.height > bottom + 4. {
                target = Some((id, rect));
                break;
            }
        }
        if target.is_some() {
            break;
        }
        app.scroll("palette-list", 11.);
        app.frames(1);
    }
    let (target_id, target_rect) = target.expect("no partially visible row after scrolling");
    let visible_top = target_rect.y.max(list.y);
    let target_y = (visible_top + bottom) / 2.;
    let target_x = target_rect.x + target_rect.width / 2.;
    let target_before = app.bounds(&target_id);
    move_pointer(&mut app, target_x, target_y);
    let hovered_fill = box_fill(&mut app, &target_id);
    assert_ne!(
        hovered_fill,
        Color(0, 0, 0, 0),
        "pointer over a clipped row showed no hover"
    );
    assert_ne!(hovered_fill, selected_fill);
    assert_eq!(
        app.bounds(&target_id),
        target_before,
        "hovering a clipped row scrolled the list"
    );
    assert_eq!(
        box_fill(&mut app, "palette-item-0"),
        selected_fill,
        "hovering a scrolled row moved keyboard selection"
    );
    assert_eq!(
        app.ui.input.focused(),
        Some(input),
        "hovering a scrolled row moved focus out of the palette input"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn palette_entrance_motion_is_short_and_skipped_for_reduced_motion() {
    let harness = harness();
    let mut app = ready_shell(&harness);
    app.keys("cmd+k");
    wait_palette_open(&mut app);
    wait_item(&mut app, 0, "a");

    let input = app.find("palette-input").expect("palette input");
    assert_eq!(
        app.ui.input.focused(),
        Some(input),
        "palette focus waited for the entrance"
    );
    assert!(
        app.clock.wants_frame(),
        "opening the palette did not request an entrance frame"
    );
    app.frame();
    let entering = app.opacity("palette-panel");
    assert!(
        entering > 0. && entering < 1.,
        "palette entrance started at opacity {entering}"
    );
    let modal = app.bounds("palette-panel");
    wait_palette_motion(&mut app);
    let settled = app.opacity("palette-panel");
    assert!(
        (settled - 1.).abs() < 0.001,
        "palette entrance did not settle at full opacity: {settled}"
    );
    assert_eq!(
        app.bounds("palette-panel"),
        modal,
        "palette entrance moved the modal geometry"
    );
    assert_eq!(
        app.ui.input.focused(),
        Some(input),
        "palette entrance moved focus out of the input"
    );

    app.keys("cmd+k");
    wait_palette_closed(&mut app);
    app.ui.theme().set_system_preferences(SystemPreferences {
        reduced_motion: true,
        increased_contrast: false,
        reduced_transparency: false,
    });
    app.frames(1);
    app.keys("cmd+k");
    wait_palette_open(&mut app);
    wait_item(&mut app, 0, "a");
    assert_eq!(
        app.opacity("palette-panel"),
        1.,
        "reduced motion animated the palette entrance"
    );
    assert!(
        !app.clock.wants_frame(),
        "reduced motion still requested entrance frames"
    );
    assert_eq!(
        app.ui.input.focused(),
        app.find("palette-input"),
        "reduced-motion open lost the palette input focus"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn system_theme_follows_appearance_changes_and_explicit_choices_override() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.settings).expect("fixture").load = Ok(Settings {
        dark_theme: None,
        light_theme: None,
        ..Settings::default()
    });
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

#[test]
fn palette_keeps_the_query_during_exit_and_reverses_on_reopen() {
    let mut app = ready_shell(&harness());
    app.keys("cmd+k");
    wait_palette_open(&mut app);
    app.fill("palette-input", "def");
    wait_item(&mut app, 0, "default");
    wait_palette_motion(&mut app);
    app.keys("Escape");
    app.frames(3);
    let leaving = app.opacity("palette-panel");
    assert!(leaving > 0. && leaving < 1.);
    assert_eq!(app.text("palette-input"), "def");
    app.keys("cmd+k");
    assert_eq!(app.opacity("palette-panel"), leaving);
    app.frames(3);
    assert!(app.opacity("palette-panel") > leaving);
    wait_palette_motion(&mut app);
    assert_eq!(app.opacity("palette-panel"), 1.);
    assert_eq!(app.error(), None);
}
