use std::sync::{Arc, Mutex, mpsc};

use reviu_core::app::state::{DiffStats, Load, Msg, Route};
use reviu_core::domain::review::{Comment, Target, WorkspaceReview};
use reviu_core::domain::workspace::{CommitId, RepoPath};
use reviu_core::ports::Snapshot;
use zgx_script::testing::TestApp;

use super::{Harness, harness, mount_shell_at};

const HEAD: &str = "bbbbbbbbbbbb2222";

fn review_with_seen(diff: &reviu_core::domain::diff::Diff) -> WorkspaceReview {
    let mut review = WorkspaceReview::default();
    for file in &diff.files {
        review.mark_seen(file);
    }
    review
}

fn shell_with(
    next: Option<&str>,
    review: WorkspaceReview,
) -> (Harness, std::rc::Rc<super::super::Desktop>, TestApp) {
    let diff = super::code_diff();
    shell_with_diff(next, review, move |_, _| Ok(diff.clone()))
}

fn shell_with_diff(
    next: Option<&str>,
    review: WorkspaceReview,
    diff: impl Fn(
        &reviu_core::domain::workspace::Workspace,
        reviu_core::ports::Snapshot,
    ) -> Result<reviu_core::domain::diff::Diff, String>
    + Send
    + Sync
    + 'static,
) -> (Harness, std::rc::Rc<super::super::Desktop>, TestApp) {
    let mut fixture = harness();
    let vcs = Arc::get_mut(&mut fixture.vcs).expect("unique vcs");
    let mut workspaces = vec![super::workspace("a", HEAD)];
    if let Some(name) = next {
        workspaces.push(super::workspace(name, HEAD));
    }
    vcs.workspaces = Ok(workspaces);
    vcs.diff = Box::new(diff);
    Arc::get_mut(&mut fixture.reviews)
        .expect("unique reviews")
        .load = Ok(review);
    Arc::get_mut(&mut fixture.settings)
        .expect("unique settings")
        .load = Ok(reviu_core::domain::settings::Settings::default());
    let (desktop, mut app) = mount_shell_at(&fixture, Some((1100., 720.)));
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    (fixture, desktop, app)
}

fn open_a(app: &mut TestApp) {
    app.click("workspace-a");
    assert!(
        app.wait_until(|app| app.shown("tree-footer") && app.find("tree-footer-action").is_some()),
        "footer did not show: {}",
        app.tree()
    );
}

#[test]
fn the_done_footer_marks_the_task_reviewed() {
    let diff = super::code_diff();
    let review = review_with_seen(&diff);
    let (_fixture, desktop, mut app) = shell_with(None, review);
    open_a(&mut app);
    assert!(app.wait_until(|app| app.text("tree-footer-label") == "Todo visto"));
    assert_eq!(app.text("tree-footer-action"), "Marcar como revisada");
    app.click("tree-footer-action");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .workspaces
            .first()
            .is_some_and(|entry| entry.review.reviewed_at == Some(CommitId::new(HEAD)))
    }));
    assert!(
        app.wait_until(|app| app.text("tree-footer-label") == "No queda nada por revisar"),
        "the footer did not move to the next state: {}",
        app.tree()
    );
    assert_eq!(app.error(), None);
}

#[test]
fn the_done_footer_review_comments_opens_the_panel() {
    let diff = super::code_diff();
    let mut review = review_with_seen(&diff);
    review.drafts.push(Comment {
        id: "draft".into(),
        target: Target::File(RepoPath::new("src/a.rs")),
        body: "revisar".into(),
        reply_to: None,
        made_at: CommitId::new(HEAD),
    });
    let (_fixture, _desktop, mut app) = shell_with(None, review);
    open_a(&mut app);
    assert!(
        app.wait_until(|app| {
            app.text("tree-footer-label") == "Todo visto · 1 comentario sin enviar"
        }),
        "label was {:?}",
        app.text("tree-footer-label")
    );
    assert_eq!(app.text("tree-footer-action"), "Revisar comentarios");
    app.click("tree-footer-action");
    assert!(
        app.wait_until(|app| app.shown("comments-panel") && app.find("comments-panel").is_some()),
        "comments panel did not open: {}",
        app.tree()
    );
    // The header still offers the review mark while comments wait.
    assert!(app.find("mark-done").is_some());
    assert_eq!(app.error(), None);
}

#[test]
fn the_footer_stays_put_and_hands_focus_to_the_replacement_then_to_the_tree() {
    let next = "an-invented-workspace-name-too-long-for-the-changes-tree";
    let (_fixture, desktop, mut app) = shell_with(Some(next), WorkspaceReview::default());
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.text("tree-footer-label") == "Archivos cambiados"));
    let footer = app.bounds("tree-footer");
    let count = app.bounds("tree-footer-count");
    let track = app.bounds("tree-progress-track");
    assert_eq!(count.x + count.width, track.x + track.width);
    desktop.apply(Msg::ToggleSeen(0));
    desktop.apply(Msg::ToggleSeen(1));
    assert!(app.wait_until(|app| app.text("tree-footer-label") == "Todo visto"));
    let mark = app.find("tree-footer-action").unwrap();
    app.ui.input.focus(&app.ui.scene, Some(mark));
    app.keys("Enter");
    let label = format!("Siguiente: {next}");
    assert!(app.wait_until(|app| app.text("tree-footer-action") == label));
    let successor = app.find("tree-footer-action").unwrap();
    assert_ne!(successor, mark);
    assert!(app.wait_until(|app| app.ui.input.focused() == Some(successor)));
    assert_eq!(app.bounds("tree-footer"), footer);
    let action = app.bounds("tree-footer-action");
    let text = app.bounds("tree-footer-label");
    assert!(
        text.width >= 40.,
        "Todo visto should remain readable: {text:?}"
    );
    assert!(text.x + text.width <= action.x);
    assert!(action.x + action.width < footer.x + footer.width);

    desktop.apply(Msg::SetReviewed {
        workspace: next.into(),
        reviewed: true,
    });
    assert!(app.wait_until(|app| app.text("tree-footer-label") == "No queda nada por revisar"));
    assert_eq!(app.bounds("tree-footer"), footer);
    assert!(app.wait_until(|app| {
        let focused = app.ui.input.focused();
        focused.is_some() && focused != Some(successor)
    }));
    assert_eq!(app.error(), None);
}

#[test]
fn the_done_footer_next_pending_opens_the_workspace() {
    let diff = super::code_diff();
    let mut review = review_with_seen(&diff);
    review.mark_reviewed(&CommitId::new(HEAD));
    let (_fixture, desktop, mut app) = shell_with(Some("b"), review);
    desktop.apply(Msg::SetReviewed {
        workspace: "b".into(),
        reviewed: false,
    });
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .workspaces
            .iter()
            .any(|entry| entry.workspace.name == "b" && entry.review.reviewed_at.is_none())
    }));
    open_a(&mut app);
    assert!(
        app.wait_until(|app| {
            app.find("tree-footer-action").is_some()
                && app.text("tree-footer-action") == "Siguiente: b"
        }),
        "footer showed {:?} / {:?}",
        app.find("tree-footer-action"),
        app.find("tree-footer-action")
            .map(|_| app.text("tree-footer-action"))
    );
    app.click("tree-footer-action");
    assert!(app.wait_until(|_| {
        matches!(
            &desktop.state.borrow().route,
            Route::Workspace { name, .. } if name == "b"
        )
    }));
    assert_eq!(app.error(), None);
}

#[test]
fn the_next_footer_hands_focus_to_a_late_tree_unless_the_reader_moves_it() {
    for (move_focus, fails) in [(false, false), (true, false), (false, true), (true, true)] {
        let diff = super::code_diff();
        let mut review = review_with_seen(&diff);
        review.mark_reviewed(&CommitId::new(HEAD));
        let stats = DiffStats::of(&diff);
        let (release, reply) = mpsc::channel();
        let reply = Arc::new(Mutex::new(Some(reply)));
        let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let gate = Arc::clone(&armed);
        let (_fixture, desktop, mut app) =
            shell_with_diff(Some("b"), review, move |ws, snapshot| {
                if ws.name == "b" {
                    if snapshot == Snapshot::Skip {
                        return Err("No cached patch".into());
                    }
                    if gate.load(std::sync::atomic::Ordering::SeqCst)
                        && let Some(reply) = reply.lock().unwrap().take()
                    {
                        let _ = reply.recv();
                        if fails {
                            return Err("The checkout is gone".into());
                        }
                    }
                }
                Ok(diff.clone())
            });
        assert!(
            app.wait_until(|_| desktop.state.borrow().workspaces.iter().any(|entry| {
                entry.workspace.name == "b" && matches!(entry.stats, Load::Failed(_))
            }))
        );
        desktop
            .state
            .borrow_mut()
            .workspaces
            .iter_mut()
            .find(|entry| entry.workspace.name == "b")
            .unwrap()
            .stats = Load::Ready(stats);
        desktop.apply(Msg::SetReviewed {
            workspace: "b".into(),
            reviewed: false,
        });
        open_a(&mut app);
        assert!(app.wait_until(|app| app.text("tree-footer-action") == "Siguiente: b"));
        armed.store(true, std::sync::atomic::Ordering::SeqCst);
        let action = app.find("tree-footer-action").unwrap();
        app.ui.input.focus(&app.ui.scene, Some(action));
        app.keys("Enter");
        assert!(
            app.wait_until(|app| app.find("code-loading").is_some()),
            "{}",
            app.tree()
        );
        assert_eq!(app.ui.input.focused(), app.find("review-focus-handoff"));

        let sidebar = app.find("workspace-a").unwrap();
        if move_focus {
            assert!(app.ui.input.focus(&app.ui.scene, Some(sidebar)));
        }
        release.send(()).unwrap();
        let arrived = if fails { "code-retry" } else { "changes-tree" };
        assert!(app.wait_until(|app| app.shown(arrived)));
        if move_focus {
            app.frames(3);
            assert_eq!(app.ui.input.focused(), Some(sidebar));
        } else if fails {
            assert!(app.wait_until(|app| {
                app.ui.input.focused() == app.find("code-retry")
                    && app.find("review-focus-handoff").is_none()
            }));
        } else {
            assert!(
                app.wait_until(|app| {
                    let focused = app.ui.input.focused();
                    focused.is_some()
                        && (focused == app.find(r#"#changes-tree >> role:treeitem "src""#)
                            || focused == app.find("filter"))
                }),
                "focus stayed at {:?}: {}",
                app.ui.input.focused(),
                app.tree()
            );
        }
        assert_eq!(app.error(), None);
    }
}

#[test]
fn the_w_shortcut_opens_the_next_pending_workspace() {
    let diff = super::code_diff();
    let mut review = review_with_seen(&diff);
    review.mark_reviewed(&CommitId::new(HEAD));
    let (_fixture, desktop, mut app) = shell_with(Some("b"), review);
    desktop.apply(Msg::SetReviewed {
        workspace: "b".into(),
        reviewed: false,
    });
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .workspaces
            .iter()
            .any(|entry| entry.workspace.name == "b" && entry.review.reviewed_at.is_none())
    }));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    app.keys("w");
    assert!(
        app.wait_until(|_| matches!(
            &desktop.state.borrow().route,
            Route::Workspace { name, .. } if name == "b"
        )),
        "w did not open the next pending workspace: {}",
        app.tree()
    );
    assert_eq!(app.error(), None);
}
