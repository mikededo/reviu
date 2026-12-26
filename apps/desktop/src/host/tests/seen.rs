use std::rc::Rc;
use std::sync::Arc;

use reviu_core::app::state::{Comparison, Msg};
use reviu_core::app::view::{LineTreatment, RowView, row_count, row_view};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::review::{Side, WorkspaceReview};
use reviu_core::domain::settings::Settings;
use reviu_core::domain::workspace::{CommitId, DiffRange};
use zgx_script::testing::TestApp;

use super::Harness;
use crate::host::Desktop;

fn added_file_patch(lines: &[&str]) -> String {
    let mut patch = format!(
        "diff --git a/src/a.rs b/src/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/a.rs\n@@ -0,0 +1,{} @@\n",
        lines.len()
    );
    for line in lines {
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    patch
}

fn diff(patch: &str) -> Diff {
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    }
}

fn harness_with_seen_before() -> Harness {
    let before = diff(&added_file_patch(&[
        "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9",
    ]));
    let after = diff(&added_file_patch(&[
        "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10",
    ]));
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before.files[0]);
    let mut harness = super::harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.workspaces = Ok(vec![super::workspace("a", "bbbbbbbbbbbb2222")]);
    vcs.diff = Box::new(move |_, _| Ok(after.clone()));
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings")
        .load = Ok(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(review);
    harness
}

fn open_shell(harness: &Harness) -> (Rc<Desktop>, TestApp) {
    let (desktop, mut app) = super::mount_real_shell_with_desktop(harness);
    app.ui.scene.borrow_mut().resize(1100., 720.);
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
    (desktop, app)
}

#[test]
fn a_changed_seen_file_shows_its_header_label_toggle_and_opens_a_gap() {
    let harness = harness_with_seen_before();
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| app.shown("seen-label-0")),
        "header label did not render: {}",
        app.tree()
    );
    assert_eq!(app.text("seen-label-0"), "1 línea nueva");
    assert!(app.wait_until(|app| app.shown("seen-toggle-0")));
    assert_eq!(app.text("seen-toggle-0"), "Ver todo");
    assert!(
        app.wait_until(|app| app.shown("expand-seen-2")),
        "seen gap did not render: {}",
        app.tree()
    );
    assert!(!app.shown(r#"#diff-list >> "l0""#));

    app.click("expand-seen-2");
    assert!(
        app.wait_until(|app| !app.shown("expand-seen-2")),
        "seen gap did not open: {}",
        app.tree()
    );
    assert!(app.wait_until(|app| app.shown(r#"#diff-list >> "l0""#)));

    app.click("seen-toggle-0");
    assert!(
        app.wait_until(|app| app.text("seen-toggle-0") == "Ver solo lo nuevo"),
        "toggle did not show everything: {}",
        app.tree()
    );
    assert!(app.shown(r#"#diff-list >> "l0""#));
    app.click("seen-toggle-0");
    assert!(
        app.wait_until(|app| app.text("seen-toggle-0") == "Ver todo"),
        "toggle did not return to only new: {}",
        app.tree()
    );
    assert_eq!(app.error(), None);
}

fn folded_three_hunks_patch(include_third: bool) -> String {
    let mut patch = String::from(concat!(
        "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n",
        "@@ -1,5 +1,5 @@ fn first()\n-old0\n+new0\n keep0\n keep0b\n keep0c\n keep0d\n",
        "@@ -20,5 +20,5 @@ fn second()\n-old1\n+new1\n keep1\n keep1b\n keep1c\n keep1d\n",
    ));
    if include_third {
        patch.push_str("@@ -40,5 +40,6 @@ fn third()\n-old2\n+new2\n+added2\n keep2\n keep2b\n keep2c\n keep2d\n");
    }
    patch
}

#[test]
fn adjacent_fold_rows_merge_into_one_row_with_both_controls() {
    let before = diff(&folded_three_hunks_patch(false));
    let after = diff(&folded_three_hunks_patch(true));
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before.files[0]);
    let mut harness = super::harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.workspaces = Ok(vec![super::workspace("a", "bbbbbbbbbbbb2222")]);
    let after_for_diff = after.clone();
    vcs.diff = Box::new(move |_, _| Ok(after_for_diff.clone()));
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings")
        .load = Ok(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(review);
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| app.shown("expand-context-2") && app.shown("expand-seen-2")),
        "both fold controls did not render on one row: {}",
        app.tree()
    );
    let context = app.bounds("expand-context-2");
    let seen = app.bounds("expand-seen-2");
    assert!(
        (context.y - seen.y).abs() < 0.01,
        "controls are not on one row: {context:?} {seen:?}"
    );
    assert!(
        app.find(r#"#expand-context-2 >> "Expandir contexto · 29 líneas""#)
            .is_some(),
        "{:?}",
        app.tree()
    );
    assert!(
        app.find(r#"#expand-seen-2 >> "Mostrar líneas ya vistas · 12""#)
            .is_some(),
        "{:?}",
        app.tree()
    );
    assert!(
        app.find(r#"#diff-list >> "fn third()""#).is_some(),
        "the last function heading did not remain: {}",
        app.tree()
    );
    assert!(app.find(r#"#diff-list >> "fn first()""#).is_none());
    let list = app.bounds("diff-list");
    app.ui
        .scene
        .borrow_mut()
        .resize(1100. - (list.width - 240.), 720.);
    assert!(app.wait_until(|app| {
        app.find(r#"#expand-context-2 >> "Contexto""#).is_some()
            && app.find(r#"#expand-seen-2 >> "Ya vistas""#).is_some()
    }));
    let list = app.bounds("diff-list");
    let seen = app.bounds("expand-seen-2");
    assert!(
        seen.x + seen.width <= list.x + list.width,
        "{seen:?} in {list:?}"
    );
    app.click("expand-seen-2");
    assert!(
        app.wait_until(|app| !app.shown("expand-seen-2")),
        "the seen control did not open its whole stretch: {}",
        app.tree()
    );
    assert!(app.wait_until(|app| app.find(r#"#diff-list >> "old0""#).is_some()));
    assert!(app.wait_until(|app| app.find(r#"#diff-list >> "old1""#).is_some()));
    assert_eq!(app.error(), None);
}

#[test]
fn a_merged_context_control_opens_every_context_gap_in_its_stretch() {
    let before = diff(&folded_three_hunks_patch(false));
    let after = diff(&folded_three_hunks_patch(true));
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before.files[0]);
    let mut lines: Vec<String> = (1..=44).map(|line| format!("line{line}")).collect();
    for (number, text) in [
        (1, "old0"),
        (2, "keep0"),
        (3, "keep0b"),
        (4, "keep0c"),
        (5, "keep0d"),
        (20, "old1"),
        (21, "keep1"),
        (22, "keep1b"),
        (23, "keep1c"),
        (24, "keep1d"),
        (40, "old2"),
        (41, "keep2"),
        (42, "keep2b"),
        (43, "keep2c"),
        (44, "keep2d"),
    ] {
        lines[number - 1] = text.to_string();
    }
    let source = lines.join("\n");
    let mut harness = super::harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.workspaces = Ok(vec![super::workspace("a", "bbbbbbbbbbbb2222")]);
    let after_for_diff = after.clone();
    vcs.diff = Box::new(move |_, _| Ok(after_for_diff.clone()));
    vcs.base_file = Some(source);
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings")
        .load = Ok(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(review);
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| app.shown("expand-context-2")),
        "context control did not render: {}",
        app.tree()
    );
    app.click("expand-context-2");
    assert!(
        app.wait_until(|app| !app.shown("expand-context-2")),
        "context control stayed after opening: {}",
        app.tree()
    );
    assert!(
        app.wait_until(|app| app.find(r#"#diff-list >> "line6""#).is_some()
            && app.find(r#"#diff-list >> "line25""#).is_some()),
        "not every context gap in the stretch opened: {}",
        app.tree()
    );
    assert!(
        app.find(r#"#diff-list >> "old0""#).is_none(),
        "opening context revealed seen lines"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn a_reloaded_review_mark_refreshes_the_mounted_file_header() {
    let before = diff(&added_file_patch(&[
        "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9",
    ]));
    let after = diff(&added_file_patch(&[
        "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10",
    ]));
    let mut harness = super::harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.workspaces = Ok(vec![super::workspace("a", "bbbbbbbbbbbb2222")]);
    vcs.diff = Box::new(move |_, _| Ok(after.clone()));
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings")
        .load = Ok(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview::default());
    let (desktop, mut app) = open_shell(&harness);
    assert!(!app.shown("seen-label-0"));
    let mut entries = desktop.state.borrow().workspaces.clone();
    entries
        .iter_mut()
        .find(|entry| entry.workspace.name == "a")
        .expect("workspace a")
        .review
        .mark_seen(&before.files[0]);
    desktop.apply(Msg::RepoLoaded(Ok((super::repo(), entries))));
    assert!(
        app.wait_until(|app| app.shown("seen-label-0")),
        "the mounted header did not show the reloaded mark: {}",
        app.tree()
    );
    assert_eq!(app.text("seen-label-0"), "1 línea nueva");
    assert_eq!(app.error(), None);
}

fn moved_lines_patch(tail: &str) -> String {
    let moved = [
        "fn moved_one() {}",
        "fn moved_two() {}",
        "fn moved_three() {}",
    ];
    let mut patch = String::from(
        "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,4 +1,1 @@\n ctx\n-fn moved_one() {}\n-fn moved_two() {}\n-fn moved_three() {}\n",
    );
    patch.push_str(
        "diff --git a/src/b.rs b/src/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/b.rs\n@@ -0,0 +1,13 @@\n",
    );
    for line in moved {
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    for index in 1..=9 {
        patch.push_str(&format!("+let filler_{index} = {index};\n"));
    }
    patch.push_str(&format!("+{tail}\n"));
    patch
}

fn harness_with_moved_diff(after: Diff, review: WorkspaceReview) -> Harness {
    let mut harness = super::harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.workspaces = Ok(vec![super::workspace("a", "bbbbbbbbbbbb2222")]);
    vcs.diff = Box::new(move |_, _| Ok(after.clone()));
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings")
        .load = Ok(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(review);
    harness
}

#[test]
fn a_move_label_opens_a_collapsed_target_file_and_goes_to_the_line() {
    let after = diff(&moved_lines_patch("let tail = 2;"));
    let harness = harness_with_moved_diff(after, WorkspaceReview::default());
    let (desktop, mut app) = open_shell(&harness);
    let label = r#"#diff-list >> role:button "Movido a src/b.rs:L1""#;
    assert!(
        app.wait_until(|app| app.shown(label)),
        "move label did not render: {}",
        app.tree()
    );
    desktop.apply(Msg::ToggleCollapsed(1));
    assert!(app.wait_until(|_| {
        desktop.state.borrow().open.as_ref().is_some_and(|open| {
            open.collapsed
                .contains(&reviu_core::domain::workspace::RepoPath::new("src/b.rs"))
        })
    }));
    app.frames(2);
    app.click(label);
    assert!(app.wait_until(|_| {
        desktop.state.borrow().open.as_ref().is_some_and(|open| {
            !open
                .collapsed
                .contains(&reviu_core::domain::workspace::RepoPath::new("src/b.rs"))
        })
    }));
    assert!(app.wait_until(|app| {
        app.shown(r#"#diff-list >> role:button "Movido desde src/a.rs:L2""#)
    }));
    let state = desktop.state.borrow();
    let open = state.open.as_ref().expect("open");
    let landed = (0..reviu_core::app::view::row_count(&state)).find_map(|row| {
        match reviu_core::app::view::row_view(&state, row)? {
            reviu_core::app::view::RowView::Line {
                kind: reviu_core::domain::diff::LineKind::Added,
                new_no: Some(1),
                text,
                move_link: Some(link),
                ..
            } if text == "fn moved_one() {}" => Some(link.label),
            _ => None,
        }
    });
    assert_eq!(open.name, "a");
    assert_eq!(landed.as_deref(), Some("a.rs:2"));
    drop(state);
    assert_eq!(app.error(), None);
}

#[test]
fn a_move_label_is_a_short_quiet_margin_note_with_the_full_description() {
    let after = diff(&moved_lines_patch("let tail = 2;"));
    let harness = harness_with_moved_diff(after, WorkspaceReview::default());
    let (_desktop, mut app) = open_shell(&harness);
    let button = r#"#diff-list >> role:button "Movido a src/b.rs:L1""#;
    assert!(
        app.wait_until(|app| app.shown(button)),
        "move note did not render: {}",
        app.tree()
    );
    let texts = app.texts();
    assert!(texts.iter().any(|text| text == "b.rs:1"), "{texts:?}");
    assert!(
        !texts.iter().any(|text| text.contains("Movido a")),
        "the visible note keeps just the name and line: {texts:?}"
    );
    let node = app.find(button).unwrap();
    let (label, description) = {
        let semantics = app.ui.semantics.borrow();
        let node = semantics.get(node).unwrap();
        (node.label.clone(), node.description.clone())
    };
    assert_eq!(label, "Movido a src/b.rs:L1");
    assert_eq!(description.as_deref(), Some("Movido a src/b.rs:L1"));
    let bounds = app.bounds("move-label-4-unified");
    let list = app.bounds("diff-list");
    assert!(bounds.height <= 20.);
    assert!(
        bounds.width <= list.width * 0.4 + 0.5,
        "{bounds:?} in {list:?}"
    );
    app.hover("move-label-4-unified");
    app.frames(2);
    let hovered = {
        let semantics = app.ui.semantics.borrow();
        semantics.get(node).unwrap().description.clone()
    };
    assert_eq!(hovered.as_deref(), Some("Movido a src/b.rs:L1"));
    assert_eq!(app.error(), None);
}

#[test]
fn a_split_move_label_reserves_code_width_when_wrapped() {
    use zgx::scene::NodeKind;

    let line = format!("    fn moved_one() {{ let body = {}; }}", "a".repeat(125));
    let patch = moved_lines_patch("let tail = 2;").replace("fn moved_one() {}", &line);
    let harness = harness_with_moved_diff(diff(&patch), WorkspaceReview::default());
    let (_, mut app) = open_shell(&harness);
    app.ui.scene.borrow_mut().resize(800., 600.);
    app.click("view-split");
    let target = r#"#diff-list >> role:button "Movido a src/b.rs:L1""#;
    assert!(app.wait_until(|app| app.shown(target)));
    let label = app.bounds(target);
    let scene = app.ui.scene.borrow();
    let mut pending = vec![scene.root()];
    let mut body = None;
    while let Some(node) = pending.pop() {
        let bounds = scene.bounds(node);
        if (bounds.y - label.y).abs() <= 2.
            && match scene.kind(node) {
                NodeKind::Text { text, .. } => text.contains("fn moved_one()"),
                NodeKind::RichText { text } => text.text().contains("fn moved_one()"),
                _ => false,
            }
        {
            body = Some(bounds);
            break;
        }
        pending.extend(scene.children(node).iter().copied());
    }
    let body = body.expect("moved code on the label's row");
    assert!(body.height > 25., "the code did not wrap: {body:?}");
    assert!(
        body.x + body.width <= label.x + 0.1,
        "{body:?} under {label:?}"
    );
}

#[test]
fn move_caption_and_arrow_contrast_with_the_painted_row_in_each_theme() {
    use reviu_core::domain::settings::ThemeChoice;
    use reviu_core::domain::theme::{Appearance, included_themes};
    use zgx::scene::{Color, NodeKind};

    fn luminance([r, g, b]: [f32; 3]) -> f32 {
        let linear = |c: f32| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }

    fn contrast(ink: Color, fill: Color) -> f32 {
        let rgb = |Color(r, g, b, _)| [r, g, b].map(|c| f32::from(c) / 255.);
        let background = rgb(fill);
        let foreground = rgb(ink);
        let alpha = f32::from(ink.3) / 255.;
        let visible = std::array::from_fn(|i| foreground[i] * alpha + background[i] * (1. - alpha));
        let (a, b) = (luminance(visible) + 0.05, luminance(background) + 0.05);
        a.max(b) / a.min(b)
    }

    for theme in included_themes() {
        let settings = match theme.base {
            Appearance::Dark => Settings {
                theme: ThemeChoice::Dark,
                dark_theme: Some(theme.id.clone()),
                ..Settings::default()
            },
            Appearance::Light => Settings {
                theme: ThemeChoice::Light,
                light_theme: Some(theme.id.clone()),
                ..Settings::default()
            },
        };
        let after = diff(&moved_lines_patch("let tail = 2;"));
        let mut harness = harness_with_moved_diff(after, WorkspaceReview::default());
        Arc::get_mut(&mut harness.settings).unwrap().load = Ok(settings);
        let (_, mut app) = open_shell(&harness);
        for target in [
            r#"role:button "Movido a src/b.rs:L1""#,
            r#"role:button "Movido desde src/a.rs:L2""#,
        ] {
            assert!(
                app.wait_until(|app| app.shown(target)),
                "{target}: {}",
                app.tree()
            );
            let root = app.find(target).unwrap();
            for state in ["rest", "hover", "focus"] {
                if state == "hover" {
                    app.hover(target);
                    app.frames(2);
                } else if state == "focus" {
                    app.hover("diff-list");
                    app.ui.input.focus(&app.ui.scene, Some(root));
                    app.frames(2);
                }
                let scene = app.ui.scene.borrow();
                let NodeKind::Panel { quad, .. } = scene.kind(root) else {
                    panic!("missing move fill");
                };
                assert_eq!(
                    quad.fill.3, 255,
                    "the move fill must be composited over the row"
                );
                let mut pending = scene.children(root).to_vec();
                let (mut text, mut icon) = (false, false);
                while let Some(node) = pending.pop() {
                    let color = match scene.kind(node) {
                        NodeKind::Text { color, .. } => {
                            text = true;
                            Some(*color)
                        }
                        NodeKind::Svg(svg) => {
                            icon = true;
                            svg.color()
                        }
                        _ => None,
                    };
                    if let Some(color) = color {
                        assert!(
                            contrast(color, quad.fill) >= 4.5,
                            "{} {target} {state}: {color:?} on {:?}",
                            theme.id.as_str(),
                            quad.fill
                        );
                    } else if matches!(scene.kind(node), NodeKind::Svg(_)) {
                        panic!("arrow did not inherit caption ink");
                    }
                    pending.extend(scene.children(node).iter().copied());
                }
                assert!(text && icon, "{target}: missing move caption or arrow");
            }
        }
        assert_eq!(app.error(), None);
    }
}

#[test]
fn a_move_label_opens_the_seen_fold_that_hides_its_target_line() {
    let before = diff(&moved_lines_patch("let tail = 1;"));
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before.files[1]);
    let after = diff(&moved_lines_patch("let tail = 2;"));
    let harness = harness_with_moved_diff(after, review);
    let (desktop, mut app) = open_shell(&harness);
    assert!(app.wait_until(|app| {
        app.find(r#"#diff-list >> role:button "Movido a src/b.rs:L1""#)
            .is_some()
    }));
    {
        let state = desktop.state.borrow();
        let open = state.open.as_ref().expect("open");
        assert!(
            open.rows.has_seen_gap(Some(1)),
            "target file has no seen fold"
        );
        assert!(
            !open.rows.rows.iter().any(|row| matches!(
                row,
                reviu_core::app::diff_rows::Row::Line {
                    file: 1,
                    hunk: 0,
                    line: 0
                }
            )),
            "target line is not hidden"
        );
    }
    app.click(r#"#diff-list >> role:button "Movido a src/b.rs:L1""#);
    assert!(app.wait_until(|app| {
        app.shown(r#"#diff-list >> role:button "Movido desde src/a.rs:L2""#)
    }));
    let state = desktop.state.borrow();
    let open = state.open.as_ref().expect("open");
    assert!(
        open.rows.rows.iter().any(|row| matches!(
            row,
            reviu_core::app::diff_rows::Row::Line {
                file: 1,
                hunk: 0,
                line: 0
            }
        )),
        "the seen fold still hides the target line"
    );
    drop(state);
    assert_eq!(app.error(), None);
}

fn large_moved_patch(offset: usize, tail: &str) -> String {
    let moved = [
        "fn moved_one() {}",
        "fn moved_two() {}",
        "fn moved_three() {}",
    ];
    let mut patch = String::from(
        "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,4 +1,1 @@\n ctx\n-fn moved_one() {}\n-fn moved_two() {}\n-fn moved_three() {}\n",
    );
    patch.push_str(&format!(
        "diff --git a/src/b.rs b/src/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/b.rs\n@@ -0,0 +1,{} @@\n",
        offset + 4
    ));
    for index in 1..=offset {
        patch.push_str(&format!("+filler_{index:04} = {index};\n"));
    }
    for line in moved {
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    patch.push_str(&format!("+{tail}\n"));
    patch
}

fn source_only_moved_patch() -> String {
    String::from(
        "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,4 +1,1 @@\n ctx\n-fn moved_one() {}\n-fn moved_two() {}\n-fn moved_three() {}\n",
    )
}

fn target_row_of_new_line(state: &reviu_core::app::state::AppState, line: u32) -> Option<usize> {
    (0..row_count(state)).find(|&row| {
        matches!(
            row_view(state, row),
            Some(RowView::Line {
                kind: reviu_core::domain::diff::LineKind::Added,
                new_no: Some(no),
                text,
                ..
            }) if no == line && text.trim() == "fn moved_one() {}"
        )
    })
}

fn landed_on_new_line(desktop: &Rc<Desktop>, app: &mut TestApp, line: u32) -> bool {
    let Some(row) = ({
        let state = desktop.state.borrow();
        target_row_of_new_line(&state, line)
    }) else {
        return false;
    };
    let gutter = format!("line-gutter-new-{}", row + 1);
    if app.find(&gutter).is_none() || !app.shown(&gutter) {
        return false;
    }
    let list = app.bounds("diff-list");
    let target = app.bounds(&gutter);
    target.y >= list.y - 0.5 && target.y + target.height <= list.y + list.height + 0.5
}

#[test]
fn a_rebase_that_shifts_lines_updates_the_move_link_and_lands_on_the_new_line() {
    let initial = diff(&large_moved_patch(10, "let tail = 1;"));
    let harness = harness_with_moved_diff(initial, WorkspaceReview::default());
    let (desktop, mut app) = open_shell(&harness);
    let old = r#"#diff-list >> role:button "Movido a src/b.rs:L11""#;
    assert!(
        app.wait_until(|app| app.shown(old)),
        "initial move label did not render: {}",
        app.tree()
    );
    let rebased = diff(&large_moved_patch(100, "let tail = 1;"));
    let request = desktop.state.borrow().open.as_ref().expect("open").request;
    desktop.apply(Msg::DiffLoaded {
        request,
        result: Ok(rebased),
    });
    let new = r#"#diff-list >> role:button "Movido a src/b.rs:L101""#;
    assert!(
        app.wait_until(|app| app.shown(new) && !app.shown(old)),
        "rebased move label did not refresh: {}",
        app.tree()
    );
    let target_row = {
        let state = desktop.state.borrow();
        target_row_of_new_line(&state, 101).expect("rebased target row")
    };
    assert!(
        target_row > 40,
        "target row {target_row} starts inside the viewport"
    );
    assert!(!app.shown(&format!("line-gutter-new-{}", target_row + 1)));
    app.click(new);
    assert!(app.wait_until(|app| landed_on_new_line(&desktop, app, 101)));
    assert_eq!(app.error(), None);
}

#[test]
fn a_preview_to_complete_diff_rebuilds_the_mounted_source_row_when_its_partner_changes() {
    let preview = diff(&source_only_moved_patch());
    let complete = diff(&large_moved_patch(100, "let tail = 1;"));
    let diff_gate = Arc::new(super::Gate::default());
    let release_gate = diff_gate.clone();
    let mut harness = super::harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.workspaces = Ok(vec![super::workspace("a", "bbbbbbbbbbbb2222")]);
    vcs.preview = Some(preview);
    vcs.diff = Box::new(move |_, _| {
        release_gate.wait();
        Ok(complete.clone())
    });
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings")
        .load = Ok(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview::default());
    let (desktop, mut app) = open_shell(&harness);
    assert!(app.wait_until(|app| app.shown(r#"#diff-list >> "fn moved_one() {}""#)));
    assert!(
        app.find(r#"#diff-list >> role:button "Movido a src/b.rs:L101""#)
            .is_none()
    );
    let source_row = {
        let state = desktop.state.borrow();
        (0..row_count(&state))
            .find(|&row| {
                matches!(
                    row_view(&state, row),
                    Some(RowView::Line { old_no: Some(2), text, .. }) if text == "fn moved_one() {}"
                )
            })
            .expect("preview source row")
    };
    diff_gate.release();
    let label = r#"#diff-list >> role:button "Movido a src/b.rs:L101""#;
    assert!(
        app.wait_until(|app| app.shown(label)),
        "the mounted source row did not rebuild with its partner: {}",
        app.tree()
    );
    {
        let state = desktop.state.borrow();
        let again = (0..row_count(&state))
            .find(|&row| {
                matches!(
                    row_view(&state, row),
                    Some(RowView::Line { old_no: Some(2), text, .. }) if text == "fn moved_one() {}"
                )
            })
            .expect("complete source row");
        assert_eq!(again, source_row, "the source row moved");
    }
    app.click(label);
    assert!(app.wait_until(|app| landed_on_new_line(&desktop, app, 101)));
    assert_eq!(app.error(), None);
}

#[test]
fn a_stale_move_click_after_changing_the_comparison_does_nothing() {
    let initial = diff(&large_moved_patch(20, "let tail = 1;"));
    let harness = harness_with_moved_diff(initial, WorkspaceReview::default());
    let (desktop, mut app) = open_shell(&harness);
    let label = r#"#diff-list >> role:button "Movido a src/b.rs:L21""#;
    assert!(app.wait_until(|app| app.shown(label)));
    desktop.apply(Msg::ListRevisions);
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.revisions.ready().is_some())
    }));
    desktop.apply(Msg::SelectComparison(Comparison::Range {
        base: CommitId::new("1111111111111111"),
        head: Some(CommitId::new("2222222222222222")),
    }));
    assert!(
        app.wait_until(|_| {
            let state = desktop.state.borrow();
            state.open.as_ref().is_some_and(|open| {
                matches!(
                    open.comparison,
                    Comparison::Range { ref base, .. } if *base == CommitId::new("1111111111111111")
                ) && open.diff.ready().is_some()
            })
        }),
        "comparison did not change: {}",
        app.tree()
    );
    desktop.apply(Msg::RevealMove {
        workspace: "a".into(),
        path: reviu_core::domain::workspace::RepoPath::new("src/a.rs"),
        side: Side::Old,
        line: 2,
        destination: (
            reviu_core::domain::workspace::RepoPath::new("src/b.rs"),
            Side::New,
            21,
        ),
    });
    app.frames(2);
    let state = desktop.state.borrow();
    let open = state.open.as_ref().expect("open");
    assert!(open.scroll_to.is_none(), "a stale link moved the view");
    assert_eq!(app.error(), None);
}

#[test]
fn a_hidden_move_target_keeps_a_plain_label_instead_of_a_button() {
    let moved = [
        "fn moved_one() {}",
        "fn moved_two() {}",
        "fn moved_three() {}",
    ];
    let mut patch = String::from(
        "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,4 +1,1 @@\n ctx\n-fn moved_one() {}\n-fn moved_two() {}\n-fn moved_three() {}\n",
    );
    patch.push_str(
        "diff --git a/Cargo.lock b/Cargo.lock\nnew file mode 100644\n--- /dev/null\n+++ b/Cargo.lock\n@@ -0,0 +1,103 @@\n",
    );
    for index in 1..=100 {
        patch.push_str(&format!("+filler_{index:04} = {index};\n"));
    }
    for line in moved {
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    let harness = harness_with_moved_diff(diff(&patch), WorkspaceReview::default());
    let (desktop, mut app) = open_shell(&harness);
    let text = r#"#diff-list >> "Movido a Cargo.lock:L101""#;
    assert!(
        app.wait_until(|app| app.find(text).is_some()),
        "hidden target label did not render: {}",
        app.tree()
    );
    assert!(
        app.find(r#"#diff-list >> role:button "Movido a Cargo.lock:L101""#)
            .is_none(),
        "hidden target label became a button"
    );
    let state = desktop.state.borrow();
    let Some(RowView::Line {
        treatment,
        move_link: Some(link),
        ..
    }) = row_view(&state, 3)
    else {
        panic!("source moved row not found");
    };
    assert_eq!(treatment, LineTreatment::Moved);
    assert!(!link.clickable);
}

fn test_file_patch() -> (String, String) {
    let mut source = String::new();
    let mut lines = Vec::new();
    for index in 0..45 {
        lines.push(format!("it('case {index}', () => {{"));
        lines.push(format!("  old_{index}();"));
        lines.push("});".to_string());
    }
    for line in &lines {
        source.push_str(line);
        source.push('\n');
    }
    let mut patch = String::from(
        "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,4 +1,1 @@\n ctx\n-  fn moved_one() {}\n-  fn moved_two() {}\n-  fn moved_three() {}\ndiff --git a/b.test.ts b/b.test.ts\n--- a/b.test.ts\n+++ b/b.test.ts\n@@ -1,135 +1,138 @@\n",
    );
    for index in 0..45 {
        patch.push_str(&format!(" it('case {index}', () => {{\n"));
        if index == 44 {
            patch.push_str("+  fn moved_one() {}\n+  fn moved_two() {}\n+  fn moved_three() {}\n");
            patch.push_str(&format!("   old_{index}();\n"));
        } else {
            patch.push_str(&format!("-  old_{index}();\n"));
            patch.push_str(&format!("+  new_{index}();\n"));
        }
        patch.push_str(" });\n");
    }
    (patch, source)
}

#[test]
fn a_collapsed_test_file_lands_on_the_move_line_after_its_outline_arrives() {
    let (patch, source) = test_file_patch();
    let mut harness = super::harness();
    let gate = Arc::new(super::Gate::default());
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.workspaces = Ok(vec![super::workspace("a", "bbbbbbbbbbbb2222")]);
    vcs.base_file = Some(source);
    vcs.file_at_gate = Some(gate.clone());
    vcs.diff = Box::new(move |_, _| Ok(diff(&patch)));
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings")
        .load = Ok(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview::default());
    let (desktop, mut app) = open_shell(&harness);
    let label = r#"#diff-list >> role:button "Movido a b.test.ts:L134""#;
    assert!(
        app.wait_until(|app| app.shown(label)),
        "move label did not render: {}",
        app.tree()
    );
    app.click(label);
    assert!(target_row_of_new_line(&desktop.state.borrow(), 134).is_none());
    gate.release();
    assert!(
        app.wait_until(|_| {
            let state = desktop.state.borrow();
            target_row_of_new_line(&state, 134).is_some()
        }),
        "outline arrival did not open the test at the move line: {}",
        app.tree()
    );
    let target_row = {
        let state = desktop.state.borrow();
        target_row_of_new_line(&state, 134).expect("target row")
    };
    assert!(
        target_row > 40,
        "target row {target_row} starts inside the viewport"
    );
    assert!(app.wait_until(|app| app.shown(&format!("line-gutter-new-{}", target_row + 1))));
    assert_eq!(app.error(), None);
}
