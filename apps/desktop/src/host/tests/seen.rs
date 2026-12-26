use std::rc::Rc;
use std::sync::Arc;

use reviu_core::app::state::Msg;
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::review::WorkspaceReview;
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
        app.wait_until(|app| app.shown("expand-seen-3")),
        "seen gap did not render: {}",
        app.tree()
    );
    assert!(!app.shown(r#"#diff-list >> "l0""#));

    app.click("expand-seen-3");
    assert!(
        app.wait_until(|app| !app.shown("expand-seen-3")),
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
