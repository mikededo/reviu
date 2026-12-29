use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use reviu_core::app::find::{FindMsg, search};
use reviu_core::app::state::{Effect, Msg, Tab, update};
use reviu_core::app::view;
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::settings::{DiffLayout, Settings};
use reviu_core::domain::theme::{catalog, included_themes};
use reviu_core::domain::workspace::{CommitId, DiffRange};
use zgx::input::{InputEvent, Key, Modifiers, PointerButton};
use zgx::scene::{Color, NodeId, NodeKind, Rect};
use zgx::theme::{Themes, TokenValue, over, parse_color};
use zgx_script::driver::first_value;
use zgx_script::testing::TestApp;
use zgx_script::{Code, MemoryFiles, ScriptFiles, ScriptHost, Value};

use super::Harness;
use crate::host::{Desktop, SyntaxCompletion};
use crate::syntax::{FileKey, highlight_file};

fn fixture_diff(patch: &str) -> Diff {
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    }
}

fn harness_with(patch: &str) -> Harness {
    let diff = fixture_diff(patch);
    let mut harness = super::harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.workspaces = Ok(vec![super::workspace("a", "bbbbbbbbbbbb2222")]);
    vcs.diff = Box::new(move |_, _| Ok(diff.clone()));
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings")
        .load = Ok(Settings::default());
    harness
}

fn open_shell(harness: &Harness) -> (Rc<Desktop>, TestApp) {
    open_at(harness, (1100., 720.))
}

fn open_at(harness: &Harness, size: (f32, f32)) -> (Rc<Desktop>, TestApp) {
    let (desktop, mut app) = super::mount_shell_at(harness, Some(size));
    open_workspace(&mut app, size);
    (desktop, app)
}

fn open_workspace(app: &mut TestApp, size: (f32, f32)) {
    app.ui.scene.borrow_mut().resize(size.0, size.1);
    app.frames(2);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("workspace-a").is_some()),
        "real shell did not render home: {:?}",
        app.error()
    );
    app.click("workspace-a");
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("code-ready").is_some()),
        "real shell did not open workspace a: {:?}",
        app.error()
    );
}

fn marked_runs(app: &mut TestApp, line: &str) -> Vec<(String, Option<Color>)> {
    let root = app.find("diff-list").expect("diff list");
    let scene = app.ui.scene.borrow();
    let mut nodes = vec![root];
    while let Some(node) = nodes.pop() {
        match scene.kind(node) {
            NodeKind::RichText { text } if text.text() == line => {
                return text
                    .runs()
                    .iter()
                    .map(|run| (text.text()[run.range.clone()].to_string(), run.background))
                    .collect();
            }
            NodeKind::Text { text, .. } if text.as_str() == line => {
                return vec![(line.to_owned(), None)];
            }
            _ => {}
        }
        nodes.extend_from_slice(scene.children(node));
    }
    Vec::new()
}

fn rich_line_under(app: &mut TestApp, root: &str, line: &str) -> Option<NodeId> {
    let mut nodes = vec![app.find(root)?];
    let scene = app.ui.scene.borrow();
    while let Some(node) = nodes.pop() {
        if matches!(scene.kind(node), NodeKind::RichText { text } if text.text() == line) {
            return Some(node);
        }
        nodes.extend_from_slice(scene.children(node));
    }
    None
}

fn drawn_ink(app: &mut TestApp, line: &str) -> Vec<Color> {
    let Some(node) = rich_line_under(app, "diff-list", line) else {
        return Vec::new();
    };
    let scene = app.ui.scene.borrow();
    let NodeKind::RichText { text } = scene.kind(node) else {
        unreachable!()
    };
    text.runs()
        .iter()
        .flat_map(|run| std::iter::repeat_n(run.color, run.range.len()))
        .collect()
}

#[test]
fn drawn_syntax_ink_survives_adding_moving_and_clearing_find_marks() {
    let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-let cita = 1;\n+let cita = 2;\n let cita = 3;\n";
    for layout in [DiffLayout::Unified, DiffLayout::Split] {
        let (desktop, mut app) = open_shell(&harness_with(patch));
        desktop.apply(Msg::SetLayout(layout));
        let lines = ["let cita = 1;", "let cita = 2;", "let cita = 3;"];
        assert!(app.wait_until(|app| lines.iter().all(|line| {
            let ink = drawn_ink(app, line);
            ink.windows(2).any(|pair| pair[0] != pair[1])
        })));
        let before = lines.map(|line| drawn_ink(&mut app, line));
        let accent_ink = match Themes::of(&app.ui.runtime).get(zgx::theme::token("accent.text")) {
            TokenValue::Color(ink) => ink,
            other => panic!("accent.text: {other:?}"),
        };
        app.keys("cmd+f");
        assert!(app.wait_until(|app| app.shown("diff-find-input")));
        app.fill("diff-find-input", "cita");
        for (current, count) in ["1 de 3", "2 de 3", "3 de 3"].into_iter().enumerate() {
            wait_count(&mut app, count);
            for (index, line) in lines.iter().enumerate() {
                assert!(
                    marked_runs(&mut app, line)
                        .iter()
                        .any(|(_, bg)| bg.is_some())
                );
                let mut expected = before[index].clone();
                if current == index {
                    expected[4..8].fill(accent_ink);
                }
                assert_eq!(drawn_ink(&mut app, line), expected, "{layout:?}: {line}");
            }
            if current + 1 < lines.len() {
                app.keys("Enter");
            }
        }
        app.keys("Escape");
        assert!(app.wait_until(|app| !app.shown("diff-find")));
        for (line, expected) in lines.into_iter().zip(before) {
            assert_eq!(drawn_ink(&mut app, line), expected, "{layout:?}: {line}");
            assert!(
                marked_runs(&mut app, line)
                    .iter()
                    .all(|(text, bg)| !text.contains("cita") || bg.is_none())
            );
        }
    }
}

#[test]
fn syntax_can_arrive_after_the_mark_is_drawn() {
    let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-let value = 1;\n+let needle = 2;\n";
    let file = fixture_diff(patch).files.remove(0);
    let key = FileKey::from_file(&file);
    let (desktop, mut app) = super::mount_shell_at(&harness_with(patch), Some((1100., 720.)));
    app.ui.scene.borrow_mut().resize(1100., 720.);
    app.frames(2);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    desktop.runtime.batch(|| {
        desktop.apply(Msg::OpenWorkspace("a".into()));
        desktop.apply(Msg::SetTab(Tab::Guide));
    });
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .and_then(|open| open.diff.ready())
            .is_some()
    }));
    assert_eq!(desktop.syntax_jobs.get(), 0);
    let job = 100;
    let generation = desktop.syntax_generation.get();
    desktop
        .syntax_in_flight
        .borrow_mut()
        .insert(key.clone(), (job, generation));
    desktop.apply(Msg::SetTab(Tab::Code));
    assert!(app.wait_until(|app| app.shown("diff-list")));
    app.keys("cmd+f");
    assert!(app.wait_until(|app| app.shown("diff-find-input")));
    desktop.apply(Msg::Find(FindMsg::Query("needle".into())));
    wait_count(&mut app, "1 de 1");
    let text = "let needle = 2;";
    let marked = marked_runs(&mut app, text);
    assert!(
        marked
            .iter()
            .any(|(text, bg)| text == "needle" && bg.is_some())
    );
    let before = drawn_ink(&mut app, text);
    assert_eq!(
        desktop.syntax_in_flight.borrow().get(&key),
        Some(&(job, generation))
    );
    let highlight = highlight_file(&file);
    assert!(matches!(
        highlight,
        crate::syntax::HighlightedFile::Highlighted(_)
    ));
    let version = desktop.syntax_version.get();
    desktop.complete_syntax(SyntaxCompletion {
        key,
        generation,
        job,
        highlighted: highlight,
    });
    assert_eq!(desktop.syntax_version.get(), version + 1);
    assert!(
        app.wait_until(|app| {
            let ink = drawn_ink(app, text);
            ink.len() == text.len() && ink[0] != before[0] && ink[13] != before[13]
        }),
        "pending colour did not reach the marked run: {:?}, before {before:?}, app error {:?}",
        drawn_ink(&mut app, text),
        app.error()
    );
    let after = drawn_ink(&mut app, text);
    assert_eq!(after[4..10], before[4..10]);
    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("diff-find")));
    let closed = drawn_ink(&mut app, text);
    assert_eq!(closed[0..4], after[0..4]);
    assert_eq!(closed[10..], after[10..]);
}

#[test]
fn background_refresh_replaces_the_pending_search_and_samples_the_reading_row() {
    let patch = find_patch();
    let (desktop, mut app) = open_shell(&harness_with(&patch));
    assert!(app.wait_until(|app| app.shown("diff-list")));
    desktop.apply(Msg::Find(FindMsg::Open));
    let refreshed = fixture_diff(&patch.replace("alpha beta alpha", "alpha alone"));
    desktop.runtime.batch(|| {
        desktop.apply(Msg::Find(FindMsg::Query("alpha".into())));
        let (request, first, key) = {
            let state = desktop.state.borrow();
            let open = state.open.as_ref().unwrap();
            let find = open.find.as_ref().unwrap();
            assert!(find.pending);
            (
                open.request,
                find.request,
                crate::model::reading_key(&state),
            )
        };
        desktop
            .reading_rows
            .set(Value::record([(key, Value::Num(4.))]));
        assert!(desktop.apply_background(Msg::DiffLoaded {
            request,
            result: Ok(refreshed)
        }));
        let state = desktop.state.borrow();
        let find = state.open.as_ref().unwrap().find.as_ref().unwrap();
        assert_ne!(find.request, first);
        assert_eq!(desktop.find_worker.retained_request(), find.request);
    });
    wait_count(&mut app, "2 de 2");
    let state = desktop.state.borrow();
    let find = state.open.as_ref().unwrap().find.as_ref().unwrap();
    assert_eq!(find.current_match().unwrap().1.number, 2);
}

#[test]
fn a_background_listing_that_removes_the_workspace_cancels_the_search() {
    let (desktop, mut app) = open_shell(&harness_with(&find_patch()));
    assert!(app.wait_until(|app| app.shown("diff-list")));
    desktop.apply(Msg::Find(FindMsg::Open));
    desktop.runtime.batch(|| {
        desktop.apply(Msg::Find(FindMsg::Query("alpha".into())));
        assert_ne!(desktop.find_worker.retained_request(), 0);
        let repo = desktop.state.borrow().repo.ready().unwrap().clone();
        assert!(desktop.apply_background(Msg::RepoLoaded(Ok((repo, Vec::new())))));
        assert_eq!(desktop.find_worker.retained_request(), 0);
        assert!(desktop.state.borrow().open.is_none());
    });
    assert!(app.wait_until(|app| !app.shown("diff-find")));
}

fn wait_count(app: &mut TestApp, expected: &str) {
    assert!(
        app.wait_until(
            |app| app.find("diff-find-count").is_some() && app.text("diff-find-count") == expected
        ),
        "count did not become {expected:?}: {:?}",
        app.find("diff-find-count")
            .map(|_| app.text("diff-find-count"))
    );
}

fn find_patch() -> String {
    "diff --git a/src/a.rs b/src/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/a.rs\n@@ -0,0 +1,2 @@\n+alpha beta alpha\n+second alpha\n".to_string()
}

#[test]
fn cmd_f_opens_the_find_bar_marks_rows_and_wraps() {
    let harness = harness_with(&find_patch());
    let (_desktop, mut app) = open_shell(&harness);
    assert!(app.wait_until(|app| app.find("diff-list").is_some()));
    app.keys("cmd+f");
    assert!(
        app.wait_until(|app| {
            app.shown("diff-find")
                && app.find("diff-find-input").is_some()
                && app.ui.input.focused() == app.find("diff-find-input")
        }),
        "find bar did not open focused: {}",
        app.tree()
    );
    assert!(
        app.bounds("diff-find").y
            >= app.bounds("diff-sticky").y + app.bounds("diff-sticky").height - 0.5,
        "the bar sits below the pinned header"
    );
    app.fill("diff-find-input", "alpha");
    wait_count(&mut app, "1 de 3");
    assert!(
        app.wait_until(|app| {
            let runs = marked_runs(app, "alpha beta alpha");
            runs.iter()
                .filter(|(text, bg)| text == "alpha" && bg.is_some())
                .count()
                == 2
        }),
        "the matches did not reach the mounted row: {}",
        app.tree()
    );
    let runs = marked_runs(&mut app, "alpha beta alpha");
    let marked: Vec<Option<Color>> = runs
        .iter()
        .filter(|(text, bg)| text == "alpha" && bg.is_some())
        .map(|(_, bg)| *bg)
        .collect();
    assert_ne!(
        marked[0], marked[1],
        "the current match is not stronger: {runs:?}"
    );

    app.keys("Enter");
    wait_count(&mut app, "2 de 3");
    app.keys("cmd+g");
    wait_count(&mut app, "3 de 3");
    app.keys("Enter");
    wait_count(&mut app, "1 de 3");
    app.keys("shift+Enter");
    wait_count(&mut app, "3 de 3");

    app.keys("cmd+f");
    let node = app.find("diff-find-input").expect("find input");
    let selection = app.ui.editor(node).map(|editor| editor.selection());
    assert_eq!(selection, Some((0, 5)), "cmd+f selects the field");
    assert_eq!(app.error(), None);
}

#[test]
fn moving_a_mark_keeps_the_inline_composer_and_its_edit() {
    for layout in [DiffLayout::Unified, DiffLayout::Split] {
        let (desktop, mut app) = open_shell(&harness_with(&find_patch()));
        desktop.apply(Msg::SetLayout(layout));
        desktop.apply(Msg::Find(FindMsg::Open));
        assert!(app.wait_until(|app| app.shown("diff-find-input")));
        app.fill("diff-find-input", "alpha");
        wait_count(&mut app, "1 de 3");
        assert!(app.wait_until(|_| view::find(&desktop.state.borrow()).unwrap().jump.is_none()));
        let gutter = app.find("line-gutter-new-3").unwrap();
        app.click("line-gutter-new-3");
        let inline = "#diff-list >> #comment-composer-input";
        assert!(app.wait_until(|app| {
            app.find(inline).is_some() && app.ui.input.focused() == app.find(inline)
        }));
        app.frames(20);
        let input = app.find(inline).unwrap();
        assert_eq!(app.ui.input.focused(), Some(input));
        app.ui.dispatch(InputEvent::Text("nota en curso".into()));
        app.keys("Left");
        let caret = app.ui.editor(input).unwrap().selection();
        assert_eq!(caret, (12, 12));

        let assert_editor = |app: &mut TestApp, step| {
            assert_eq!(app.find(inline), Some(input), "{layout:?}: {step}");
            assert_eq!(
                app.find("line-gutter-new-3"),
                Some(gutter),
                "{layout:?}: {step}"
            );
            assert_eq!(app.ui.input.focused(), Some(input), "{layout:?}");
            assert_eq!(
                app.ui.editor(input).unwrap().selection(),
                caret,
                "{layout:?}"
            );
            assert_eq!(
                first_value(&app.ui, input).as_deref(),
                Some("nota en curso")
            );
        };
        assert_editor(&mut app, "before moving");
        desktop.apply(Msg::Find(FindMsg::Next));
        wait_count(&mut app, "2 de 3");
        assert!(app.wait_until(|_| view::find(&desktop.state.borrow()).unwrap().jump.is_none()));
        assert_editor(&mut app, "after next");

        desktop.apply(Msg::Find(FindMsg::Query("alpha beta".into())));
        assert!(
            desktop
                .state
                .borrow()
                .open
                .as_ref()
                .unwrap()
                .find
                .as_ref()
                .unwrap()
                .pending
        );
        wait_count(&mut app, "1 de 1");
        assert!(app.wait_until(|_| view::find(&desktop.state.borrow()).unwrap().jump.is_none()));
        assert_editor(&mut app, "after background results");
    }
}

#[test]
fn escape_closes_the_bar_drops_marks_and_returns_focus_to_the_diff() {
    let harness = harness_with(&find_patch());
    let (_desktop, mut app) = open_shell(&harness);
    let line = r#"#diff-list >> "alpha beta alpha""#;
    assert!(app.wait_until(|app| app.shown(line)));
    app.click(line);
    app.frames(2);
    let before = app.bounds(line);
    app.keys("cmd+f");
    assert!(app.wait_until(|app| app.ui.input.focused() == app.find("diff-find-input")));
    app.fill("diff-find-input", "alpha");
    wait_count(&mut app, "1 de 3");
    assert!(app.wait_until(|app| {
        marked_runs(app, "alpha beta alpha")
            .iter()
            .any(|(_, bg)| bg.is_some())
    }));
    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("diff-find")));
    assert!(
        app.wait_until(|app| app.ui.input.focused() == app.find("diff-surface")),
        "focus did not return to the diff: {:?}",
        app.ui.input.focused()
    );
    assert_eq!(
        app.bounds(line),
        before,
        "closing moved the reading position"
    );
    assert!(app.wait_until(|app| {
        let runs = marked_runs(app, "alpha beta alpha");
        !runs.is_empty() && runs.iter().all(|(_, bg)| bg.is_none())
    }));
    assert_eq!(app.error(), None);
}

#[test]
fn typing_j_or_v_in_the_find_field_does_not_move_the_diff() {
    let mut patch = String::new();
    for file in 0..12 {
        let path = format!("f{file:02}.rs");
        patch.push_str(&format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,20 @@\n"
        ));
        for line in 1..=20 {
            patch.push_str(&format!("+f{file:02}-line{line}\n"));
        }
    }
    let harness = harness_with(&patch);
    let (desktop, mut app) = open_shell(&harness);
    assert!(app.wait_until(|app| app.shown("diff-list")));
    app.scroll("diff-list", 160.);
    app.frames(3);
    let marker = r#"#diff-list >> "f03-line5""#;
    assert!(app.wait_until(|app| app.shown(marker)));
    let before = app.bounds(marker);
    app.keys("cmd+f");
    assert!(app.wait_until(|app| app.ui.input.focused() == app.find("diff-find-input")));
    app.keys("j");
    app.ui.dispatch(InputEvent::Text("j".into()));
    app.keys("v");
    app.ui.dispatch(InputEvent::Text("v".into()));
    app.frames(3);
    assert_eq!(app.bounds(marker), before, "typing moved the diff");
    let state = desktop.state.borrow();
    let open = state.open.as_ref().expect("open workspace");
    assert!(open.scroll_to.is_none(), "typing triggered a diff scroll");
    assert!(open.collapsed.is_empty(), "typing folded a file");
    assert!(
        state.workspaces[0].review.seen.is_empty(),
        "typing marked a file seen"
    );
    assert_eq!(
        open.find.as_ref().map(|find| find.query.as_str()),
        Some("jv")
    );
    assert_eq!(app.error(), None);
}

#[test]
fn the_palette_action_opens_the_find_bar() {
    let harness = harness_with(&find_patch());
    let (_desktop, mut app) = open_shell(&harness);
    let viewport = app.ui.runtime.signal((1100., 720.));
    app.host.window_size(viewport);
    app.frames(1);
    assert!(app.wait_until(|app| app.find("diff-list").is_some()));
    app.keys("cmd+k");
    assert!(app.wait_until(|app| {
        app.shown("command-palette")
            && app.find("palette-input").is_some()
            && app.ui.input.focused() == app.find("palette-input")
    }));
    app.fill("palette-input", ">Buscar en los cambios");
    assert!(
        app.wait_until(|app| app.shown("palette-item-0")),
        "palette item did not show: {}",
        app.tree()
    );
    assert_eq!(app.text("palette-key-0"), "⌘F");
    app.keys("Enter");
    assert!(
        app.wait_until(|app| {
            app.shown("diff-find")
                && !app.shown("command-palette")
                && app.ui.input.focused() == app.find("diff-find-input")
        }),
        "palette action did not open find: {}",
        app.tree()
    );
    assert_eq!(app.error(), None);
}

fn marked_box(app: &mut TestApp, id: &str, start: usize) -> Option<Rect> {
    let mut nodes = vec![app.find(id)?];
    let scene = app.ui.scene.borrow();
    while let Some(node) = nodes.pop() {
        if matches!(scene.kind(node), NodeKind::RichText { .. }) {
            return scene.text_range_area(node, start..start + "needle".len());
        }
        nodes.extend_from_slice(scene.children(node));
    }
    None
}

fn assert_landed(app: &mut TestApp, desktop: &Desktop, id: &str, start: usize) -> Rect {
    assert!(
        app.wait_until(|app| {
            view::find(&desktop.state.borrow()).unwrap().jump.is_none()
                && marked_box(app, id, start).is_some()
        }),
        "pending jump to {id}: {:?}; state {:?}; node {:?}; {}",
        app.error(),
        view::find(&desktop.state.borrow()).unwrap().jump,
        app.find(id),
        app.tree()
    );
    let rect = marked_box(app, id, start).expect("mark box");
    let bar = app.bounds("diff-find");
    let sticky = app.bounds("diff-sticky");
    let viewport = app.bounds("diff-list");
    assert!(
        rect.y + 0.5 >= (bar.y + bar.height).max(sticky.y + sticky.height),
        "{id}: {rect:?} under {bar:?} / {sticky:?}"
    );
    assert!(
        rect.y + rect.height <= viewport.y + viewport.height + 0.5,
        "{id}: {rect:?} below {viewport:?}"
    );
    rect
}

#[test]
fn split_jumps_keep_the_wrapped_match_clear_in_both_directions() {
    let mut patch =
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,100 +1,100 @@\n".to_string();
    let prefix = "offset ".repeat(12);
    for number in 1..=100 {
        match number {
            15 => patch.push_str("-needle first with some code\n+first change\n"),
            75 => patch.push_str(&format!("-{prefix}needle far away\n+second change\n")),
            _ => patch.push_str(&format!(" line {number}\n")),
        }
    }
    let (desktop, mut app) = open_shell(&harness_with(&patch));
    desktop.apply(Msg::SetLayout(DiffLayout::Split));
    app.keys("cmd+f");
    assert!(app.wait_until(|app| app.shown("diff-find-input")));
    app.fill("diff-find-input", "needle");
    wait_count(&mut app, "1 de 2");
    assert_landed(&mut app, &desktop, "find-code-left-17", 0);
    app.keys("Enter");
    wait_count(&mut app, "2 de 2");
    let rect = assert_landed(&mut app, &desktop, "find-code-left-77", prefix.len());
    assert!(
        rect.y > app.bounds("find-code-left-77").y + rect.height * 0.5,
        "fixture did not wrap"
    );
    app.keys("shift+Enter");
    wait_count(&mut app, "1 de 2");
    assert_landed(&mut app, &desktop, "find-code-left-17", 0);
}

#[test]
fn marks_skip_the_hanging_indent_of_a_wrapped_line() {
    let filler = "filler ".repeat(12);
    let line = format!("        needle {filler}needle end");
    let other = format!("        other {filler}tail end");
    let patch = format!(
        "diff --git a/a.txt b/a.txt\nnew file mode 100644\n--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1,4 @@\n+first\n+{line}\n+{other}\n+last\n"
    );
    let Ok(gpu) = zgx_gpu::GpuRenderer::new(1100, 720) else {
        eprintln!("skipped: no GPU adapter");
        return;
    };
    let (desktop, mut app) = open_shell(&harness_with(&patch));
    gpu.install_text(&mut app.ui.scene.borrow_mut());
    app.frames(3);
    for (layout, id) in [
        (DiffLayout::Unified, "find-code-unified-4"),
        (DiffLayout::Split, "find-code-right-4"),
    ] {
        desktop.apply(Msg::SetLayout(layout));
        app.keys("cmd+f");
        assert!(app.wait_until(|app| app.shown("diff-find-input")));
        app.fill("diff-find-input", "needle");
        wait_count(&mut app, "1 de 2");
        let first = assert_landed(&mut app, &desktop, id, 0);
        app.keys("Enter");
        wait_count(&mut app, "2 de 2");
        let start = "needle ".len() + filler.len();
        let second = assert_landed(&mut app, &desktop, id, start);
        assert!(second.y > first.y, "fixture did not wrap");
        let marked = |app: &mut TestApp| -> Vec<String> {
            marked_runs(app, line.trim_start())
                .into_iter()
                .filter_map(|(text, background)| background.map(|_| text))
                .collect()
        };
        assert_eq!(marked(&mut app), ["needle", "needle"]);

        // Part of this match is the indentation, which is no longer text.
        app.fill("diff-find-input", "  needle f");
        wait_count(&mut app, "1 de 1");
        assert_landed(&mut app, &desktop, id, 0);
        assert_eq!(marked(&mut app), ["needle f"]);

        // Only indentation: it lands on its line, washed beside the code.
        // The other match is not text either, so a line stands in for the
        // underline: its wash can be the colour of the surface.
        app.fill("diff-find-input", "     ");
        wait_count(&mut app, "1 de 2");
        assert!(app.wait_until(|app| {
            let find = view::find(&desktop.state.borrow()).unwrap();
            find.jump.is_none() && app.shown(id)
        }));
        assert!(marked(&mut app).is_empty());
        // The wash lies beside the code, under the row that holds both.
        let wash = |app: &mut TestApp, line: &str| {
            app.ui.prepare_frame();
            app.ui.scene.borrow_mut().flush();
            let mut nodes = vec![app.find("diff-list")?];
            let scene = app.ui.scene.borrow();
            let mut code = None;
            while let Some(node) = nodes.pop() {
                let found = match scene.kind(node) {
                    NodeKind::RichText { text } => text.text() == line,
                    NodeKind::Text { text, .. } => text.as_str() == line,
                    _ => false,
                };
                if found {
                    code = Some(node);
                    break;
                }
                nodes.extend_from_slice(scene.children(node));
            }
            let mut node = code?;
            for _ in 0..3 {
                node = scene.parent(node)?;
                let line = scene.children(node).iter().find_map(|&child| {
                    let width = scene.bounds(child).width;
                    match scene.kind(child) {
                        NodeKind::Quad(quad) | NodeKind::Panel { quad, .. }
                            if width > 0. && width < 60. =>
                        {
                            Some((quad.border_sides().bottom, quad.border_color))
                        }
                        _ => None,
                    }
                });
                if line.is_some() {
                    return line;
                }
            }
            None
        };
        let accent = match Themes::of(&app.ui.runtime).get(zgx::theme::token("accent")) {
            TokenValue::Color(accent) => accent,
            other => panic!("accent: {other:?}"),
        };
        let current = wash(&mut app, line.trim_start());
        assert_eq!(
            current.map(|(width, _)| width),
            Some(0.),
            "no wash over the indentation: {}",
            app.tree()
        );
        let waiting = wash(&mut app, other.trim_start());
        assert_eq!(
            waiting,
            Some((1., accent)),
            "the match that is not current has no accent line: {}",
            app.tree()
        );
        app.keys("Escape");
        assert!(app.wait_until(|app| !app.shown("diff-find")));
    }
    assert_eq!(app.error(), None);
}

#[test]
fn a_selection_that_starts_in_the_current_match_copies_its_indent() {
    let long = "code ".repeat(40);
    let patch = format!(
        "diff --git a/a.txt b/a.txt\nnew file mode 100644\n--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1,2 @@\n+    needle {long}\n+    other {long}\n"
    );
    let (desktop, mut app) = open_shell(&harness_with(&patch));
    app.keys("cmd+f");
    assert!(app.wait_until(|app| app.shown("diff-find-input")));
    app.fill("diff-find-input", "needle");
    wait_count(&mut app, "1 de 1");
    let start = assert_landed(&mut app, &desktop, "find-code-unified-3", 0);
    let end = app.bounds("code-line-4");
    let (x, y) = (start.x, start.y + start.height / 2.);
    let (ex, ey) = (end.x + end.width - 2., end.y + end.height - 4.);
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    app.ui.dispatch(InputEvent::PointerMove { x: ex, y: ey });
    app.ui.dispatch(InputEvent::PointerUp {
        x: ex,
        y: ey,
        button,
    });
    let mut copied = String::new();
    assert!(app.ui.copy_selection_from(|content| {
        copied = content.text.clone();
        true
    }));
    assert_eq!(copied, format!("    needle {long}\n    other {long}"));
}

#[test]
fn jumping_to_an_already_visible_match_does_not_scroll() {
    let mut patch = "diff --git a/a.txt b/a.txt\nnew file mode 100644\n--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1,80 @@\n".to_owned();
    for i in 1..=80 {
        let prefix = if i == 17 || i == 20 { "needle" } else { "line" };
        patch += &format!("+{prefix} {i}\n");
    }
    let (desktop, mut app) = open_shell(&harness_with(&patch));
    app.scroll("diff-list", 180.);
    app.keys("cmd+f");
    assert!(app.wait_until(|app| app.shown("diff-find-input")));
    app.fill("diff-find-input", "needle");
    wait_count(&mut app, "1 de 2");
    assert_landed(&mut app, &desktop, "find-code-unified-19", 0);
    let marker = r#"#diff-list >> "needle 20""#;
    let before = app.bounds(marker);
    let top = app.bounds("diff-find");
    let list = app.bounds("diff-list");
    assert!(before.y >= top.y + top.height && before.y + before.height <= list.y + list.height);
    app.keys("Enter");
    wait_count(&mut app, "2 de 2");
    assert_landed(&mut app, &desktop, "find-code-unified-22", 0);
    assert_eq!(app.bounds(marker), before);
}

#[test]
fn a_pending_jump_lands_on_the_same_source_match_after_switching_layout() {
    let mut patch =
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,100 +1,100 @@\n".to_owned();
    for i in 1..=100 {
        match i {
            15 => patch += "-needle first\n+new first\n",
            80 => patch += "-old second\n+needle second\n",
            _ => patch += &format!(" line {i}\n"),
        }
    }
    let (desktop, mut app) = open_shell(&harness_with(&patch));
    desktop.apply(Msg::Find(FindMsg::Open));
    assert!(app.wait_until(|app| app.shown("diff-find-input")));
    app.fill("diff-find-input", "needle");
    wait_count(&mut app, "1 de 2");
    assert_landed(&mut app, &desktop, "find-code-unified-17", 0);
    desktop.runtime.batch(|| {
        desktop.apply(Msg::Find(FindMsg::Next));
        let (jump, unified, request) = {
            let state = desktop.state.borrow();
            let jump = view::find(&state).unwrap().jump.unwrap();
            let row = view::find_jump_row(&state, jump).unwrap();
            let find = state.open.as_ref().unwrap().find.as_ref().unwrap();
            (jump, row, find.request)
        };
        desktop.apply(Msg::SetLayout(DiffLayout::Split));
        let state = desktop.state.borrow();
        let find = state.open.as_ref().unwrap().find.as_ref().unwrap();
        assert_eq!(find.request, request);
        assert_eq!(find.current_match().unwrap().1.number, 80);
        assert_eq!(view::find(&state).unwrap().jump, Some(jump));
        assert_ne!(view::find_jump_row(&state, jump).unwrap(), unified);
    });
    wait_count(&mut app, "2 de 2");
    assert_landed(&mut app, &desktop, "find-code-right-82", 0);
}

#[test]
fn unwrapped_jump_reveals_the_columns_of_the_match() {
    let prefix = "offset ".repeat(120);
    let patch = format!(
        "diff --git a/a.rs b/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/a.rs\n@@ -0,0 +1,2 @@\n+needle start\n+{prefix}needle end\n"
    );
    let (desktop, mut app) = open_shell(&harness_with(&patch));
    desktop.apply(Msg::SetWrapCode(false));
    app.keys("cmd+f");
    assert!(app.wait_until(|app| app.shown("diff-find-input")));
    app.fill("diff-find-input", "needle");
    wait_count(&mut app, "1 de 2");
    app.keys("Enter");
    wait_count(&mut app, "2 de 2");
    let rect = assert_landed(&mut app, &desktop, "find-code-unified-4", prefix.len());
    let viewport = app.bounds("find-across-unified-4");
    assert!(
        rect.x >= viewport.x && rect.x + rect.width <= viewport.x + viewport.width + 0.5,
        "{rect:?} outside {viewport:?}"
    );
    app.keys("shift+Enter");
    wait_count(&mut app, "1 de 2");
    let rect = assert_landed(&mut app, &desktop, "find-code-unified-3", 0);
    let viewport = app.bounds("find-across-unified-3");
    assert!(
        rect.x >= viewport.x && rect.x + rect.width <= viewport.x + viewport.width + 0.5,
        "{rect:?} outside {viewport:?}"
    );
}

#[test]
fn unwrapped_jump_keeps_the_match_clear_of_the_note_of_a_moved_line() {
    let prefix = "offset ".repeat(9);
    let suffix = " trailing".repeat(30);
    let end = prefix.len() + "needle".len() + suffix.len() + 1;
    let moved = [
        format!("{prefix}needle{suffix} needle"),
        "let second_moved_line = 2;".to_owned(),
        "let third_moved_line = 3;".to_owned(),
    ];
    let block = |sign: char| {
        moved
            .iter()
            .map(|line| format!("{sign}{line}\n"))
            .collect::<String>()
    };
    let patch = format!(
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,4 +1,1 @@\n ctx\n{}\
         diff --git a/b.rs b/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/b.rs\n@@ -0,0 +1,3 @@\n{}",
        block('-'),
        block('+')
    );
    let (desktop, mut app) = open_shell(&harness_with(&patch));
    desktop.apply(Msg::SetWrapCode(false));
    let note = r#"#diff-list >> role:button "Movido a b.rs:L1""#;
    assert!(app.wait_until(|app| app.shown(note)), "{}", app.tree());
    app.keys("cmd+f");
    assert!(app.wait_until(|app| app.shown("diff-find-input")));
    app.fill("diff-find-input", "needle");
    wait_count(&mut app, "1 de 4");
    for (count, start) in [("1 de 4", prefix.len()), ("2 de 4", end)] {
        wait_count(&mut app, count);
        let rect = assert_landed(&mut app, &desktop, "find-code-unified-4", start);
        let note = app.bounds(note);
        assert!(
            rect.x + rect.width <= note.x,
            "{rect:?} under the note {note:?}"
        );
        app.keys("Enter");
    }
}

#[test]
fn unwrapped_jump_shows_the_leading_edge_of_a_match_wider_than_the_viewport() {
    let prefix = "offset ".repeat(120);
    let needle = "n".repeat(200);
    let patch = format!(
        "diff --git a/a.rs b/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/a.rs\n@@ -0,0 +1,2 @@\n+{needle}\n+{prefix}{needle}\n"
    );
    let (desktop, mut app) = open_shell(&harness_with(&patch));
    desktop.apply(Msg::SetWrapCode(false));
    app.keys("cmd+f");
    assert!(app.wait_until(|app| app.shown("diff-find-input")));
    app.fill("diff-find-input", &needle);
    wait_count(&mut app, "1 de 2");
    assert_landed(&mut app, &desktop, "find-code-unified-3", 0);
    let viewport = app.bounds("find-across-unified-3");
    let node = rich_line_under(&mut app, "find-code-unified-3", &needle).unwrap();
    let area = app
        .ui
        .scene
        .borrow()
        .text_range_area(node, 0..needle.len())
        .unwrap();
    assert!(area.width > viewport.width, "{area:?} fits in {viewport:?}");

    app.keys("Enter");
    wait_count(&mut app, "2 de 2");
    let edge = assert_landed(&mut app, &desktop, "find-code-unified-4", prefix.len());
    let viewport = app.bounds("find-across-unified-4");
    assert!(
        edge.x + 0.5 >= viewport.x && edge.x + edge.width <= viewport.x + viewport.width,
        "leading edge {edge:?} is outside {viewport:?}"
    );
}

#[test]
fn find_buttons_stay_inside_the_diff_at_minimum_width_with_comments_open() {
    let (_desktop, mut app) = open_at(&harness_with(&find_patch()), (760., 500.));
    app.click("comments-toggle");
    assert!(app.wait_until(|app| app.shown("comments-panel")));
    app.keys("cmd+f");
    assert!(app.wait_until(|app| app.shown("diff-find-input")));
    app.fill("diff-find-input", "alpha");
    wait_count(&mut app, "1 de 3");
    app.frames(20);
    let viewport = app.bounds("diff-list");
    let bar = app.bounds("diff-find");
    assert!(bar.x >= viewport.x && bar.x + bar.width <= viewport.x + viewport.width);
    for id in [
        "diff-find-input",
        "diff-find-prev",
        "diff-find-next",
        "diff-find-close",
    ] {
        let rect = app.bounds(id);
        assert!(
            rect.width > 0. && rect.x >= bar.x && rect.x + rect.width <= bar.x + bar.width,
            "{id}: {rect:?} outside {bar:?}"
        );
    }
    app.click("diff-find-next");
    wait_count(&mut app, "2 de 3");
    app.click("diff-find-prev");
    wait_count(&mut app, "1 de 3");
    app.click("diff-find-close");
    assert!(app.wait_until(|app| !app.shown("diff-find")));
}

#[test]
fn current_marks_keep_full_strength_on_faded_code() {
    let space_patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-let needle = 1;\n+let needle=1;\n";
    let moved_patch = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,4 +1 @@\n ctx\n-fn needle() {}\n-fn moved_two() {}\n-fn moved_three() {}\ndiff --git a/src/b.rs b/src/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/b.rs\n@@ -0,0 +1,3 @@\n+fn needle() {}\n+fn moved_two() {}\n+fn moved_three() {}\n";
    for (patch, id, first) in [
        (space_patch, "find-code-unified-3", "let needle = 1;"),
        (moved_patch, "find-code-unified-4", "fn needle() {}"),
    ] {
        let (desktop, mut app) = open_shell(&harness_with(patch));
        assert!(app.wait_until(|app| drawn_ink(app, first).windows(2).any(|p| p[0] != p[1])));
        let before = drawn_ink(&mut app, first);
        let themes = Themes::of(&app.ui.runtime);
        let token = |name| match themes.get(zgx::theme::token(name)) {
            TokenValue::Color(color) => color,
            other => panic!("{name}: {other:?}"),
        };
        let accent = token("accent");
        let accent_ink = token("accent.text");
        desktop.apply(Msg::Find(FindMsg::Open));
        assert!(app.wait_until(|app| app.shown("diff-find-input")));
        app.fill("diff-find-input", "needle");
        wait_count(&mut app, "1 de 2");
        assert_landed(&mut app, &desktop, id, first.find("needle").unwrap());
        let node = rich_line_under(&mut app, id, first).expect("current code");
        let scene = app.ui.scene.borrow();
        assert!(
            std::iter::once(node)
                .chain(scene.ancestors(node))
                .all(|ancestor| scene.effects(ancestor).opacity == 1.)
        );
        let NodeKind::RichText { text } = scene.kind(node) else {
            panic!("not rich")
        };
        let current = text
            .runs()
            .iter()
            .find(|run| &text.text()[run.range.clone()] == "needle")
            .unwrap();
        assert_eq!(current.background, Some(accent));
        assert_eq!(current.color, accent_ink);
        assert!(
            text.runs()[0].color.3 < before[0].3,
            "surrounding code stopped fading"
        );
        drop(scene);
        if patch == moved_patch {
            continue;
        }
        app.keys("Enter");
        wait_count(&mut app, "2 de 2");
        let node = rich_line_under(&mut app, "diff-list", first).expect("soft mark");
        let scene = app.ui.scene.borrow();
        let NodeKind::RichText { text } = scene.kind(node) else {
            unreachable!()
        };
        let decoration = text
            .runs()
            .iter()
            .find(|run| &text.text()[run.range.clone()] == "needle")
            .and_then(|run| run.underline);
        assert_eq!(
            decoration,
            Some(zgx::rich_text::Decoration::new(1.).color(accent))
        );
    }
}

#[test]
fn a_one_sided_split_match_does_not_change_the_other_cells_faded_code() {
    let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-let needle = 1;\n+let needle=1;\n";
    let (desktop, mut app) = open_shell(&harness_with(patch));
    desktop.apply(Msg::SetLayout(DiffLayout::Split));
    let right = "let needle=1;";
    assert!(app.wait_until(|app| {
        rich_line_under(app, "split-right-3", right).is_some()
            && drawn_ink(app, right).windows(2).any(|p| p[0] != p[1])
    }));
    let opacity = |app: &mut TestApp| {
        let node = rich_line_under(app, "split-right-3", right).expect("right code");
        let scene = app.ui.scene.borrow();
        std::iter::once(node)
            .chain(scene.ancestors(node))
            .map(|node| scene.effects(node).opacity)
            .product::<f32>()
    };
    let before = (drawn_ink(&mut app, right), opacity(&mut app));
    assert!(before.1 < 1., "fixture does not fade the right cell");

    app.keys("cmd+f");
    assert!(app.wait_until(|app| app.shown("diff-find-input")));
    app.fill("diff-find-input", "needle =");
    wait_count(&mut app, "1 de 1");
    assert_landed(&mut app, &desktop, "find-code-left-3", 4);
    assert_eq!((drawn_ink(&mut app, right), opacity(&mut app)), before);
}

#[test]
fn a_right_column_jump_accounts_for_the_comments_panel() {
    let prefix = "offset ".repeat(18);
    let suffix = " trailing".repeat(60);
    let mut patch =
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,80 +1,80 @@\n".to_owned();
    for i in 1..=80 {
        match i {
            10 => patch += "-needle start\n+first change\n",
            65 => patch += &format!("-old line\n+{prefix}needle end{suffix}\n"),
            _ => patch += &format!(" line {i}\n"),
        }
    }
    for width in [760., 1900.] {
        let (desktop, mut app) = open_at(&harness_with(&patch), (width, 500.));
        desktop.apply(Msg::SetLayout(DiffLayout::Split));
        desktop.apply(Msg::SetWrapCode(false));
        app.click("comments-toggle");
        assert!(app.wait_until(|app| app.shown("comments-panel")));
        app.frames(20);
        app.keys("cmd+f");
        assert!(app.wait_until(|app| app.shown("diff-find-input")));
        app.fill("diff-find-input", "needle");
        wait_count(&mut app, "1 de 2");
        app.keys("Enter");
        wait_count(&mut app, "2 de 2");
        let rect = assert_landed(&mut app, &desktop, "find-code-right-67", prefix.len());
        let viewport = app.bounds("find-across-right-67");
        let panel = app.bounds("comments-panel-slot");
        if width == 760. {
            assert!(
                panel.x <= viewport.x,
                "fixture should leave no room in the right column"
            );
            assert!(
                rect.x >= panel.x,
                "only the match's line can be shown at this width"
            );
        } else {
            assert!(
                viewport.x + rect.width < panel.x,
                "{viewport:?} and {panel:?} should leave room for {rect:?}"
            );
            assert!(
                rect.x + rect.width <= panel.x + 0.5,
                "{rect:?} covered by {panel:?}"
            );
        }
    }
}

#[test]
fn only_cells_whose_marks_change_rebuild_their_code() {
    let left = "let alpha = alpha;";
    let right = "let alpha = 1;";
    let patch = format!(
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-{left}\n+{right}\n let unmarked = 0;\n"
    );
    let builds = Rc::new(RefCell::new(BTreeMap::<String, usize>::new()));
    let recorded = builds.clone();
    let size = (1100., 720.);
    let (desktop, mut app) =
        super::mount_shell_with_host(harness_with(&patch).ports(), Some(size), |runtime| {
            let rows = include_str!("../../../ui/code/rows.luau");
            let anchor = "\tlocal paint = env.syntax";
            assert_eq!(rows.matches(anchor).count(), 1);
            let rows = rows.replace(
                anchor,
                "\tui.call_sync(\"test.cell_build\", text)\n\tlocal paint = env.syntax",
            );
            let files = MemoryFiles::new_at(
                crate::UI.root,
                crate::UI.files.iter().map(|file| {
                    let bytes = if file.path == "code/rows.luau" {
                        rows.as_bytes()
                    } else {
                        file.bytes
                    };
                    (file.path.to_owned(), bytes.to_vec())
                }),
            );
            let host = ScriptHost::from_files(
                runtime,
                ScriptFiles::Memory(Arc::new(files)),
                "app.luau",
                Code::VerifiedBytecode,
            );
            host.function("test.cell_build", move |arg| {
                let Value::Str(text) = arg else {
                    panic!("expected cell text");
                };
                *recorded.borrow_mut().entry(text.to_string()).or_default() += 1;
                Value::Nil
            });
            host
        });
    open_workspace(&mut app, size);
    desktop.apply(Msg::SetLayout(DiffLayout::Split));
    assert!(
        app.wait_until(|app| app.shown("split-left-3") && app.shown("split-right-3")),
        "split code did not mount: {:?}\n{}",
        app.error(),
        app.tree()
    );
    assert!(app.wait_until(|_| desktop.syntax_in_flight.borrow().is_empty()));
    let lookups = Rc::new(Cell::new(0));
    let recorded = lookups.clone();
    let host = desktop.clone();
    app.host.replace_function("diff.find", move |arg| {
        recorded.set(recorded.get() + 1);
        host.find_marks(arg)
    });
    builds.borrow_mut().clear();
    desktop.apply(Msg::SetWrapCode(false));
    assert!(app.wait_until(|_| builds.borrow().contains_key("let unmarked = 0;")));
    assert_eq!(
        lookups.get(),
        0,
        "closed find looked up marks while rebuilding cells"
    );
    desktop.apply(Msg::Find(FindMsg::Open));
    assert!(app.wait_until(|app| app.shown("diff-find-input")));
    app.fill("diff-find-input", "alpha");
    wait_count(&mut app, "1 de 3");
    assert!(app.wait_until(|_| view::find(&desktop.state.borrow()).unwrap().jump.is_none()));
    assert!(lookups.get() > 0);
    for (count, expected) in [
        ("2 de 3", BTreeMap::from([(left.to_owned(), 1)])),
        (
            "3 de 3",
            BTreeMap::from([(left.to_owned(), 1), (right.to_owned(), 1)]),
        ),
    ] {
        builds.borrow_mut().clear();
        app.keys("Enter");
        wait_count(&mut app, count);
        assert!(app.wait_until(|_| view::find(&desktop.state.borrow()).unwrap().jump.is_none()));
        assert_eq!(*builds.borrow(), expected, "on {count}");
    }
}

fn contrast(foreground: Color, background: Color) -> f64 {
    fn luminance(Color(r, g, b, _): Color) -> f64 {
        [r, g, b]
            .into_iter()
            .zip([0.2126, 0.7152, 0.0722])
            .map(|(channel, weight)| {
                let srgb = f64::from(channel) / 255.;
                weight
                    * if srgb <= 0.04045 {
                        srgb / 12.92
                    } else {
                        ((srgb + 0.055) / 1.055).powf(2.4)
                    }
            })
            .sum()
    }
    let ink = luminance(over(background, foreground));
    let paper = luminance(background);
    (ink.max(paper) + 0.05) / (ink.min(paper) + 0.05)
}

#[test]
fn the_find_wash_preserves_syntax_contrast_in_all_shipped_themes() {
    fn check(name: &str, color: impl Fn(&str) -> Color) {
        let surface = color("reviu.surface");
        let wash = color("reviu.match");
        let papers = [
            surface,
            over(surface, color("reviu.add.bg")),
            over(surface, color("reviu.del.bg")),
        ];
        let strongest = |Color(r, g, b, _)| {
            (0..=255)
                .rev()
                .find(|&alpha| {
                    papers.iter().all(|&paper| {
                        catalog()
                            .iter()
                            .filter(|token| token.name.starts_with("reviu.syntax."))
                            .all(|token| {
                                let ink = color(token.name);
                                contrast(ink, over(paper, Color(r, g, b, alpha)))
                                    >= contrast(ink, paper).min(3.)
                            })
                    })
                })
                .unwrap()
        };
        assert_eq!(
            wash.3,
            strongest(wash),
            "{name}: a stronger wash preserves contrast"
        );
        for (line, paper) in [
            ("context", surface),
            ("added", over(surface, color("reviu.add.bg"))),
            ("removed", over(surface, color("reviu.del.bg"))),
        ] {
            let highlighted = over(paper, wash);
            for token in catalog()
                .iter()
                .filter(|token| token.name.starts_with("reviu.syntax."))
            {
                let ink = color(token.name);
                let minimum = contrast(ink, paper).min(3.);
                let actual = contrast(ink, highlighted);
                assert!(
                    actual >= minimum,
                    "{name} / {line} / {}: {actual:.2}:1 < {minimum:.2}:1",
                    token.name
                );
            }
        }
    }
    let (_desktop, app) = super::mount_real_shell_with_desktop(&super::harness());
    let themes = Themes::of(&app.ui.runtime);
    themes.follow_system(None);
    for name in ["reviu-dark", "reviu-light"] {
        themes.set(name).unwrap();
        check(name, |token| match themes.get(zgx::theme::token(token)) {
            TokenValue::Color(color) => color,
            other => panic!("{name} / {token}: {other:?}"),
        });
    }
    for theme in included_themes() {
        check(theme.name, |token| {
            parse_color(&theme.tokens[token]).unwrap()
        });
    }
}

#[test]
fn find_does_not_open_without_diff_rows() {
    let mut harness = harness_with("");
    Arc::get_mut(&mut harness.settings).unwrap().load = Ok(Settings {
        hide_empty: false,
        ..Settings::default()
    });
    let (desktop, mut app) = super::mount_shell_at(&harness, Some((1100., 720.)));
    assert!(app.wait_until(|_| !desktop.state.borrow().workspaces.is_empty()));
    desktop.apply(Msg::OpenWorkspace("a".into()));
    assert!(
        app.wait_until(|app| app.shown("code-empty")),
        "{}",
        app.tree()
    );
    app.keys("cmd+f");
    app.frames(2);
    assert!(!app.shown("diff-find"));
}

#[test]
#[ignore = "manual release timings for find in a large diff"]
fn find_release_timings() {
    let mut patch = String::new();
    let body = "+let hit = input.unwrap_or_default();\n".repeat(1_999);
    for i in 0..70 {
        let path = format!("file-{i:02}.rs");
        patch += &format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,2000 @@\n"
        );
        patch += &body;
        patch += if i == 0 || i == 69 {
            "+needle\n"
        } else {
            "+line\n"
        };
    }
    let (desktop, mut app) = open_shell(&harness_with(&patch));
    app.keys("cmd+f");
    assert!(app.wait_until(|app| app.shown("diff-find-input")));
    for (query, expected) in [("hit", 10_000), ("zzz", 0)] {
        let effects = update(
            &mut desktop.state.borrow_mut(),
            Msg::Find(FindMsg::Query(query.into())),
        );
        let source = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::FindMatches { source, .. } => Some(source),
                _ => None,
            })
            .expect("find source");
        let mut elapsed = Vec::new();
        for _ in 0..7 {
            let start = Instant::now();
            let result = search(source, query);
            elapsed.push(start.elapsed());
            assert_eq!(result.matches.len(), expected);
        }
        elapsed.sort_unstable();
        eprintln!(
            "search {query:?}: {:?} median ({expected} matches)",
            elapsed[3]
        );
    }
    app.click("diff-find-input");
    let start = Instant::now();
    app.ui.dispatch(InputEvent::Text("needle".into()));
    eprintln!("text input on UI thread: {:?}", start.elapsed());
    wait_count(&mut app, "1 de 2");
    let start = Instant::now();
    app.ui.dispatch(InputEvent::KeyDown {
        key: Key::Enter,
        modifiers: Modifiers::default(),
        repeat: false,
    });
    eprintln!("Enter to a late file on UI thread: {:?}", start.elapsed());
    wait_count(&mut app, "2 de 2");
    assert!(app.wait_until(|_| {
        let state = desktop.state.borrow();
        let open = state.open.as_ref().unwrap();
        let hit = open.find.as_ref().unwrap().current_match().unwrap().1;
        hit.path.as_str() == "file-69.rs" && view::find(&state).unwrap().jump.is_none()
    }));
}
