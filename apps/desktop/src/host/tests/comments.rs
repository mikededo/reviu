use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use reviu_core::app::state::Msg;
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::review::{
    Anchor, Comment, SeenMark, SentComment, Side, Target, WorkspaceReview,
};
use reviu_core::domain::settings::Settings;
use reviu_core::domain::workspace::{CommitId, DiffRange, RepoPath, Workspace};
use reviu_core::ports::Snapshot;
use zgx::input::{InputEvent, Modifiers, PointerButton};
use zgx::scene::{Color, NodeKind, Rect};
use zgx::theme::SystemPreferences;
use zgx_script::driver::first_value;
use zgx_script::testing::TestApp;

use crate::host::Desktop;

fn base_harness(
    settings: Settings,
    diff: impl Fn(&Workspace, Snapshot) -> Result<Diff, String> + Send + Sync + 'static,
) -> super::Harness {
    let mut harness = super::harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.workspaces = Ok(vec![super::workspace("a", "bbbbbbbbbbbb2222")]);
    vcs.diff = Box::new(diff);
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings")
        .load = Ok(settings);
    harness
}

fn code_harness(settings: Settings) -> super::Harness {
    base_harness(settings, |_, _| Ok(super::code_diff()))
}

fn open_shell(harness: &super::Harness) -> (Rc<Desktop>, TestApp) {
    open_mounted(super::mount_real_shell_with_desktop(harness))
}

fn open_mounted((desktop, mut app): (Rc<Desktop>, TestApp)) -> (Rc<Desktop>, TestApp) {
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

fn drafts_of(desktop: &Desktop) -> Vec<Comment> {
    desktop
        .state
        .borrow()
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == "a")
        .map(|entry| entry.review.drafts.clone())
        .unwrap_or_default()
}

fn wait_draft_count(desktop: &Desktop, app: &mut TestApp, count: usize) {
    assert!(
        app.wait_until(|_| drafts_of(desktop).len() == count),
        "expected {count} drafts, got {:?}",
        drafts_of(desktop)
    );
}

fn wait_saved(
    harness: &super::Harness,
    app: &mut TestApp,
    check: impl Fn(&WorkspaceReview) -> bool,
) {
    let saved = harness.reviews.saved.clone();
    assert!(
        app.wait_until(|_| {
            let saved = saved.lock().expect("saved lock");
            saved
                .iter()
                .rev()
                .find(|(workspace, _)| workspace == "a")
                .is_some_and(|(_, review)| check(review))
        }),
        "review was not saved as expected: {:?}",
        saved.lock().expect("saved lock")
    );
}

fn composer_target(app: &mut TestApp) -> String {
    let lead = app.text("comment-composer-target");
    format!("{lead} {}", app.text("comment-composer-place"))
}

fn wait_composer(app: &mut TestApp, expected: &str) {
    wait_composer_mount(app, expected);
    settle_motion(app);
}

fn wait_composer_mount(app: &mut TestApp, expected: &str) {
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("comment-composer")
                && composer_target(app) == expected
        }),
        "composer target was {:?}, expected {expected:?}; error {:?}",
        if app.find("comment-composer-target").is_some() {
            composer_target(app)
        } else {
            String::new()
        },
        app.error()
    );
}

fn wait_composer_closed(app: &mut TestApp) {
    assert!(
        app.wait_until(|app| app.error().is_none() && !app.shown("comment-composer")),
        "composer stayed open after saving: {:?}",
        app.error()
    );
}

fn composer_value(app: &mut TestApp) -> Option<String> {
    let input = app.find("comment-composer-input")?;
    first_value(&app.ui, input)
}

fn composer_count(app: &TestApp) -> usize {
    app.handle.find_all("comment-composer").len()
}

fn shift_click(app: &mut TestApp, id: &str) {
    let bounds = app.bounds(id);
    let (x, y) = (bounds.x + bounds.width / 2., bounds.y + bounds.height / 2.);
    let held = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    let button = PointerButton::Primary;
    app.ui
        .dispatch_with_modifiers(InputEvent::PointerMove { x, y }, held);
    app.ui
        .dispatch_with_modifiers(InputEvent::PointerDown { x, y, button }, held);
    app.ui
        .dispatch_with_modifiers(InputEvent::PointerUp { x, y, button }, held);
    app.settle();
    app.frames(2);
}

#[test]
fn an_added_file_drops_the_empty_old_number_column_in_unified() {
    let harness = code_harness(Settings::default());
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find(r#"#diff-list >> "one""#).is_some()),
        "the added file did not render: {:?}",
        app.error()
    );
    let column = (0..16)
        .find_map(|row| {
            let id = format!("line-gutter-old-{row}");
            app.find(&id)?;
            app.find(&format!("line-gutter-new-{row}"))?;
            Some(app.bounds(&id).width)
        })
        .expect("a context line with both numbers");
    let start = |app: &mut TestApp, text: &str| app.bounds(&format!(r#"#diff-list >> "{text}""#)).x;
    let modified = start(&mut app, "added");
    assert_eq!(start(&mut app, "ctx"), modified);
    let added = start(&mut app, "one");
    assert!(
        (modified - added - column).abs() < 0.5,
        "an added file's code starts at {added}, a modified file's at {modified}, a number column is {column}"
    );
}

#[test]
fn closing_over_unsaved_text_asks_and_only_the_answer_closes() {
    let harness = code_harness(Settings::default());
    let (desktop, mut app) = open_mounted(super::mount_shell_with_ports(
        harness.ports(),
        Some((1100., 720.)),
    ));
    let closed = Rc::new(std::cell::Cell::new(None));
    let (weak, seen) = (Rc::downgrade(&desktop), closed.clone());
    desktop.on_request_close(move || seen.set(weak.upgrade().map(|d| d.close_requested())));
    assert!(app.wait_until(|app| app.shown("line-gutter-new-5")));
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    app.fill("comment-composer-input", "Conservar este comentario");
    let text = |app: &mut TestApp| {
        let input = app.find("comment-composer-input").unwrap();
        first_value(&app.ui, input)
    };

    assert!(!desktop.close_requested());
    assert!(!desktop.close_requested(), "asking twice is no answer");
    assert!(app.wait_until(|app| app.shown("close-question-card")));
    app.frames(16);
    app.click("close-keep-editing");
    assert!(app.wait_until(|app| !app.shown("close-question-card")));
    assert_eq!(text(&mut app).as_deref(), Some("Conservar este comentario"));
    assert_eq!(closed.get(), None);

    // Settings is a dialog too, and the text is behind it.
    app.keys("cmd+,");
    assert!(app.wait_until(|app| app.shown("settings-close")));
    app.frames(16);
    assert!(!desktop.close_requested());
    assert!(app.wait_until(|app| app.shown("close-question-card")));
    app.frames(16);
    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("close-question-card")));
    assert!(app.shown("settings-close"));
    assert!(!desktop.close_requested());
    assert!(app.wait_until(|app| app.shown("close-question-card")));
    app.frames(16);
    app.keys("Enter");
    assert!(app.wait_until(|app| !app.shown("close-question-card")));
    assert_eq!(closed.get(), None, "Return keeps the text every time");
    assert!(!desktop.close_requested());
    assert!(app.wait_until(|app| app.shown("close-question-card")));
    app.frames(16);
    app.click("close-anyway");
    assert_eq!(closed.get(), Some(true));

    // The answer was for that close only.
    assert!(!desktop.close_requested());
    desktop.apply(Msg::KeepEditing);
    assert!(app.wait_until(|app| !app.shown("close-question-card")));
    app.frames(16);
    app.click("settings-close");
    assert!(app.wait_until(|app| !app.shown("settings-close")));
    app.click("comment-composer-save");
    wait_draft_count(&desktop, &mut app, 1);
    assert!(desktop.close_requested());
    desktop.shutdown();
}

#[test]
fn an_update_cannot_restart_over_unsaved_comment_text_and_close_flushes_the_saved_draft() {
    let harness = code_harness(Settings::default());
    let (desktop, mut app) = open_shell(&harness);
    assert!(app.wait_until(|app| app.shown("line-gutter-new-5")));
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    app.fill("comment-composer-input", "Conservar este comentario");
    desktop.apply(Msg::UpdateBuildResumed);
    desktop.apply(Msg::BuildInstalled {
        build: "build-one".into(),
        bundle: "/Applications/Reviu.app".into(),
        commit: None,
    });
    assert!(app.wait_until(|app| app.shown("update-button")));
    assert_eq!(
        reviu_core::app::view::update_notice(&desktop.state.borrow()),
        Some(reviu_core::app::state::UpdateNotice::Updating)
    );
    app.click("update-button");
    assert!(app.wait_until(|app| app.shown("update-action")));
    let restart = app.bounds("update-action");
    app.click("sidebar-collapse");
    assert!(app.wait_until(|app| app.shown("rail-update-button") && !app.shown("update-button")));
    app.frames(16);
    app.click("rail-update-button");
    assert!(app.wait_until(|app| app.shown("update-action")));
    app.frames(16);
    let rail_restart = app.bounds("update-action");
    app.click("update-action");
    let refusal = r#"#update-status >> "Hay texto sin guardar. Guárdalo o reinicia igualmente y se perderá.""#;
    assert!(
        app.wait_until(|app| app.shown("update-restart-anyway")),
        "state: {:?}, status: {:?}, error: {:?}",
        reviu_core::app::view::installed_update(&desktop.state.borrow()),
        app.find("update-status"),
        app.error(),
    );
    assert!(app.shown(refusal));
    let override_button = app.bounds("update-restart-anyway");
    assert!(override_button.y >= rail_restart.y + rail_restart.height);
    desktop.apply(Msg::UpdateBuildFinished { succeeded: false });
    assert_eq!(
        reviu_core::app::view::update_notice(&desktop.state.borrow()),
        Some(reviu_core::app::state::UpdateNotice::Failed)
    );
    app.frames(2);
    assert_eq!(app.bounds("update-restart-anyway"), override_button);
    app.click("sidebar-reopen");
    assert!(app.wait_until(|app| app.shown("update-button") && !app.shown("rail-update-button")));
    desktop.apply(Msg::UpdateRestartCancelled);
    app.frames(16);
    app.click("update-button");
    assert!(app.wait_until(|app| app.shown("update-action")));
    assert!(!desktop.restarting());
    let input = app.find("comment-composer-input").unwrap();
    assert_eq!(
        first_value(&app.ui, input).as_deref(),
        Some("Conservar este comentario")
    );
    // A second press where «Reiniciar» was must not discard the text.
    app.click("update-action");
    assert!(app.wait_until(|app| app.shown(refusal)));
    let override_button = app.bounds("update-restart-anyway");
    assert!(override_button.y >= restart.y + restart.height);
    let status = app.find("update-status").unwrap();
    assert!(
        app.ui
            .semantics
            .borrow()
            .get(status)
            .is_some_and(|node| node.live.is_some())
    );

    app.click("update-restart-anyway");
    assert!(desktop.restarting());
    desktop.apply(Msg::UpdateRestartCancelled);

    app.click("comment-composer-save");
    wait_draft_count(&desktop, &mut app, 1);
    app.click("update-button");
    assert!(app.wait_until(|app| app.shown("update-action")));
    app.click("update-action");
    assert!(desktop.restarting());
    assert!(desktop.close_requested());
    desktop.shutdown();
    assert!(
        harness
            .reviews
            .saved
            .lock()
            .unwrap()
            .iter()
            .any(|(_, review)| {
                review
                    .drafts
                    .iter()
                    .any(|draft| draft.body == "Conservar este comentario")
            })
    );
}

fn open_modified_test(settings: Settings) -> (super::Harness, TestApp) {
    let path = "a.test.ts";
    let before = "  before();\n".repeat(7);
    let after = "  after();\n".repeat(7);
    let source = format!("it('focused', () => {{\n{before}{after}}})\n");
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -8,2 +8,4 @@\n   before();\n+  first();\n+  second();\n   after();\n"
    );
    open_test(settings, patch, source)
}

fn open_test(settings: Settings, patch: String, source: String) -> (super::Harness, TestApp) {
    let mut harness = base_harness(settings, move |_, _| {
        Ok(Diff {
            range: DiffRange {
                base: CommitId::new("base"),
                head: CommitId::new("bbbbbbbbbbbb2222"),
            },
            files: parse_git_patch(&patch).unwrap(),
        })
    });
    Arc::get_mut(&mut harness.vcs).unwrap().base_file = Some(source);
    let (_, mut app) = open_mounted(super::mount_shell_at(&harness, Some((1100., 720.))));
    let title = r#"role:button "focused""#;
    assert!(app.wait_until(|app| app.shown(title)), "{}", app.tree());
    app.click(title);
    assert!(app.wait_until(|app| app.find("diff-opening-body").is_none()));
    (harness, app)
}

#[test]
fn test_sort_headers_use_fill_without_changing_text_ink() {
    let (_, mut app) = open_modified_test(Settings::default());
    for target in [
        r#"role:button "Ordenar por estado""#,
        r#"role:button "Ordenar por título""#,
    ] {
        app.hover("settings-btn");
        let fill = |app: &mut TestApp| super::quad_style(app, target).map_or(0, |quad| quad.fill.3);
        let rest = first_text_color(&mut app, target);
        assert_eq!(fill(&mut app), 0);
        app.hover(target);
        assert_eq!(first_text_color(&mut app, target), rest);
        assert!(fill(&mut app) > 0);
        let (x, y) = button_center(&mut app, target);
        let button = PointerButton::Primary;
        app.ui.dispatch(InputEvent::PointerDown { x, y, button });
        app.settle();
        assert!(fill(&mut app) > 0);
        app.ui.dispatch(InputEvent::PointerUp { x, y, button });
        app.hover("settings-btn");
        assert_eq!(first_text_color(&mut app, target), rest);
    }
}

#[test]
fn an_open_test_shows_changes_saves_on_the_right_line_and_can_show_its_full_body() {
    let (harness, mut app) = open_modified_test(Settings::default());
    assert!(
        app.wait_until(|app| app.shown("line-gutter-new-8")),
        "{}",
        app.tree()
    );
    assert!(app.shown("expand-context-4"));
    let opener = r#"#diff-list >> "it('focused', () => {""#;
    assert!(app.find(opener).is_none());
    app.click("line-gutter-new-8");
    wait_composer(&mut app, "Nuevo comentario · a.test.ts · L9");
    app.fill("comment-composer-input", "Revisar");
    app.click("comment-composer-save");
    wait_saved(&harness, &mut app, |review| {
        matches!(&review.drafts[..], [Comment { target: Target::Lines(anchor), .. }]
            if anchor.path.as_str() == "a.test.ts" && anchor.side == Side::New
                && anchor.start == 9 && anchor.end == 9 && anchor.excerpt == "  first();")
    });
    wait_composer_closed(&mut app);
    choose_test_body(&mut app, "Test completo");
    assert!(app.wait_until(|app| app.shown(opener)), "{}", app.tree());
    assert!(app.find("expand-context-4").is_none());
}

fn choose_test_body(app: &mut TestApp, choice: &str) {
    app.click("settings-btn");
    assert!(app.wait_until(|app| app.shown("settings-modal")));
    settle_motion(app);
    app.click("settings-nav-visibility");
    assert!(
        app.wait_until(|app| app.find("settings-test-body").is_some()),
        "{:?}",
        app.error()
    );
    app.scroll("settings-content", 600.);
    app.frames(2);
    app.click(&format!(r#"#settings-test-body >> role:radio "{choice}""#));
    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("settings-modal")));
}

#[test]
fn appearance_switch_removes_indentation_from_an_already_open_test() {
    let patch = "diff --git a/a.test.ts b/a.test.ts\n--- a/a.test.ts\n+++ b/a.test.ts\n@@ -2,3 +2,3 @@\n   it('focused', () => {\n-    old();\n+    new();\n   })\n";
    let source = "describe('suite', () => {\n  it('focused', () => {\n    old();\n  })\n})\n";
    let (harness, mut app) = open_test(Settings::default(), patch.into(), source.into());
    let code = r#"#diff-list >> "new();""#;
    assert!(app.wait_until(|app| app.shown(code)), "{}", app.tree());
    let indented_x = app.bounds(code).x;
    app.click("settings-btn");
    assert!(app.wait_until(|app| app.shown("settings-modal")));
    settle_motion(&mut app);
    app.click("settings-nav-appearance");
    assert!(app.wait_until(|app| app.shown("settings-strip-test-indent")));
    app.click("settings-strip-test-indent");
    app.keys("Escape");
    assert!(
        app.wait_until(|app| {
            !app.shown("settings-modal") && app.shown(code) && app.bounds(code).x < indented_x - 8.
        }),
        "{}",
        app.tree()
    );
    app.click("line-gutter-new-6");
    wait_composer(&mut app, "Nuevo comentario · a.test.ts · L3");
    app.fill("comment-composer-input", "Revisar");
    app.click("comment-composer-save");
    wait_saved(&harness, &mut app, |review| {
        matches!(&review.drafts[..], [Comment { target: Target::Lines(anchor), .. }]
            if anchor.side == Side::New && anchor.start == 3 && anchor.excerpt == "    new();")
    });
}

#[test]
fn compact_test_keeps_an_unsaved_comment_inline_on_its_unchanged_line() {
    use reviu_core::domain::settings::TestBody;

    let (_, mut app) = open_modified_test(Settings {
        test_body: TestBody::Full,
        ..Settings::default()
    });
    let gutter = "line-gutter-new-4";
    let inline = "#diff-list row 4 >> #comment-composer";
    assert!(app.wait_until(|app| app.shown(gutter)));
    app.click(gutter);
    wait_composer(&mut app, "Nuevo comentario · a.test.ts · L1");
    assert!(app.shown(inline));
    app.fill("comment-composer-input", "Todavía no guardado");

    choose_test_body(&mut app, "Solo los cambios");
    assert!(app.wait_until(|app| app.shown(inline)), "{}", app.tree());
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("Todavía no guardado")
    );
    app.click("comment-composer-cancel");
    assert!(app.wait_until(|app| app.shown("expand-context-4") && !app.shown(gutter)));
}

#[test]
fn gutter_clicks_save_single_and_range_drafts_across_unified_and_split() {
    let harness = code_harness(Settings::default());
    let (desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.find("line-gutter-new-5").is_some()
                && app.find("line-gutter-new-6").is_some()
        }),
        "unified gutters did not render: {:?}",
        app.error()
    );

    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    app.fill("comment-composer-input", "Comentario simple");
    app.click("comment-composer-save");
    wait_draft_count(&desktop, &mut app, 1);
    let mut initial_drafts = drafts_of(&desktop);
    let single = initial_drafts.remove(0);
    assert!(single.id.starts_with("draft-"));
    assert_eq!(single.body, "Comentario simple");
    assert_eq!(
        single.target,
        Target::Lines(Anchor {
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 2,
            end: 2,
            excerpt: "new".to_string(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        })
    );
    wait_saved(&harness, &mut app, |review| {
        review.drafts.len() == 1
            && review.drafts[0].body == "Comentario simple"
            && review.drafts[0].target == single.target
    });
    wait_composer_closed(&mut app);
    let single_card = format!("comment-card-{}", single.id);
    assert!(
        app.wait_until(|app| {
            app.shown(&format!("#diff-list row 5 >> #{single_card}"))
                && app
                    .find(&format!("#{single_card} >> \"Comentario simple\""))
                    .is_some()
        }),
        "single-line draft did not render inline in unified: {}",
        app.tree()
    );
    assert_eq!(app.text("comments-toggle-count"), "1");

    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    settle_motion(&mut app);
    shift_click(&mut app, "line-gutter-new-6");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2–L3");
    settle_motion(&mut app);
    let last = app.bounds("line-gutter-new-6");
    let composer = app.bounds("comment-composer");
    assert!(
        (0. ..=12.).contains(&(composer.y - last.y - last.height)),
        "composer {composer:?} is not below the last selected line {last:?}"
    );
    let next = app.bounds("#diff-list row 7");
    assert!(
        next.y >= composer.y + composer.height - 0.05,
        "next row {next:?} starts above composer bottom {:?}",
        composer.y + composer.height
    );
    app.fill("comment-composer-input", "Comentario de rango");
    app.click("comment-composer-save");
    wait_draft_count(&desktop, &mut app, 2);
    let range = drafts_of(&desktop)
        .into_iter()
        .find(|draft| draft.body == "Comentario de rango")
        .expect("range draft");
    assert_eq!(
        range.target,
        Target::Lines(Anchor {
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 2,
            end: 3,
            excerpt: "new".to_string(),
            following_lines: vec!["added".into()],
            context_base: None,
            old_path: None,
        })
    );
    wait_saved(&harness, &mut app, |review| {
        review.drafts.len() == 2
            && review.drafts.iter().any(|draft| {
                draft.body == "Comentario de rango"
                    && draft.target
                        == Target::Lines(Anchor {
                            path: RepoPath::new("src/a.rs"),
                            side: Side::New,
                            start: 2,
                            end: 3,
                            excerpt: "new".to_string(),
                            following_lines: vec!["added".into()],
                            context_base: None,
                            old_path: None,
                        })
            })
    });
    wait_composer_closed(&mut app);
    let range_card = format!("comment-card-{}", range.id);
    assert!(
        app.wait_until(|app| {
            app.shown(&format!("#diff-list row 6 >> #{range_card}"))
                && app
                    .find(&format!("#{range_card} >> \"Comentario de rango\""))
                    .is_some()
                && app.text("comments-toggle-count") == "2"
        }),
        "range draft did not render inline in unified: {}",
        app.tree()
    );

    app.click("view-split");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown(&format!("#diff-list row 4 >> #{single_card}"))
                && app.shown(&format!("#diff-list row 5 >> #{range_card}"))
        }),
        "drafts did not stay anchored after switching to split: {}",
        app.tree()
    );
    assert!(
        app.find(&format!("#{single_card} >> \"Comentario simple\""))
            .is_some()
            && app
                .find(&format!("#{range_card} >> \"Comentario de rango\""))
                .is_some()
    );

    app.click("view-unified");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown(&format!("#diff-list row 5 >> #{single_card}"))
                && app.shown(&format!("#diff-list row 6 >> #{range_card}"))
        }),
        "drafts did not return to unified rows: {}",
        app.tree()
    );
    assert_eq!(app.error(), None);
}

#[test]
fn persisted_draft_edits_and_deletes_via_comments_list_in_split_and_unified() {
    let mut harness = code_harness(Settings::default());
    let expected_target = Target::Lines(Anchor {
        path: RepoPath::new("src/a.rs"),
        side: Side::New,
        start: 2,
        end: 3,
        excerpt: "new".to_string(),
        following_lines: Vec::new(),
        context_base: None,
        old_path: None,
    });
    let initial = Comment {
        id: "draft-loaded".to_string(),
        target: expected_target.clone(),
        body: "Borrador inicial".to_string(),
        reply_to: None,
        made_at: CommitId::new("bbbbbbbbbbbb2222"),
    };
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![initial],
        ..Default::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("#diff-list row 6 >> #comment-card-draft-loaded")
                && app
                    .find(r##"#comment-card-draft-loaded >> "Borrador inicial""##)
                    .is_some()
                && app.text("comments-toggle-count") == "1"
        }),
        "persisted draft did not render in unified: {}",
        app.tree()
    );

    app.click("view-split");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("#diff-list row 5 >> #comment-card-draft-loaded")
                && app
                    .find(r##"#comment-card-draft-loaded >> "Borrador inicial""##)
                    .is_some()
        }),
        "persisted draft did not render in split: {}",
        app.tree()
    );

    app.click("comments-toggle");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("comments-panel")
                && app.shown("#comment-list-card-draft-loaded")
                && app
                    .find(r##"#comment-list-card-draft-loaded >> "Borrador inicial""##)
                    .is_some()
                && app
                    .texts()
                    .windows(2)
                    .any(|pair| pair[0] == "src/" && pair[1] == "a.rs")
                && app
                    .find(r##"#comment-list-card-draft-loaded >> "L2–L3""##)
                    .is_some()
        }),
        "comments list did not show the persisted draft: {}",
        app.tree()
    );
    for _ in 0..30 {
        if !app.clock.wants_frame() {
            break;
        }
        app.frame();
    }
    assert!(
        !app.clock.wants_frame(),
        "comments panel motion did not settle: {}",
        app.tree()
    );

    app.click("comment-list-edit-draft-loaded");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2–L3");
    assert!(
        app.wait_until(|app| {
            let Some(input) = app.find("comment-composer-input") else {
                return false;
            };
            first_value(&app.ui, input).as_deref() == Some("Borrador inicial")
        }),
        "edit composer did not prefill the saved body: {}",
        app.tree()
    );
    let panel = app.bounds("comments-panel-slot");
    let composer = app.bounds("comment-composer");
    assert!(composer.width > 0. && composer.width <= 720.);
    assert!(
        composer.x + composer.width <= panel.x + 0.05,
        "composer {composer:?} overlaps the open panel {panel:?}"
    );
    let diff = app.bounds("diff-list");
    assert!(
        composer.y > diff.y + diff.height / 2.,
        "a narrow inline cap did not fall back to the docked composer: {composer:?}"
    );
    assert!(
        app.find("#diff-list >> #comment-composer").is_none(),
        "the docked fallback stayed inside a diff row"
    );
    app.fill("comment-composer-input", "Cuerpo editado");
    app.click("comment-composer-save");
    wait_saved(&harness, &mut app, |review| {
        review.drafts.len() == 1
            && review.drafts[0].id == "draft-loaded"
            && review.drafts[0].body == "Cuerpo editado"
            && review.drafts[0].target == expected_target
    });
    wait_composer_closed(&mut app);
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("#comment-list-card-draft-loaded")
                && app
                    .find(r##"#comment-list-card-draft-loaded >> "Cuerpo editado""##)
                    .is_some()
                && app
                    .find(r##"#comment-list-card-draft-loaded >> "Borrador inicial""##)
                    .is_none()
                && app
                    .find(r##"#diff-list row 5 >> "Cuerpo editado""##)
                    .is_some()
        }),
        "edited draft did not update in split: {}",
        app.tree()
    );
    let edited = drafts_of(&desktop);
    assert_eq!(edited.len(), 1);
    assert_eq!(edited[0].id, "draft-loaded");
    assert_eq!(edited[0].body, "Cuerpo editado");
    assert_eq!(edited[0].target, expected_target);

    app.click("view-unified");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("#diff-list row 6 >> #comment-card-draft-loaded")
                && app
                    .find(r##"#comment-card-draft-loaded >> "Cuerpo editado""##)
                    .is_some()
        }),
        "edited draft did not return to unified: {}",
        app.tree()
    );

    app.click("comment-list-delete-draft-loaded");
    wait_draft_count(&desktop, &mut app, 0);
    wait_saved(&harness, &mut app, |review| review.drafts.is_empty());
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && !app.shown("#comment-list-card-draft-loaded")
                && !app.shown("#comment-card-draft-loaded")
                && app.shown("comments-empty")
                && app.text("comments-toggle-count") == "0"
        }),
        "deleted draft stayed visible: {}",
        app.tree()
    );
    assert_eq!(app.error(), None);
}

#[test]
fn stale_composer_target_is_rejected_without_saving_a_draft() {
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let calls = refresh_calls.clone();
    let new_head = CommitId::new("cccccccccccc3333");
    let head_for_diff = new_head.clone();
    let harness = base_harness(Settings::default(), move |_, snapshot| {
        let mut diff = super::code_diff();
        if snapshot == Snapshot::Refresh && calls.fetch_add(1, Ordering::SeqCst) > 0 {
            diff.range.head = head_for_diff.clone();
        }
        Ok(diff)
    });
    let (desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|_| refresh_calls.load(Ordering::SeqCst) >= 1),
        "opening the workspace did not refresh its diff"
    );
    assert!(
        app.wait_until(|app| app.find("line-gutter-new-5").is_some()),
        "gutter did not render: {:?}",
        app.error()
    );

    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    app.fill("comment-composer-input", "Comentario obsoleto");
    desktop.apply(Msg::Reload);
    assert!(
        app.wait_until(|_| reviu_core::app::view::header(&desktop.state.borrow())
            .is_some_and(|header| header.head_id == "cccccccccccc")),
        "reload did not update the displayed range: {:?}",
        app.error()
    );
    assert!(
        app.shown("comment-composer"),
        "the composer closed before saving the stale target"
    );

    app.click("comment-composer-save");
    assert!(
        app.wait_until(|app| {
            app.texts()
                .iter()
                .any(|text| text == "El diff ha cambiado; vuelve a seleccionar las líneas")
        }),
        "stale draft did not show the rejection notice: {}",
        app.tree()
    );
    assert!(
        drafts_of(&desktop).is_empty(),
        "stale draft was added: {:?}",
        drafts_of(&desktop)
    );
    assert!(
        harness.reviews.saved.lock().expect("saved lock").is_empty(),
        "stale draft wrote a review: {:?}",
        harness.reviews.saved.lock().expect("saved lock")
    );
    assert!(!harness.log.contains("review.save"));
    assert_eq!(app.error(), None);
}

#[test]
fn edit_buttons_keep_unsaved_inline_and_panel_compositions() {
    let harness = harness_with_drafts(vec![
        line_draft("draft-first", 2, 2, "new", "Primero"),
        line_draft("draft-second", 3, 3, "added", "Segundo"),
    ]);
    let (_desktop, mut app) = open_shell(&harness);
    app.ui.scene.borrow_mut().resize(1600., 960.);
    app.frames(3);
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.find("line-gutter-new-5").is_some()
                && app.find("comment-edit-draft-first").is_some()
                && app.find("comment-edit-draft-second").is_some()
        }),
        "inline drafts did not render: {}",
        app.tree()
    );

    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    app.fill("comment-composer-input", "Nuevo sin guardar");
    app.click("comment-edit-draft-first");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2");
    app.click("comment-composer-cancel");
    wait_composer_closed(&mut app);
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    assert_eq!(
        composer_target(&mut app),
        "Nuevo comentario · src/a.rs · L2"
    );
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("Nuevo sin guardar")
    );

    app.click("comment-composer-cancel");
    wait_composer_closed(&mut app);

    app.click("comment-edit-draft-first");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2");
    assert_eq!(composer_value(&mut app).as_deref(), Some("Primero"));
    app.fill("comment-composer-input", "Primero editado sin guardar");
    app.click("comment-edit-draft-second");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L3");
    app.click("comment-edit-draft-first");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2");
    assert_eq!(
        composer_target(&mut app),
        "Editar comentario · src/a.rs · L2"
    );
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("Primero editado sin guardar")
    );

    app.click("comment-composer-cancel");
    wait_composer_closed(&mut app);

    app.click("comments-toggle");
    settle_motion(&mut app);
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("comments-panel")
                && app.find("comment-list-edit-draft-first").is_some()
                && app.find("comment-list-edit-draft-second").is_some()
        }),
        "panel drafts did not render: {}",
        app.tree()
    );

    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    app.fill("comment-composer-input", "Nuevo desde panel");
    app.click("comment-list-edit-draft-second");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L3");
    app.click("comment-composer-cancel");
    wait_composer_closed(&mut app);
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    assert_eq!(
        composer_target(&mut app),
        "Nuevo comentario · src/a.rs · L2"
    );
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("Nuevo desde panel")
    );

    app.click("comment-composer-cancel");
    wait_composer_closed(&mut app);

    app.click("comment-list-edit-draft-first");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2");
    settle_motion(&mut app);
    let panel = app.bounds("comments-panel-slot");
    let composer = app.bounds("comment-composer");
    assert!(
        composer.width >= 320. && composer.width <= 720.,
        "inline composer width {} is outside 320–720 pt",
        composer.width
    );
    assert!(
        composer.x + composer.width <= panel.x + 0.05,
        "inline composer {composer:?} overlaps the open panel {panel:?}"
    );
    assert!(
        app.find("#diff-list row 5 >> #comment-composer").is_some(),
        "the composer did not stay inline inside its diff row with the panel open"
    );
    app.fill("comment-composer-input", "Primero desde panel sin guardar");
    app.click("comment-list-edit-draft-second");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L3");
    app.click("comment-list-edit-draft-first");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2");
    assert_eq!(
        composer_target(&mut app),
        "Editar comentario · src/a.rs · L2"
    );
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("Primero desde panel sin guardar")
    );

    app.click("comment-composer-cancel");
    wait_composer_closed(&mut app);

    app.click("comment-list-edit-draft-second");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L3");
    assert_eq!(composer_value(&mut app).as_deref(), Some("Segundo"));
    assert_eq!(app.error(), None);
}

#[test]
fn unicode_padding_on_new_draft_confirms_once_and_closes_composer() {
    let harness = code_harness(Settings::default());
    let (desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("line-gutter-new-5").is_some()),
        "gutter did not render: {:?}",
        app.error()
    );

    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    app.fill("comment-composer-input", "\u{00A0}\u{2003}");
    app.click("comment-composer-save");
    app.frames(2);
    assert!(
        drafts_of(&desktop).is_empty(),
        "Unicode-only body added a draft: {:?}",
        drafts_of(&desktop)
    );
    assert!(
        app.shown("comment-composer"),
        "Unicode-only body closed the composer"
    );

    app.fill(
        "comment-composer-input",
        "\u{00A0}Comentario Unicode\u{2003}",
    );
    app.click("comment-composer-save");
    wait_saved(&harness, &mut app, |review| {
        review.drafts.len() == 1 && review.drafts[0].body == "Comentario Unicode"
    });
    wait_composer_closed(&mut app);
    let drafts = drafts_of(&desktop);
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].body, "Comentario Unicode");
    settle_motion(&mut app);
    assert_eq!(drafts_of(&desktop).len(), 1);
    assert_eq!(
        harness.reviews.saved.lock().expect("saved lock").len(),
        1,
        "saving the same new draft twice duplicated it"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn unicode_padding_on_edited_draft_confirms_and_closes_composer() {
    let harness = harness_with_draft();
    let (desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| {
            app.error().is_none() && app.find("comment-edit-draft-loaded").is_some()
        }),
        "inline draft did not render: {}",
        app.tree()
    );

    app.click("comment-edit-draft-loaded");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2–L3");
    app.fill("comment-composer-input", "\u{00A0}Cuerpo editado\u{2003}");
    app.click("comment-composer-save");
    wait_saved(&harness, &mut app, |review| {
        review.drafts.len() == 1
            && review.drafts[0].id == "draft-loaded"
            && review.drafts[0].body == "Cuerpo editado"
    });
    wait_composer_closed(&mut app);
    let drafts = drafts_of(&desktop);
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].body, "Cuerpo editado");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app
                    .find(r##"#comment-card-draft-loaded >> "Cuerpo editado""##)
                    .is_some()
        }),
        "edited draft did not update: {}",
        app.tree()
    );
    settle_motion(&mut app);
    assert_eq!(
        harness.reviews.saved.lock().expect("saved lock").len(),
        1,
        "editing the same draft saved twice"
    );
    assert_eq!(app.error(), None);
}

fn tall_added_patch(path: &str, label: &str, lines: usize) -> String {
    let mut patch = format!(
        "diff --git a/{path} b/{path}\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/{path}\n\
@@ -0,0 +1,{lines} @@\n"
    );
    for index in 0..lines {
        patch.push_str(&format!("+{label} {index}\n"));
    }
    patch
}

fn vkey_diff() -> Diff {
    let patch = format!(
        "{}{}{}",
        super::added_patch("Cargo.lock"),
        tall_added_patch("src/first.rs", "first", 40),
        tall_added_patch("src/last.rs", "last", 40),
    );
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: parse_git_patch(&patch).expect("vkey fixture patch parses"),
    }
}

#[test]
fn v_on_last_file_after_a_hidden_lockfile_marks_that_raw_path_seen() {
    let settings = Settings::default();
    let diff = vkey_diff();
    let expected = diff.clone();
    let harness = base_harness(settings, move |_, _| Ok(diff.clone()));
    let (desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.find(r#"role:treeitem "last.rs""#).is_some()
                && app.find("diff-list").is_some()
        }),
        "last file did not render with the hidden lockfile: {:?}",
        app.error()
    );
    assert!(app.find(r#"role:treeitem "Cargo.lock""#).is_none());

    let open_paths = desktop
        .state
        .borrow()
        .open
        .as_ref()
        .and_then(|open| open.diff.ready())
        .map(|diff| {
            diff.files
                .iter()
                .map(|file| file.path.as_str().to_string())
                .collect::<Vec<_>>()
        })
        .expect("open diff");
    assert_eq!(
        open_paths,
        vec![
            "Cargo.lock".to_string(),
            "src/first.rs".to_string(),
            "src/last.rs".to_string()
        ]
    );
    let last_mark = SeenMark::of(&expected.files[2]);

    app.click(r#"role:treeitem "last.rs""#);
    assert!(
        app.wait_until(|app| {
            app.find(r#"#diff-list >> "last.rs""#).is_some()
                && app.find(r#"#diff-list >> "last 0""#).is_some()
        }),
        "last file did not scroll into view: {}",
        app.tree()
    );
    app.click(r#"#diff-list >> "last 0""#);
    app.frames(2);
    assert!(
        app.ui.input.focused().is_some(),
        "diff did not take keyboard focus"
    );

    app.keys("v");
    assert!(
        app.wait_until(|_| {
            desktop
                .state
                .borrow()
                .workspaces
                .iter()
                .find(|entry| entry.workspace.name == "a")
                .is_some_and(|entry| !entry.review.seen.is_empty())
        }),
        "V key did not mark a file seen"
    );
    let seen: Vec<(String, SeenMark)> = desktop
        .state
        .borrow()
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == "a")
        .expect("workspace a")
        .review
        .seen
        .iter()
        .map(|(path, mark)| (path.as_str().to_string(), mark.clone()))
        .collect();
    assert_eq!(
        seen,
        vec![("src/last.rs".to_string(), last_mark.clone())],
        "V key marked the wrong raw path seen"
    );
    wait_saved(&harness, &mut app, |review| {
        review.seen.len() == 1 && review.seen.get(&RepoPath::new("src/last.rs")) == Some(&last_mark)
    });
    assert_eq!(app.error(), None);
}

const PANEL_WIDTH: f32 = 448.;

pub(super) fn settle_motion(app: &mut TestApp) {
    for _ in 0..40 {
        if !app.clock.wants_frame() {
            return;
        }
        app.frame();
    }
    assert!(
        !app.clock.wants_frame(),
        "motion did not settle: {}",
        app.tree()
    );
}

fn assert_close(what: &str, expected: f32, actual: f32) {
    assert!(
        (expected - actual).abs() < 0.05,
        "{what}: expected {expected}, got {actual}"
    );
}

fn assert_rect_close(what: &str, expected: Rect, actual: Rect) {
    assert!(
        (expected.x - actual.x).abs() < 0.05
            && (expected.y - actual.y).abs() < 0.05
            && (expected.width - actual.width).abs() < 0.05
            && (expected.height - actual.height).abs() < 0.05,
        "{what}: expected {expected:?}, got {actual:?}"
    );
}

fn box_style(app: &mut TestApp, id: &str) -> (Color, f32) {
    let node = app.find(id).unwrap_or_else(|| panic!("no node `{id}`"));
    app.ui.prepare_frame();
    app.ui.scene.borrow_mut().flush();
    let scene = app.ui.scene.borrow();
    match scene.kind(node) {
        NodeKind::Panel { quad, .. } | NodeKind::Quad(quad) => (quad.fill, quad.radius),
        other => panic!("`{id}` is not a box: {other:?}"),
    }
}

fn box_fill(app: &mut TestApp, id: &str) -> Color {
    box_style(app, id).0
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
        stack.extend(scene.children(current).iter().rev().copied());
    }
    panic!("no text in `{id}`");
}

fn first_svg_color(app: &mut TestApp, id: &str) -> Color {
    let node = app.find(id).unwrap_or_else(|| panic!("no node `{id}`"));
    app.ui.prepare_frame();
    app.ui.scene.borrow_mut().flush();
    let scene = app.ui.scene.borrow();
    let mut stack = vec![node];
    while let Some(current) = stack.pop() {
        if let NodeKind::Svg(svg) = scene.kind(current)
            && let Some(color) = svg.color().or_else(|| svg.tint())
        {
            return color;
        }
        stack.extend(scene.children(current).iter().rev().copied());
    }
    panic!("no svg color in `{id}`");
}

fn move_pointer(app: &mut TestApp, x: f32, y: f32) {
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.settle();
}

fn button_center(app: &mut TestApp, id: &str) -> (f32, f32) {
    let b = app.bounds(id);
    (b.x + b.width / 2., b.y + b.height / 2.)
}

fn harness_with_draft() -> super::Harness {
    let mut harness = code_harness(Settings::default());
    let initial = Comment {
        id: "draft-loaded".to_string(),
        target: Target::Lines(Anchor {
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 2,
            end: 3,
            excerpt: "new".to_string(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
        body: "Borrador inicial".to_string(),
        reply_to: None,
        made_at: CommitId::new("bbbbbbbbbbbb2222"),
    };
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![initial],
        ..Default::default()
    });
    harness
}

fn line_draft(id: &str, start: u32, end: u32, excerpt: &str, body: &str) -> Comment {
    Comment {
        id: id.to_string(),
        target: Target::Lines(Anchor {
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start,
            end,
            excerpt: excerpt.to_string(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
        body: body.to_string(),
        reply_to: None,
        made_at: CommitId::new("bbbbbbbbbbbb2222"),
    }
}

fn harness_with_drafts(drafts: Vec<Comment>) -> super::Harness {
    let mut harness = code_harness(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts,
        ..Default::default()
    });
    harness
}

#[test]
fn comments_panel_reveals_over_the_diff_without_reflowing_content() {
    let harness = harness_with_draft();
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.find("comments-toggle").is_some()
                && app.find("line-gutter-new-5").is_some()
        }),
        "workspace did not render: {:?}",
        app.error()
    );
    let toggle = app.find("comments-toggle").expect("comments toggle");
    let body = app.bounds("workspace-body");
    let content_before = app.bounds("workspace-content");
    let diff_before = app.bounds("diff-list");
    let closed_slot = app.bounds("comments-panel-slot");
    assert_close("panel width", PANEL_WIDTH, closed_slot.width);
    assert_close(
        "closed panel sits past the right edge",
        body.x + body.width,
        closed_slot.x,
    );
    assert!(!app.shown("comments-panel"));

    app.click("comments-toggle");
    assert_eq!(
        app.ui.input.focused(),
        Some(toggle),
        "opening the panel moved focus"
    );
    assert_close(
        "panel moved before the first frame",
        closed_slot.x,
        app.bounds("comments-panel-slot").x,
    );
    assert!(
        app.clock.wants_frame(),
        "opening the panel did not start a frame"
    );
    assert_rect_close(
        "content moved on open start",
        content_before,
        app.bounds("workspace-content"),
    );
    assert_rect_close(
        "diff moved on open start",
        diff_before,
        app.bounds("diff-list"),
    );

    // From an idle engine the first frame only starts anime's clock (zgx's
    // `engine.rs` gives it no time); the second is the first to move.
    app.frames(2);
    let opening_slot = app.bounds("comments-panel-slot");
    let opening_opacity = app.opacity("comments-panel");
    let open_x = body.x + body.width - PANEL_WIDTH;
    assert!(
        opening_slot.x > open_x && opening_slot.x < closed_slot.x,
        "opening x {} is not between {open_x} and {}",
        opening_slot.x,
        closed_slot.x
    );
    assert!(
        opening_opacity > 0. && opening_opacity < 1.,
        "opening opacity {opening_opacity} is not intermediate"
    );
    assert_close(
        "opening reveal and opacity",
        (closed_slot.x - opening_slot.x) / PANEL_WIDTH,
        opening_opacity,
    );
    assert_close("opening panel width", PANEL_WIDTH, opening_slot.width);
    assert_close(
        "opening inner width",
        PANEL_WIDTH,
        app.bounds("comments-panel").width,
    );
    assert_rect_close(
        "content moved during open",
        content_before,
        app.bounds("workspace-content"),
    );
    assert_rect_close(
        "diff moved during open",
        diff_before,
        app.bounds("diff-list"),
    );
    assert!(
        app.shown("comment-list-card-draft-loaded"),
        "panel content did not mount with the panel"
    );

    settle_motion(&mut app);
    assert_close("open panel x", open_x, app.bounds("comments-panel-slot").x);
    assert_close("open opacity", 1., app.opacity("comments-panel"));
    assert_close(
        "open inner width",
        PANEL_WIDTH,
        app.bounds("comments-panel").width,
    );
    assert_rect_close(
        "content moved after open",
        content_before,
        app.bounds("workspace-content"),
    );
    assert_rect_close(
        "diff moved after open",
        diff_before,
        app.bounds("diff-list"),
    );

    let close_button = app.find("comments-close").expect("comments close");
    let close_center = button_center(&mut app, "comments-close");
    let panel_card = app
        .find("comment-list-card-draft-loaded")
        .expect("panel card");
    app.click("comments-close");
    assert_close(
        "panel moved before close frame",
        open_x,
        app.bounds("comments-panel-slot").x,
    );
    assert_close("close start opacity", 1., app.opacity("comments-panel"));
    assert!(
        app.clock.wants_frame(),
        "closing the panel did not start a frame"
    );
    app.frames(3);
    let closing_slot = app.bounds("comments-panel-slot");
    let closing_opacity = app.opacity("comments-panel");
    assert!(
        closing_slot.x > open_x && closing_slot.x < closed_slot.x,
        "closing x {} is not between {open_x} and {}",
        closing_slot.x,
        closed_slot.x
    );
    assert!(
        closing_opacity > 0. && closing_opacity < 1.,
        "closing opacity {closing_opacity} is not intermediate"
    );
    assert_close(
        "closing reveal and opacity",
        (closed_slot.x - closing_slot.x) / PANEL_WIDTH,
        closing_opacity,
    );
    assert_rect_close(
        "content moved during close",
        content_before,
        app.bounds("workspace-content"),
    );
    assert_rect_close(
        "diff moved during close",
        diff_before,
        app.bounds("diff-list"),
    );

    settle_motion(&mut app);
    assert_close(
        "closed panel x",
        closed_slot.x,
        app.bounds("comments-panel-slot").x,
    );
    assert_eq!(app.opacity("comments-panel"), 0.);
    assert!(!app.shown("comments-panel"));
    assert!(!app.ui.scene.borrow().layout_visible(panel_card));
    assert_rect_close(
        "content changed after close",
        content_before,
        app.bounds("workspace-content"),
    );
    assert_rect_close(
        "diff changed after close",
        diff_before,
        app.bounds("diff-list"),
    );
    app.ui.prepare_frame();
    let hit = app
        .ui
        .scene
        .borrow()
        .hit_test(close_center.0, close_center.1);
    assert!(hit.is_some(), "closed panel left a hole in hit testing");
    assert_ne!(
        hit,
        Some(close_button),
        "closed close button still received hits"
    );
    assert_eq!(
        app.ui.input.focused(),
        Some(toggle),
        "closing the panel lost keyboard focus"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn comments_panel_reverses_from_the_presented_frame() {
    let harness = code_harness(Settings::default());
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| { app.error().is_none() && app.find("comments-toggle").is_some() }),
        "workspace did not render: {:?}",
        app.error()
    );
    let body = app.bounds("workspace-body");
    let content_before = app.bounds("workspace-content");
    let diff_before = app.bounds("diff-list");
    let open_x = body.x + body.width - PANEL_WIDTH;

    app.click("comments-toggle");
    // From an idle engine the first frame only starts anime's clock (zgx's
    // `engine.rs` gives it no time); the second is the first to move.
    app.frames(2);
    let opening = app.bounds("comments-panel-slot");
    let opening_opacity = app.opacity("comments-panel");
    assert!(opening.x > open_x && opening_opacity > 0. && opening_opacity < 1.);
    app.click("comments-toggle");
    assert_close(
        "close reversal jumped before frame",
        opening.x,
        app.bounds("comments-panel-slot").x,
    );
    assert_close(
        "close reversal opacity jumped",
        opening_opacity,
        app.opacity("comments-panel"),
    );
    app.frame();
    let reversing = app.bounds("comments-panel-slot");
    let reversing_opacity = app.opacity("comments-panel");
    assert!(reversing.x > opening.x, "reversal did not move right");
    assert!(reversing_opacity < opening_opacity);
    assert_rect_close(
        "content moved during reversal",
        content_before,
        app.bounds("workspace-content"),
    );
    assert_rect_close(
        "diff moved during reversal",
        diff_before,
        app.bounds("diff-list"),
    );
    app.click("comments-toggle");
    assert_close(
        "open reversal jumped before frame",
        reversing.x,
        app.bounds("comments-panel-slot").x,
    );
    assert_close(
        "open reversal opacity jumped",
        reversing_opacity,
        app.opacity("comments-panel"),
    );
    app.frame();
    let reopening = app.bounds("comments-panel-slot");
    let reopening_opacity = app.opacity("comments-panel");
    assert!(reopening.x < reversing.x, "reopen did not move left");
    assert!(reopening_opacity > reversing_opacity);
    settle_motion(&mut app);
    assert_close(
        "reversed open x",
        open_x,
        app.bounds("comments-panel-slot").x,
    );
    assert_close("reversed open opacity", 1., app.opacity("comments-panel"));
    assert!(!app.clock.wants_frame());
    assert_rect_close(
        "content moved after reversal",
        content_before,
        app.bounds("workspace-content"),
    );
    assert_rect_close(
        "diff moved after reversal",
        diff_before,
        app.bounds("diff-list"),
    );
    assert_eq!(app.error(), None);
}

#[test]
fn comments_divider_clamps_and_commits_only_on_release_then_resets() {
    let harness = code_harness(Settings::default());
    let (desktop, mut app) = open_shell(&harness);
    app.ui.scene.borrow_mut().resize(1600., 1000.);
    let viewport = app.ui.runtime.signal((1600., 1000.));
    app.host.window_size(viewport.clone());
    app.click("comments-toggle");
    settle_motion(&mut app);
    let list = app.bounds("diff-list");
    let (x, y) = button_center(&mut app, "comments-resize");
    let button = PointerButton::Primary;
    let saves = harness.log.count("settings.save");
    move_pointer(&mut app, x, y);
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    move_pointer(&mut app, x + 120., y);
    assert_close(
        "minimum width",
        448.,
        app.bounds("comments-panel-slot").width,
    );
    move_pointer(&mut app, x - 350., y);
    assert_close(
        "live capped width",
        640.,
        app.bounds("comments-panel-slot").width,
    );
    assert_eq!(desktop.state.borrow().settings.comments_panel_width, None);
    assert_eq!(harness.log.count("settings.save"), saves);
    app.ui.dispatch(InputEvent::PointerUp {
        x: x - 350.,
        y,
        button,
    });
    assert!(
        app.wait_until(|_| harness.log.count("settings.save") > saves),
        "{:?}",
        app.error()
    );
    assert_eq!(
        desktop.state.borrow().settings.comments_panel_width,
        Some(640)
    );
    assert_rect_close(
        "resizing preserves diff layout",
        list,
        app.bounds("diff-list"),
    );

    viewport.set((1100., 720.));
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert_close(
        "small window uses the minimum",
        448.,
        app.bounds("comments-panel-slot").width,
    );
    assert_eq!(
        desktop.state.borrow().settings.comments_panel_width,
        Some(640)
    );
    viewport.set((1600., 1000.));
    app.ui.scene.borrow_mut().resize(1600., 1000.);
    assert_close(
        "growing restores the preference",
        640.,
        app.bounds("comments-panel-slot").width,
    );
    let edge = app.find("comments-resize").unwrap();
    app.ui.input.focus(&app.ui.scene, Some(edge));
    app.keys("ArrowRight");
    assert_eq!(
        desktop.state.borrow().settings.comments_panel_width,
        Some(624)
    );
    app.double_click("comments-resize");
    assert_eq!(desktop.state.borrow().settings.comments_panel_width, None);
    assert_close("reset width", 448., app.bounds("comments-panel-slot").width);
}

#[test]
fn comments_divider_uses_release_position_and_current_window_limit() {
    let (desktop, mut app) = open_shell(&code_harness(Settings::default()));
    let viewport = app.ui.runtime.signal((1600., 1000.));
    app.host.window_size(viewport.clone());
    app.ui.scene.borrow_mut().resize(1600., 1000.);
    app.click("comments-toggle");
    settle_motion(&mut app);
    let (x, y) = button_center(&mut app, "comments-resize");
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    move_pointer(&mut app, x - 60., y);
    assert_close("live width", 508., app.bounds("comments-panel-slot").width);
    viewport.set((1400., 1000.));
    app.ui.scene.borrow_mut().resize(1400., 1000.);
    app.ui.dispatch(InputEvent::PointerUp {
        x: x - 350.,
        y,
        button,
    });
    assert_eq!(
        desktop.state.borrow().settings.comments_panel_width,
        Some(560)
    );
    assert_close(
        "released width",
        560.,
        app.bounds("comments-panel-slot").width,
    );
}

#[test]
fn losing_window_focus_cancels_the_comments_divider_without_saving() {
    let harness = code_harness(Settings::default());
    let (desktop, mut app) = open_shell(&harness);
    app.host.window_state(&app.ui);
    let viewport = app.ui.runtime.signal((1600., 1000.));
    app.host.window_size(viewport);
    app.ui.scene.borrow_mut().resize(1600., 1000.);
    app.click("comments-toggle");
    settle_motion(&mut app);
    let (x, y) = button_center(&mut app, "comments-resize");
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    move_pointer(&mut app, x - 60., y);
    assert_close("live width", 508., app.bounds("comments-panel-slot").width);
    app.ui.dispatch(InputEvent::PointerCancel);
    app.ui.set_window_active(false);
    app.frames(2);
    assert_close(
        "cancelled width",
        448.,
        app.bounds("comments-panel-slot").width,
    );
    app.ui.set_window_active(true);
    move_pointer(&mut app, x - 90., y);
    app.ui.dispatch(InputEvent::PointerUp {
        x: x - 90.,
        y,
        button,
    });
    assert_eq!(desktop.state.borrow().settings.comments_panel_width, None);
    assert_close(
        "width after returning",
        448.,
        app.bounds("comments-panel-slot").width,
    );
}

#[test]
fn comments_panel_respects_live_reduced_motion() {
    let harness = code_harness(Settings::default());
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| { app.error().is_none() && app.find("comments-toggle").is_some() }),
        "workspace did not render: {:?}",
        app.error()
    );
    let body = app.bounds("workspace-body");
    let content_before = app.bounds("workspace-content");
    let closed_slot = app.bounds("comments-panel-slot");
    let open_x = body.x + body.width - PANEL_WIDTH;
    app.click("comments-toggle");
    app.frame();
    assert!(app.clock.wants_frame());
    app.ui.theme().set_system_preferences(SystemPreferences {
        reduced_motion: true,
        increased_contrast: false,
        reduced_transparency: false,
    });
    app.frames(1);
    assert_close(
        "reduced motion did not snap open",
        open_x,
        app.bounds("comments-panel-slot").x,
    );
    assert_close("reduced open opacity", 1., app.opacity("comments-panel"));
    assert!(
        !app.clock.wants_frame(),
        "reduced motion kept frames after snapping"
    );

    app.click("comments-close");
    assert_close(
        "reduced close did not snap closed",
        closed_slot.x,
        app.bounds("comments-panel-slot").x,
    );
    assert_eq!(app.opacity("comments-panel"), 0.);
    assert!(!app.shown("comments-panel"));
    assert!(!app.clock.wants_frame(), "reduced close requested frames");

    app.ui.theme().set_system_preferences(SystemPreferences {
        reduced_motion: false,
        increased_contrast: false,
        reduced_transparency: false,
    });
    app.frames(1);
    app.click("comments-toggle");
    assert_eq!(app.opacity("comments-panel"), 0.);
    assert!(app.clock.wants_frame(), "motion did not resume");
    app.frames(3);
    let resumed = app.bounds("comments-panel-slot");
    let resumed_opacity = app.opacity("comments-panel");
    assert!(resumed.x > open_x && resumed.x < closed_slot.x);
    assert!(resumed_opacity > 0. && resumed_opacity < 1.);
    settle_motion(&mut app);
    assert_close(
        "resumed open x",
        open_x,
        app.bounds("comments-panel-slot").x,
    );
    assert_rect_close(
        "content moved with reduced motion",
        content_before,
        app.bounds("workspace-content"),
    );
    assert_eq!(app.error(), None);
}

#[test]
fn comments_panel_fits_a_narrow_workspace_without_overflow() {
    let harness = code_harness(Settings::default());
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| { app.error().is_none() && app.find("comments-toggle").is_some() }),
        "workspace did not render: {:?}",
        app.error()
    );
    app.click("comments-toggle");
    settle_motion(&mut app);
    app.ui.scene.borrow_mut().resize(720., 720.);
    app.frames(2);
    assert_eq!(app.error(), None);
    let body = app.bounds("workspace-body");
    let content = app.bounds("workspace-content");
    let slot = app.bounds("comments-panel-slot");
    let panel = app.bounds("comments-panel");
    assert!(body.width > 0., "workspace body collapsed");
    assert!(
        body.width < PANEL_WIDTH,
        "test viewport did not narrow the workspace: {}",
        body.width
    );
    assert_close("narrow body width", body.width, slot.width);
    assert_close("narrow inner width", slot.width, panel.width);
    assert_close("narrow content keeps full width", body.width, content.width);
    assert_close("narrow panel starts at body left", body.x, slot.x);
    assert_eq!(app.error(), None);
}

#[test]
fn composer_opens_and_closes_coherently_and_restores_focus() {
    let harness = code_harness(Settings::default());
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| { app.error().is_none() && app.find("line-gutter-new-5").is_some() }),
        "workspace did not render: {:?}",
        app.error()
    );
    let gutter = app.find("line-gutter-new-5").expect("gutter");
    let line_before = app.bounds("line-gutter-new-5");
    let content_before = app.bounds("workspace-content");
    let diff_before = app.bounds("diff-list");
    app.click("line-gutter-new-5");
    assert!(!app.shown("comment-composer"));
    assert!(app.clock.wants_frame());
    // From an idle engine the first frame only starts anime's clock (zgx's
    // `engine.rs` gives it no time); the second is the first to move.
    app.frames(2);
    let opening_opacity = app.opacity("comment-composer");
    let opening_bounds = app.bounds("comment-composer");
    assert!(opening_opacity > 0. && opening_opacity < 1.);
    assert_rect_close(
        "content moved while composer opened",
        content_before,
        app.bounds("workspace-content"),
    );
    assert_rect_close(
        "diff moved while composer opened",
        diff_before,
        app.bounds("diff-list"),
    );
    settle_motion(&mut app);
    assert_close("composer open opacity", 1., app.opacity("comment-composer"));
    let open_bounds = app.bounds("comment-composer");
    assert!(open_bounds.width <= 720.);
    let line = app.bounds("line-gutter-new-5");
    assert!(
        (0. ..=12.).contains(&(open_bounds.y - line.y - line.height)),
        "composer {open_bounds:?} is not below line {line:?}"
    );
    assert_eq!(
        line.y, line_before.y,
        "the selected line moved while the composer opened"
    );
    let next = app.bounds("#diff-list row 6");
    assert!(
        next.y >= open_bounds.y + open_bounds.height - 0.05,
        "next row {next:?} starts above composer bottom {:?}",
        open_bounds.y + open_bounds.height
    );
    assert!(
        open_bounds.x >= line.x + line.width,
        "the composer covers the gutter: {open_bounds:?} vs {line:?}"
    );
    assert_close(
        "composer top moved on entry",
        open_bounds.y,
        opening_bounds.y,
    );
    let input = app.find("comment-composer-input").expect("composer input");
    assert_eq!(app.ui.input.focused(), Some(input));
    let input_center = button_center(&mut app, "comment-composer-input");
    let label = composer_target(&mut app);
    app.fill("comment-composer-input", "Comentario");
    app.keys("Escape");
    assert_close(
        "composer snapped before close frame",
        1.,
        app.opacity("comment-composer"),
    );
    assert!(app.clock.wants_frame(), "closing composer did not animate");
    app.frames(3);
    let closing_opacity = app.opacity("comment-composer");
    let closing_bounds = app.bounds("comment-composer");
    assert_eq!(composer_target(&mut app), label);
    assert_eq!(first_value(&app.ui, input).as_deref(), Some("Comentario"));
    assert!(closing_opacity > 0. && closing_opacity < 1.);
    assert_close(
        "composer top moved on exit",
        open_bounds.y,
        closing_bounds.y,
    );
    assert_rect_close(
        "content moved while composer closed",
        content_before,
        app.bounds("workspace-content"),
    );
    settle_motion(&mut app);
    assert_eq!(app.opacity("comment-composer"), 0.);
    assert!(!app.shown("comment-composer"));
    assert!(!app.ui.scene.borrow().layout_visible(input));
    app.ui.prepare_frame();
    let hit = app
        .ui
        .scene
        .borrow()
        .hit_test(input_center.0, input_center.1);
    assert_ne!(hit, Some(input), "closed composer input still got hits");
    assert_eq!(
        app.ui.input.focused(),
        Some(gutter),
        "closing the composer lost keyboard focus"
    );
    assert_rect_close(
        "diff changed after composer closed",
        diff_before,
        app.bounds("diff-list"),
    );
    assert_eq!(app.error(), None);
}

#[test]
fn comment_action_buttons_are_pill_shaped_with_immediate_hover_and_press() {
    let harness = harness_with_draft();
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| { app.error().is_none() && app.find("comments-toggle").is_some() }),
        "workspace did not render: {:?}",
        app.error()
    );
    app.click("comments-toggle");
    settle_motion(&mut app);
    app.click("comment-list-edit-draft-loaded");
    settle_motion(&mut app);

    for id in [
        "workspace-layout",
        "view-unified",
        "view-split",
        "comments-close",
        "comment-list-edit-draft-loaded",
        "comment-list-delete-draft-loaded",
        "comment-composer-cancel",
        "comment-composer-save",
    ] {
        let (_, radius) = box_style(&mut app, id);
        assert!(radius >= 999., "`{id}` is not pill-shaped: radius {radius}");
    }

    move_pointer(&mut app, 10., 10.);
    settle_motion(&mut app);
    let (close_x, close_y) = button_center(&mut app, "comments-close");
    let close_rest = box_fill(&mut app, "comments-close");
    let close_icon_rest = first_svg_color(&mut app, "comments-close");
    move_pointer(&mut app, close_x, close_y);
    let close_hover = box_fill(&mut app, "comments-close");
    let close_icon_hover = first_svg_color(&mut app, "comments-close");
    assert_ne!(close_hover, close_rest, "close hover did not change fill");
    assert_ne!(
        close_icon_hover, close_icon_rest,
        "close hover did not change its icon"
    );
    app.ui.dispatch(InputEvent::PointerDown {
        x: close_x,
        y: close_y,
        button: PointerButton::Primary,
    });
    app.settle();
    let close_pressed = box_fill(&mut app, "comments-close");
    assert_ne!(
        close_pressed, close_hover,
        "close press did not change fill"
    );
    assert_ne!(close_pressed, close_rest);
    app.ui.dispatch(InputEvent::PointerCancel);
    app.settle();

    move_pointer(&mut app, 10., 10.);
    settle_motion(&mut app);
    let (edit_x, edit_y) = button_center(&mut app, "comment-list-edit-draft-loaded");
    let edit_rest_fill = box_fill(&mut app, "comment-list-edit-draft-loaded");
    let edit_rest_text = first_text_color(&mut app, "comment-list-edit-draft-loaded");
    move_pointer(&mut app, edit_x, edit_y);
    let edit_hover_fill = box_fill(&mut app, "comment-list-edit-draft-loaded");
    assert_ne!(edit_hover_fill, edit_rest_fill, "edit hover has no fill");
    assert_eq!(
        first_text_color(&mut app, "comment-list-edit-draft-loaded"),
        edit_rest_text,
        "hover mutated the edit label colour"
    );
    app.ui.dispatch(InputEvent::PointerDown {
        x: edit_x,
        y: edit_y,
        button: PointerButton::Primary,
    });
    app.settle();
    let edit_pressed_fill = box_fill(&mut app, "comment-list-edit-draft-loaded");
    assert_ne!(edit_pressed_fill, edit_hover_fill, "edit press has no fill");
    assert_ne!(edit_pressed_fill, edit_rest_fill);
    assert_eq!(
        first_text_color(&mut app, "comment-list-edit-draft-loaded"),
        edit_rest_text,
        "press mutated the edit label colour"
    );
    app.ui.dispatch(InputEvent::PointerCancel);
    app.settle();

    move_pointer(&mut app, 10., 10.);
    settle_motion(&mut app);
    let (save_x, save_y) = button_center(&mut app, "comment-composer-save");
    let save_rest = box_fill(&mut app, "comment-composer-save");
    let save_text = first_text_color(&mut app, "comment-composer-save");
    move_pointer(&mut app, save_x, save_y);
    let save_hover = box_fill(&mut app, "comment-composer-save");
    assert_ne!(save_hover, save_rest, "save hover has no fill");
    assert_eq!(
        first_text_color(&mut app, "comment-composer-save"),
        save_text,
        "hover mutated the save label colour"
    );
    app.ui.dispatch(InputEvent::PointerDown {
        x: save_x,
        y: save_y,
        button: PointerButton::Primary,
    });
    app.settle();
    let save_pressed = box_fill(&mut app, "comment-composer-save");
    assert_ne!(save_pressed, save_hover, "save press has no fill");
    assert_ne!(save_pressed, save_rest);
    assert_eq!(
        first_text_color(&mut app, "comment-composer-save"),
        save_text,
        "press mutated the save label colour"
    );
    app.ui.dispatch(InputEvent::PointerCancel);
    app.settle();
    assert_eq!(app.error(), None);
}

#[test]
fn docked_composer_uses_body_width_above_the_panel_at_minimum_window() {
    let harness = harness_with_draft();
    let (_desktop, mut app) = open_shell(&harness);
    app.click("comments-toggle");
    settle_motion(&mut app);
    let viewport = app.ui.runtime.signal((760., 500.));
    app.host.window_size(viewport);
    app.ui.scene.borrow_mut().resize(760., 500.);
    app.frames(2);
    assert!(app.wait_until(|app| app.shown("comment-list-edit-draft-loaded")));
    app.scroll("comments-list", 96.);
    app.click("comment-list-edit-draft-loaded");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2–L3");
    settle_motion(&mut app);
    let body = app.bounds("workspace-body");
    let panel = app.bounds("comments-panel-slot");
    let composer = app.bounds("comment-composer");
    let expected = (body.width - 32.).min(720.);
    assert!(
        composer.width >= 320. && (composer.width - expected).abs() < 1.0,
        "minimum-window docked width {} is not body {} minus padding (expected {expected})",
        composer.width,
        body.width
    );
    assert!(composer.x >= body.x && composer.x + composer.width <= body.x + body.width + 0.05);
    assert!(
        composer.x + composer.width > panel.x,
        "a window too narrow for panel-left space should dock above the panel: {composer:?} {panel:?}"
    );
    app.click("comment-composer-cancel");
    wait_composer_closed(&mut app);
    assert_eq!(app.error(), None);
}

#[test]
fn composer_near_the_viewport_bottom_reveals_its_bottom_without_autofocus_scrolling() {
    let harness = base_harness(Settings::default(), |_, _| Ok(super::tall_diff("a", 30)));
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.shown("line-gutter-new-27")),
        "edge row did not render: {}",
        app.tree()
    );
    app.scroll("diff-list", 180.);
    app.frames(2);
    let diff_before = app.bounds("diff-list");
    let line_before = app.bounds("line-gutter-new-27");
    assert!(
        line_before.y > diff_before.y + diff_before.height / 2.,
        "fixture row is not near the viewport bottom: {line_before:?} in {diff_before:?}"
    );
    app.click("line-gutter-new-27");
    wait_composer(&mut app, "Nuevo comentario · f08.rs · L1");
    settle_motion(&mut app);
    let diff = app.bounds("diff-list");
    let line = app.bounds("line-gutter-new-27");
    let composer = app.bounds("comment-composer");
    let gap = diff.y + diff.height - (composer.y + composer.height);
    assert!(
        (-0.05..=20.).contains(&gap),
        "composer bottom {} is not minimally inside the viewport {}",
        composer.y + composer.height,
        diff.y + diff.height
    );
    assert!(
        line.y < line_before.y,
        "the edge composer was not revealed by a scroll"
    );
    assert!(
        line.y + line.height > diff.y + diff.height / 2.,
        "the selected line was scrolled too far up: {line:?} in {diff:?}"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn composer_follows_the_live_panel_width_and_keeps_it_until_exit_finishes() {
    let harness = harness_with_draft();
    let (_desktop, mut app) = open_shell(&harness);
    let viewport = app.ui.runtime.signal((1600., 960.));
    app.host.window_size(viewport);
    app.ui.scene.borrow_mut().resize(1600., 960.);
    app.frames(2);
    app.click("comments-toggle");
    settle_motion(&mut app);
    assert!(app.wait_until(|app| app.shown("comment-list-edit-draft-loaded")));
    app.click("comment-list-edit-draft-loaded");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2–L3");
    settle_motion(&mut app);
    let panel_before = app.bounds("comments-panel-slot");
    let composer_before = app.bounds("comment-composer");
    assert!(
        composer_before.width >= 320. && composer_before.width < 720.,
        "fixture composer is not inline-capped by the open panel: {composer_before:?}"
    );
    assert!(composer_before.x + composer_before.width <= panel_before.x + 0.05);
    let (x, y) = button_center(&mut app, "comments-resize");
    let button = PointerButton::Primary;
    move_pointer(&mut app, x, y);
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    let x = x - 64.;
    move_pointer(&mut app, x, y);
    let live_panel = app.bounds("comments-panel-slot");
    let live_composer = app.bounds("comment-composer");
    assert_close(
        "live panel grew",
        panel_before.width + 64.,
        live_panel.width,
    );
    assert_close(
        "live composer narrowed",
        composer_before.width - 64.,
        live_composer.width,
    );
    assert!(live_composer.x + live_composer.width <= live_panel.x + 0.05);
    app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    assert_rect_close(
        "release preserves composer geometry",
        live_composer,
        app.bounds("comment-composer"),
    );

    app.click("comments-close");
    app.frame();
    let panel_mid = app.bounds("comments-panel-slot");
    let composer_mid = app.bounds("comment-composer");
    assert!(app.shown("comments-panel"));
    assert!(
        (composer_mid.width - live_composer.width).abs() < 0.05,
        "composer widened before the panel finished exiting: {} -> {}",
        live_composer.width,
        composer_mid.width
    );
    assert!(
        composer_mid.x + composer_mid.width <= panel_mid.x + 0.05,
        "composer overlapped the exiting panel: {composer_mid:?} {panel_mid:?}"
    );
    settle_motion(&mut app);
    let composer_after = app.bounds("comment-composer");
    assert!(
        composer_after.width > live_composer.width,
        "composer did not return to its full width after the panel closed: {composer_after:?}"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn editing_a_distant_draft_in_guide_does_not_queue_a_code_scroll() {
    let mut harness = base_harness(Settings::default(), |_, _| Ok(super::tall_diff("a", 160)));
    let draft = Comment {
        id: "far".to_string(),
        target: Target::Lines(Anchor {
            path: RepoPath::new("f90.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            excerpt: "a90".to_string(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
        body: "Lejano".to_string(),
        reply_to: None,
        made_at: CommitId::new("bbbbbbbbbbbb2222"),
    };
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![draft],
        ..Default::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("line-gutter-new-3").is_some()),
        "diff did not render: {:?}",
        app.error()
    );
    app.click("tab-guide");
    assert!(app.wait_until(|app| app.shown("guide")));
    app.click("comments-toggle");
    settle_motion(&mut app);
    assert!(app.wait_until(|app| app.shown("comment-list-edit-far")));
    app.click("comment-list-edit-far");
    wait_composer(&mut app, "Editar comentario · f90.rs · L1");
    assert_eq!(composer_value(&mut app).as_deref(), Some("Lejano"));
    assert!(
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.scroll_to.is_none()),
        "editing in Guide queued a Code scroll request"
    );
    app.click("comment-composer-cancel");
    wait_composer_closed(&mut app);
    app.click("tab-code");
    assert!(
        app.wait_until(|app| app.error().is_none() && app.shown("line-gutter-new-3")),
        "returning to Code lost the saved reading position: {}",
        app.tree()
    );
    assert!(
        app.find("line-gutter-new-273").is_none(),
        "returning to Code jumped to the distant draft row"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn editing_a_distant_draft_in_guide_stays_docked_after_switching_to_code_without_cancel() {
    let mut harness = base_harness(Settings::default(), |_, _| Ok(super::tall_diff("a", 160)));
    let draft = Comment {
        id: "far".to_string(),
        target: Target::Lines(Anchor {
            path: RepoPath::new("f90.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            excerpt: "a90".to_string(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
        body: "Lejano".to_string(),
        reply_to: None,
        made_at: CommitId::new("bbbbbbbbbbbb2222"),
    };
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![draft],
        ..Default::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("line-gutter-new-3").is_some()),
        "diff did not render: {:?}",
        app.error()
    );
    app.click("tab-guide");
    assert!(app.wait_until(|app| app.shown("guide")));
    app.click("comments-toggle");
    settle_motion(&mut app);
    assert!(app.wait_until(|app| app.shown("comment-list-edit-far")));
    app.click("comment-list-edit-far");
    wait_composer(&mut app, "Editar comentario · f90.rs · L1");
    app.click("tab-code");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("line-gutter-new-3")
                && app.shown("comment-composer")
                && app.shown("comment-composer-save")
                && app.shown("comment-composer-cancel")
        }),
        "switching Guide to Code lost the docked editor: {} {:?}",
        app.tree(),
        app.error()
    );
    settle_motion(&mut app);
    assert!(
        app.find("#diff-list >> #comment-composer").is_none(),
        "distant unmounted anchor was treated as inline"
    );
    assert!(
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.scroll_to.is_none()),
        "switching Guide to Code queued a Code scroll request"
    );
    assert!(
        app.find("line-gutter-new-273").is_none(),
        "switching Guide to Code jumped to the distant draft row"
    );
    assert_eq!(composer_value(&mut app).as_deref(), Some("Lejano"));
    assert_eq!(app.error(), None);
}

#[test]
fn dragging_gutters_saves_a_range_in_either_direction_and_layout() {
    for (layout, from, to) in [("view-unified", 5, 6), ("view-split", 5, 4)] {
        let harness = code_harness(Settings::default());
        let (desktop, mut app) = open_shell(&harness);
        app.click(layout);
        let source = format!("line-gutter-new-{from}");
        let destination = format!("line-gutter-new-{to}");
        assert!(app.wait_until(|app| app.shown(&source) && app.shown(&destination)));
        let last_id = if layout == "view-unified" {
            "line-gutter-new-6"
        } else {
            "line-gutter-new-5"
        };
        let last_before = app.bounds(last_id);
        app.drag(&source, &destination);
        wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2–L3");
        settle_motion(&mut app);
        let last = app.bounds(last_id);
        assert_eq!(
            last.y, last_before.y,
            "the last selected line moved while the composer opened in {layout}"
        );
        let composer = app.bounds("comment-composer");
        assert!(
            (0. ..=12.).contains(&(composer.y - last.y - last.height)),
            "composer {composer:?} is not below the last selected line {last:?} in {layout}"
        );
        let next_id = if layout == "view-unified" {
            "#diff-list row 7"
        } else {
            "#diff-list row 6"
        };
        let next = app.bounds(next_id);
        assert!(
            next.y >= composer.y + composer.height - 0.05,
            "next row {next:?} starts above composer bottom {:?} in {layout}",
            composer.y + composer.height
        );
        let side = if layout == "view-unified" {
            "unified"
        } else {
            "right"
        };
        for index in [from, to] {
            let overlay = format!("range-{side}-{index}");
            assert_eq!(app.opacity(&overlay), 1.);
            assert!(app.bounds(&overlay).width > app.bounds(&source).width);
        }
        if layout == "view-split" {
            assert_eq!(app.opacity("range-left-4"), 0.);
        }
        app.fill("comment-composer-input", "Dos líneas");
        app.click("comment-composer-save");
        wait_draft_count(&desktop, &mut app, 1);
        wait_saved(
            &harness,
            &mut app,
            |review| matches!(&review.drafts[0].target, Target::Lines(anchor) if anchor.start == 2 && anchor.end == 3 && anchor.side == Side::New),
        );
    }
}

#[test]
fn expand_context_above_and_below_in_both_layouts_and_comment_on_it() {
    let patch = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -3,4 +3,4 @@\n-old\n+new\n four\n five\n six\n";
    for layout in ["view-unified", "view-split"] {
        let mut harness = base_harness(Settings::default(), move |_, _| {
            Ok(Diff {
                range: DiffRange {
                    base: CommitId::new("base"),
                    head: CommitId::new("bbbbbbbbbbbb2222"),
                },
                files: parse_git_patch(patch).expect("patch"),
            })
        });
        Arc::get_mut(&mut harness.vcs).expect("vcs").base_file =
            Some("let x = 1;\ntwo\nold\nfour\nfive\nsix\nseven\neight".into());
        let (desktop, mut app) = super::mount_shell_at(&harness, Some((760., 500.)));
        app.ui.scene.borrow_mut().resize(760., 500.);
        assert!(app.wait_until(|app| app.shown("workspace-a")));
        app.click("workspace-a");
        assert!(app.wait_until(|app| app.shown("diff-list")));
        app.click(layout);
        assert!(
            app.wait_until(|app| app.shown("expand-context-2")),
            "{:?}",
            app.error()
        );
        let list = app.bounds("diff-list");
        let expand = app.bounds("expand-context-2");
        assert_eq!(expand.x, list.x);
        assert_eq!(app.bounds("#diff-list row 2").height, 22.);
        assert!(expand.width <= list.width - 12., "{expand:?} {list:?}");
        let range_label = r##"#diff-list row 2 >> "@@ −3,4 +3,4 @@""##;
        assert!(app.wait_until(|app| app.bounds(range_label).width == 0.));
        app.ui.scene.borrow_mut().resize(920., 500.);
        assert!(app.wait_until(|app| app.bounds(range_label).width > 0.));
        let range = app.bounds(range_label);
        let wider = app.bounds("diff-list");
        assert!(
            range.width > 0. && range.x + range.width <= wider.x + wider.width - 12. + 0.01,
            "{range:?} {wider:?}"
        );
        app.ui.scene.borrow_mut().resize(760., 500.);
        app.frames(3);
        app.click("expand-context-2");
        assert!(
            app.wait_until(|app| !app.shown("expand-context-2")),
            "{:?}",
            app.error()
        );
        let tail = if layout == "view-unified" {
            "expand-context-10"
        } else {
            "expand-context-9"
        };
        assert!(app.wait_until(|app| app.shown(tail)), "{:?}", app.error());
        assert!(app.bounds(tail).width <= list.width);
        app.click(tail);
        assert!(app.wait_until(|app| !app.shown(tail)), "{:?}", app.error());
        let last = if layout == "view-unified" {
            "line-gutter-new-11"
        } else {
            "line-gutter-new-10"
        };
        assert!(app.wait_until(|app| app.shown(last)));
        app.click(last);
        wait_composer(&mut app, "Nuevo comentario · src/a.rs · L8");
        app.fill("comment-composer-input", "Contexto");
        app.click("comment-composer-save");
        wait_draft_count(&desktop, &mut app, 1);
        assert!(
            matches!(&drafts_of(&desktop)[0].target, Target::Lines(anchor) if anchor.excerpt == "eight")
        );
        assert_eq!(app.error(), None);
    }
}

#[test]
fn unified_changes_accept_both_number_columns_and_the_sign_without_losing_text() {
    let harness = code_harness(Settings::default());
    let (desktop, mut app) = open_shell(&harness);
    let list = app.find("diff-list").unwrap();
    let left = app.bounds("line-gutter-old-3");
    let right = app.bounds("line-gutter-new-3");
    let removed = app.bounds("line-gutter-old-4");
    let added = app.bounds("line-gutter-new-5");
    assert_eq!(removed.width, 88.);
    assert_eq!(added.width, removed.width);
    assert_eq!(removed.x, left.x);
    assert_eq!(right.x, left.x + 36.);
    assert_eq!(right.x + right.width, added.x + added.width);
    let click = |app: &mut TestApp, id: &str, offset: f32, label: &str| {
        let row = app.bounds(id);
        let x = left.x + offset;
        let y = row.y + row.height / 2.;
        let button = PointerButton::Primary;
        app.ui.dispatch(InputEvent::PointerMove { x, y });
        app.ui.dispatch(InputEvent::PointerDown { x, y, button });
        app.ui.dispatch(InputEvent::PointerUp { x, y, button });
        app.settle();
        wait_composer(app, label);
        assert_eq!(app.find("diff-list"), Some(list));
    };
    let removed_label = "Nuevo comentario · src/a.rs · L2 (anterior)";
    click(&mut app, "line-gutter-old-4", 54., removed_label);
    app.fill("comment-composer-input", "Una sola nota");
    for offset in [12., 54., 80.] {
        click(
            &mut app,
            "line-gutter-new-5",
            offset,
            "Nuevo comentario · src/a.rs · L2",
        );
        click(&mut app, "line-gutter-old-4", offset, removed_label);
        assert_eq!(composer_value(&mut app).as_deref(), Some("Una sola nota"));
    }
    app.click("comment-composer-save");
    wait_draft_count(&desktop, &mut app, 1);
    assert!(
        matches!(&drafts_of(&desktop)[0].target, Target::Lines(anchor) if anchor.side == Side::Old && anchor.excerpt == "old")
    );
}

#[test]
fn inline_composer_keeps_its_text_when_its_virtualized_row_unmounts_and_returns() {
    let harness = base_harness(Settings::default(), |_, _| Ok(super::tall_diff("a", 160)));
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.shown("line-gutter-new-3")),
        "tall diff did not render: {:?}",
        app.error()
    );
    let line_before = app.bounds("line-gutter-new-3");
    app.click("line-gutter-new-3");
    wait_composer(&mut app, "Nuevo comentario · f00.rs · L1");
    app.fill("comment-composer-input", "Sigue aquí");
    settle_motion(&mut app);
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("Sigue aquí"),
        "composer text was not stored before its row scrolled away"
    );

    app.scroll("diff-list", 6000.);
    app.frames(3);
    assert!(
        app.find("comment-composer").is_none(),
        "composer stayed mounted after its row left the virtual list: {}",
        app.tree()
    );
    assert_eq!(composer_count(&app), 0);
    app.scroll("diff-list", -100_000.);
    app.frames(2);
    wait_composer(&mut app, "Nuevo comentario · f00.rs · L1");
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("Sigue aquí"),
        "composer text was lost when its row remounted"
    );
    let line_after = app.bounds("line-gutter-new-3");
    assert!(
        (line_after.y - line_before.y).abs() < 0.05,
        "remounting the composer moved the selected line: {line_before:?} -> {line_after:?}"
    );
    assert_ne!(
        app.ui.input.focused(),
        app.find("comment-composer-input"),
        "remounting the composer stole focus back into the editor"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn editing_a_draft_scrolls_its_anchor_row_into_view_before_opening_inline() {
    let mut harness = base_harness(Settings::default(), |_, _| Ok(super::tall_diff("a", 160)));
    let draft = Comment {
        id: "far".to_string(),
        target: Target::Lines(Anchor {
            path: RepoPath::new("f90.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            excerpt: "a90".to_string(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
        body: "Lejano".to_string(),
        reply_to: None,
        made_at: CommitId::new("bbbbbbbbbbbb2222"),
    };
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![draft],
        ..Default::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    app.ui.scene.borrow_mut().resize(1600., 500.);
    app.frames(2);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("line-gutter-new-3").is_some()),
        "tall diff did not render: {:?}",
        app.error()
    );
    let line_id = {
        let state = desktop.state.borrow();
        let open = state.open.as_ref().expect("open workspace");
        let diff = open.diff.ready().expect("ready diff");
        let file = diff
            .files
            .iter()
            .position(|file| file.path.as_str() == "f90.rs")
            .expect("f90 file");
        format!(
            "line-gutter-new-{}",
            open.rows.row_of_file(file).expect("row") + 3
        )
    };
    assert!(!app.shown(&line_id));
    app.click("comments-toggle");
    settle_motion(&mut app);
    assert!(app.wait_until(|app| app.shown("comment-list-edit-far")));
    app.scroll("comments-list", 96.);
    app.click("comment-list-edit-far");
    wait_composer(&mut app, "Editar comentario · f90.rs · L1");
    assert!(
        app.wait_until(|app| app.shown(&line_id)),
        "the draft anchor row was not scrolled into view: {}",
        app.tree()
    );
    settle_motion(&mut app);
    assert_eq!(composer_value(&mut app).as_deref(), Some("Lejano"));
    let line = app.bounds(&line_id);
    let composer = app.bounds("comment-composer");
    let diff = app.bounds("diff-list");
    assert!(
        composer.y >= line.y + line.height
            && composer.y + composer.height <= diff.y + diff.height + 0.05,
        "composer {composer:?} is not inside the revealed anchor below {line:?}"
    );
    let panel = app.bounds("comments-panel-slot");
    assert!(
        composer.x + composer.width <= panel.x + 0.05,
        "composer {composer:?} overlaps the open panel {panel:?}"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn edit_composer_rechecks_its_draft_by_id_after_the_diff_changes() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let changed_patch = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,2 +1,3 @@ fn main()
 ctx
-old
+other
+added
diff --git a/src/b.rs b/src/b.rs
new file mode 100644
--- /dev/null
+++ b/src/b.rs
@@ -0,0 +1,2 @@
+one
+two
";
    let harness = base_harness(Settings::default(), move |_, snapshot| {
        let mut diff = super::code_diff();
        if snapshot == Snapshot::Refresh && count.fetch_add(1, Ordering::SeqCst) > 0 {
            diff.files = parse_git_patch(changed_patch).expect("changed fixture patch parses");
        }
        Ok(diff)
    });
    let mut harness = harness;
    let draft = line_draft("draft-loaded", 2, 3, "new", "Borrador inicial");
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![draft],
        ..Default::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|_| calls.load(Ordering::SeqCst) >= 1),
        "the initial background refresh did not finish"
    );
    assert!(
        app.wait_until(|app| app.find("comment-edit-draft-loaded").is_some()),
        "inline draft did not render: {}",
        app.tree()
    );
    app.click("comment-edit-draft-loaded");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2–L3");
    app.fill("comment-composer-input", "Editando");
    settle_motion(&mut app);

    desktop.apply(Msg::Reload);
    assert!(
        app.wait_until(|app| {
            app.error().is_none() && app.find(r#"#diff-list row 5 >> "other""#).is_some()
        }),
        "changed diff did not render: {}",
        app.tree()
    );
    assert!(
        app.shown("comment-composer"),
        "the edit composer closed after its anchor became outdated"
    );
    assert_eq!(
        composer_target(&mut app),
        "Editar comentario · src/a.rs · L2–L3"
    );
    assert_eq!(composer_value(&mut app).as_deref(), Some("Editando"));
    let diff = app.bounds("diff-list");
    let composer = app.bounds("comment-composer");
    assert!(
        composer.y > diff.y + diff.height / 2.,
        "the outdated edit stayed attached to unrelated code: {composer:?} in {diff:?}"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn drag_preview_stays_continuous_across_rows_and_clears_on_cancel() {
    let harness = code_harness(Settings::default());
    let (_, mut app) = open_shell(&harness);
    let from = app.bounds("line-gutter-new-5");
    let to = app.bounds("line-gutter-new-6");
    let list = app.find("diff-list").unwrap();
    let source = app.find("line-gutter-new-5").unwrap();
    let x = from.x + 9.;
    let y = from.y + 6.;
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.ui.dispatch(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
    });
    for (row, next) in [(from, 0.), (to, 1.), (from, 0.), (to, 1.)] {
        app.ui.dispatch(InputEvent::PointerMove {
            x: x + 7.,
            y: row.y + 7.,
        });
        app.frame();
        assert_eq!(app.find("diff-list"), Some(list));
        assert_eq!(app.find("line-gutter-new-5"), Some(source));
        assert_eq!(app.opacity("range-unified-5"), 1.);
        assert_eq!(app.opacity("range-unified-6"), next);
        assert!(!app.shown("comment-composer"));
    }
    let (outside_x, outside_y) = button_center(&mut app, "filter");
    move_pointer(&mut app, outside_x, outside_y);
    assert_eq!(app.opacity("range-unified-5"), 0.);
    assert_eq!(app.opacity("range-unified-6"), 0.);
    move_pointer(&mut app, x, to.y + 7.);
    assert_eq!(app.opacity("range-unified-6"), 1.);
    app.ui.dispatch(InputEvent::PointerCancel);
    app.settle();
    assert_eq!(app.opacity("range-unified-5"), 0.);
    assert_eq!(app.opacity("range-unified-6"), 0.);
    assert!(!app.shown("comment-composer"));
}

#[test]
fn guide_leaves_the_pending_line_comment_in_code() {
    let harness = harness_with_draft();
    let (_, mut app) = open_shell(&harness);
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    app.fill("comment-composer-input", "Conservar el comentario");
    assert_eq!(
        super::border_sides(&mut app, "comment-composer"),
        zgx::scene::Insets::all(1.)
    );
    app.click("tab-guide");
    assert!(app.wait_until(|app| app.shown("guide") && !app.shown("comment-composer")));
    app.click("comments-toggle");
    settle_motion(&mut app);
    app.click("comment-list-edit-draft-loaded");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2–L3");
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("Borrador inicial")
    );
    app.click("comment-composer-cancel");
    wait_composer_closed(&mut app);
    app.click("tab-code");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    assert!(app.shown("diff-list"));
    assert_eq!(app.opacity("range-unified-5"), 1.);
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("Conservar el comentario")
    );
}

#[test]
fn dragging_does_not_transfer_row_indices_to_another_layout() {
    use reviu_core::domain::settings::DiffLayout;
    let harness = code_harness(Settings::default());
    let (desktop, mut app) = open_shell(&harness);
    let (x, y) = button_center(&mut app, "line-gutter-new-5");
    move_pointer(&mut app, x, y);
    app.ui.dispatch(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
    });
    move_pointer(&mut app, x + 7., y + 19.);
    assert_eq!(app.opacity("range-unified-6"), 1.);
    desktop.apply(Msg::SetLayout(DiffLayout::Split));
    assert!(app.wait_until(|app| app.find("range-right-5").is_some()));
    let (x, y) = button_center(&mut app, "line-gutter-new-5");
    move_pointer(&mut app, x, y);
    assert_eq!(app.opacity("range-right-5"), 0.);
    app.ui.dispatch(InputEvent::PointerUp {
        x,
        y,
        button: PointerButton::Primary,
    });
    settle_motion(&mut app);
    assert!(!app.shown("comment-composer"));
    assert_eq!(app.error(), None);
}

#[test]
fn file_comments_save_without_lines_in_normal_and_compact_headers() {
    for compact_headers in [false, true] {
        let harness = code_harness(Settings {
            compact_headers,
            ..Settings::default()
        });
        let (desktop, mut app) = open_shell(&harness);
        if compact_headers {
            app.click(r#"#diff-sticky >> role:button "Acciones del archivo""#);
            settle_motion(&mut app);
        }
        let action = r#"#diff-sticky >> role:button "Comentar archivo""#;
        let marker = r#"role:treeitem "a.rs" >> #tree-drafts-0"#;
        assert!(
            app.shown(action),
            "compact={compact_headers} {}",
            app.tree()
        );
        let before = app.bounds(r#"role:treeitem "a.rs""#);
        app.click(action);
        wait_composer(&mut app, "Nuevo comentario · src/a.rs");
        app.fill("comment-composer-input", "   Revisa el archivo entero   ");
        app.click("comment-composer-save");
        wait_composer_closed(&mut app);
        wait_draft_count(&desktop, &mut app, 1);
        let draft = drafts_of(&desktop).remove(0);
        assert_eq!(draft.target, Target::File(RepoPath::new("src/a.rs")));
        assert_eq!(draft.body, "Revisa el archivo entero");
        wait_saved(&harness, &mut app, |review| {
            review.drafts == [draft.clone()]
        });
        assert!(app.shown(marker));
        assert_rect_close("tree row", before, app.bounds(r#"role:treeitem "a.rs""#));
        assert!(app.find(&format!("comment-card-{}", draft.id)).is_none());
        app.click("comments-toggle");
        settle_motion(&mut app);
        app.click(&format!("comment-list-edit-{}", draft.id));
        wait_composer(&mut app, "Editar comentario · src/a.rs");
        app.fill("comment-composer-input", "Texto nuevo");
        app.click("comment-composer-save");
        wait_composer_closed(&mut app);
        wait_saved(&harness, &mut app, |review| {
            review.drafts.len() == 1
                && review.drafts[0].target == draft.target
                && review.drafts[0].body == "Texto nuevo"
        });
        app.click(&format!("comment-list-delete-{}", draft.id));
        wait_draft_count(&desktop, &mut app, 0);
        assert!(!app.shown(marker));
        assert_eq!(app.error(), None);
    }
}

#[test]
fn reselecting_a_file_after_a_refresh_preserves_the_composer_body() {
    let calls = AtomicUsize::new(0);
    let harness = base_harness(Settings::default(), move |_, snapshot| {
        let mut diff = super::code_diff();
        if snapshot == Snapshot::Refresh && calls.fetch_add(1, Ordering::SeqCst) > 0 {
            diff.range.head = CommitId::new("cccccccccccc3333");
        }
        Ok(diff)
    });
    let (desktop, mut app) = open_shell(&harness);
    let action = r#"#diff-sticky >> role:button "Comentar archivo""#;
    assert!(app.wait_until(|app| app.shown(action)));
    app.click(action);
    wait_composer(&mut app, "Nuevo comentario · src/a.rs");
    app.fill("comment-composer-input", "Sigue pendiente");
    desktop.apply(Msg::Reload);
    assert!(app.wait_until(|_| {
        reviu_core::app::view::header(&desktop.state.borrow())
            .is_some_and(|header| header.head_id == "cccccccccccc")
    }));
    app.click("comment-composer-save");
    assert!(app.wait_until(|app| app.shown("notice-dismiss")));
    let panel = app.bounds("main-panel");
    let toast = app.bounds("notice-toast");
    let right_gap = panel.x + panel.width - (toast.x + toast.width);
    let bottom_gap = panel.y + panel.height - (toast.y + toast.height);
    assert!(
        (right_gap - 12.).abs() < 0.01 && (bottom_gap - 12.).abs() < 0.01,
        "the notice sits 12 pt from the panel's right and bottom edges: {right_gap} {bottom_gap}"
    );
    assert!(
        toast.width >= 356.,
        "a short notice keeps the toast's minimum width: {}",
        toast.width
    );
    assert!(drafts_of(&desktop).is_empty());
    app.click(action);
    assert_eq!(composer_value(&mut app).as_deref(), Some("Sigue pendiente"));
    app.click("comment-composer-save");
    wait_composer_closed(&mut app);
    wait_saved(&harness, &mut app, |review| {
        review.drafts.len() == 1
            && review.drafts[0].made_at == CommitId::new("cccccccccccc3333")
            && review.drafts[0].body == "Sigue pendiente"
    });
}

#[test]
fn split_copy_keeps_one_column_in_either_direction() {
    for wrap_code in [true, false] {
        split_copy_keeps_one_column(wrap_code);
    }
}

fn split_copy_keeps_one_column(wrap_code: bool) {
    let settings = Settings {
        wrap_code,
        ..Settings::default()
    };
    let harness = base_harness(settings, |_, _| {
        let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,4 @@\n-antes\n-versión anterior\n+inicio\n+\tactual 🦀\n+extra\n final\n";
        Ok(Diff {
            files: parse_git_patch(patch).unwrap(),
            ..super::code_diff()
        })
    });
    let (_, mut app) = open_shell(&harness);
    app.click("view-split");
    assert!(app.wait_until(|app| app.shown("line-gutter-old-6")));
    let right = if wrap_code {
        "\tactual 🦀\nextra"
    } else {
        "  actual 🦀\nextra"
    };
    for (side, middle) in [("old", "versión anterior"), ("new", right)] {
        let first = app.bounds(&format!("line-gutter-{side}-3"));
        let last = app.bounds(&format!("line-gutter-{side}-6"));
        let start = (first.x + first.width + 10.1, first.y + 8.);
        let end = (last.x + last.width + 86., last.y + 8.);
        let initial = if side == "old" { "antes" } else { "inicio" };
        let full = format!("{initial}\n{middle}\nfinal");
        let inner = format!("\n{middle}\n");
        // Starting after the first character run and ending before the
        // last one leaves both edge cells out of zgx's selected leaves.
        let after = (end.0, start.1);
        let before = (start.0, end.1);
        for ((x, y), (ex, ey), expected) in [
            (start, end, &full),
            (end, start, &full),
            (before, after, &inner),
            (after, before, &inner),
        ] {
            app.ui.clear_text_selection();
            let button = PointerButton::Primary;
            app.ui.dispatch(InputEvent::PointerMove { x, y });
            app.ui.dispatch(InputEvent::PointerDown { x, y, button });
            app.ui.dispatch(InputEvent::PointerMove { x: ex, y: ey });
            app.ui.dispatch(InputEvent::PointerUp {
                x: ex,
                y: ey,
                button,
            });
            assert!(app.ui.copy_selection_from(|content| {
                assert_eq!(&content.text, expected, "{side} at {y}");
                assert!(content.html.is_none());
                true
            }));
        }
    }
    let prior = app.ui.selected_text();
    app.keys("shift+Left");
    app.keys("shift+Left");
    let extended = app.ui.selected_text();
    assert_ne!(prior, extended);
    assert!(app.ui.copy_selection_from(|content| {
        assert_eq!(content.text, extended);
        true
    }));
    // Row 5 is an addition. A drag on the old side ending in its
    // placeholder must not include "extra" or a trailing empty line.
    app.ui.clear_text_selection();
    let first = app.bounds("line-gutter-old-3");
    let gap = app.bounds("line-gutter-new-5");
    let button = PointerButton::Primary;
    let (x, y) = (first.x + first.width + 10.1, first.y + 8.);
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    let (x, y) = (gap.x - 12., gap.y + 8.);
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    assert!(app.ui.copy_selection_from(|content| {
        assert_eq!(content.text, "antes\nversión anterior");
        true
    }));
    assert!(app.ui.select_all());
    assert!(app.ui.copy_selection_from(|content| {
        assert!(content.text.contains("antes\tinicio"), "{}", content.text);
        true
    }));
    assert_eq!(app.error(), None);
}

#[test]
fn a_wrapped_diff_line_continues_at_its_indentation_and_copies_leading_spaces() {
    let code = format!("let value = {};", "a".repeat(240));
    let indented = format!("    {code}");
    let patch = format!(
        "diff --git a/a.txt b/a.txt\nnew file mode 100644\n--- /dev/null\n+++ b/a.txt\n\
         @@ -0,0 +1,2 @@\n+short\n+{indented}\n"
    );
    let harness = base_harness(Settings::default(), move |_, _| {
        let mut diff = super::code_diff();
        diff.files = parse_git_patch(&patch).expect("patch");
        Ok(diff)
    });
    let (_desktop, mut app) = open_shell(&harness);
    assert!(app.wait_until(|app| app.shown("line-gutter-new-3")));
    app.frames(4);
    let bounds_of = |app: &mut TestApp, needle: &str| {
        let scene = app.ui.scene.borrow();
        let mut stack = vec![scene.root()];
        let mut found = Vec::new();
        while let Some(node) = stack.pop() {
            if let NodeKind::Text { text, .. } = scene.kind(node) {
                if text.contains(needle) {
                    found.push(scene.bounds(node));
                }
            } else if let NodeKind::RichText { text } = scene.kind(node)
                && text.text().contains(needle)
            {
                found.push(scene.bounds(node));
            }
            stack.extend(scene.children(node).iter().copied());
        }
        drop(scene);
        assert_eq!(found.len(), 1, "{needle}: {found:?}");
        found[0]
    };
    let indented_bounds = bounds_of(&mut app, "let value");
    let short_bounds = bounds_of(&mut app, "short");
    assert!(
        indented_bounds.x > short_bounds.x + 4.,
        "wrapped diff line has no hanging indent: {indented_bounds:?} vs {short_bounds:?}"
    );
    assert!(indented_bounds.height > 25., "{indented_bounds:?}");
    app.ui.clear_text_selection();
    assert!(app.ui.select_all());
    let mut copied = String::new();
    assert!(app.ui.copy_selection_from(|content| {
        copied = content.text.clone();
        true
    }));
    assert!(
        copied.contains(&indented),
        "copied without leading spaces: {copied:?}"
    );
    assert!(!copied.contains('\t'), "copied a separator tab: {copied:?}");

    app.click("view-split");
    assert!(app.wait_until(|app| app.shown("split-right-3") || app.shown("line-gutter-new-3")));
    app.frames(6);
    let right = bounds_of(&mut app, "let value");
    let right_short = bounds_of(&mut app, "short");
    assert!(
        right.x > right_short.x + 4.,
        "split wrapped line has no hanging indent: {right:?} vs {right_short:?}"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn partial_wrapped_diff_selection_copies_the_right_indent_in_either_direction() {
    let indent = "\t  \t";
    let codes = ['a', 'b', 'c', 'd', 'e', 'f'].map(|letter| letter.to_string().repeat(126));
    let [a, b, c, d, e, f] = &codes;
    let patch = format!(
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n-{indent}{a}\n-{indent}{b}\n-{indent}{c}\n+{indent}{d}\n+{indent}{e}\n+{indent}{f}\n"
    );
    let harness = base_harness(Settings::default(), move |_, _| {
        let mut diff = super::code_diff();
        diff.files = parse_git_patch(&patch).expect("patch");
        Ok(diff)
    });
    let (_, mut app) = open_shell(&harness);
    assert!(app.wait_until(|app| app.shown("line-gutter-old-5")));
    let caret = |app: &TestApp, line: &str, byte: usize| {
        let scene = app.ui.scene.borrow();
        let mut pending = vec![scene.root()];
        while let Some(node) = pending.pop() {
            if let NodeKind::Text { text, .. } = scene.kind(node)
                && text.as_str() == line
            {
                let rect = scene.text_range_rects(node, byte..byte)[0];
                return (rect.x, rect.y + rect.height / 2.);
            }
            pending.extend(scene.children(node).iter().copied());
        }
        panic!("missing code leaf beginning with {}", &line[..1]);
    };
    let drag_copy = |app: &mut TestApp, start, end, expected: &str| {
        for ((x, y), (ex, ey)) in [(start, end), (end, start)] {
            app.ui.clear_text_selection();
            let button = PointerButton::Primary;
            app.ui.dispatch(InputEvent::PointerMove { x, y });
            app.ui.dispatch(InputEvent::PointerDown { x, y, button });
            app.ui.dispatch(InputEvent::PointerMove { x: ex, y: ey });
            app.ui.dispatch(InputEvent::PointerUp {
                x: ex,
                y: ey,
                button,
            });
            assert!(app.ui.copy_selection_from(|content| {
                assert_eq!(content.text, expected);
                assert!(content.html.is_none());
                true
            }));
        }
    };
    let check = |app: &mut TestApp, lines: [&str; 3]| {
        let [first, middle, last] = lines;
        let end = caret(app, last, 5);
        for cut in [0, 3] {
            let start = caret(app, first, cut);
            let expected = format!(
                "{}{}\n{indent}{middle}\n{indent}{}",
                if cut == 0 { indent } else { "" },
                &first[cut..],
                &last[..5]
            );
            drag_copy(app, start, end, &expected);
        }
    };
    check(&mut app, [a, b, c]);
    app.click("view-split");
    assert!(app.wait_until(|app| app.shown("split-left-3") && app.shown("split-right-5")));
    check(&mut app, [a, b, c]);
    check(&mut app, [d, e, f]);
    // From the hunk heading: its text is not code, and every line keeps its indent.
    let first = app.bounds("split-left-3");
    let expected = format!("{indent}{a}\n{indent}{b}\n{indent}{}", &c[..5]);
    let heading = (caret(&app, a, 0).0, first.y - 8.);
    let end = caret(&app, c, 5);
    drag_copy(&mut app, heading, end, &expected);
    let start = caret(&app, a, 3);
    let end = caret(&app, f, 5);
    let expected = format!(
        "{}\t{indent}{d}\n{indent}{b}\t{indent}{e}\n{indent}{c}\t{indent}{}",
        &a[3..],
        &f[..5]
    );
    drag_copy(&mut app, start, end, &expected);
    assert_eq!(app.error(), None);
}

#[test]
fn changed_word_marks_continue_across_a_split_column_wrap() {
    let indent = " \t".repeat(100);
    let shared = "common".repeat(36);
    let word = "NEEDLE".repeat(34);
    let old = format!("{indent}let x = {shared} {}", "old".repeat(60));
    let new = format!("{indent}let x = {shared} {word}");
    let patch = format!(
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-{old}\n+{new}\n"
    );
    let harness = base_harness(Settings::default(), move |_, _| {
        let mut diff = super::code_diff();
        diff.files = parse_git_patch(&patch).expect("patch");
        Ok(diff)
    });
    let (_desktop, mut app) = open_shell(&harness);
    app.ui.scene.borrow_mut().resize(760., 600.);
    app.click("view-split");
    assert!(app.wait_until(|app| app.shown("split-right-3")));
    let cell = app.bounds("split-right-3");
    let scene = app.ui.scene.borrow();
    let mut stack = vec![scene.root()];
    let mut marked = None;
    while let Some(node) = stack.pop() {
        if let NodeKind::RichText { text } = scene.kind(node)
            && text.text().contains("NEEDLE")
        {
            for run in text.runs() {
                if run.background.is_some() {
                    let slice = &text.text()[run.range.clone()];
                    if slice.contains("NEEDLE") {
                        let body = scene.bounds(node);
                        let rects = scene
                            .shape_rich_text(text, Some(body.width))
                            .selection(run.range.clone());
                        marked = Some((body, rects));
                    }
                }
            }
        }
        stack.extend(scene.children(node).iter().copied());
    }
    drop(scene);
    let (body, rects) = marked.expect("changed-word mark missed NEEDLE");
    assert!(
        rects.windows(2).any(|pair| pair[0].y < pair[1].y),
        "the changed mark did not cross a visual line: {rects:?}",
    );
    assert!(body.x > cell.x + 8. && body.x <= cell.x + cell.width / 2. + 2.);
    assert_eq!(app.error(), None);
}

#[test]
fn lines_that_do_not_wrap_move_sideways_with_their_file_only() {
    let long = "x".repeat(400);
    let patch = ["a", "b"].map(|name| {
        format!(
            "diff --git a/{name}.rs b/{name}.rs\n--- a/{name}.rs\n+++ b/{name}.rs\n\
             @@ -1,2 +1,2 @@\n {name}_first\n-{name}_old\n+{name}_{long}\n"
        )
    });
    let mut harness = base_harness(Settings::default(), move |_, _| {
        Ok(Diff {
            files: parse_git_patch(&patch.concat()).unwrap(),
            ..super::code_diff()
        })
    });
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(["a", "b"]
        .map(|name| super::workspace(name, "bbbbbbbbbbbb2222"))
        .to_vec());
    let (desktop, mut app) = open_mounted(super::mount_shell_at(&harness, Some((1100., 720.))));
    app.click("view-split");
    let end = "line-gutter-new-4";
    assert!(app.wait_until(|app| app.shown(end)));
    let line = app.bounds("line-gutter-new-3").height;
    assert!(app.bounds(end).height > 2. * line);

    app.click("view-wrap");
    assert!(app.wait_until(|app| app.bounds(end).height == line));
    assert!(!desktop.state.borrow().settings.wrap_code);

    let left = |app: &mut TestApp, text: &str| app.bounds(&format!("\"{text}\"[1]")).x;
    let lefts = |app: &mut TestApp| ["a_first", "a_old", "b_first"].map(|text| left(app, text));
    let before = lefts(&mut app);
    let swipe = |app: &mut TestApp, by: f32| {
        let row = app.find("split-right-4").expect("long line");
        zgx_script::driver::wheel(&mut app.ui, row, by, 0., None);
        app.frames(2);
    };
    swipe(&mut app, 60.);
    let after = lefts(&mut app);
    assert_eq!(after[0], before[0] - 60.);
    assert_eq!(after[1], before[1] - 60.);
    assert_eq!(after[2], before[2]);

    swipe(&mut app, 10_000.);
    // A new layout holds the offset of each row to its own range.
    app.ui.scene.borrow_mut().resize(1096., 720.);
    app.frames(2);
    let text = app.bounds(&format!("\"a_{long}\""));
    let view = app.bounds("split-right-4");
    assert!(text.x + text.width <= view.x + view.width + 1.);

    app.click("workspace-b");
    assert!(app.wait_until(|app| app.error().is_none() && app.text("workspace-title") == "b"));
    assert!(app.wait_until(|app| app.shown(end)));
    app.frames(3);
    assert_eq!(
        lefts(&mut app),
        before,
        "another workspace starts at its left"
    );

    app.click("view-wrap");
    assert!(app.wait_until(|app| app.bounds(end).height > 2. * line));
    assert_eq!(app.error(), None);
}

#[test]
fn split_copy_with_both_ends_outside_the_mounted_rows() {
    let patch = format!(
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,200 +1,200 @@\n{}{}",
        (1..=200).map(|i| format!("-old{i}\n")).collect::<String>(),
        (1..=200).map(|i| format!("+new{i}\n")).collect::<String>(),
    );
    let harness = base_harness(Settings::default(), move |_, _| {
        Ok(Diff {
            files: parse_git_patch(&patch).unwrap(),
            ..super::code_diff()
        })
    });
    for (side, end, empty_start) in [
        ("old", "old", false),
        ("new", "new", false),
        ("new", "new", true),
        ("old", "new", false),
        ("new", "old", false),
    ] {
        let (_, mut app) = open_shell(&harness);
        app.click("view-split");
        assert!(app.wait_until(|app| app.shown("line-gutter-old-3")));
        let first = app.bounds(&format!("line-gutter-{side}-3"));
        let (x, y) = (
            first.x + first.width + if empty_start { 86. } else { 10.5 },
            first.y + 8.,
        );
        let button = PointerButton::Primary;
        app.ui.dispatch(InputEvent::PointerMove { x, y });
        app.ui.dispatch(InputEvent::PointerDown { x, y, button });
        let target = app.bounds(&format!("line-gutter-{end}-3"));
        let (x, y) = (target.x + target.width + 90., y + 19. * 20.);
        app.ui.dispatch(InputEvent::PointerMove { x, y });
        app.frame();
        for _ in 0..15 {
            app.scroll("diff-list", 152.);
            app.frame();
            app.ui.dispatch(InputEvent::PointerMove { x, y });
            app.frame();
        }
        app.ui.dispatch(InputEvent::PointerUp { x, y, button });
        app.frames(3);
        app.scroll("diff-list", -1140.);
        app.frames(3);
        assert!(app.find("line-gutter-old-3").is_none());
        assert!(app.find("line-gutter-old-143").is_none());
        if side != end {
            let native = app.ui.selected_text();
            assert!(app.ui.copy_selection_from(|content| {
                assert_eq!(content.text, native);
                true
            }));
            continue;
        }
        let mut expected = (1..=141)
            .map(|i| format!("{side}{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        if empty_start {
            expected = expected.trim_start_matches("new1").to_owned();
        }
        assert!(app.ui.copy_selection_from(|content| {
            assert_eq!(content.text, expected);
            true
        }));
    }
}

#[test]
fn split_copy_keeps_a_parked_suffix_when_the_visible_end_is_empty() {
    let patch = format!(
        "diff --git a/a.txt b/a.txt\ndeleted file mode 100644\n--- a/a.txt\n+++ /dev/null\n@@ -1,200 +0,0 @@\n{}",
        (1..=200)
            .map(|i| format!("-\t  before{i}\n"))
            .collect::<String>(),
    );
    let harness = base_harness(Settings::default(), move |_, _| {
        Ok(Diff {
            files: parse_git_patch(&patch).unwrap(),
            ..super::code_diff()
        })
    });
    let (_, mut app) = open_shell(&harness);
    app.click("view-split");
    assert!(app.wait_until(|app| app.shown("line-gutter-old-3")));
    let first = app.bounds("line-gutter-old-3");
    let (x, y) = (first.x + first.width + 57., first.y + 8.);
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    let (x, y) = (first.x + first.width + 10.1, y + 19. * 20.);
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.frame();
    app.scroll("diff-list", 19. * 120.);
    app.frames(3);
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    app.frames(3);
    assert!(app.find("line-gutter-old-3").is_none());
    assert!(app.shown("line-gutter-old-143"));
    let native = app.ui.selected_text();
    let suffix = native.lines().next().expect("first suffix");
    assert!(!suffix.is_empty() && "before1".ends_with(suffix));
    assert!(app.ui.copy_selection_from(|content| {
        assert_eq!(content.text.lines().next(), Some(suffix));
        assert_eq!(content.text.lines().nth(1), Some("\t  before2"));
        assert!(content.text.ends_with("\t  before140\n"));
        true
    }));
}

#[test]
fn file_actions_stay_inside_the_diff_at_minimum_width() {
    for compact_headers in [false, true] {
        let harness = code_harness(Settings {
            compact_headers,
            ..Settings::default()
        });
        let (_, mut app) = super::mount_shell_at(&harness, Some((760., 500.)));
        app.ui.scene.borrow_mut().resize(760., 500.);
        assert!(app.wait_until(|app| app.shown("workspace-a")));
        app.click("workspace-a");
        assert!(app.wait_until(|app| app.shown("diff-list")));
        let list = app.bounds("diff-list");
        for parent in ["#diff-sticky", "#diff-list row 1"] {
            let action = if compact_headers {
                r#"role:button "Acciones del archivo""#
            } else {
                r#"role:checkbox "Marcar como visto""#
            };
            let rect = app.bounds(&format!("{parent} >> {action}"));
            assert!(
                rect.width >= 14. && rect.x + rect.width <= list.x + list.width,
                "{parent}: {rect:?} in {list:?}"
            );
        }
    }
}

#[test]
fn tree_and_header_share_the_seen_checkbox_and_toggle_once() {
    for compact_headers in [false, true] {
        let harness = code_harness(Settings {
            compact_headers,
            ..Settings::default()
        });
        let (desktop, mut app) = open_shell(&harness);
        let tree = r#"role:treeitem "a.rs" >> role:checkbox"#;
        let header = r#"#diff-sticky >> role:checkbox "Marcar como visto""#;
        let node = app.find(header).expect("header checkbox");
        app.ui.input.focus(&app.ui.scene, Some(node));
        settle_motion(&mut app);
        assert_eq!(app.ui.input.focused(), Some(node));
        app.ui.dispatch(InputEvent::KeyDown {
            key: zgx::input::Key::Space,
            modifiers: Modifiers::default(),
            repeat: false,
        });
        app.frames(2);
        assert!(desktop.state.borrow().workspaces[0].review.seen.is_empty());
        app.keys("Tab");
        app.ui.dispatch(InputEvent::KeyUp {
            key: zgx::input::Key::Space,
            modifiers: Modifiers::default(),
        });
        app.frames(2);
        assert!(desktop.state.borrow().workspaces[0].review.seen.is_empty());
        app.ui.input.focus(&app.ui.scene, Some(node));
        settle_motion(&mut app);
        assert!(app.shown(tree) && app.shown(header));
        let name = r#"role:treeitem "a.rs" >> "a.rs""#;
        let before = app.bounds(name);
        for id in [tree, header] {
            let rect = app.bounds(id);
            assert_eq!((rect.width, rect.height), (14., 14.));
        }
        if compact_headers {
            app.keys("space");
        } else {
            app.click(header);
        }
        wait_saved(&harness, &mut app, |review| review.seen.len() == 1);
        assert_rect_close("seen file name", before, app.bounds(name));
        app.click(tree);
        wait_saved(&harness, &mut app, |review| review.seen.is_empty());
        assert_eq!(app.ui.input.focused(), app.find(tree));
        app.keys("space");
        wait_saved(&harness, &mut app, |review| review.seen.len() == 1);
        assert_rect_close("seen file name", before, app.bounds(name));
        assert_eq!(app.error(), None);
    }
}

#[test]
fn the_seen_checkbox_updates_without_motion_or_remounting() {
    let harness = code_harness(Settings::default());
    let (_, mut app) = open_shell(&harness);
    let header = r#"#diff-sticky >> role:checkbox "Marcar como visto""#;
    let tree = r#"role:treeitem "a.rs" >> role:checkbox"#;
    let node = app.find(header).expect("header checkbox");
    let place = app.bounds(tree);
    let rest = (box_fill(&mut app, header), box_fill(&mut app, tree));

    for (how, marked) in [("click", true), ("key", false), ("tree", true)] {
        match how {
            "click" => super::click_to_first_paint(&mut app, header),
            "key" => app.keys("v"),
            _ => super::click_to_first_paint(&mut app, tree),
        }
        for checkbox in [header, tree] {
            let root = app
                .find(checkbox)
                .unwrap_or_else(|| panic!("{how}: {checkbox}"));
            let scene = app.ui.scene.borrow();
            let mut nodes = vec![root];
            let mut has_glyph = false;
            while let Some(node) = nodes.pop() {
                assert!(
                    scene.clip_inset(node).is_none(),
                    "{how}: animated check clip"
                );
                has_glyph |= matches!(scene.kind(node), NodeKind::Svg(_));
                nodes.extend_from_slice(scene.children(node));
            }
            assert_eq!(has_glyph, marked, "{how}: wrong glyph on first paint");
        }
        let fill = (box_fill(&mut app, header), box_fill(&mut app, tree));
        if how == "key" {
            assert_eq!(fill, rest);
        } else {
            assert_ne!(fill, rest);
        }
        app.frames(5);
        assert_eq!((box_fill(&mut app, header), box_fill(&mut app, tree)), fill);
        assert_eq!(app.find(header), Some(node));
        assert_eq!(app.bounds(tree), place);
    }
    assert_eq!(app.error(), None);
}

#[test]
fn a_fold_keeps_inline_draft_paint_but_not_its_actions() {
    let mut harness = code_harness(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![Comment {
            id: "fold-draft".to_string(),
            target: Target::Lines(Anchor {
                path: RepoPath::new("src/a.rs"),
                side: Side::New,
                start: 2,
                end: 3,
                excerpt: "new".to_string(),
                following_lines: Vec::new(),
                context_base: None,
                old_path: None,
            }),
            body: "Borrador en el diff".to_string(),
            reply_to: None,
            made_at: CommitId::new("bbbbbbbbbbbb2222"),
        }],
        ..Default::default()
    });
    let (_, mut app) = open_shell(&harness);
    assert!(app.wait_until(|app| app.shown("comment-card-fold-draft")));
    super::click_to_first_paint(&mut app, r#"#diff-sticky >> role:checkbox"#);
    let fold = "diff-collapsing-body";
    assert!(
        super::painted_texts(&app, fold)
            .iter()
            .any(|text| text == "Borrador en el diff")
    );
    assert!(app.handle.find("comment-edit-fold-draft").is_none());
    assert_eq!(app.error(), None);
}

#[test]
fn an_unreadable_review_blocks_both_seen_checkboxes() {
    let mut harness = code_harness(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Err("unreadable".to_string());
    let (desktop, mut app) = open_shell(&harness);
    for id in [
        r#"role:treeitem "a.rs" >> role:checkbox"#,
        "#diff-sticky >> role:checkbox",
    ] {
        assert!(app.shown(id));
        let node = app.find(id).expect("checkbox");
        assert!(!app.ui.input.is_enabled(&app.ui.scene.borrow(), node));
        app.click(id);
        app.frames(2);
        assert!(desktop.state.borrow().workspaces[0].review.seen.is_empty());
    }
    assert!(harness.reviews.saved.lock().expect("saved").is_empty());
    assert_eq!(app.error(), None);
}

fn refresh_tick(desktop: &Rc<Desktop>, app: &mut TestApp) {
    let desktop = desktop.clone();
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    app.executor.borrow_mut().spawn(async move {
        desktop.refresh_once(0).await;
        finished.set(true);
    });
    assert!(app.wait_until(|_| done.get()));
}
#[test]
fn refresh_keeps_unsubmitted_text_accessible_after_workspace_removal_until_cancel() {
    let harness = code_harness(Settings::default());
    let (desktop, mut app) = open_shell(&harness);
    assert!(app.wait_until(
        |app| app.find("line-gutter-new-5").is_some() && desktop.diff_started.get().is_none()
    ));
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    app.fill("comment-composer-input", "Todavía estoy escribiendo");
    let mut removed = code_harness(Settings::default());
    Arc::get_mut(&mut removed.vcs)
        .expect("unique vcs")
        .workspaces = Ok(vec![]);
    desktop.ports.replace(Arc::new(removed.ports()));
    refresh_tick(&desktop, &mut app);
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("Todavía estoy escribiendo")
    );
    app.click("comment-composer-cancel");
    wait_composer_closed(&mut app);
    refresh_tick(&desktop, &mut app);
    assert_eq!(
        desktop.state.borrow().route,
        reviu_core::app::state::Route::Home
    );
}

#[test]
fn a_refreshed_head_revalidates_the_selected_gutter_highlight() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let harness = base_harness(Settings::default(), move |_, snapshot| {
        let mut diff = super::code_diff();
        if snapshot == Snapshot::Refresh && count.fetch_add(1, Ordering::SeqCst) > 0 {
            diff.range.head = CommitId::new("cccccccccccc3333");
        }
        Ok(diff)
    });
    let (desktop, mut app) = open_shell(&harness);
    assert!(app.wait_until(
        |app| app.find("line-gutter-new-5").is_some() && desktop.diff_started.get().is_none()
    ));
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    assert_eq!(app.opacity("range-unified-5"), 1.);
    app.click("comment-composer-cancel");
    wait_composer_closed(&mut app);
    refresh_tick(&desktop, &mut app);
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .and_then(|open| open.diff.ready())
            .is_some_and(|diff| diff.range.head == CommitId::new("cccccccccccc3333"))
    }));
    assert!(app.wait_until(|app| app.find("line-gutter-new-5").is_some()));
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    assert_eq!(app.opacity("range-unified-5"), 1.);
    assert_eq!(app.error(), None);
}

#[test]
fn refresh_waits_until_save_before_changing_a_composers_revision() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let harness = base_harness(Settings::default(), move |_, snapshot| {
        let mut diff = super::code_diff();
        if snapshot == Snapshot::Refresh && count.fetch_add(1, Ordering::SeqCst) > 0 {
            diff.range.head = CommitId::new("cccccccccccc3333");
        }
        Ok(diff)
    });
    let (desktop, mut app) = open_shell(&harness);
    assert!(app.wait_until(
        |app| app.find("line-gutter-new-5").is_some() && desktop.diff_started.get().is_none()
    ));
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    app.fill("comment-composer-input", "Mi comentario");
    refresh_tick(&desktop, &mut app);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    app.click("comment-composer-save");
    wait_draft_count(&desktop, &mut app, 1);
    wait_composer_closed(&mut app);
    refresh_tick(&desktop, &mut app);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(drafts_of(&desktop)[0].body, "Mi comentario");
}

#[test]
fn the_review_note_takes_one_line_grows_with_its_content_and_caps_at_today_height() {
    let harness = harness_with_drafts(vec![]);
    let (_desktop, mut app) = open_shell(&harness);
    app.click("comments-toggle");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("review-note")
                && app.bounds("review-note").height > 0.
        }),
        "review note did not show: {:?}",
        app.error()
    );
    for _ in 0..10 {
        app.frames(1);
    }
    let collapsed = app.bounds("review-note");
    assert!(
        collapsed.height < 44.,
        "an empty unfocused note should take one line: {collapsed:?}"
    );
    let below = app.bounds("comments-list");
    app.click("review-note");
    app.frames(2);
    let focused = app.bounds("review-note");
    let below_after = app.bounds("comments-list");
    assert!(
        below_after.y - below.y <= (focused.height - collapsed.height).max(0.) + 0.5,
        "clicking the note moved what is below more than its growth: {collapsed:?} {focused:?} {below:?} {below_after:?}"
    );
    app.fill("review-note", "uno\ndos\ntres\ncuatro\ncinco");
    assert!(
        app.wait_until(|app| app.bounds("review-note").height >= 71.5),
        "growing note did not reach today's height: {:?}",
        app.bounds("review-note")
    );
    app.frames(10);
    assert!(app.bounds("review-note").height <= 72.5);
}

#[test]
fn comments_panel_keeps_the_note_in_the_header_and_withdraws_a_guide_draft() {
    let mut harness = code_harness(Settings::default());
    let initial = Comment {
        id: "draft-loaded".to_string(),
        target: Target::Lines(Anchor {
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 2,
            end: 3,
            excerpt: "new".to_string(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
        body: "Borrador inicial".to_string(),
        reply_to: None,
        made_at: CommitId::new("bbbbbbbbbbbb2222"),
    };
    let guide_draft = Comment {
        id: "guide-1".to_string(),
        target: Target::Guide {
            point: "fecha-de-alta".to_string(),
            title: "La tarjeta decía una fecha equivocada".to_string(),
        },
        body: "Falta el caso".to_string(),
        reply_to: None,
        made_at: CommitId::new("bbbbbbbbbbbb2222"),
    };
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![initial, guide_draft],
        ..WorkspaceReview::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    app.click("comments-toggle");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.find("review-preview").is_none()
                && app.text("comment-excerpt-draft-loaded") == "new"
                && app.shown("comment-list-card-guide-1")
                && app.texts().iter().any(|text| text == "rev bbbbbbbbbbbb")
        }),
        "the panel did not show the grouped comments: {}",
        app.tree()
    );
    for _ in 0..30 {
        if !app.clock.wants_frame() {
            break;
        }
        app.frame();
    }

    let note = app.find("review-note").unwrap();
    let header = app.find("comments-header").unwrap();
    assert!(
        app.ui
            .scene
            .borrow()
            .ancestors(note)
            .any(|node| node == header)
    );
    app.fill("review-note", "Mirar el borde");
    wait_saved(&harness, &mut app, |review| {
        review.note == "Mirar el borde" && review.drafts.len() == 2
    });
    app.click("comment-list-delete-guide-1");
    wait_saved(&harness, &mut app, |review| {
        review.note == "Mirar el borde"
            && review.drafts.len() == 1
            && review.drafts[0].id == "draft-loaded"
            && review.drafts[0].body == "Borrador inicial"
    });
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && !app.shown("comment-list-card-guide-1")
                && app.shown("comment-list-card-draft-loaded")
        }),
        "withdrawing a guide draft dropped the rest of the review: {}",
        app.tree()
    );
    let Some(input) = app.find("review-note") else {
        panic!("review note field missing: {}", app.tree());
    };
    assert_eq!(
        first_value(&app.ui, input).as_deref(),
        Some("Mirar el borde")
    );
    assert_eq!(drafts_of(&desktop)[0].body, "Borrador inicial");
    assert_eq!(app.error(), None);
}

fn type_a_note(app: &mut TestApp) {
    app.click("comments-toggle");
    assert!(app.wait_until(|app| app.shown("review-note")));
    settle_motion(app);
    app.fill("review-note", "Mirar el borde");
}

#[test]
fn a_note_still_being_typed_is_saved_when_the_reader_leaves_or_the_workspace_moves() {
    for moved in [false, true] {
        let harness = harness_with_drafts(vec![]);
        let (desktop, mut app) = open_shell(&harness);
        type_a_note(&mut app);
        assert_eq!(desktop.state.borrow().workspaces[0].review.note, "");
        if moved {
            app.frames(1);
            let (repo, mut listed) = {
                let state = desktop.state.borrow();
                let repo = state.repo.ready().unwrap().clone();
                (repo, state.workspaces.clone())
            };
            listed[0].workspace.path = "/repo/moved".into();
            let msg = desktop.guard_reload_listing(Msg::RepoLoaded(Ok((repo, listed))));
            desktop.apply(msg);
        } else {
            desktop.apply(Msg::GoHome);
        }
        wait_saved(&harness, &mut app, |review| review.note == "Mirar el borde");
        desktop.shutdown();
    }
}

#[test]
fn a_note_held_by_an_unreadable_review_asks_before_closing_and_blocks_nothing_else() {
    let harness = harness_with_drafts(vec![]);
    let (desktop, mut app) = open_shell(&harness);
    let closed = Rc::new(std::cell::Cell::new(None));
    let (weak, seen) = (Rc::downgrade(&desktop), closed.clone());
    desktop.on_request_close(move || seen.set(weak.upgrade().map(|d| d.close_requested())));
    type_a_note(&mut app);
    desktop.state.borrow_mut().workspaces[0].review_error = Some("unreadable".into());
    desktop.apply(Msg::GoHome);
    assert!(app.wait_until(|_| !desktop.unsaved_text()));
    assert_eq!(
        desktop.state.borrow().workspaces[0].review.note,
        "Mirar el borde"
    );
    assert!(!desktop.has_unsaved_feedback(), "projects can change");
    assert!(!desktop.close_requested());
    assert!(desktop.state.borrow().asks_before_closing());
    desktop.close_anyway();
    assert_eq!(closed.get(), Some(true));
    desktop.shutdown();
}

#[test]
fn editing_a_draft_below_viewport_content_reveals_the_composer_bottom() {
    let body = "Borrador muy largo ".repeat(300);
    let harness = harness_with_drafts(vec![line_draft("long", 2, 3, "new", &body)]);
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("comments-toggle").is_some()),
        "workspace did not render: {:?}",
        app.error()
    );
    assert!(app.wait_until(|app| app.shown("comment-edit-long")));
    app.click("comment-edit-long");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2–L3");
    settle_motion(&mut app);
    assert!(
        app.find("#diff-list >> #comment-composer").is_some(),
        "composer was not inline in its row: {}",
        app.tree()
    );
    let diff = app.bounds("diff-list");
    let composer = app.bounds("comment-composer");
    let gap = diff.y + diff.height - (composer.y + composer.height);
    assert!(
        (-0.05..=20.).contains(&gap),
        "composer bottom {} was not revealed inside viewport {} while draft content filled it: {composer:?} {diff:?}",
        composer.y + composer.height,
        diff.y + diff.height
    );
    assert!(composer.y >= diff.y && composer.y < diff.y + diff.height);
    assert_eq!(composer_count(&app), 1);
    assert_eq!(app.error(), None);
}

#[test]
fn inline_edit_moves_the_rows_below_with_the_composer_in_both_directions() {
    let (_desktop, mut app) = open_shell(&harness_with_draft());
    let card = "comment-card-draft-loaded";
    let next = "#diff-list row 7";
    assert!(app.wait_until(|app| app.shown(card) && app.shown(next)));
    let closed = app.bounds(next).y;
    let anchor = app.bounds(card).y;

    let sample = |app: &mut TestApp| {
        let mut frames = Vec::new();
        while app.clock.wants_frame() && frames.len() < 40 {
            app.frame();
            frames.push((app.bounds(next).y, app.opacity("comment-composer")));
            assert_close("saved comment card moved", anchor, app.bounds(card).y);
        }
        assert!(!app.clock.wants_frame());
        assert!(
            frames
                .iter()
                .any(|&(_, opacity)| (0.1..0.9).contains(&opacity))
        );
        frames
    };

    app.click("comment-edit-draft-loaded");
    let opening = sample(&mut app);
    let opened = app.bounds(next).y;
    assert!(opened - closed > 100.);
    app.click("comment-composer-cancel");
    let closing = sample(&mut app);
    for (y, opacity) in opening.into_iter().chain(closing) {
        assert_close(
            "next row did not follow the editor",
            closed + (opened - closed) * opacity,
            y,
        );
    }
    assert_close("closed row position", closed, app.bounds(next).y);

    app.click("comment-edit-draft-loaded");
    settle_motion(&mut app);
    app.click("comment-composer-cancel");
    app.frames(3);
    let reversing = app.bounds(next).y;
    assert!(reversing > closed && reversing < opened);
    app.click("comment-edit-draft-loaded");
    assert_close("reopening jumped", reversing, app.bounds(next).y);
    settle_motion(&mut app);
    assert_close("reopened row position", opened, app.bounds(next).y);

    app.ui.theme().set_system_preferences(SystemPreferences {
        reduced_motion: true,
        ..Default::default()
    });
    app.click("comment-composer-cancel");
    assert_close("reduced motion close", closed, app.bounds(next).y);
    app.click("comment-edit-draft-loaded");
    assert_close("reduced motion open", opened, app.bounds(next).y);
    assert!(!app.clock.wants_frame());
    assert_eq!(app.error(), None);
}

#[test]
fn wheeling_the_diff_discards_a_queued_composer_reveal() {
    let harness = base_harness(Settings::default(), |_, _| Ok(super::tall_diff("a", 160)));
    let (desktop, mut app) = open_shell(&harness);
    assert!(app.wait_until(|app| app.shown("line-gutter-new-3")));
    app.click("line-gutter-new-3");
    wait_composer(&mut app, "Nuevo comentario · f00.rs · L1");
    let diff = app.bounds("diff-list");
    let row = "#diff-list row 10";
    let before = app.bounds(row).y;
    let session = 10;
    desktop.apply(Msg::SetComposerSession {
        session: Some(session),
    });
    desktop.apply(Msg::ScrollToComposer {
        row: 2,
        session,
        delta: 75.,
    });
    app.ui.dispatch(InputEvent::Scroll {
        x: diff.x + diff.width / 2.,
        y: diff.y + diff.height - 30.,
        delta_x: 0.,
        delta_y: 40.,
    });
    app.frame();
    assert_close(
        "only wheel input should scroll",
        before - 40.,
        app.bounds(row).y,
    );
    assert!(
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.scroll_to.is_none())
    );
    assert_eq!(app.error(), None);
}

#[test]
fn guide_round_trip_does_not_restart_a_composer_reveal_cancelled_by_wheel() {
    let harness = base_harness(Settings::default(), |_, _| Ok(super::tall_diff("a", 30)));
    let (_desktop, mut app) = open_shell(&harness);
    let anchor = "line-gutter-new-27";
    assert!(app.wait_until(|app| app.shown(anchor)));
    app.scroll("diff-list", 180.);
    app.frames(2);
    app.click(anchor);
    app.frames(2);
    assert!((0.1..0.9).contains(&app.opacity("comment-composer")));
    app.scroll("diff-list", -20.);
    wait_composer(&mut app, "Nuevo comentario · f08.rs · L1");
    let before = app.bounds(anchor).y;
    let composer = app.bounds("comment-composer");
    let diff = app.bounds("diff-list");
    assert!(composer.y + composer.height > diff.y + diff.height + 1.);

    app.click("tab-guide");
    assert!(app.wait_until(|app| app.shown("guide")));
    app.click("tab-code");
    wait_composer(&mut app, "Nuevo comentario · f08.rs · L1");
    assert_close(
        "returning to Code restarted the reveal",
        before,
        app.bounds(anchor).y,
    );
    assert_eq!(app.error(), None);
}

#[test]
fn diff_shortcuts_open_and_resize_a_comment_and_toggle_its_panel() {
    let harness = code_harness(Settings::default());
    let (_desktop, mut app) = open_shell(&harness);
    app.ui.input.focus(&app.ui.scene, None);
    app.keys("c");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L1");
    app.fill("comment-composer-input", "Texto");
    app.keys("shift+j");
    assert_eq!(
        composer_target(&mut app),
        "Nuevo comentario · src/a.rs · L1"
    );

    app.ui.input.focus(&app.ui.scene, None);
    app.keys("shift+j");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L1–L2");
    assert_eq!(composer_value(&mut app).as_deref(), Some("Texto"));
    app.ui.input.focus(&app.ui.scene, None);
    app.keys("shift+k");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L1");
    app.ui.input.focus(&app.ui.scene, None);
    app.keys("shift+c");
    assert!(app.wait_until(|app| app.shown("comments-list")));
    app.keys("shift+c");
    assert!(app.wait_until(|app| !app.shown("comments-list")));

    app.ui.input.focus(&app.ui.scene, None);
    app.keys("3");
    assert!(
        app.wait_until(|app| !app.shown("code-ready")),
        "{}",
        app.tree()
    );
    app.keys("shift+c");
    assert!(app.wait_until(|app| app.shown("comments-list")));
}

#[test]
fn closing_a_diff_composer_keeps_only_unsubmitted_text_at_its_place() {
    let harness = harness_with_draft();
    let (_desktop, mut app) = open_shell(&harness);
    assert!(app.wait_until(|app| app.shown("line-gutter-new-5")));
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    app.keys("Escape");
    wait_composer_closed(&mut app);
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    assert_eq!(composer_value(&mut app).as_deref(), Some(""));

    app.fill("comment-composer-input", "  Texto sin guardar  ");
    app.keys("Escape");
    wait_composer_closed(&mut app);
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("  Texto sin guardar  ")
    );

    app.click("comment-composer-cancel");
    wait_composer_closed(&mut app);
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Nuevo comentario · src/a.rs · L2");
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("  Texto sin guardar  ")
    );
}

#[test]
fn switching_resizing_and_closing_a_diff_comment_keeps_text_at_its_place() {
    let mut failures = Vec::new();
    for (action, origin, destination) in [
        ("open", "", ""),
        ("open", "Borrador de origen", ""),
        ("open", "", "Borrador de destino"),
        ("open", "Borrador de origen", "Borrador de destino"),
        ("resize", "", ""),
        ("resize", "Borrador de origen", ""),
        ("resize", "", "Borrador de destino"),
        ("resize", "Borrador de origen", "Borrador de destino"),
    ] {
        let (_, mut app) = open_shell(&code_harness(Settings::default()));
        let first = "line-gutter-new-5";
        let second = "line-gutter-new-6";
        let show_destination = |app: &mut TestApp| {
            if action == "resize" {
                app.drag(first, second);
            } else {
                app.click(second);
            }
        };
        let destination_label = if action == "resize" { "L2–L3" } else { "L3" };
        let show = |app: &mut TestApp, line: &str| {
            wait_composer(app, &format!("Nuevo comentario · src/a.rs · {line}"));
        };
        if !destination.is_empty() {
            show_destination(&mut app);
            show(&mut app, destination_label);
            app.fill("comment-composer-input", destination);
            app.keys("Escape");
            wait_composer_closed(&mut app);
        }
        app.click(first);
        show(&mut app, "L2");
        if !origin.is_empty() {
            app.fill("comment-composer-input", origin);
        }
        let resized = action == "resize" && destination.is_empty();
        let expected_target = if action == "open" || resized {
            destination_label
        } else {
            "L2"
        };
        let expected_body = if action == "open" {
            destination
        } else {
            origin
        };
        if action == "open" {
            app.click(second);
        } else {
            app.ui.input.focus(&app.ui.scene, None);
            app.keys("shift+j");
        }
        app.frames(3);
        let expected = format!("Nuevo comentario · src/a.rs · {expected_target}");
        let actual = (
            composer_target(&mut app),
            composer_value(&mut app).unwrap_or_default(),
        );
        if actual != (expected.clone(), expected_body.to_owned()) {
            failures.push(format!("{action} ({origin:?}, {destination:?}): {actual:?}, expected ({expected:?}, {expected_body:?})"));
        }
        app.click("comment-composer-cancel");
        wait_composer_closed(&mut app);
        app.click(first);
        show(&mut app, "L2");
        let expected_origin = if resized { "" } else { origin };
        if composer_value(&mut app).as_deref() != Some(expected_origin) {
            failures.push(format!(
                "{action} ({origin:?}, {destination:?}): origin was not preserved"
            ));
        }
        app.keys("Escape");
        wait_composer_closed(&mut app);
        show_destination(&mut app);
        show(&mut app, destination_label);
        let expected_destination = if resized { origin } else { destination };
        if composer_value(&mut app).as_deref() != Some(expected_destination) {
            failures.push(format!(
                "{action} ({origin:?}, {destination:?}): destination was not preserved"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_refresh_keeps_parked_text_only_where_the_anchor_still_matches() {
    for (change, expected) in [("unchanged", "Pendiente"), ("changed", "")] {
        let calls = Arc::new(AtomicUsize::new(0));
        let harness = base_harness(Settings::default(), move |_, snapshot| {
            let mut diff = super::code_diff();
            if snapshot == Snapshot::Refresh && calls.fetch_add(1, Ordering::SeqCst) > 0 {
                diff.range.head = CommitId::new("cccccccccccc3333");
                if change == "changed" {
                    let line = diff
                        .files
                        .iter_mut()
                        .find(|f| f.path.as_str() == "src/a.rs")
                        .unwrap()
                        .hunks
                        .iter_mut()
                        .flat_map(|h| &mut h.lines)
                        .find(|l| l.new_no == Some(2))
                        .unwrap();
                    line.text = "different".into();
                }
            }
            Ok(diff)
        });
        let (desktop, mut app) = open_shell(&harness);
        let gutter = "line-gutter-new-5";
        let label = "Nuevo comentario · src/a.rs · L2";
        app.click(gutter);
        wait_composer(&mut app, label);
        app.fill("comment-composer-input", "Pendiente");
        app.keys("Escape");
        wait_composer_closed(&mut app);
        refresh_tick(&desktop, &mut app);
        assert!(app.wait_until(|_| {
            reviu_core::app::view::header(&desktop.state.borrow())
                .is_some_and(|header| header.head_id == "cccccccccccc")
        }));
        assert_eq!(
            desktop.state.borrow().comment_buffers.has_diff_buffers(),
            !expected.is_empty(),
            "{change}"
        );
        app.click(gutter);
        wait_composer(&mut app, label);
        assert_eq!(
            composer_value(&mut app).as_deref(),
            Some(expected),
            "{change}"
        );
    }
}

#[test]
fn composer_exit_animation_keeps_exactly_one_copy() {
    let harness = harness_with_draft();
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("line-gutter-new-5").is_some()),
        "workspace did not render: {:?}",
        app.error()
    );
    app.click("line-gutter-new-5");
    wait_composer_mount(&mut app, "Nuevo comentario · src/a.rs · L2");
    for frame in 0..20 {
        assert_eq!(
            composer_count(&app),
            1,
            "opening frame {frame}: {}",
            app.tree()
        );
        app.frame();
        if !app.clock.wants_frame() {
            break;
        }
    }
    settle_motion(&mut app);
    assert_eq!(composer_count(&app), 1);
    app.keys("Escape");
    assert!(app.clock.wants_frame(), "closing composer did not animate");
    let mut saw_intermediate = false;
    for frame in 0..40 {
        let opacity = app.opacity("comment-composer");
        if opacity > 0. && opacity < 1. {
            saw_intermediate = true;
        }
        assert_eq!(
            composer_count(&app),
            1,
            "inline closing frame {frame} rendered a duplicate composer: {}",
            app.tree()
        );
        if !app.clock.wants_frame() {
            break;
        }
        app.frame();
    }
    assert!(
        saw_intermediate,
        "closing animation was not observed: {}",
        app.tree()
    );
    settle_motion(&mut app);
    assert_eq!(composer_count(&app), 1);
    assert!(!app.shown("comment-composer"));

    app.click("comments-toggle");
    settle_motion(&mut app);
    let viewport = app.ui.runtime.signal((760., 500.));
    app.host.window_size(viewport);
    app.ui.scene.borrow_mut().resize(760., 500.);
    app.frames(2);
    assert!(app.wait_until(|app| app.shown("comment-list-edit-draft-loaded")));
    app.scroll("comments-list", 96.);
    app.click("comment-list-edit-draft-loaded");
    wait_composer(&mut app, "Editar comentario · src/a.rs · L2–L3");
    settle_motion(&mut app);
    assert_eq!(composer_count(&app), 1);
    app.ui.scene.borrow_mut().resize(1600., 900.);
    for frame in 0..6 {
        app.frame();
        assert_eq!(
            composer_count(&app),
            1,
            "inline switch frame {frame} rendered a duplicate composer: {}",
            app.tree()
        );
    }
    app.ui.scene.borrow_mut().resize(760., 500.);
    for frame in 0..6 {
        app.frame();
        assert_eq!(
            composer_count(&app),
            1,
            "docked switch frame {frame} rendered a duplicate composer: {}",
            app.tree()
        );
    }
    assert_eq!(
        app.ui.input.focused(),
        app.find("comment-composer-input"),
        "focus should follow the editor when it docks again"
    );
    app.keys("Escape");
    assert!(
        app.clock.wants_frame(),
        "docked closing composer did not animate"
    );
    let mut saw_docked = false;
    for frame in 0..40 {
        let opacity = app.opacity("comment-composer");
        if opacity > 0. && opacity < 1. {
            saw_docked = true;
        }
        assert_eq!(
            composer_count(&app),
            1,
            "docked closing frame {frame} rendered a duplicate composer: {}",
            app.tree()
        );
        if !app.clock.wants_frame() {
            break;
        }
        app.frame();
    }
    assert!(
        saw_docked,
        "docked closing animation was not observed: {}",
        app.tree()
    );
    settle_motion(&mut app);
    assert_eq!(composer_count(&app), 1);
    assert!(!app.shown("comment-composer"));
    assert_eq!(app.error(), None);
}

#[test]
fn marking_an_earlier_file_seen_does_not_re_reveal_an_open_composer() {
    let mut harness = base_harness(Settings::default(), |_, _| Ok(super::tall_diff("a", 160)));
    let draft = Comment {
        id: "far".to_string(),
        target: Target::Lines(Anchor {
            path: RepoPath::new("f90.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            excerpt: "a90".to_string(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
        body: "Lejano".to_string(),
        reply_to: None,
        made_at: CommitId::new("bbbbbbbbbbbb2222"),
    };
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![draft],
        ..Default::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    app.ui.scene.borrow_mut().resize(1600., 500.);
    app.frames(2);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("line-gutter-new-3").is_some()),
        "tall diff did not render: {:?}",
        app.error()
    );
    app.click("comments-toggle");
    settle_motion(&mut app);
    assert!(app.wait_until(|app| app.shown("comment-list-edit-far")));
    app.scroll("comments-list", 96.);
    app.click("comment-list-edit-far");
    wait_composer(&mut app, "Editar comentario · f90.rs · L1");
    settle_motion(&mut app);
    assert!(
        app.find("#diff-list >> #comment-composer").is_some(),
        "composer was not inline before the row reindex: {}",
        app.tree()
    );
    let before = app.bounds("comment-composer");
    let diff = app.bounds("diff-list");
    assert!(super::bottom_edge(before) <= super::bottom_edge(diff));

    desktop.apply(Msg::ToggleSeen(0));
    for frame in 0..12 {
        app.frame();
        assert!(
            desktop
                .state
                .borrow()
                .open
                .as_ref()
                .is_some_and(|open| open.scroll_to.is_none()),
            "marking an earlier file seen re-fired the composer reveal at frame {frame}"
        );
    }
    settle_motion(&mut app);
    assert!(app.shown("comment-composer"));
    assert!(
        app.find("#diff-list >> #comment-composer").is_some(),
        "composer did not remain inline after the row reindex: {}",
        app.tree()
    );
    assert_eq!(composer_count(&app), 1);
    assert_rect_close(
        "composer after row restore",
        before,
        app.bounds("comment-composer"),
    );
    assert_eq!(app.error(), None);
}

#[test]
fn cancelling_edit_before_the_distant_draft_jump_applies_does_not_scroll() {
    let mut harness = base_harness(Settings::default(), |_, _| Ok(super::tall_diff("a", 160)));
    let draft = Comment {
        id: "far".to_string(),
        target: Target::Lines(Anchor {
            path: RepoPath::new("f90.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            excerpt: "a90".to_string(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
        body: "Lejano".to_string(),
        reply_to: None,
        made_at: CommitId::new("bbbbbbbbbbbb2222"),
    };
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![draft],
        ..Default::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    app.ui.theme().set_system_preferences(SystemPreferences {
        reduced_motion: true,
        ..Default::default()
    });
    app.ui.scene.borrow_mut().resize(1600., 900.);
    app.frames(2);
    app.click("comments-toggle");
    settle_motion(&mut app);
    assert!(app.wait_until(|app| app.shown("comment-list-edit-far")));
    let anchor_line = {
        let state = desktop.state.borrow();
        let open = state.open.as_ref().expect("open workspace");
        let diff = open.diff.ready().expect("ready diff");
        let file = diff
            .files
            .iter()
            .position(|file| file.path.as_str() == "f90.rs")
            .expect("f90 file");
        format!(
            "line-gutter-new-{}",
            open.rows.row_of_file(file).expect("row") + 3
        )
    };
    assert!(app.find(&anchor_line).is_none());

    let (x, y) = button_center(&mut app, "comment-list-edit-far");
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    assert!(
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.scroll_to.is_some()),
        "Editar did not queue its jump request"
    );
    app.settle();
    app.ui.prepare_frame();
    let cancel = app
        .handle
        .find("comment-composer-cancel")
        .expect("cancel button mounted");
    let bounds = app.ui.scene.borrow().bounds(cancel);
    assert!(
        bounds.width > 0. && bounds.height > 0.,
        "cancel bounds {bounds:?}"
    );
    let (cx, cy) = (bounds.x + bounds.width / 2., bounds.y + bounds.height / 2.);
    app.ui.dispatch(InputEvent::PointerMove { x: cx, y: cy });
    app.ui.dispatch(InputEvent::PointerDown {
        x: cx,
        y: cy,
        button,
    });
    app.ui.dispatch(InputEvent::PointerUp {
        x: cx,
        y: cy,
        button,
    });
    assert!(
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.scroll_to.is_none()),
        "Cancelar did not clear the queued Editar jump"
    );
    app.frames(4);
    assert!(
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.scroll_to.is_none()),
        "the cancelled jump was queued again"
    );
    assert!(
        app.find("line-gutter-new-3").is_some(),
        "the cancelled edit scrolled the diff: {}",
        app.tree()
    );
    assert!(
        app.find(&anchor_line).is_none(),
        "the cancelled edit jumped to the distant draft row"
    );
    assert!(!app.shown("comment-composer"));
    assert_eq!(app.error(), None);
}

#[test]
fn closing_panel_with_a_scrolled_away_docked_anchor_keeps_the_docked_editor_visible() {
    let mut harness = base_harness(Settings::default(), |_, _| Ok(super::tall_diff("a", 160)));
    let draft = Comment {
        id: "far".to_string(),
        target: Target::Lines(Anchor {
            path: RepoPath::new("f90.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            excerpt: "a90".to_string(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
        body: "Lejano".to_string(),
        reply_to: None,
        made_at: CommitId::new("bbbbbbbbbbbb2222"),
    };
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![draft],
        ..Default::default()
    });
    let (_desktop, mut app) = open_shell(&harness);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("line-gutter-new-3").is_some()),
        "tall diff did not render: {:?}",
        app.error()
    );
    let anchor_line = {
        let state = _desktop.state.borrow();
        let open = state.open.as_ref().expect("open workspace");
        let diff = open.diff.ready().expect("ready diff");
        let file = diff
            .files
            .iter()
            .position(|file| file.path.as_str() == "f90.rs")
            .expect("f90 file");
        format!(
            "line-gutter-new-{}",
            open.rows.row_of_file(file).expect("row") + 3
        )
    };
    app.click("comments-toggle");
    settle_motion(&mut app);
    assert!(app.wait_until(|app| app.shown("comment-list-edit-far")));
    app.click("comment-list-edit-far");
    wait_composer(&mut app, "Editar comentario · f90.rs · L1");
    settle_motion(&mut app);
    assert!(
        app.find("#diff-list >> #comment-composer").is_none(),
        "expected the narrow window with the panel open to dock the editor: {}",
        app.tree()
    );
    app.fill("comment-composer-input", "Texto conservado");
    assert!(app.wait_until(|app| app.shown(&anchor_line)));
    let list = app.bounds("diff-list");
    app.ui.dispatch(InputEvent::Scroll {
        x: list.x + 8.,
        y: list.y + list.height / 2.,
        delta_x: 0.,
        delta_y: -100_000.,
    });
    app.settle();
    app.frames(2);
    assert!(
        app.find(&anchor_line).is_none(),
        "the anchor row stayed mounted after scrolling away: {}",
        app.tree()
    );
    assert!(app.shown("comment-composer"));
    app.click("comments-close");
    settle_motion(&mut app);
    assert!(
        app.shown("comment-composer"),
        "closing the panel hid the docked editor with its anchor scrolled away: {}",
        app.tree()
    );
    assert!(
        app.find("#diff-list >> #comment-composer").is_none(),
        "the editor should stay docked with no mounted inline row"
    );
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("Texto conservado")
    );
    assert_eq!(composer_count(&app), 1);
    assert_eq!(app.error(), None);
}

#[test]
fn inline_edit_near_the_viewport_bottom_scrolls_with_the_editor_instead_of_jumping() {
    let mut harness = base_harness(Settings::default(), |_, _| Ok(super::tall_diff("a", 40)));
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![Comment {
            id: "deep".to_string(),
            target: Target::Lines(Anchor {
                path: RepoPath::new("f09.rs"),
                side: Side::New,
                start: 1,
                end: 1,
                excerpt: "a9".to_string(),
                following_lines: Vec::new(),
                context_base: None,
                old_path: None,
            }),
            body: "Borrador inicial".to_string(),
            reply_to: None,
            made_at: CommitId::new("bbbbbbbbbbbb2222"),
        }],
        ..Default::default()
    });
    let (_desktop, mut app) = open_shell(&harness);
    let card = "comment-card-deep";
    assert!(app.wait_until(|app| app.shown(card)));
    let diff = app.bounds("diff-list");
    let bottom = diff.y + diff.height;
    let below = app.bounds(card);
    app.scroll("diff-list", below.y + below.height - (bottom - 30.));
    settle_motion(&mut app);
    let mut last = app.bounds(card).y;
    assert!(last + app.bounds(card).height < bottom);

    app.click("comment-edit-deep");
    let mut frames = 0;
    while app.clock.wants_frame() && frames < 40 {
        app.frame();
        frames += 1;
        let y = app.bounds(card).y;
        assert!(
            y <= last + 0.05 && last - y < 40.,
            "the card jumped from {last} to {y} on frame {frames}"
        );
        last = y;
    }
    assert!(!app.clock.wants_frame());
    let composer = app.bounds("comment-composer");
    assert!(
        composer.y + composer.height <= bottom + 0.05
            && composer.y + composer.height > bottom - 20.,
        "the editor {composer:?} was not revealed just enough above {bottom}"
    );
    assert_eq!(app.error(), None);
}

fn sent_comment(id: &str, target: Target, body: &str) -> SentComment {
    SentComment {
        id: id.to_string(),
        comment: Comment {
            id: id.to_string(),
            target,
            body: body.to_string(),
            reply_to: None,
            made_at: CommitId::new("bbbbbbbbbbbb2222"),
        },
        head: CommitId::new("bbbbbbbbbbbb2222"),
        thread: "thread-1".to_string(),
    }
}

fn line_target(path: &str, start: u32, end: u32, excerpt: &str) -> Target {
    Target::Lines(Anchor {
        path: RepoPath::new(path),
        side: Side::New,
        start,
        end,
        excerpt: excerpt.to_string(),
        following_lines: Vec::new(),
        context_base: None,
        old_path: None,
    })
}

#[test]
fn sent_comments_group_under_drafts_with_changed_notice_and_without_counting() {
    let mut harness = code_harness(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![line_draft("draft-loaded", 2, 3, "new", "Borrador inicial")],
        sent_comments: vec![
            sent_comment("same", line_target("src/a.rs", 2, 2, "new"), "Sigue igual"),
            sent_comment("changed", line_target("src/a.rs", 2, 2, "viejo"), "Cambió"),
            sent_comment(
                "unknown",
                line_target("src/a.rs", 40, 40, "lejos"),
                "No se sabe",
            ),
            sent_comment(
                "guide",
                Target::Guide {
                    point: "fecha".into(),
                    title: "La fecha".into(),
                },
                "Sobre la guía",
            ),
        ],
        ..WorkspaceReview::default()
    });
    let (_desktop, mut app) = open_shell(&harness);
    app.click("comments-toggle");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("comments-panel")
                && app.shown("sent-card-same")
                && app.shown("sent-card-changed")
                && app.shown("sent-card-unknown")
                && app.shown("sent-card-guide")
        }),
        "sent group did not render: {}",
        app.tree()
    );
    assert_eq!(app.text("comments-toggle-count"), "1");
    assert_eq!(app.text("comments-count"), "1");
    assert!(app.texts().iter().any(|text| text == "Enviados"));
    assert!(app.find(r##"#sent-card-same >> "Sigue igual""##).is_some());
    assert!(app.find(r##"#sent-card-changed >> "Cambió""##).is_some());
    assert!(
        app.find(r##"#sent-card-guide >> "Sobre la guía""##)
            .is_some()
    );
    assert!(
        app.find("sent-changed-changed").is_some(),
        "changed code did not say so: {}",
        app.tree()
    );
    assert!(
        app.find(r##"#sent-changed-changed >> "El código ha cambiado""##)
            .is_some()
    );
    assert!(app.find("sent-changed-same").is_none());
    assert!(app.find("sent-changed-unknown").is_none());
    assert!(app.find("sent-changed-guide").is_none());
    assert_eq!(app.error(), None);
}

#[test]
fn sent_comments_resolve_one_and_all_from_the_panel() {
    let mut harness = code_harness(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![line_draft("draft-loaded", 2, 3, "new", "Borrador inicial")],
        sent_comments: vec![
            sent_comment("one", line_target("src/a.rs", 2, 2, "new"), "Primero"),
            sent_comment("two", line_target("src/a.rs", 2, 2, "new"), "Segundo"),
        ],
        ..WorkspaceReview::default()
    });
    let (_desktop, mut app) = open_shell(&harness);
    app.click("comments-toggle");
    assert!(
        app.wait_until(|app| app.error().is_none() && app.shown("sent-card-one")),
        "sent cards missing: {}",
        app.tree()
    );
    settle_motion(&mut app);
    app.click("sent-resolve-one");
    wait_saved(&harness, &mut app, |review| {
        review
            .sent_comments
            .iter()
            .map(|sent| sent.comment.id.as_str())
            .collect::<Vec<_>>()
            == ["two"]
            && review.drafts.len() == 1
    });
    assert!(
        app.wait_until(|app| app.shown("sent-card-two") && !app.shown("sent-card-one")),
        "resolved sent comment stayed: {}",
        app.tree()
    );
    app.click("sent-resolve-all");
    wait_saved(&harness, &mut app, |review| {
        review.sent_comments.is_empty() && review.drafts.len() == 1
    });
    assert!(
        app.wait_until(|app| {
            !app.shown("sent-section")
                && app.shown("comment-list-card-draft-loaded")
                && app.text("comments-toggle-count") == "1"
        }),
        "resolving all left the sent group or dropped drafts: {}",
        app.tree()
    );
    assert_eq!(app.error(), None);
}

#[test]
fn a_sent_comment_reveals_its_place_from_the_panel() {
    let mut harness = code_harness(Settings::default());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        sent_comments: vec![sent_comment(
            "one",
            line_target("src/a.rs", 2, 2, "new"),
            "Ve a la línea",
        )],
        ..WorkspaceReview::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    app.click("comments-toggle");
    assert!(
        app.wait_until(|app| app.error().is_none() && app.shown("sent-card-one")),
        "sent card missing: {}",
        app.tree()
    );
    settle_motion(&mut app);
    let before = desktop.state.borrow().next_scroll;
    app.click("sent-reveal-one");
    assert!(
        app.wait_until(|app| {
            app.error().is_none() && desktop.state.borrow().next_scroll > before
        }),
        "sent comment did not reveal its line"
    );
    assert!(matches!(
        &desktop.state.borrow().route,
        reviu_core::app::state::Route::Workspace {
            tab: reviu_core::app::state::Tab::Code,
            ..
        }
    ));
    assert_eq!(app.error(), None);
}

#[test]
fn shift_click_resolves_the_composer_line_after_a_file_above_collapses() {
    let before_lines: Vec<String> = (0..30).map(|i| format!("l{i}")).collect();
    let mut after_lines = before_lines.clone();
    after_lines.insert(5, "newA".into());
    after_lines.insert(25, "newB".into());
    let patch = |lines: &[String]| {
        let mut patch = format!(
            "diff --git a/f.rs b/f.rs\nnew file mode 100644\n--- /dev/null\n+++ b/f.rs\n@@ -0,0 +1,{} @@\n",
            lines.len()
        );
        for line in lines {
            patch.push('+');
            patch.push_str(line);
            patch.push('\n');
        }
        patch
    };
    let before_file = parse_git_patch(&patch(&before_lines))
        .expect("before patch")
        .remove(0);
    let after = Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: parse_git_patch(
            &("diff --git a/a.rs b/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/a.rs\n@@ -0,0 +1 @@\n+above\n".to_string()
                + &patch(&after_lines)),
        )
        .expect("after patch"),
    };
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before_file);
    let mut harness = base_harness(Settings::default(), move |_, _| Ok(after.clone()));
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(review);
    let (desktop, mut app) = open_shell(&harness);
    let gutter = |line| {
        let state = desktop.state.borrow();
        let rows = &state.open.as_ref()?.rows.rows;
        let row = (0..rows.len()).find(|&row| {
            reviu_core::app::view::diff_target(&state, row, Side::New)
                .is_some_and(|target| target.path == "f.rs" && target.line == line)
        })?;
        Some(format!("line-gutter-new-{}", row + 1))
    };
    assert!(app.wait_until(|app| gutter(9).is_some_and(|id| app.shown(&id))));
    let original = gutter(9).unwrap();
    app.click(&original);
    wait_composer(&mut app, "Nuevo comentario · f.rs · L9");
    settle_motion(&mut app);

    desktop.apply(Msg::ToggleCollapsed(0));
    assert!(app.wait_until(|app| gutter(8).is_some_and(|id| app.shown(&id))));
    settle_motion(&mut app);
    assert_ne!(gutter(9).unwrap(), original);
    shift_click(&mut app, &gutter(8).unwrap());
    wait_composer(&mut app, "Nuevo comentario · f.rs · L8–L9");
    settle_motion(&mut app);

    let across_gap = gutter(23).unwrap();
    assert!(app.shown(&across_gap));
    shift_click(&mut app, &across_gap);
    settle_motion(&mut app);
    assert_eq!(
        composer_target(&mut app),
        "Nuevo comentario · f.rs · L8–L9",
        "shift-click across the gap must not extend the range"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn a_mounted_panel_shows_an_answer_written_while_it_is_open_and_replies_to_it() {
    let mut harness = code_harness(Settings::default());
    let answers = Arc::new(super::FakeAnswers::default());
    harness.answers = Some(answers.clone());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        sent_comments: vec![sent_comment(
            "one",
            line_target("src/a.rs", 2, 2, "new"),
            "Comentario enviado",
        )],
        ..WorkspaceReview::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    app.click("comments-toggle");
    assert!(
        app.wait_until(|app| app.error().is_none() && app.shown("sent-card-one")),
        "sent card missing: {}",
        app.tree()
    );
    assert!(!app.shown("sent-answer-one"));
    assert!(
        !app.shown("sent-reply-one"),
        "no Contestar before an answer"
    );

    answers.set("one", "Respuesta del agente\nEn dos lines");
    refresh_tick(&desktop, &mut app);
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("sent-answer-one")
                && app.shown("sent-reply-one")
                && app.text("sent-answer-label-one") == "Respuesta"
                && app.text("sent-answer-body-one") == "Respuesta del agente\nEn dos lines"
        }),
        "answer did not render while the panel was open: {}",
        app.tree()
    );
    assert_eq!(
        desktop
            .state
            .borrow()
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == "a")
            .unwrap()
            .review
            .sent_comments
            .len(),
        1,
        "an answer never resolves a sent comment"
    );

    settle_motion(&mut app);
    app.click("sent-reply-one");
    assert!(
        app.wait_until(|app| {
            app.shown("comment-composer")
                && app.shown("comment-composer-input")
                && app.find("#sent-card-one >> #comment-composer").is_none()
        }),
        "reply editor did not open in the dock: {}",
        app.tree()
    );
    settle_motion(&mut app);
    wait_composer(&mut app, "Contestar comentario · src/a.rs · L2");
    app.fill("comment-composer-input", "Lo reviso ahora");
    app.frames(2);
    app.click("comment-composer-save");
    wait_saved(&harness, &mut app, |review| {
        review.drafts.len() == 1
            && review.drafts[0].body == "Lo reviso ahora"
            && review.drafts[0].reply_to.as_deref() == Some("one")
    });
    assert!(
        app.wait_until(|app| {
            app.texts()
                .iter()
                .any(|text| text == "En respuesta a tu comentario enviado")
                && app.texts().iter().any(|text| text == "Lo reviso ahora")
        }),
        "the reply draft does not say what it answers: {}",
        app.tree()
    );
    assert!(
        app.wait_until(|app| app.shown("sent-card-one")),
        "the sent comment stays after replying"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn a_reply_stays_in_the_dock_through_resolves_panel_and_workspace_changes() {
    let mut harness = code_harness(Settings::default());
    let answers = Arc::new(super::FakeAnswers::default());
    answers.set("one", "Respuesta inicial");
    harness.answers = Some(answers.clone());
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(["a", "b"]
        .map(|name| super::workspace(name, "bbbbbbbbbbbb2222"))
        .to_vec());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        sent_comments: vec![
            sent_comment("one", line_target("src/a.rs", 2, 2, "new"), "Primero"),
            sent_comment("two", line_target("src/a.rs", 3, 3, "added"), "Segundo"),
        ],
        ..WorkspaceReview::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    app.click("comments-toggle");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("sent-card-one")
                && app.shown("sent-card-two")
                && app.shown("sent-reply-one")
        }),
        "sent cards did not render: {}",
        app.tree()
    );
    settle_motion(&mut app);
    app.click("sent-reply-one");
    assert!(
        app.wait_until(|app| {
            app.shown("comment-composer-input")
                && app.find("#sent-card-one >> #comment-composer").is_none()
        }),
        "reply editor did not open in the dock: {}",
        app.tree()
    );
    wait_composer(&mut app, "Contestar comentario · src/a.rs · L2");
    let reply = "  Texto exacto sin guardar  ";
    app.fill("comment-composer-input", reply);
    assert_eq!(composer_value(&mut app).as_deref(), Some(reply));
    // Like an edit, an open reply is not replaced by a click on another line.
    app.click("line-gutter-new-5");
    wait_composer(&mut app, "Contestar comentario · src/a.rs · L2");
    assert_eq!(composer_value(&mut app).as_deref(), Some(reply));

    answers.set("one", "Respuesta nueva");
    refresh_tick(&desktop, &mut app);
    assert!(
        app.wait_until(|app| app.shown("sent-answer-body-one")
            && app.text("sent-answer-body-one") == "Respuesta nueva"),
        "the new answer did not arrive: {}",
        app.tree()
    );
    assert_eq!(composer_value(&mut app).as_deref(), Some(reply));

    settle_motion(&mut app);
    app.click("sent-resolve-two");
    wait_saved(&harness, &mut app, |review| {
        review
            .sent_comments
            .iter()
            .map(|sent| sent.id.as_str())
            .collect::<Vec<_>>()
            == ["one"]
    });
    assert!(app.wait_until(|app| app.shown("comment-composer-input")));
    assert_eq!(composer_value(&mut app).as_deref(), Some(reply));
    assert!(
        desktop
            .state
            .borrow()
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == "a")
            .unwrap()
            .review
            .drafts
            .is_empty()
    );

    settle_motion(&mut app);
    app.click("sent-resolve-all");
    wait_saved(&harness, &mut app, |review| review.sent_comments.is_empty());
    assert!(app.wait_until(|app| app.shown("comment-composer-input")));
    assert_eq!(composer_value(&mut app).as_deref(), Some(reply));

    app.click("comments-close");
    assert!(app.wait_until(|app| !app.shown("comments-panel")));
    assert!(app.shown("comment-composer-input"));
    assert_eq!(composer_value(&mut app).as_deref(), Some(reply));
    app.click("comments-toggle");
    assert!(app.wait_until(|app| app.shown("comments-panel")));
    assert!(app.shown("comment-composer-input"));
    assert_eq!(composer_value(&mut app).as_deref(), Some(reply));

    app.click("workspace-b");
    assert!(
        app.wait_until(|app| app.error().is_none() && app.text("workspace-title") == "b"),
        "workspace b did not open: {}",
        app.tree()
    );
    app.click("workspace-a");
    assert!(
        app.wait_until(|app| app.error().is_none() && app.text("workspace-title") == "a"),
        "workspace a did not reopen: {}",
        app.tree()
    );
    assert!(
        app.wait_until(|app| app.shown("comment-composer-input")),
        "the docked reply did not return: {}",
        app.tree()
    );
    assert_eq!(composer_value(&mut app).as_deref(), Some(reply));

    // Its card is gone, so closing the editor keeps the text as a draft.
    app.click("comment-composer-cancel");
    wait_saved(&harness, &mut app, |review| {
        review.drafts.len() == 1
            && review.drafts[0].body == "Texto exacto sin guardar"
            && review.drafts[0].reply_to.as_deref() == Some("one")
    });
    assert_eq!(app.error(), None);
}

#[test]
fn a_parked_reply_on_resolve_one_saves_one_follow_up_and_clears_the_buffer() {
    let mut harness = code_harness(Settings::default());
    let answers = Arc::new(super::FakeAnswers::default());
    answers.set("one", "Respuesta inicial");
    harness.answers = Some(answers);
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![line_draft("draft-loaded", 2, 3, "new", "Borrador inicial")],
        sent_comments: vec![sent_comment(
            "one",
            line_target("src/a.rs", 2, 2, "new"),
            "Primero",
        )],
        ..WorkspaceReview::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    app.click("comments-toggle");
    assert!(
        app.wait_until(|app| {
            app.error().is_none() && app.shown("sent-card-one") && app.shown("sent-reply-one")
        }),
        "sent card did not render: {}",
        app.tree()
    );
    settle_motion(&mut app);
    app.click("sent-reply-one");
    assert!(app.wait_until(|app| app.shown("comment-composer-input")));
    app.fill("comment-composer-input", "Respuesta aparcada");
    settle_motion(&mut app);
    app.click("comment-list-edit-draft-loaded");
    assert!(
        app.wait_until(|app| {
            app.shown("comment-composer-input")
                && app
                    .text("comment-composer-target")
                    .contains("Editar comentario")
        }),
        "another editor did not open: {}",
        app.tree()
    );
    assert_eq!(
        composer_value(&mut app).as_deref(),
        Some("Borrador inicial")
    );
    assert!(
        desktop.state.borrow().comment_buffers.has_diff_buffers(),
        "the reply text was not parked"
    );

    settle_motion(&mut app);
    app.click("sent-resolve-one");
    wait_saved(&harness, &mut app, |review| {
        review.sent_comments.is_empty()
            && review.drafts.len() == 2
            && review.drafts.iter().any(|draft| {
                draft.body == "Respuesta aparcada" && draft.reply_to.as_deref() == Some("one")
            })
    });
    assert!(
        !desktop.state.borrow().comment_buffers.has_diff_buffers(),
        "resolving left the parked reply buffer behind"
    );
    assert!(desktop.close_requested(), "nothing is left to save");
    assert_eq!(
        desktop.state.borrow().workspaces[0]
            .review
            .drafts
            .iter()
            .filter(|draft| draft.reply_to.is_some())
            .count(),
        1
    );
    refresh_tick(&desktop, &mut app);
    assert_eq!(
        desktop.state.borrow().workspaces[0]
            .review
            .drafts
            .iter()
            .filter(|draft| draft.reply_to.as_deref() == Some("one"))
            .count(),
        1,
        "the parked reply is saved once"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn parked_replies_on_resolve_all_save_each_follow_up_once() {
    let mut harness = code_harness(Settings::default());
    let answers = Arc::new(super::FakeAnswers::default());
    answers.set("one", "Respuesta inicial");
    answers.set("two", "Respuesta inicial");
    harness.answers = Some(answers);
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        sent_comments: vec![
            sent_comment("one", line_target("src/a.rs", 2, 2, "new"), "Primero"),
            sent_comment("two", line_target("src/a.rs", 3, 3, "added"), "Segundo"),
        ],
        ..WorkspaceReview::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    app.click("comments-toggle");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("sent-card-one")
                && app.shown("sent-card-two")
                && app.shown("sent-reply-one")
                && app.shown("sent-reply-two")
        }),
        "sent cards did not render: {}",
        app.tree()
    );
    settle_motion(&mut app);
    app.click("sent-reply-one");
    assert!(app.wait_until(|app| app.shown("comment-composer-input")));
    app.fill("comment-composer-input", "Respuesta uno");
    settle_motion(&mut app);
    app.click("sent-reply-two");
    assert!(
        app.wait_until(|app| {
            app.shown("comment-composer-input") && composer_value(app).as_deref() == Some("")
        }),
        "the second reply editor did not open: {}",
        app.tree()
    );
    app.fill("comment-composer-input", "Respuesta dos");
    settle_motion(&mut app);
    app.click("sent-reply-one");
    assert!(
        app.wait_until(|app| { composer_value(app).as_deref() == Some("Respuesta uno") }),
        "the first reply text was not parked in its buffer: {}",
        app.tree()
    );
    settle_motion(&mut app);
    app.click("sent-reply-two");
    assert!(
        app.wait_until(|app| { composer_value(app).as_deref() == Some("Respuesta dos") }),
        "the second reply text was not parked in its buffer: {}",
        app.tree()
    );
    // Park the open reply by opening another editor.
    settle_motion(&mut app);
    app.click("comment-composer-cancel");
    assert!(app.wait_until(|app| !app.shown("comment-composer-input")));
    assert!(desktop.state.borrow().comment_buffers.has_diff_buffers());

    app.click("sent-resolve-all");
    wait_saved(&harness, &mut app, |review| {
        review.sent_comments.is_empty() && review.drafts.len() == 2
    });
    let drafts = desktop.state.borrow().workspaces[0].review.drafts.clone();
    for (id, body) in [("one", "Respuesta uno"), ("two", "Respuesta dos")] {
        assert_eq!(
            drafts
                .iter()
                .filter(|draft| draft.reply_to.as_deref() == Some(id))
                .collect::<Vec<_>>()
                .len(),
            1,
            "one follow-up for {id}"
        );
        assert!(
            drafts
                .iter()
                .any(|draft| draft.reply_to.as_deref() == Some(id) && draft.body == body)
        );
    }
    assert!(!desktop.state.borrow().comment_buffers.has_diff_buffers());
    refresh_tick(&desktop, &mut app);
    assert_eq!(
        desktop.state.borrow().workspaces[0].review.drafts.len(),
        2,
        "parked replies are saved once"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn unreadable_answers_do_not_block_the_review_or_drafts() {
    let mut harness = code_harness(Settings::default());
    let answers = Arc::new(super::FakeAnswers::default());
    answers.fail("unreadable answers");
    harness.answers = Some(answers);
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        drafts: vec![line_draft("draft-loaded", 2, 3, "new", "Borrador inicial")],
        sent_comments: vec![sent_comment(
            "one",
            line_target("src/a.rs", 2, 2, "new"),
            "Comentario enviado",
        )],
        ..WorkspaceReview::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    app.click("comments-toggle");
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("sent-card-one")
                && app.shown("comment-list-card-draft-loaded")
                && !app.shown("sent-answer-one")
                && !app.shown("sent-reply-one")
        }),
        "unreadable answers affected the panel: {}",
        app.tree()
    );
    assert!(
        desktop
            .state
            .borrow()
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == "a")
            .unwrap()
            .review_error
            .is_none()
    );
    settle_motion(&mut app);
    app.click("comment-list-edit-draft-loaded");
    assert!(
        app.wait_until(|app| app.shown("comment-composer-input")),
        "draft editor did not open: {}",
        app.tree()
    );
    app.fill("comment-composer-input", "Sigue editándose");
    app.click("comment-composer-save");
    wait_saved(&harness, &mut app, |review| {
        review
            .drafts
            .iter()
            .any(|draft| draft.body == "Sigue editándose")
    });
    assert_eq!(app.error(), None);
}

#[test]
fn an_answer_renders_markdown_lists_without_loose_hyphens_and_keeps_its_height() {
    let mut harness = code_harness(Settings::default());
    let answers = Arc::new(super::FakeAnswers::default());
    harness.answers = Some(answers.clone());
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        sent_comments: vec![sent_comment(
            "one",
            line_target("src/a.rs", 2, 2, "new"),
            "Comentario enviado",
        )],
        ..WorkspaceReview::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    app.click("comments-toggle");
    assert!(app.wait_until(|app| app.error().is_none() && app.shown("sent-card-one")));
    answers.set(
        "one",
        "Hay dos cosas:\n\n- uno\n- dos\n\n![Texto de la captura](private.png)\n\n```rust\nfn main() { println!(\"hola\"); }\n```",
    );
    refresh_tick(&desktop, &mut app);
    assert!(
        app.wait_until(|app| {
            app.error().is_none()
                && app.shown("sent-answer-body-one")
                && app.texts().iter().any(|text| text == "uno")
                && app.texts().iter().any(|text| text == "dos")
        }),
        "formatted answer did not render: {}",
        app.tree()
    );
    let texts = app.texts();
    assert!(
        texts
            .iter()
            .all(|text| !text.contains("- uno") && !text.contains("- dos")),
        "loose list hyphens shown: {texts:?}"
    );
    assert!(texts.iter().any(|text| text == "•"), "{texts:?}");
    assert!(
        texts.iter().any(|text| text == "Texto de la captura"),
        "{texts:?}"
    );
    assert_eq!(desktop.markdown_image_loads(), 0);
    let height = app.bounds("sent-answer-one").height;
    app.frames(8);
    assert_eq!(
        app.bounds("sent-answer-one").height,
        height,
        "answer height jumped after it appeared"
    );
    app.click("sent-answer-body-one");
    app.ui.clear_text_selection();
    assert!(app.ui.select_all());
    let mut copied = String::new();
    assert!(app.ui.copy_selection_from(|content| {
        copied = content.text.clone();
        true
    }));
    assert!(
        copied.contains("uno") && copied.contains("dos") && copied.contains("fn main"),
        "formatted answer copy was not sensible: {copied:?}"
    );
    assert!(
        !copied.contains("**") && !copied.contains("- uno"),
        "{copied:?}"
    );

    let prefix = "# Con formato\n\n";
    let at_byte_limit = format!("{prefix}{}", "a".repeat(16 * 1024 - prefix.len()));
    answers.set("one", &at_byte_limit);
    refresh_tick(&desktop, &mut app);
    assert!(app.wait_until(|app| app.texts().iter().any(|text| text == "Con formato")));

    answers.set("one", &(at_byte_limit + "a"));
    refresh_tick(&desktop, &mut app);
    assert!(app.wait_until(|app| {
        app.text("sent-answer-body-one")
            .starts_with("# Con formato")
    }));

    let at_line_limit = format!("# Otra respuesta\n\n{}", "- punto\n".repeat(398));
    answers.set("one", &at_line_limit);
    refresh_tick(&desktop, &mut app);
    assert!(app.wait_until(|app| app.texts().iter().any(|text| text == "Otra respuesta")));

    answers.set("one", &(at_line_limit + "- una línea más\n"));
    refresh_tick(&desktop, &mut app);
    assert!(app.wait_until(|app| {
        app.text("sent-answer-body-one")
            .starts_with("# Otra respuesta")
    }));

    let table = |rows: usize| {
        format!(
            "# Tabla\n\n{}\n{}\n{}",
            "|a".repeat(40),
            "|-".repeat(40),
            "|b\n".repeat(rows)
        )
    };
    answers.set("one", &table(49));
    refresh_tick(&desktop, &mut app);
    assert!(app.wait_until(|app| app.texts().iter().any(|text| text == "Tabla")));

    answers.set("one", &table(50));
    refresh_tick(&desktop, &mut app);
    assert!(app.wait_until(|app| app.text("sent-answer-body-one").starts_with("# Tabla")));
    assert_eq!(app.error(), None);
}

#[test]
#[ignore = "release rendering measurements"]
fn measure_markdown_answers() {
    use std::time::Instant;

    let mut harness = code_harness(Settings::default());
    let answers = Arc::new(super::FakeAnswers::default());
    let sample = "Reviewed the branch and confirmed that the other view retains its place. The behavior needs no extra setting.\n";
    let prose = sample.repeat(9);
    let suffix = "\n- Checks pass.\n- **No extra writes.**\n\n```lua\nlocal ready = true\n```";
    let body = format!("{}{}", &prose[..1024 - suffix.len()], suffix);
    assert_eq!(body.len(), 1024);
    let sent_comments = (0..50)
        .map(|index| {
            let id = format!("note-{index:02}");
            answers.set(&id, &body);
            sent_comment(
                &id,
                line_target("src/a.rs", 2, 2, "new"),
                "Comentario enviado",
            )
        })
        .collect();
    harness.answers = Some(answers);
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        sent_comments,
        ..WorkspaceReview::default()
    });
    let (desktop, mut app) = open_shell(&harness);
    refresh_tick(&desktop, &mut app);
    let mut renderer = zgx_gpu::GpuRenderer::new(1100, 720).expect("offscreen renderer");
    renderer.install_text(&mut app.ui.scene.borrow_mut());
    app.ui.refresh_text_geometry();
    let mut draw = |app: &TestApp| {
        let mut scene = app.ui.scene.borrow_mut();
        let _ = scene.flush();
        renderer
            .render(&scene, &[Rect::new(0., 0., 1100., 720.)])
            .expect("offscreen frame");
    };
    draw(&app);
    let now = Instant::now();
    app.click("comments-toggle");
    app.frame();
    draw(&app);
    let initial = now.elapsed();
    assert!(app.find("sent-answer-body-note-00").is_some());
    assert!(app.find("sent-answer-body-note-49").is_some());
    let now = Instant::now();
    desktop.apply(Msg::SetTheme(reviu_core::app::state::ThemeChoice::Light));
    app.frame();
    draw(&app);
    eprintln!(
        "50 × 1 KiB: first panel frame {initial:.1?}; theme {:.1?}",
        now.elapsed()
    );
    assert_eq!(app.error(), None);
}
