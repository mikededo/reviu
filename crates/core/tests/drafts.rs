use std::path::PathBuf;
use std::sync::Arc;

use reviu_core::app::state::{
    AppState, DiffLayout, Effect, Load, Msg, Route, ScrollAlign, ScrollRequest, Settings, Tab,
    WorkspaceEntry, update,
};
use reviu_core::app::view::{
    self, ComposerAnchor, DiffTarget, DraftView, composer_row, diff_target, draft_row, drafts,
    range_target,
};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::review::{Anchor, Comment, ReviewStatus, Side, Target, WorkspaceReview};
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, Repo, RepoPath, Revision, Workspace,
};

fn repo() -> Repo {
    Repo {
        root: PathBuf::from("/repo"),
        name: "reviu".to_string(),
    }
}

fn ws(name: &str, head: &str) -> Workspace {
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

fn entry(name: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: ws(name, &format!("{name}-head")),
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }
}

fn state_with_entries(entries: Vec<WorkspaceEntry>) -> AppState {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    state
}

fn state_with_workspaces(names: &[&str]) -> AppState {
    state_with_entries(names.iter().map(|name| entry(name)).collect())
}

fn open(state: &AppState) -> &reviu_core::app::state::OpenWorkspace {
    state.open.as_ref().expect("open workspace")
}

fn open_diff(state: &mut AppState, name: &str, diff: Diff) {
    update(state, Msg::OpenWorkspace(name.to_string()));
    let request = open(state).request;
    update(
        state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
}

fn rich_diff(head: &str) -> Diff {
    let patch = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,4 +1,5 @@
 context
-removed
+added
+added2
 context2
 tail
diff --git a/src/b.rs b/src/b.rs
--- a/src/b.rs
+++ b/src/b.rs
@@ -10,2 +10,2 @@
-ten
+TEN
 keep
diff --git a/src/c.rs b/src/c.rs
--- a/src/c.rs
+++ b/src/c.rs
@@ -5,2 +5,0 @@
-five
-six
diff --git a/src/d.rs b/src/d.rs
--- a/src/d.rs
+++ b/src/d.rs
@@ -20,0 +20,2 @@
+twenty
+twentyone
";
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new(head),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    }
}

fn save_review(workspace: &str, review: &WorkspaceReview) -> Effect {
    Effect::SaveReview {
        repo: repo(),
        workspace: workspace.to_string(),
        review: review.clone(),
    }
}

#[test]
fn add_draft_anchors_range_captures_excerpt_and_saves_review() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );
    update(&mut state, Msg::ToggleSeen(0));
    let rows = open(&state).rows.clone();
    let tree = open(&state).tree.clone();

    let effects = update(
        &mut state,
        Msg::AddDraft {
            id: "draft-1".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::Old,
            start: 2,
            end: 2,
            body: "  check this  ".to_string(),
        },
    );
    let review = state.workspaces[0].review.clone();
    assert_eq!(review.drafts.len(), 1);
    let draft = &review.drafts[0];
    assert_eq!(draft.id, "draft-1");
    assert_eq!(draft.body, "check this");
    assert_eq!(draft.made_at, CommitId::new("a-head"));
    assert_eq!(
        draft.target,
        Target::Lines(Anchor {
            path: RepoPath::new("src/a.rs"),
            side: Side::Old,
            start: 2,
            end: 2,
            excerpt: "removed".to_string(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        })
    );
    assert_eq!(review.reviewed_at, Some(CommitId::new("a-head")));
    assert_eq!(
        review.status(&CommitId::new("a-head")),
        ReviewStatus::Reviewed
    );
    assert!(review.seen.contains_key(&RepoPath::new("src/a.rs")));
    assert_eq!(effects, vec![save_review("a", &review)]);
    assert!(Arc::ptr_eq(&open(&state).rows, &rows));
    assert!(Arc::ptr_eq(&open(&state).tree, &tree));
    assert_eq!(
        drafts(&state),
        vec![DraftView {
            id: draft.id.clone(),
            body: "check this".to_string(),
            path: "src/a.rs".to_string(),
            side: Some(Side::Old),
            start: Some(2),
            end: Some(2),
            excerpt: "removed".to_string(),
            outdated: false,
            point: None,
            title: None,
        }]
    );
}

#[test]
fn add_draft_accepts_contiguous_ranges_on_both_sides() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));

    let cases = [
        ("src/a.rs", Side::Old, 1, 2, "context", "removed"),
        ("src/a.rs", Side::New, 2, 3, "added", "added2"),
        ("src/c.rs", Side::Old, 5, 6, "five", "six"),
        ("src/d.rs", Side::New, 20, 21, "twenty", "twentyone"),
    ];
    for (index, (path, side, start, end, excerpt, following)) in cases.into_iter().enumerate() {
        let id = format!("range-{index}");
        let effects = update(
            &mut state,
            Msg::AddDraft {
                id: id.clone(),
                workspace: "a".to_string(),
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
                path: RepoPath::new(path),
                side,
                start,
                end,
                body: format!("{path} {start}"),
            },
        );
        assert_eq!(effects.len(), 1);
        let draft = state.workspaces[0]
            .review
            .drafts
            .last()
            .expect("draft added");
        assert_eq!(draft.id, id);
        assert_eq!(
            draft.target,
            Target::Lines(Anchor {
                path: RepoPath::new(path),
                side,
                start,
                end,
                excerpt: excerpt.to_string(),
                following_lines: vec![following.into()],
                context_base: None,
                old_path: None,
            })
        );
    }
    assert_eq!(state.workspaces[0].review.drafts.len(), cases.len());
}

#[test]
fn add_draft_rejects_whitespace_stale_target_and_invalid_ranges() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    let invalid = [
        Msg::AddDraft {
            id: "draft-3".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "   \n\t".to_string(),
        },
        Msg::AddDraft {
            id: "draft-4".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("stale-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "stale".to_string(),
        },
        Msg::AddDraft {
            id: "draft-5".to_string(),
            workspace: "b".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "wrong workspace".to_string(),
        },
        Msg::AddDraft {
            id: "draft-6".to_string(),
            workspace: "missing".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "missing workspace".to_string(),
        },
        Msg::AddDraft {
            id: "draft-7".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/missing.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "missing path".to_string(),
        },
        Msg::AddDraft {
            id: "draft-8".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 0,
            end: 1,
            body: "zero start".to_string(),
        },
        Msg::AddDraft {
            id: "draft-9".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 3,
            end: 2,
            body: "reversed".to_string(),
        },
        Msg::AddDraft {
            id: "draft-10".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/c.rs"),
            side: Side::New,
            start: 5,
            end: 6,
            body: "removed on new side".to_string(),
        },
        Msg::AddDraft {
            id: "draft-11".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/d.rs"),
            side: Side::Old,
            start: 20,
            end: 21,
            body: "added on old side".to_string(),
        },
        Msg::AddDraft {
            id: "draft-12".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/c.rs"),
            side: Side::Old,
            start: 5,
            end: 7,
            body: "missing end".to_string(),
        },
        Msg::AddDraft {
            id: "draft-13".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/b.rs"),
            side: Side::Old,
            start: 10,
            end: 12,
            body: "gap".to_string(),
        },
        Msg::AddDraft {
            id: "draft-base-old".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("changed-base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::Old,
            start: 2,
            end: 2,
            body: "changed base old side".to_string(),
        },
        Msg::AddDraft {
            id: "draft-base-new".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("changed-base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "changed base new side".to_string(),
        },
    ];
    for msg in invalid {
        let before = state.workspaces[0].review.clone();
        state.notice = None;
        let effects = update(&mut state, msg);
        assert!(effects.is_empty());
        assert_eq!(state.workspaces[0].review, before);
        assert!(
            state
                .notice
                .as_ref()
                .is_some_and(|notice| notice.error && !notice.text.is_empty())
        );
    }
    assert!(state.workspaces[0].review.drafts.is_empty());
    assert!(state.workspaces[1].review.drafts.is_empty());

    update(&mut state, Msg::GoHome);
    state.notice = None;
    let effects = update(
        &mut state,
        Msg::AddDraft {
            id: "draft-14".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "not displayed".to_string(),
        },
    );
    assert!(effects.is_empty());
    assert!(state.workspaces[0].review.drafts.is_empty());
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("El diff ha cambiado; vuelve a seleccionar las líneas")
    );
}

#[test]
fn add_draft_rejects_ranges_spanning_hunk_headers() {
    let patch = "\
diff --git a/src/e.rs b/src/e.rs
--- a/src/e.rs
+++ b/src/e.rs
@@ -1 +1 @@
-one
+ONE
@@ -2 +2 @@
-two
+TWO
";
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    };
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff);

    let effects = update(
        &mut state,
        Msg::AddDraft {
            id: "draft-15".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/e.rs"),
            side: Side::Old,
            start: 1,
            end: 2,
            body: "split across hunks".to_string(),
        },
    );
    assert!(effects.is_empty());
    assert!(state.workspaces[0].review.drafts.is_empty());
}

#[test]
fn edit_and_delete_draft_operate_by_identity_and_preserve_review_state() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );
    update(&mut state, Msg::ToggleSeen(0));
    for (id, side, start, end, body) in [
        ("draft-old", Side::Old, 2, 2, "first"),
        ("draft-new", Side::New, 1, 2, "second"),
    ] {
        assert_eq!(
            update(
                &mut state,
                Msg::AddDraft {
                    id: id.to_string(),
                    workspace: "a".to_string(),
                    base: CommitId::new("base"),
                    head: CommitId::new("a-head"),
                    path: RepoPath::new("src/a.rs"),
                    side,
                    start,
                    end,
                    body: body.to_string(),
                },
            )
            .len(),
            1
        );
    }
    let first = state.workspaces[0].review.drafts[0].clone();
    let second = state.workspaces[0].review.drafts[1].clone();
    let rows = open(&state).rows.clone();
    let tree = open(&state).tree.clone();

    let effects = update(
        &mut state,
        Msg::EditDraft {
            workspace: "a".to_string(),
            id: first.id.clone(),
            body: "  edited  ".to_string(),
        },
    );
    let review = state.workspaces[0].review.clone();
    assert_eq!(effects, vec![save_review("a", &review)]);
    assert_eq!(review.drafts.len(), 2);
    assert_eq!(review.drafts[0].id, first.id);
    assert_eq!(review.drafts[0].body, "edited");
    assert_eq!(review.drafts[0].target, first.target);
    assert_eq!(review.drafts[0].made_at, first.made_at);
    assert_eq!(review.drafts[1], second);
    assert_eq!(review.reviewed_at, Some(CommitId::new("a-head")));
    assert!(review.seen.contains_key(&RepoPath::new("src/a.rs")));
    assert!(Arc::ptr_eq(&open(&state).rows, &rows));
    assert!(Arc::ptr_eq(&open(&state).tree, &tree));

    let effects = update(
        &mut state,
        Msg::DeleteDraft {
            workspace: "a".to_string(),
            id: second.id.clone(),
        },
    );
    let review = state.workspaces[0].review.clone();
    assert_eq!(effects[0], save_review("a", &review));
    assert_eq!(review.drafts.len(), 1);
    assert_eq!(review.drafts[0].id, first.id);
    assert_eq!(review.reviewed_at, Some(CommitId::new("a-head")));
    assert!(review.seen.contains_key(&RepoPath::new("src/a.rs")));

    let before = state.workspaces[0].review.clone();
    let invalid = [
        Msg::EditDraft {
            workspace: "a".to_string(),
            id: first.id.clone(),
            body: " \n\t".to_string(),
        },
        Msg::EditDraft {
            workspace: "a".to_string(),
            id: "missing".to_string(),
            body: "no draft".to_string(),
        },
        Msg::DeleteDraft {
            workspace: "a".to_string(),
            id: "missing".to_string(),
        },
        Msg::EditDraft {
            workspace: "b".to_string(),
            id: first.id.clone(),
            body: "wrong workspace".to_string(),
        },
        Msg::DeleteDraft {
            workspace: "b".to_string(),
            id: first.id.clone(),
        },
    ];
    for msg in invalid {
        let effects = update(&mut state, msg);
        assert!(effects.is_empty());
        assert_eq!(state.workspaces[0].review, before);
        assert!(state.workspaces[1].review.drafts.is_empty());
    }
}

#[test]
fn deleted_drafts_can_only_be_restored_by_their_live_undo_token() {
    use std::time::Duration;

    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    for id in ["one", "two", "three"] {
        update(
            &mut state,
            file_draft(id, "a", "base", "a-head", "src/a.rs", id),
        );
    }
    let before = state.workspaces[0].review.clone();
    fn delete(state: &mut AppState) -> u64 {
        let effects = update(
            state,
            Msg::DeleteDraft {
                workspace: "a".into(),
                id: "two".into(),
            },
        );
        let token = state.draft_undo_token().expect("undo token");
        assert_eq!(
            effects[1],
            Effect::ExpireDraftUndo {
                token,
                delay: Duration::from_secs(6)
            }
        );
        token
    }
    let token = delete(&mut state);
    assert_eq!(state.workspaces[0].review.drafts.len(), 2);
    assert_eq!(
        update(&mut state, Msg::UndoDraftDelete(token)),
        [save_review("a", &before)]
    );
    assert_eq!(state.workspaces[0].review, before);

    let latest = delete(&mut state);
    update(&mut state, Msg::DraftUndoExpired(token));
    assert_eq!(state.draft_undo_token(), Some(latest));
    update(&mut state, Msg::DraftUndoExpired(latest));
    assert!(update(&mut state, Msg::UndoDraftDelete(latest)).is_empty());
    assert_eq!(state.workspaces[0].review.drafts.len(), 2);

    let token = {
        update(
            &mut state,
            file_draft("two", "a", "base", "a-head", "src/a.rs", "two"),
        );
        delete(&mut state)
    };
    assert!(state.clear_stale_project_notice());
    assert!(update(&mut state, Msg::UndoDraftDelete(token)).is_empty());
    assert_eq!(state.workspaces[0].review.drafts.len(), 2);
}

#[test]
fn draft_mutations_ignore_wrong_workspace_ids_and_unreadable_reviews() {
    let existing = Comment {
        id: "a0".to_string(),
        target: Target::File(RepoPath::new("src/a.rs")),
        body: "keep".to_string(),
        made_at: CommitId::new("a-head"),
    };
    let unreadable = WorkspaceEntry {
        review: WorkspaceReview {
            drafts: vec![existing.clone()],
            ..WorkspaceReview::default()
        },
        review_error: Some("review broken".to_string()),
        ..entry("a")
    };
    let mut state = state_with_entries(vec![unreadable, entry("b")]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    let before = state.workspaces[0].review.clone();
    for msg in [
        Msg::AddDraft {
            id: "draft-17".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "blocked".to_string(),
        },
        Msg::EditDraft {
            workspace: "a".to_string(),
            id: "a0".to_string(),
            body: "blocked".to_string(),
        },
        Msg::DeleteDraft {
            workspace: "a".to_string(),
            id: "a0".to_string(),
        },
    ] {
        let effects = update(&mut state, msg);
        assert!(effects.is_empty());
        assert_eq!(state.workspaces[0].review, before);
    }

    open_diff(&mut state, "b", rich_diff("b-head"));
    let effects = update(
        &mut state,
        Msg::AddDraft {
            id: "draft-18".to_string(),
            workspace: "b".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("b-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "writable".to_string(),
        },
    );
    assert_eq!(effects.len(), 1);
    let b_id = state.workspaces[1].review.drafts[0].id.clone();
    assert_eq!(state.workspaces[1].review.drafts[0].body, "writable");

    open_diff(&mut state, "a", rich_diff("a-head"));
    let effects = update(
        &mut state,
        Msg::EditDraft {
            workspace: "a".to_string(),
            id: b_id.clone(),
            body: "wrong workspace".to_string(),
        },
    );
    assert!(effects.is_empty());
    let effects = update(
        &mut state,
        Msg::DeleteDraft {
            workspace: "a".to_string(),
            id: b_id.clone(),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(state.workspaces[1].review.drafts[0].id, b_id);
    assert_eq!(state.workspaces[1].review.drafts[0].body, "writable");
    assert_eq!(state.workspaces[0].review.drafts, vec![existing]);
    let effects = update(
        &mut state,
        Msg::EditDraft {
            workspace: "b".to_string(),
            id: "a0".to_string(),
            body: "wrong workspace".to_string(),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(state.workspaces[0].review.drafts[0].body, "keep");
}

#[test]
fn reload_reconciles_draft_journal_and_rejects_duplicate_ids() {
    let existing = Comment {
        id: "existing".to_string(),
        target: Target::File(RepoPath::new("src/b.rs")),
        body: "old".to_string(),
        made_at: CommitId::new("a-head"),
    };
    let mut state = state_with_entries(vec![WorkspaceEntry {
        review: WorkspaceReview {
            drafts: vec![existing.clone()],
            ..WorkspaceReview::default()
        },
        ..entry("a")
    }]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(&mut state, Msg::GoHome);
    let effects = update(&mut state, Msg::Reload);
    assert!(matches!(effects.as_slice(), [Effect::LoadRepo { .. }]));
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert!(open(&state).diff.ready().is_some());

    assert_eq!(
        update(
            &mut state,
            Msg::EditDraft {
                workspace: "a".to_string(),
                id: existing.id.clone(),
                body: "edited during reload".to_string(),
            },
        )
        .len(),
        1
    );
    assert_eq!(
        update(
            &mut state,
            Msg::AddDraft {
                id: "draft-19".to_string(),
                workspace: "a".to_string(),
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
                path: RepoPath::new("src/a.rs"),
                side: Side::Old,
                start: 2,
                end: 2,
                body: "temporary".to_string(),
            },
        )
        .len(),
        1
    );
    assert_eq!(state.workspaces[0].review.drafts[1].id, "draft-19");
    assert_eq!(
        update(
            &mut state,
            Msg::DeleteDraft {
                workspace: "a".to_string(),
                id: "draft-19".to_string(),
            },
        )
        .iter()
        .filter(|effect| matches!(effect, Effect::SaveReview { .. }))
        .count(),
        1
    );
    assert_eq!(
        update(
            &mut state,
            Msg::AddDraft {
                id: "draft-20".to_string(),
                workspace: "a".to_string(),
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
                path: RepoPath::new("src/a.rs"),
                side: Side::New,
                start: 1,
                end: 1,
                body: "second".to_string(),
            },
        )
        .len(),
        1
    );
    assert_eq!(state.workspaces[0].review.drafts[1].id, "draft-20");

    let external = Comment {
        id: "external".to_string(),
        target: Target::Lines(Anchor {
            path: RepoPath::new("src/b.rs"),
            side: Side::Old,
            start: 10,
            end: 10,
            excerpt: "ten".to_string(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
        body: "keep".to_string(),
        made_at: CommitId::new("a-head"),
    };
    let loaded = WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: WorkspaceReview {
            drafts: vec![existing.clone(), external.clone()],
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![loaded]))));
    let review = &state.workspaces[0].review;
    assert_eq!(review.drafts.len(), 3);
    assert_eq!(review.drafts[0].id, existing.id);
    assert_eq!(review.drafts[0].body, "edited during reload");
    assert_eq!(review.drafts[1], external);
    assert_eq!(review.drafts[2].id, "draft-20");
    assert_eq!(
        drafts(&state)
            .into_iter()
            .map(|draft| draft.id)
            .collect::<Vec<_>>(),
        vec![
            existing.id.clone(),
            external.id.clone(),
            "draft-20".to_string()
        ]
    );

    assert_eq!(
        update(
            &mut state,
            Msg::DeleteDraft {
                workspace: "a".to_string(),
                id: "draft-20".to_string(),
            },
        )
        .iter()
        .filter(|effect| matches!(effect, Effect::SaveReview { .. }))
        .count(),
        1
    );
    update(&mut state, Msg::GoHome);
    let effects = update(&mut state, Msg::Reload);
    assert!(matches!(effects.as_slice(), [Effect::LoadRepo { .. }]));
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert_eq!(
        update(
            &mut state,
            Msg::AddDraft {
                id: "draft-21".to_string(),
                workspace: "a".to_string(),
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
                path: RepoPath::new("src/a.rs"),
                side: Side::New,
                start: 1,
                end: 1,
                body: "third".to_string(),
            },
        )
        .len(),
        1
    );
    assert_eq!(
        state.workspaces[0]
            .review
            .drafts
            .last()
            .expect("third draft")
            .id,
        "draft-21"
    );

    let persisted = WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: WorkspaceReview {
            drafts: vec![
                Comment {
                    body: "edited during reload".to_string(),
                    ..existing.clone()
                },
                external.clone(),
            ],
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![persisted]))));
    let review = &state.workspaces[0].review;
    assert_eq!(review.drafts.len(), 3);
    assert_eq!(review.drafts[2].id, "draft-21");

    let before = review.clone();
    state.notice = None;
    assert!(
        update(
            &mut state,
            Msg::AddDraft {
                id: "existing".to_string(),
                workspace: "a".to_string(),
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
                path: RepoPath::new("src/a.rs"),
                side: Side::New,
                start: 1,
                end: 1,
                body: "duplicate".to_string(),
            },
        )
        .is_empty()
    );
    assert_eq!(state.workspaces[0].review, before);
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("No se pudo añadir el borrador")
    );
}

fn review_saves(effects: &[Effect]) -> Vec<(String, WorkspaceReview)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SaveReview {
                repo: save_repo,
                workspace,
                review,
            } => {
                assert_eq!(save_repo, &repo());
                Some((workspace.clone(), review.clone()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn repo_loaded_saves_loaded_review_when_local_delete_is_noop_after_external_replacement() {
    let draft_x = Comment {
        id: "x".to_string(),
        target: Target::File(RepoPath::new("src/a.rs")),
        body: "X".to_string(),
        made_at: CommitId::new("a-head"),
    };
    let draft_y = Comment {
        id: "y".to_string(),
        target: Target::File(RepoPath::new("src/b.rs")),
        body: "Y".to_string(),
        made_at: CommitId::new("a-head"),
    };
    let mut state = state_with_entries(vec![WorkspaceEntry {
        review: WorkspaceReview {
            drafts: vec![draft_x],
            ..WorkspaceReview::default()
        },
        ..entry("a")
    }]);
    assert!(matches!(
        update(&mut state, Msg::Reload).as_slice(),
        [Effect::LoadRepo { .. }]
    ));
    let local = update(
        &mut state,
        Msg::DeleteDraft {
            workspace: "a".to_string(),
            id: "x".to_string(),
        },
    );
    let local_saves = review_saves(&local);
    assert_eq!(local_saves.len(), 1);
    assert!(local_saves[0].1.drafts.is_empty());
    assert!(state.workspaces[0].review.drafts.is_empty());

    let loaded = WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: WorkspaceReview {
            drafts: vec![draft_y.clone()],
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![loaded]))));
    let saves = review_saves(&effects);
    assert_eq!(saves.len(), 1);
    assert_eq!(saves[0].0, "a");
    assert_eq!(saves[0].1.drafts, vec![draft_y.clone()]);
    assert_eq!(state.workspaces[0].review.drafts, vec![draft_y]);
}

#[test]
fn repo_loaded_saves_merged_reviews_in_loaded_order_when_external_changes_interleave() {
    let draft_a = Comment {
        id: "a".to_string(),
        target: Target::File(RepoPath::new("src/a.rs")),
        body: "A".to_string(),
        made_at: CommitId::new("a-head"),
    };
    let draft_b = Comment {
        id: "b".to_string(),
        target: Target::File(RepoPath::new("src/b.rs")),
        body: "B".to_string(),
        made_at: CommitId::new("a-head"),
    };
    let mut state = state_with_entries(vec![
        entry("b"),
        WorkspaceEntry {
            review: WorkspaceReview {
                drafts: vec![draft_a.clone()],
                ..WorkspaceReview::default()
            },
            ..entry("a")
        },
    ]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(&mut state, Msg::GoHome);
    assert!(matches!(
        update(&mut state, Msg::Reload).as_slice(),
        [Effect::LoadRepo { .. }]
    ));
    update(&mut state, Msg::OpenWorkspace("a".to_string()));

    let local = update(
        &mut state,
        Msg::AddDraft {
            id: "c".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "C".to_string(),
        },
    );
    let local_save = review_saves(&local);
    assert_eq!(local_save.len(), 1);
    assert_eq!(local_save[0].0, "a");
    assert_eq!(local_save[0].1.drafts.len(), 2);
    update(
        &mut state,
        Msg::SetHidden {
            workspace: "b".to_string(),
            hidden: true,
        },
    );

    let loaded_b = WorkspaceEntry {
        workspace: ws("b", "b-head"),
        review: WorkspaceReview {
            reviewed_at: Some(CommitId::new("b-head")),
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    let loaded_a = WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: WorkspaceReview {
            drafts: vec![draft_a.clone(), draft_b.clone()],
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![loaded_b, loaded_a]))),
    );
    let saves = review_saves(&effects);
    assert_eq!(saves.len(), 2);
    assert_eq!(saves[0].0, "b");
    assert_eq!(saves[0].1.reviewed_at, Some(CommitId::new("b-head")));
    assert!(saves[0].1.hidden);
    assert_eq!(saves[1].0, "a");
    assert_eq!(
        saves[1]
            .1
            .drafts
            .iter()
            .map(|draft| draft.id.as_str())
            .collect::<Vec<_>>(),
        vec!["a", "b", "c"]
    );
    assert_eq!(state.workspaces[0].review, saves[0].1);
    assert_eq!(state.workspaces[1].review, saves[1].1);
    assert_eq!(
        effects
            .iter()
            .filter(|effect| matches!(effect, Effect::LoadStats { .. }))
            .count(),
        2
    );
}

#[test]
fn repo_loaded_does_not_resave_unchanged_local_or_untouched_reviews() {
    let mut state = state_with_entries(vec![entry("a")]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::Reload);
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let local = update(
        &mut state,
        Msg::AddDraft {
            id: "c".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "C".to_string(),
        },
    );
    assert_eq!(review_saves(&local).len(), 1);

    let loaded_same = entry("a");
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![loaded_same]))));
    assert!(review_saves(&effects).is_empty());
    assert_eq!(state.workspaces[0].review.drafts.len(), 1);

    let mut untouched = state_with_entries(vec![entry("a")]);
    update(&mut untouched, Msg::Reload);
    let external = WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: WorkspaceReview {
            reviewed_at: Some(CommitId::new("a-head")),
            hidden: true,
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    let effects = update(
        &mut untouched,
        Msg::RepoLoaded(Ok((repo(), vec![external.clone()]))),
    );
    assert!(review_saves(&effects).is_empty());
    assert_eq!(untouched.workspaces[0].review, external.review);
}

#[test]
fn repo_loaded_does_not_save_unreadable_or_missing_workspaces() {
    let draft_a = Comment {
        id: "a".to_string(),
        target: Target::File(RepoPath::new("src/a.rs")),
        body: "A".to_string(),
        made_at: CommitId::new("a-head"),
    };
    let mut state = state_with_entries(vec![WorkspaceEntry {
        review: WorkspaceReview {
            drafts: vec![draft_a.clone()],
            ..WorkspaceReview::default()
        },
        ..entry("a")
    }]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::Reload);
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let local = update(
        &mut state,
        Msg::AddDraft {
            id: "c".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "C".to_string(),
        },
    );
    assert_eq!(review_saves(&local).len(), 1);

    let retained = state.workspaces[0].review.clone();
    let unreadable = WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: WorkspaceReview::default(),
        review_error: Some("review broken".to_string()),
        threads: Vec::new(),
        stats: Load::Idle,
    };
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![unreadable, entry("b")]))),
    );
    assert!(review_saves(&effects).is_empty());
    assert_eq!(
        state
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == "a")
            .and_then(|entry| entry.review_error.as_deref()),
        Some("review broken")
    );

    assert_eq!(state.workspaces[0].review, retained);
    assert!(
        state
            .failed_feedback_retries(&["a".into()].into())
            .is_empty()
    );
    assert!(
        review_saves(&update(
            &mut state,
            Msg::SetReviewNote {
                workspace: "a".into(),
                note: "Locked".into(),
            }
        ))
        .is_empty()
    );

    let mut missing = state_with_entries(vec![WorkspaceEntry {
        review: WorkspaceReview {
            drafts: vec![draft_a.clone()],
            ..WorkspaceReview::default()
        },
        ..entry("a")
    }]);
    open_diff(&mut missing, "a", rich_diff("a-head"));
    update(&mut missing, Msg::GoHome);
    update(&mut missing, Msg::Reload);
    update(&mut missing, Msg::OpenWorkspace("a".to_string()));
    update(
        &mut missing,
        Msg::AddDraft {
            id: "c".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "C".to_string(),
        },
    );
    let effects = update(
        &mut missing,
        Msg::RepoLoaded(Ok((repo(), vec![entry("b")]))),
    );
    assert!(review_saves(&effects).is_empty());
}

#[test]
fn repo_loaded_ignores_pending_edits_from_a_different_repo_without_saving() {
    let mut state = state_with_entries(vec![entry("a")]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::Reload);
    update(
        &mut state,
        Msg::SetHidden {
            workspace: "a".to_string(),
            hidden: true,
        },
    );
    let other_repo = Repo {
        root: PathBuf::from("/other"),
        name: "reviu".to_string(),
    };
    let loaded = WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: WorkspaceReview {
            reviewed_at: Some(CommitId::new("a-head")),
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((other_repo, vec![loaded.clone()]))),
    );
    assert!(review_saves(&effects).is_empty());
    assert_eq!(state.workspaces[0].review, loaded.review);
}

#[test]
fn view_drafts_keeps_outdated_drafts_and_reports_optional_targets() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    assert_eq!(
        update(
            &mut state,
            Msg::AddDraft {
                id: "draft-22".to_string(),
                workspace: "a".to_string(),
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
                path: RepoPath::new("src/a.rs"),
                side: Side::New,
                start: 1,
                end: 1,
                body: "line note".to_string(),
            },
        )
        .len(),
        1
    );
    let line_id = state.workspaces[0].review.drafts[0].id.clone();
    update(&mut state, Msg::SetFilter("zzz".to_string()));
    assert!(open(&state).tree.is_empty());
    assert_eq!(
        drafts(&state),
        vec![DraftView {
            id: line_id.clone(),
            body: "line note".to_string(),
            path: "src/a.rs".to_string(),
            side: Some(Side::New),
            start: Some(1),
            end: Some(1),
            excerpt: "context".to_string(),
            outdated: false,
            point: None,
            title: None,
        }]
    );

    let mut changed = rich_diff("a-head");
    changed.files[0].hunks[0].lines[0].text = "changed".to_string().into();
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(changed),
        },
    );
    let views = drafts(&state);
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].id, line_id);
    assert!(views[0].outdated);

    let mut removed = rich_diff("a-head");
    removed
        .files
        .retain(|file| file.path.as_str() != "src/a.rs");
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(removed),
        },
    );
    state.workspaces[0].review.drafts.push(Comment {
        id: "file-note".to_string(),
        target: Target::File(RepoPath::new("src/b.rs")),
        body: "file body".to_string(),
        made_at: CommitId::new("a-head"),
    });
    let views = drafts(&state);
    assert_eq!(views.len(), 2);
    assert_eq!(views[0].id, line_id);
    assert!(views[0].outdated);
    assert_eq!(views[0].path, "src/a.rs");
    assert_eq!(views[1].id, "file-note");
    assert_eq!(views[1].body, "file body");
    assert_eq!(views[1].path, "src/b.rs");
    assert_eq!(views[1].side, None);
    assert_eq!(views[1].start, None);
    assert_eq!(views[1].end, None);
    assert!(!views[1].outdated);

    state.workspaces[1].review.drafts.push(Comment {
        id: "b-note".to_string(),
        target: Target::File(RepoPath::new("src/b.rs")),
        body: "other".to_string(),
        made_at: CommitId::new("b-head"),
    });
    assert!(drafts(&state).iter().all(|draft| draft.id != "b-note"));
    update(&mut state, Msg::GoHome);
    assert!(drafts(&state).is_empty());
}

#[test]
fn add_draft_rejects_empty_and_duplicate_ids_without_writing() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    let add = |state: &mut AppState, workspace: &str, head: &str, id: &str| {
        update(
            state,
            Msg::AddDraft {
                id: id.to_string(),
                workspace: workspace.to_string(),
                base: CommitId::new("base"),
                head: CommitId::new(head),
                path: RepoPath::new("src/a.rs"),
                side: Side::New,
                start: 1,
                end: 1,
                body: "note".to_string(),
            },
        )
    };
    assert_eq!(add(&mut state, "a", "a-head", "d1").len(), 1);
    let before = state.workspaces[0].review.clone();
    for id in ["", "   ", "d1"] {
        state.notice = None;
        assert!(add(&mut state, "a", "a-head", id).is_empty());
        assert_eq!(state.workspaces[0].review, before);
        assert_eq!(
            state.notice.as_ref().map(|notice| notice.text.as_str()),
            Some("No se pudo añadir el borrador")
        );
    }

    open_diff(&mut state, "b", rich_diff("b-head"));
    let before_b = state.workspaces[1].review.clone();
    state.notice = None;
    assert!(add(&mut state, "b", "b-head", "d1").is_empty());
    assert_eq!(state.workspaces[1].review, before_b);
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("No se pudo añadir el borrador")
    );
}

#[test]
fn add_draft_shows_spanish_feedback_for_empty_body_and_stale_target() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    let before = state.workspaces[0].review.clone();
    state.notice = None;
    let effects = update(
        &mut state,
        Msg::AddDraft {
            id: "empty-body".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: " \n\t".to_string(),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(state.workspaces[0].review, before);
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("El comentario no puede estar vacío")
    );

    state.notice = None;
    let effects = update(
        &mut state,
        Msg::AddDraft {
            id: "stale".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("old-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "stale".to_string(),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(state.workspaces[0].review, before);
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("El diff ha cambiado; vuelve a seleccionar las líneas")
    );
}

#[test]
fn diff_target_resolves_active_unified_and_split_rows_for_each_side() {
    let mut state = state_with_workspaces(&["a"]);
    assert_eq!(diff_target(&state, 0, Side::Old), None);
    open_diff(&mut state, "a", rich_diff("a-head"));
    let target = |side, line| DiffTarget {
        workspace: "a".to_string(),
        base: CommitId::new("base"),
        head: CommitId::new("a-head"),
        path: "src/a.rs".to_string(),
        side,
        line,
    };

    assert_eq!(diff_target(&state, 0, Side::Old), None);
    assert_eq!(diff_target(&state, 1, Side::Old), None);
    assert_eq!(
        diff_target(&state, 2, Side::Old),
        Some(target(Side::Old, 1))
    );
    assert_eq!(
        diff_target(&state, 2, Side::New),
        Some(target(Side::New, 1))
    );
    assert_eq!(
        diff_target(&state, 3, Side::Old),
        Some(target(Side::Old, 2))
    );
    assert_eq!(diff_target(&state, 3, Side::New), None);
    assert_eq!(
        diff_target(&state, 4, Side::New),
        Some(target(Side::New, 2))
    );
    assert_eq!(diff_target(&state, 4, Side::Old), None);

    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert_eq!(
        diff_target(&state, 2, Side::Old),
        Some(target(Side::Old, 1))
    );
    assert_eq!(
        diff_target(&state, 2, Side::New),
        Some(target(Side::New, 1))
    );
    assert_eq!(
        diff_target(&state, 3, Side::Old),
        Some(target(Side::Old, 2))
    );
    assert_eq!(
        diff_target(&state, 3, Side::New),
        Some(target(Side::New, 2))
    );
    assert_eq!(diff_target(&state, 4, Side::Old), None);
    assert_eq!(
        diff_target(&state, 4, Side::New),
        Some(target(Side::New, 3))
    );
    assert_eq!(diff_target(&state, 999, Side::Old), None);

    update(&mut state, Msg::GoHome);
    assert_eq!(diff_target(&state, 2, Side::Old), None);
}

#[test]
fn draft_row_and_scroll_to_draft_require_a_current_valid_line_anchor() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    let effects = update(
        &mut state,
        Msg::AddDraft {
            id: "range".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 2,
            end: 3,
            body: "nota".to_string(),
        },
    );
    assert_eq!(effects.len(), 1);
    let row = draft_row(&state, "a", "range").expect("draft anchor row");
    assert_eq!(
        composer_row(
            &state,
            ComposerAnchor {
                workspace: "a",
                base: Some("base"),
                head: Some("a-head"),
                path: "src/a.rs",
                side: Side::New,
                line: 3,
                outdated: false,
                draft_id: Some("range"),
            }
        ),
        Some(row)
    );
    assert_eq!(draft_row(&state, "a", "missing"), None);
    assert_eq!(draft_row(&state, "b", "range"), None);

    update(&mut state, Msg::SetComposerSession { session: Some(7) });
    update(
        &mut state,
        Msg::ScrollToDraft {
            workspace: "a".to_string(),
            id: "range".to_string(),
        },
    );
    let request = open(&state).scroll_to.expect("scroll request");
    assert_eq!(request.row, row);
    update(&mut state, Msg::ScrollApplied(request.id));
    assert!(open(&state).scroll_to.is_none());

    update(&mut state, Msg::ToggleSeen(0));
    assert!(open(&state).collapsed.contains(&RepoPath::new("src/a.rs")));
    assert_eq!(draft_row(&state, "a", "range"), None);
    update(
        &mut state,
        Msg::ScrollToDraft {
            workspace: "a".to_string(),
            id: "range".to_string(),
        },
    );
    assert!(open(&state).scroll_to.is_none());
    update(&mut state, Msg::ToggleSeen(0));

    update(
        &mut state,
        Msg::AddFileDraft {
            id: "file".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            body: "archivo".to_string(),
        },
    );
    assert_eq!(draft_row(&state, "a", "file"), None);

    update(&mut state, Msg::Reload);
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(rich_diff("other-head")),
        },
    );
    assert_eq!(draft_row(&state, "a", "range"), Some(row));
    assert_eq!(
        composer_row(
            &state,
            ComposerAnchor {
                workspace: "a",
                base: Some("base"),
                head: Some("a-head"),
                path: "src/a.rs",
                side: Side::New,
                line: 3,
                outdated: false,
                draft_id: None,
            }
        ),
        None
    );
    assert_eq!(
        composer_row(
            &state,
            ComposerAnchor {
                workspace: "a",
                base: Some("base"),
                head: Some("other-head"),
                path: "src/a.rs",
                side: Side::New,
                line: 3,
                outdated: false,
                draft_id: Some("range"),
            }
        ),
        Some(row)
    );
    assert_eq!(
        composer_row(
            &state,
            ComposerAnchor {
                workspace: "a",
                base: Some("base"),
                head: Some("other-head"),
                path: "src/a.rs",
                side: Side::New,
                line: 3,
                outdated: false,
                draft_id: Some("file"),
            }
        ),
        None
    );
}

#[test]
fn scroll_to_composer_scopes_its_reveal_to_the_composer_session_and_row_generation() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(&mut state, Msg::SetComposerSession { session: Some(7) });
    update(
        &mut state,
        Msg::ScrollToComposer {
            row: 3,
            session: 7,
            delta: 12.0,
        },
    );
    assert_eq!(
        open(&state).scroll_to,
        Some(ScrollRequest {
            id: 1,
            row: 3,
            align: ScrollAlign::Nearest,
            delta: Some(12.0),
        })
    );
    update(
        &mut state,
        Msg::ScrollToComposer {
            row: 3,
            session: 8,
            delta: 12.0,
        },
    );
    assert_eq!(open(&state).scroll_to.map(|scroll| scroll.id), Some(1));
    update(
        &mut state,
        Msg::ScrollToComposer {
            row: 999,
            session: 7,
            delta: 12.0,
        },
    );
    assert_eq!(open(&state).scroll_to.map(|scroll| scroll.id), Some(1));

    update(&mut state, Msg::SetComposerSession { session: None });
    assert_eq!(open(&state).scroll_to, None);
    update(&mut state, Msg::SetComposerSession { session: Some(9) });
    update(
        &mut state,
        Msg::ScrollToComposer {
            row: 3,
            session: 9,
            delta: 12.0,
        },
    );
    assert!(open(&state).scroll_to.is_some());
    update(&mut state, Msg::SetComposerSession { session: Some(10) });
    assert_eq!(open(&state).scroll_to, None);
    update(
        &mut state,
        Msg::ScrollToComposer {
            row: 3,
            session: 10,
            delta: 12.0,
        },
    );
    update(&mut state, Msg::SetTab(Tab::Guide));
    assert_eq!(open(&state).scroll_to, None);
    update(&mut state, Msg::SetTab(Tab::Code));
    update(
        &mut state,
        Msg::ScrollToComposer {
            row: 3,
            session: 10,
            delta: 12.0,
        },
    );
    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    assert_ne!(
        open(&state).scroll_to.map(|scroll| scroll.align),
        Some(ScrollAlign::Nearest)
    );
    update(&mut state, Msg::SetComposerSession { session: Some(11) });
    update(
        &mut state,
        Msg::ScrollToComposer {
            row: 3,
            session: 11,
            delta: 12.0,
        },
    );
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert_eq!(open(&state).scroll_to, None);
    update(
        &mut state,
        Msg::ScrollToComposer {
            row: 3,
            session: 11,
            delta: 12.0,
        },
    );
    update(&mut state, Msg::OpenWorkspace("b".to_string()));
    assert_eq!(open(&state).scroll_to, None);
}

#[test]
fn composer_jump_and_reveal_share_one_composer_scope_and_drop_rules() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(
        &mut state,
        Msg::AddDraft {
            id: "range".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 2,
            end: 3,
            body: "nota".to_string(),
        },
    );
    let row = draft_row(&state, "a", "range").expect("draft anchor row");
    update(
        &mut state,
        Msg::ScrollToDraft {
            workspace: "a".to_string(),
            id: "range".to_string(),
        },
    );
    assert_eq!(
        open(&state).scroll_to,
        None,
        "a jump without a composer session is not composer-scoped"
    );

    update(&mut state, Msg::SetComposerSession { session: Some(7) });
    update(
        &mut state,
        Msg::ScrollToDraft {
            workspace: "a".to_string(),
            id: "range".to_string(),
        },
    );
    assert_eq!(
        open(&state).scroll_to,
        Some(ScrollRequest {
            id: 1,
            row,
            align: ScrollAlign::Start,
            delta: None,
        })
    );
    update(&mut state, Msg::ScrollApplied(1));
    assert_eq!(open(&state).scroll_to, None);

    update(
        &mut state,
        Msg::ScrollToDraft {
            workspace: "a".to_string(),
            id: "range".to_string(),
        },
    );
    update(&mut state, Msg::SetComposerSession { session: None });
    assert_eq!(open(&state).scroll_to, None);

    update(&mut state, Msg::SetComposerSession { session: Some(8) });
    update(
        &mut state,
        Msg::ScrollToDraft {
            workspace: "a".to_string(),
            id: "range".to_string(),
        },
    );
    assert!(open(&state).scroll_to.is_some());
    update(&mut state, Msg::SetTab(Tab::Guide));
    assert_eq!(open(&state).scroll_to, None);

    update(&mut state, Msg::SetTab(Tab::Code));
    update(&mut state, Msg::SetComposerSession { session: Some(9) });
    update(
        &mut state,
        Msg::ScrollToDraft {
            workspace: "a".to_string(),
            id: "range".to_string(),
        },
    );
    assert!(open(&state).scroll_to.is_some());
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert_eq!(open(&state).scroll_to, None);
}

#[test]
fn scroll_to_draft_is_ignored_outside_the_code_tab() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(
        &mut state,
        Msg::AddDraft {
            id: "far".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 2,
            end: 3,
            body: "nota".to_string(),
        },
    );
    update(&mut state, Msg::SetTab(Tab::Guide));
    update(
        &mut state,
        Msg::ScrollToDraft {
            workspace: "a".to_string(),
            id: "far".to_string(),
        },
    );
    assert_eq!(open(&state).scroll_to, None);
    update(&mut state, Msg::SetTab(Tab::Code));
    update(&mut state, Msg::SetComposerSession { session: Some(7) });
    update(
        &mut state,
        Msg::ScrollToDraft {
            workspace: "a".to_string(),
            id: "far".to_string(),
        },
    );
    assert_eq!(
        open(&state).scroll_to.map(|scroll| scroll.align),
        Some(ScrollAlign::Start)
    );
}

#[test]
fn drag_range_requires_both_endpoints_in_the_same_hunk_and_side() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    assert_eq!(
        range_target(&state, 5, 4, Side::New),
        diff_target(&state, 4, Side::New)
    );
    assert!(range_target(&state, 3, 5, Side::New).is_none());
    assert!(range_target(&state, 4, 11, Side::New).is_none());
    assert!(range_target(&state, 5, 1, Side::Old).is_none());
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert_eq!(
        range_target(&state, 3, 4, Side::New),
        diff_target(&state, 4, Side::New)
    );
    assert!(range_target(&state, 3, 4, Side::Old).is_none());
}

fn context_diff(head: &str) -> Diff {
    let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -3,1 +3,2 @@\n-3\n+three\n+extra\n@@ -7,4 +8,4 @@\n-7\n+seven\n 8\n 9\n 10\n";
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new(head),
        },
        files: parse_git_patch(patch).expect("context patch"),
    }
}

fn context_reply(state: &mut AppState, row: usize, source: &str) -> Msg {
    let effects = update(state, Msg::ExpandContext { row });
    let [
        Effect::LoadContext {
            request,
            file,
            gap,
            diff,
            previous,
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("no context request for row {row}");
    };
    let current = previous
        .as_ref()
        .map_or(&diff.files[*file], |entry| &entry.file);
    let result =
        reviu_core::app::context::expand(current, *gap, source).ok_or("invalid base".into());
    Msg::ContextLoaded {
        request: *request,
        file: *file,
        result,
    }
}

#[test]
fn expanded_context_draft_stays_current_after_reopening_the_same_diff() {
    let mut state = state_with_workspaces(&["a"]);
    let diff = context_diff("a-head");
    let source = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
    open_diff(&mut state, "a", diff.clone());
    let reply = context_reply(&mut state, 1, source);
    update(&mut state, reply);
    let effects = update(
        &mut state,
        Msg::AddDraft {
            id: "context".into(),
            workspace: "a".into(),
            base: diff.range.base.clone(),
            head: diff.range.head.clone(),
            path: diff.files[0].path.clone(),
            side: Side::Old,
            start: 1,
            end: 2,
            body: "Check context".into(),
        },
    );
    let [Effect::SaveReview { review, .. }] = effects.as_slice() else {
        panic!("expected a draft save");
    };
    assert!(!drafts(&state)[0].outdated);

    let mut restored = entry("a");
    restored.review = serde_json::from_slice(&serde_json::to_vec(review).unwrap()).unwrap();
    let mut reopened = state_with_entries(vec![restored]);
    open_diff(&mut reopened, "a", diff);
    assert!(open(&reopened).rows.expanded.is_empty());
    assert!(!drafts(&reopened)[0].outdated);
    let reply = context_reply(&mut reopened, 1, source);
    update(&mut reopened, reply);
    assert!(!drafts(&reopened)[0].outdated);
}

#[test]
fn reading_position_tracks_the_same_side_and_line_when_context_arrives() {
    for layout in [DiffLayout::Unified, DiffLayout::Split] {
        let mut state = state_with_workspaces(&["a"]);
        let diff = context_diff("a-head");
        open_diff(&mut state, "a", diff.clone());
        update(&mut state, Msg::SetLayout(layout));
        let source = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11";
        for gap in [1, 0] {
            let before = open(&state).rows.clone();
            let row = before
                .rows
                .iter()
                .position(|row| {
                    matches!(row,
                        reviu_core::app::diff_rows::Row::HunkHeader { hunk, .. } if hunk == gap
                    )
                })
                .expect("gap");
            let reply = context_reply(&mut state, row, source);
            let targets = (0..before.rows.len())
                .flat_map(|i| [(i, Side::Old), (i, Side::New)])
                .filter_map(|(i, side)| {
                    diff_target(&state, i, side).map(|target| (i, side, target))
                })
                .collect::<Vec<_>>();
            update(&mut state, reply);
            let after = &open(&state).rows;
            assert_eq!(after.row_after_context(&before, &diff, row), Some(row));
            for (i, side, target) in targets {
                let new_row = after
                    .row_after_context(&before, &diff, i)
                    .expect("reading row");
                assert_eq!(diff_target(&state, new_row, side), Some(target));
            }
        }
    }
}

#[test]
fn tail_control_tracks_first_revealed_line_before_the_next_file() {
    for layout in [DiffLayout::Unified, DiffLayout::Split] {
        let mut state = state_with_workspaces(&["a"]);
        let mut diff = context_diff("a-head");
        let mut second = diff.files[0].clone();
        second.path = RepoPath::new("b.rs");
        diff.files.push(second);
        open_diff(&mut state, "a", diff.clone());
        update(&mut state, Msg::SetLayout(layout));
        let before = open(&state).rows.clone();
        let tail = before.row_of_file(1).expect("next file") - 1;
        let reply = context_reply(
            &mut state,
            tail,
            "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13",
        );
        update(&mut state, reply);
        let after = &open(&state).rows;
        let row = after
            .row_after_context(&before, &diff, tail)
            .expect("expanded tail");
        assert_eq!(row, tail);
        assert_eq!(
            diff_target(&state, row, Side::Old)
                .expect("first revealed line")
                .line,
            11
        );
        assert_eq!(
            after.row_after_context(&before, &diff, tail + 1),
            after.row_of_file(1)
        );
    }
}

#[test]
fn expands_between_hunks_without_changing_review_identity_or_navigation() {
    use reviu_core::app::view::{RowView, row_view};
    let mut state = state_with_workspaces(&["a", "b"]);
    let diff = context_diff("a-head");
    open_diff(&mut state, "a", diff.clone());
    update(&mut state, Msg::ToggleSeen(0));
    if open(&state).collapsed.contains(&diff.files[0].path) {
        update(&mut state, Msg::ToggleCollapsed(0));
    }
    let review = state.workspaces[0].review.clone();
    assert!(matches!(
        row_view(&state, 5),
        Some(RowView::HunkHeader {
            omitted: Some(3),
            ..
        })
    ));
    let source = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11";
    let reply = context_reply(&mut state, 5, source);
    assert!(update(&mut state, Msg::ExpandContext { row: 5 }).is_empty());
    update(&mut state, reply);
    assert!(
        matches!(row_view(&state, 6), Some(RowView::Line { old_no: Some(4), new_no: Some(5), ref text, .. }) if text == "4")
    );
    assert_eq!(diff_target(&state, 8, Side::New).expect("new").line, 7);
    assert_eq!(open(&state).rows.next_change(&diff, 3), Some(9));
    assert_eq!(open(&state).rows.prev_change(&diff, 9), Some(2));
    assert_eq!(state.workspaces[0].review, review);
    assert!(state.workspaces[0].review.is_seen(&diff.files[0]));
    assert_eq!(open(&state).diff.ready().expect("diff").as_ref(), &diff);
    let reply = context_reply(&mut state, 1, source);
    update(&mut state, reply);
    let last = open(&state).rows.rows.len() - 1;
    assert_eq!(
        row_view(&state, last),
        Some(RowView::Tail { omitted: Some(1) })
    );
    let reply = context_reply(&mut state, last, source);
    update(&mut state, reply);
    let projected = &open(&state).rows.expanded[&0].file;
    assert_eq!(projected.fingerprint, diff.files[0].fingerprint);
    let lines: Vec<_> = projected.hunks.iter().flat_map(|h| &h.lines).collect();
    assert!(lines.last().expect("last line").no_newline);
    assert_eq!(
        lines
            .iter()
            .filter_map(|line| line.new_no)
            .collect::<Vec<_>>(),
        (1..=12).collect::<Vec<_>>()
    );
    assert_eq!(
        lines
            .iter()
            .filter_map(|line| line.old_no)
            .collect::<Vec<_>>(),
        (1..=11).collect::<Vec<_>>()
    );
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    update(&mut state, Msg::ToggleCollapsed(0));
    update(&mut state, Msg::ToggleCollapsed(0));
    update(&mut state, Msg::OpenWorkspace("b".into()));
    open_diff(&mut state, "a", diff);
    assert_eq!(open(&state).rows.expanded.len(), 1);
    assert_eq!(diff_target(&state, 2, Side::Old).expect("first").line, 1);
}

#[test]
fn context_ignores_stale_replies_rejects_mismatches_and_allows_retry() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", context_diff("first"));
    let source = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
    let reply = context_reply(&mut state, 1, source);
    open_diff(&mut state, "a", context_diff("second"));
    update(&mut state, reply);
    assert!(open(&state).rows.expanded.is_empty());
    let mismatch = context_reply(&mut state, 1, "1\n2\nwrong");
    update(&mut state, mismatch);
    assert!(state.notice.is_some());
    assert!(open(&state).rows.expanded.is_empty());
    let reply = context_reply(&mut state, 1, source);
    update(&mut state, reply);
    assert!(state.notice.is_none());
    assert!(
        !open(&state)
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, reviu_core::app::diff_rows::Row::Tail { .. }))
    );
    open_diff(&mut state, "a", context_diff("third"));
    assert!(open(&state).rows.expanded.is_empty());
}

fn file_draft(id: &str, workspace: &str, base: &str, head: &str, path: &str, body: &str) -> Msg {
    Msg::AddFileDraft {
        id: id.into(),
        workspace: workspace.into(),
        base: CommitId::new(base),
        head: CommitId::new(head),
        path: RepoPath::new(path),
        body: body.into(),
    }
}

fn file_diff_with_binary(head: &str) -> Diff {
    let patch = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1 +1 @@
-old
+new
diff --git a/img.png b/img.png
new file mode 100644
index 0000000..1111111
Binary files /dev/null and b/img.png differ
";
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new(head),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    }
}

#[test]
fn add_file_draft_anchors_file_target_without_side_and_saves_review() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );
    update(&mut state, Msg::ToggleSeen(0));
    let rows = open(&state).rows.clone();
    let tree = open(&state).tree.clone();
    assert!(open(&state).collapsed.contains(&RepoPath::new("src/a.rs")));

    let effects = update(
        &mut state,
        file_draft("file-1", "a", "base", "a-head", "src/a.rs", "  file note  "),
    );
    let review = state.workspaces[0].review.clone();
    assert_eq!(effects, vec![save_review("a", &review)]);
    assert_eq!(review.drafts.len(), 1);
    let draft = &review.drafts[0];
    assert_eq!(draft.id, "file-1");
    assert_eq!(draft.body, "file note");
    assert_eq!(draft.made_at, CommitId::new("a-head"));
    assert_eq!(draft.target, Target::File(RepoPath::new("src/a.rs")));
    assert_eq!(review.reviewed_at, Some(CommitId::new("a-head")));
    assert!(review.seen.contains_key(&RepoPath::new("src/a.rs")));
    assert!(Arc::ptr_eq(&open(&state).rows, &rows));
    assert!(Arc::ptr_eq(&open(&state).tree, &tree));
    assert_eq!(
        drafts(&state),
        vec![DraftView {
            id: "file-1".to_string(),
            body: "file note".to_string(),
            path: "src/a.rs".to_string(),
            side: None,
            start: None,
            end: None,
            excerpt: String::new(),
            outdated: false,
            point: None,
            title: None,
        }]
    );

    let effects = update(
        &mut state,
        Msg::EditDraft {
            workspace: "a".to_string(),
            id: "file-1".to_string(),
            body: "  edited  ".to_string(),
        },
    );
    let review = state.workspaces[0].review.clone();
    assert_eq!(effects, vec![save_review("a", &review)]);
    assert_eq!(review.drafts[0].body, "edited");
    assert_eq!(
        review.drafts[0].target,
        Target::File(RepoPath::new("src/a.rs"))
    );
    assert_eq!(review.reviewed_at, Some(CommitId::new("a-head")));
    assert!(review.seen.contains_key(&RepoPath::new("src/a.rs")));

    let effects = update(
        &mut state,
        Msg::DeleteDraft {
            workspace: "a".to_string(),
            id: "file-1".to_string(),
        },
    );
    let review = state.workspaces[0].review.clone();
    assert_eq!(effects[0], save_review("a", &review));
    assert!(review.drafts.is_empty());
    assert_eq!(review.reviewed_at, Some(CommitId::new("a-head")));
}

#[test]
fn add_file_draft_accepts_folded_and_binary_paths_and_rejects_invalid() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", file_diff_with_binary("a-head"));
    update(&mut state, Msg::ToggleSeen(0));
    assert!(open(&state).collapsed.contains(&RepoPath::new("src/a.rs")));

    let folded = update(
        &mut state,
        file_draft("folded", "a", "base", "a-head", "src/a.rs", "folded"),
    );
    assert_eq!(review_saves(&folded).len(), 1);
    let binary = update(
        &mut state,
        file_draft("binary", "a", "base", "a-head", "img.png", "binary"),
    );
    assert_eq!(review_saves(&binary).len(), 1);
    let views = drafts(&state);
    assert_eq!(views.len(), 2);
    assert_eq!(views[1].id, "binary");
    assert_eq!(views[1].path, "img.png");
    assert_eq!(views[1].side, None);
    assert_eq!(views[1].start, None);
    assert_eq!(views[1].end, None);
    assert!(!views[1].outdated);

    let stale = "El diff ha cambiado. Vuelve a seleccionar el archivo.";
    let failed = "No se pudo añadir el borrador";
    let invalid = [
        (
            file_draft("empty-body", "a", "base", "a-head", "src/a.rs", "   \n\t"),
            "El comentario no puede estar vacío",
        ),
        (
            file_draft("   ", "a", "base", "a-head", "src/a.rs", "blank id"),
            failed,
        ),
        (
            file_draft("folded", "a", "base", "a-head", "src/a.rs", "duplicate"),
            failed,
        ),
        (
            file_draft("stale-head", "a", "base", "old-head", "src/a.rs", "stale"),
            stale,
        ),
        (
            file_draft("stale-base", "a", "old-base", "a-head", "src/a.rs", "stale"),
            stale,
        ),
        (
            file_draft(
                "wrong-workspace",
                "b",
                "base",
                "a-head",
                "src/a.rs",
                "wrong workspace",
            ),
            stale,
        ),
        (
            file_draft(
                "missing-workspace",
                "missing",
                "base",
                "a-head",
                "src/a.rs",
                "missing workspace",
            ),
            stale,
        ),
        (
            file_draft(
                "missing-path",
                "a",
                "base",
                "a-head",
                "src/missing.rs",
                "missing path",
            ),
            stale,
        ),
        (
            file_draft(
                "different-path",
                "a",
                "base",
                "a-head",
                "src/a.rs ",
                "inexact path",
            ),
            stale,
        ),
    ];
    for (msg, expected) in invalid {
        let before = state.workspaces[0].review.clone();
        state.notice = None;
        let effects = update(&mut state, msg);
        assert!(effects.is_empty());
        assert_eq!(state.workspaces[0].review, before);
        assert!(state.workspaces[1].review.drafts.is_empty());
        assert_eq!(
            state.notice.as_ref().map(|notice| notice.text.as_str()),
            Some(expected)
        );
    }

    let mut unreadable = state_with_entries(vec![WorkspaceEntry {
        review_error: Some("review broken".to_string()),
        ..entry("a")
    }]);
    open_diff(&mut unreadable, "a", file_diff_with_binary("a-head"));
    let before = unreadable.workspaces[0].review.clone();
    unreadable.notice = None;
    let effects = update(
        &mut unreadable,
        file_draft("blocked", "a", "base", "a-head", "img.png", "blocked"),
    );
    assert!(effects.is_empty());
    assert_eq!(unreadable.workspaces[0].review, before);
    assert_eq!(
        unreadable
            .notice
            .as_ref()
            .map(|notice| notice.text.as_str()),
        Some(failed)
    );
}

#[test]
fn tree_counts_file_and_line_drafts_by_exact_path_including_outdated_anchors() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    assert_eq!(
        update(
            &mut state,
            Msg::AddDraft {
                id: "line-a".to_string(),
                workspace: "a".to_string(),
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
                path: RepoPath::new("src/a.rs"),
                side: Side::Old,
                start: 2,
                end: 2,
                body: "line".to_string(),
            },
        )
        .len(),
        1
    );
    for (id, path) in [("file-a", "src/a.rs"), ("file-b", "src/b.rs")] {
        assert_eq!(
            update(
                &mut state,
                Msg::AddFileDraft {
                    id: id.to_string(),
                    workspace: "a".to_string(),
                    base: CommitId::new("base"),
                    head: CommitId::new("a-head"),
                    path: RepoPath::new(path),
                    body: "file".to_string(),
                },
            )
            .len(),
            1
        );
    }

    let counts = |state: &AppState| {
        let rows = reviu_core::app::view::tree(state);
        let dir = rows.iter().find(|row| row.path == "src").expect("dir row");
        assert!(dir.dir);
        assert_eq!(dir.drafts, 0);
        let count = |path: &str| {
            rows.iter()
                .find(|row| row.path == path)
                .expect("file row")
                .drafts
        };
        [
            count("src/a.rs"),
            count("src/b.rs"),
            count("src/c.rs"),
            count("src/d.rs"),
        ]
    };
    assert_eq!(counts(&state), [2, 1, 0, 0]);

    let mut changed = rich_diff("a-head");
    changed.files[0].hunks[0].lines[1].text = "replaced".to_string().into();
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(changed),
        },
    );
    let views = drafts(&state);
    assert!(
        views
            .iter()
            .find(|draft| draft.id == "line-a")
            .is_some_and(|draft| draft.outdated)
    );
    assert!(
        !views
            .iter()
            .find(|draft| draft.id == "file-a")
            .expect("file draft")
            .outdated
    );
    assert_eq!(counts(&state), [2, 1, 0, 0]);
}

#[test]
fn preview_checks_every_commented_line_even_when_the_first_line_still_matches() {
    let mut state = state_with_workspaces(&["a"]);
    let mut original = rich_diff("a-head");
    for index in [2, 3] {
        original.files[0].hunks[0].lines[index].text = "}".to_string().into();
    }
    open_diff(&mut state, "a", original.clone());
    update(
        &mut state,
        Msg::AddDraft {
            id: "range".into(),
            workspace: "a".into(),
            base: original.range.base.clone(),
            head: original.range.head.clone(),
            path: original.files[0].path.clone(),
            side: Side::New,
            start: 2,
            end: 4,
            body: "Check range".into(),
        },
    );
    let mut legacy = state.workspaces[0].review.drafts[0].clone();
    legacy.id = "legacy".into();
    legacy.target = serde_json::from_str(
        r#"{"lines":{"path":"src/a.rs","side":"new","start":2,"end":4,"excerpt":"}"}}"#,
    )
    .unwrap();
    state.workspaces[0].review.drafts.push(legacy);
    let outdated = |state: &AppState| {
        view::review_preview(state).files[0]
            .items
            .iter()
            .map(|item| item.outdated)
            .collect::<Vec<_>>()
    };
    assert_eq!(outdated(&state), [false, false]);
    let mut middle_changed = original.clone();
    middle_changed.files[0].hunks[0].lines[3].text = "changed".to_string().into();
    let mut shifted = original.clone();
    shifted.files[0].hunks[0].lines.remove(2);
    for line in &mut shifted.files[0].hunks[0].lines[2..] {
        line.new_no = line.new_no.map(|number| number - 1);
    }
    for candidate in [middle_changed, shifted] {
        let request = open(&state).request;
        update(
            &mut state,
            Msg::DiffLoaded {
                request,
                result: Ok(candidate),
            },
        );
        assert_eq!(outdated(&state), [true, false]);
    }
}

#[test]
fn changing_only_the_base_updates_old_side_anchor_validity_and_restores_the_original() {
    let mut state = state_with_workspaces(&["a"]);
    let original = rich_diff("a-head");
    open_diff(&mut state, "a", original.clone());

    for (id, side, start, end) in [
        ("old-context", Side::Old, 1, 1),
        ("old-removed", Side::Old, 2, 2),
        ("new-added", Side::New, 2, 2),
    ] {
        assert_eq!(
            update(
                &mut state,
                Msg::AddDraft {
                    id: id.to_string(),
                    workspace: "a".to_string(),
                    base: CommitId::new("base"),
                    head: CommitId::new("a-head"),
                    path: RepoPath::new("src/a.rs"),
                    side,
                    start,
                    end,
                    body: id.to_string(),
                },
            )
            .len(),
            1
        );
    }
    assert_eq!(
        update(
            &mut state,
            Msg::AddFileDraft {
                id: "file-a".to_string(),
                workspace: "a".to_string(),
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
                path: RepoPath::new("src/a.rs"),
                body: "file".to_string(),
            },
        )
        .len(),
        1
    );
    let stored = state.workspaces[0].review.drafts.clone();
    let outdated = |state: &AppState, id: &str| {
        drafts(state)
            .into_iter()
            .find(|view| view.id == id)
            .expect("draft view")
            .outdated
    };
    for id in ["old-context", "old-removed", "new-added", "file-a"] {
        assert!(!outdated(&state, id), "{id}");
    }

    let mut changed_base = rich_diff("a-head");
    changed_base.range.base = CommitId::new("changed-base");
    changed_base.files[0].hunks[0].lines[1].text = "replaced".to_string().into();
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(changed_base),
        },
    );
    assert!(!outdated(&state, "old-context"));
    assert!(outdated(&state, "old-removed"));
    assert!(!outdated(&state, "new-added"));
    assert!(!outdated(&state, "file-a"));
    assert_eq!(state.workspaces[0].review.drafts, stored);

    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(original),
        },
    );
    for id in ["old-context", "old-removed", "new-added", "file-a"] {
        assert!(!outdated(&state, id), "{id}");
    }
    assert_eq!(state.workspaces[0].review.drafts, stored);
}

#[test]
fn view_drafts_marks_removed_file_target_outdated_and_keeps_it_filtered() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    assert_eq!(
        update(
            &mut state,
            file_draft("file-b", "a", "base", "a-head", "src/b.rs", "  file b  "),
        )
        .len(),
        1
    );
    update(&mut state, Msg::SetFilter("zzz".to_string()));
    assert!(
        reviu_core::app::view::tree(&state).is_empty(),
        "filter hides the tree"
    );
    assert_eq!(
        drafts(&state),
        vec![DraftView {
            id: "file-b".to_string(),
            body: "file b".to_string(),
            path: "src/b.rs".to_string(),
            side: None,
            start: None,
            end: None,
            excerpt: String::new(),
            outdated: false,
            point: None,
            title: None,
        }]
    );

    let mut removed = rich_diff("a-head");
    removed
        .files
        .retain(|file| file.path.as_str() != "src/b.rs");
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(removed),
        },
    );
    assert_eq!(
        drafts(&state),
        vec![DraftView {
            id: "file-b".to_string(),
            body: "file b".to_string(),
            path: "src/b.rs".to_string(),
            side: None,
            start: None,
            end: None,
            excerpt: String::new(),
            outdated: true,
            point: None,
            title: None,
        }]
    );
    assert!(reviu_core::app::view::tree(&state).is_empty());
}

#[test]
fn file_draft_persists_and_reconciles_pending_edits_on_repo_reload() {
    let mut state = state_with_entries(vec![entry("a")]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(&mut state, Msg::GoHome);
    let effects = update(&mut state, Msg::Reload);
    assert!(matches!(effects.as_slice(), [Effect::LoadRepo { .. }]));
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let local = update(
        &mut state,
        file_draft("file-local", "a", "base", "a-head", "src/a.rs", "local"),
    );
    let local_saves = review_saves(&local);
    assert_eq!(local_saves.len(), 1);
    assert_eq!(local_saves[0].1.drafts.len(), 1);
    assert_eq!(
        local_saves[0].1.drafts[0].target,
        Target::File(RepoPath::new("src/a.rs"))
    );

    let external = Comment {
        id: "external".to_string(),
        target: Target::File(RepoPath::new("src/b.rs")),
        body: "external".to_string(),
        made_at: CommitId::new("a-head"),
    };
    let loaded = WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: WorkspaceReview {
            drafts: vec![external.clone()],
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![loaded]))));
    let saves = review_saves(&effects);
    assert_eq!(saves.len(), 1);
    assert_eq!(saves[0].0, "a");
    assert_eq!(saves[0].1.drafts.len(), 2);
    assert_eq!(saves[0].1.drafts[0], external);
    assert_eq!(saves[0].1.drafts[1].id, "file-local");
    assert_eq!(
        saves[0].1.drafts[1].target,
        Target::File(RepoPath::new("src/a.rs"))
    );
    assert_eq!(state.workspaces[0].review, saves[0].1);
}

#[test]
fn a_new_base_invalidates_pending_context_even_when_the_patch_is_identical() {
    use reviu_core::app::state::Comparison;
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", context_diff("current"));
    let old = context_reply(&mut state, 1, "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n");
    let base = CommitId::new("a".repeat(40));
    state.workspaces[0].review.reviewed_at = Some(base.clone());
    update(
        &mut state,
        Msg::SelectComparison(Comparison::SinceReview { base: base.clone() }),
    );
    let request = open(&state).request;
    let mut diff = context_diff("current");
    diff.range.base = base.clone();
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
    update(&mut state, old);
    assert!(open(&state).rows.expanded.is_empty());
    let request = update(&mut state, Msg::ExpandContext { row: 1 });
    assert!(matches!(request.as_slice(),[Effect::LoadContext {diff,..}] if diff.range.base==base));
}

#[test]
fn reveal_draft_unfolds_and_scrolls_to_the_first_anchored_line_without_a_composer() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(
        &mut state,
        Msg::AddDraft {
            id: "range".into(),
            workspace: "a".into(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::Old,
            start: 2,
            end: 3,
            body: "En las dos líneas anteriores".into(),
        },
    );
    let preview = view::review_preview(&state);
    assert_eq!(
        preview.files[0].items[0].range.as_deref(),
        Some("L2–L3 (anterior)")
    );
    update(&mut state, Msg::ToggleCollapsed(0));
    update(&mut state, Msg::SetTab(Tab::Guide));
    update(
        &mut state,
        Msg::RevealDraft {
            workspace: "a".into(),
            id: "range".into(),
        },
    );

    assert!(matches!(
        state.route,
        Route::Workspace { tab: Tab::Code, .. }
    ));
    let open_view = open(&state);
    assert!(!open_view.collapsed.contains(&RepoPath::new("src/a.rs")));
    let request = open_view.scroll_to.expect("reveal scroll");
    assert_eq!(request.align, ScrollAlign::Start);
    assert!(matches!(
        view::row_view(&state, request.row),
        Some(view::RowView::Line {
            old_no: Some(2),
            ..
        })
    ));

    // That jump showed no held file, so src/a.rs (three changed lines) still
    // follows a lower limit; a jump while it is held shows it.
    let size_note = |state: &AppState| {
        open(state).rows.rows.iter().any(|row| {
            matches!(
                row,
                reviu_core::app::diff_rows::Row::Note {
                    file: 0,
                    note: reviu_core::app::diff_rows::FileNote::Large { lines: 3 },
                }
            )
        })
    };
    update(&mut state, Msg::SetLargeDiffLines(2));
    assert!(size_note(&state));
    update(
        &mut state,
        Msg::RevealDraft {
            workspace: "a".into(),
            id: "range".into(),
        },
    );
    assert!(!size_note(&state));
    let request = open(&state).scroll_to.expect("reveal scroll");
    assert!(matches!(
        view::row_view(&state, request.row),
        Some(view::RowView::Line {
            old_no: Some(2),
            ..
        })
    ));
}

#[test]
fn reveal_draft_uses_the_header_for_whole_files_and_stale_lines_and_ignores_missing_files() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    for (id, target) in [
        ("file", Target::File(RepoPath::new("src/b.rs"))),
        (
            "stale",
            Target::Lines(Anchor {
                path: RepoPath::new("src/b.rs"),
                side: Side::New,
                start: 10,
                end: 10,
                excerpt: "previous excerpt".into(),
                following_lines: Vec::new(),
                context_base: None,
                old_path: None,
            }),
        ),
        ("gone", Target::File(RepoPath::new("gone.rs"))),
    ] {
        state.workspaces[0].review.drafts.push(Comment {
            id: id.into(),
            target,
            body: "Revisar".into(),
            made_at: CommitId::new("a-head"),
        });
    }
    update(&mut state, Msg::ToggleCollapsed(1));
    let revealable: Vec<(String, bool)> = reviu_core::app::view::review_preview(&state)
        .files
        .iter()
        .flat_map(|group| &group.items)
        .map(|item| (item.id.clone(), item.revealable))
        .collect();
    assert_eq!(
        revealable,
        [
            ("gone".to_string(), false),
            ("file".to_string(), true),
            ("stale".to_string(), true),
        ]
    );
    let header = open(&state).rows.row_of_file(1).unwrap();
    for id in ["file", "stale"] {
        update(
            &mut state,
            Msg::RevealDraft {
                workspace: "a".into(),
                id: id.into(),
            },
        );
        let request = open(&state).scroll_to.expect("header scroll");
        assert_eq!(request.row, header);
        assert!(open(&state).collapsed.contains(&RepoPath::new("src/b.rs")));
    }
    let previous = open(&state).scroll_to;
    update(
        &mut state,
        Msg::RevealDraft {
            workspace: "a".into(),
            id: "gone".into(),
        },
    );
    assert_eq!(open(&state).scroll_to, previous);
}

#[test]
fn a_quoted_line_keeps_its_indentation_in_the_review_message() {
    let mut state = state_with_workspaces(&["a"]);
    let mut diff = rich_diff("a-head");
    diff.files[0].hunks[0].lines[2].text = "\t    call();".into();
    open_diff(&mut state, "a", diff);
    update(
        &mut state,
        Msg::AddDraft {
            id: "indent".into(),
            workspace: "a".into(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 2,
            end: 2,
            body: "Check the call".into(),
        },
    );
    assert!(
        view::review_preview(&state)
            .message
            .contains("\n> \t    call();\nCheck the call")
    );
}

#[test]
fn renamed_file_line_comments_cite_the_path_for_the_commented_side() {
    let mut state = state_with_workspaces(&["a"]);
    let mut diff = rich_diff("a-head");
    diff.files[0].status = reviu_core::domain::diff::FileStatus::Renamed;
    diff.files[0].old_path = Some(RepoPath::new("src/old.rs"));
    open_diff(&mut state, "a", diff.clone());
    for (id, side) in [("old", Side::Old), ("new", Side::New)] {
        update(
            &mut state,
            Msg::AddDraft {
                id: id.into(),
                workspace: "a".into(),
                base: diff.range.base.clone(),
                head: diff.range.head.clone(),
                path: diff.files[0].path.clone(),
                side,
                start: 2,
                end: 2,
                body: id.into(),
            },
        );
    }
    let preview = view::review_preview(&state);
    assert_eq!(preview.files[0].path, "src/a.rs");
    assert!(
        preview
            .message
            .contains("\nsrc/old.rs:L2 (anterior)\n> removed\nold")
    );
    assert!(preview.message.contains("\nsrc/a.rs:L2\n> added\nnew"));

    let mut restarted = entry("a");
    restarted.review =
        serde_json::from_slice(&serde_json::to_vec(&state.workspaces[0].review).unwrap()).unwrap();
    let mut state = state_with_entries(vec![restarted]);
    diff.files[0].old_path = None;
    diff.files[0].status = reviu_core::domain::diff::FileStatus::Modified;
    open_diff(&mut state, "a", diff);
    assert!(
        view::review_preview(&state)
            .message
            .contains("\nsrc/old.rs:L2 (anterior)\n")
    );
}

#[test]
fn review_preview_groups_excerpts_guide_drafts_and_the_general_note() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(
        &mut state,
        Msg::AddDraft {
            id: "range".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 2,
            end: 3,
            body: "El rango está mal".to_string(),
        },
    );
    update(
        &mut state,
        file_draft(
            "file-a",
            "a",
            "base",
            "a-head",
            "src/a.rs",
            "Nota de archivo",
        ),
    );
    update(
        &mut state,
        file_draft(
            "file-b",
            "a",
            "base",
            "a-head",
            "src/b.rs",
            "El archivo sobra",
        ),
    );
    update(
        &mut state,
        Msg::AddGuideDraft {
            id: "guide-1".to_string(),
            workspace: "a".to_string(),
            point: "fecha-de-alta/visual".to_string(),
            title: "La tarjeta decía una fecha equivocada".to_string(),
            body: "El 1/2/2024 no era la fecha de alta.".to_string(),
        },
    );
    update(
        &mut state,
        Msg::AddGuideDraft {
            id: "guide-2".to_string(),
            workspace: "a".to_string(),
            point: "fecha-de-alta".to_string(),
            title: "La regla de la tarifa plana".to_string(),
            body: "Doce meses completos.".to_string(),
        },
    );
    let guide_draft = state.workspaces[0]
        .review
        .drafts
        .iter()
        .find(|draft| draft.id == "guide-1")
        .expect("guide draft");
    assert_eq!(
        guide_draft.target,
        Target::Guide {
            point: "fecha-de-alta/visual".to_string(),
            title: "La tarjeta decía una fecha equivocada".to_string(),
        }
    );
    assert_eq!(guide_draft.made_at, CommitId::new("a-head"));
    update(
        &mut state,
        Msg::SetReviewNote {
            workspace: "a".to_string(),
            note: "  Mirar el borde  ".to_string(),
        },
    );

    let preview = view::review_preview(&state);
    assert_eq!(
        preview
            .files
            .iter()
            .map(|group| group.path.as_str())
            .collect::<Vec<_>>(),
        vec!["src/a.rs", "src/b.rs"]
    );
    assert_eq!(preview.files[0].items[0].excerpt, "added");
    assert_eq!(preview.revision, "a-head");
    assert_eq!(preview.files[0].dir, "src/");
    assert_eq!(preview.files[0].name, "a.rs");
    assert_eq!(preview.files[0].items[0].range.as_deref(), Some("L2–L3"));
    assert_eq!(preview.files[0].items[1].range, None);
    assert_eq!(preview.files[0].items[1].excerpt, "");
    assert_eq!(
        preview
            .guide
            .iter()
            .map(|item| (item.point.as_str(), item.title.as_str(), item.body.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (
                "fecha-de-alta/visual",
                "La tarjeta decía una fecha equivocada",
                "El 1/2/2024 no era la fecha de alta."
            ),
            (
                "fecha-de-alta",
                "La regla de la tarifa plana",
                "Doce meses completos."
            )
        ]
    );
    assert_eq!(
        preview.message,
        "\
Feedback de revisión · a (rev a-head)

src/a.rs:L2–L3
> added
El rango está mal

src/a.rs:Archivo
Nota de archivo

src/b.rs:Archivo
El archivo sobra

Sobre la guía
La tarjeta decía una fecha equivocada
El 1/2/2024 no era la fecha de alta.

La regla de la tarifa plana
Doce meses completos.

Nota general
Mirar el borde"
    );

    let drafts = drafts(&state);
    assert_eq!(
        drafts
            .iter()
            .filter(|draft| draft.point.is_some())
            .map(|draft| (draft.id.as_str(), draft.title.as_deref()))
            .collect::<Vec<_>>(),
        vec![
            ("guide-1", Some("La tarjeta decía una fecha equivocada")),
            ("guide-2", Some("La regla de la tarifa plana")),
        ]
    );

    update(
        &mut state,
        Msg::SetReviewNote {
            workspace: "a".to_string(),
            note: "   ".to_string(),
        },
    );
    let blank = view::review_preview(&state);
    assert!(!blank.message.contains("Nota general"));
    assert_eq!(state.workspaces[0].review.note, "   ");

    let mut changed = rich_diff("a-head");
    changed.files[0].hunks[0].lines[2].text = "replaced".to_string().into();
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(changed),
        },
    );
    let stale = view::review_preview(&state);
    assert!(stale.files[0].items[0].outdated);
    assert!(stale.message.contains("src/a.rs:L2–L3 · desactualizado"));
    assert!(stale.message.contains("> added"));
    assert!(stale.message.contains("Sobre la guía"));
}

#[test]
fn review_note_and_guide_drafts_survive_navigation_reload_and_a_failed_save() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff("a-head"));
    update(
        &mut state,
        file_draft(
            "file-a",
            "a",
            "base",
            "a-head",
            "src/a.rs",
            "Nota de archivo",
        ),
    );
    update(
        &mut state,
        Msg::AddGuideDraft {
            id: "d1".to_string(),
            workspace: "a".to_string(),
            point: "fecha-de-alta".to_string(),
            title: "La fecha de alta".to_string(),
            body: "¿Es la fecha correcta?".to_string(),
        },
    );
    update(
        &mut state,
        Msg::AddGuideDraft {
            id: "d2".to_string(),
            workspace: "a".to_string(),
            point: "fecha-de-alta/context".to_string(),
            title: "La regla".to_string(),
            body: "¿Y las pruebas?".to_string(),
        },
    );

    let effects = update(
        &mut state,
        Msg::SetReviewNote {
            workspace: "a".to_string(),
            note: "conservar".to_string(),
        },
    );
    assert_eq!(review_saves(&effects)[0].1.note, "conservar");
    assert!(
        update(
            &mut state,
            Msg::SetReviewNote {
                workspace: "a".to_string(),
                note: "conservar".to_string(),
            },
        )
        .is_empty()
    );

    update(&mut state, Msg::GoHome);
    assert!(view::review_preview(&state).message.is_empty());
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(rich_diff("a-head")),
        },
    );
    assert_eq!(view::review_preview(&state).note, "conservar");
    assert!(
        view::review_preview(&state)
            .message
            .contains("Nota de archivo")
    );
    assert!(
        view::review_preview(&state)
            .message
            .contains("Sobre la guía")
    );

    update(&mut state, Msg::Saved(Err("disk".to_string())));
    assert_eq!(state.workspaces[0].review.note, "conservar");
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("No se pudo guardar")
    );

    let deleted = update(
        &mut state,
        Msg::DeleteDraft {
            workspace: "a".to_string(),
            id: "d1".to_string(),
        },
    );
    assert_eq!(review_saves(&deleted)[0].1.drafts.len(), 2);
    assert_eq!(state.workspaces[0].review.note, "conservar");
    assert_eq!(state.workspaces[0].review.drafts.len(), 2);
    assert!(
        update(
            &mut state,
            Msg::DeleteDraft {
                workspace: "a".to_string(),
                id: "missing".to_string(),
            },
        )
        .is_empty()
    );

    state.workspaces[0].review_error = Some("no se pudo leer".to_string());
    update(
        &mut state,
        Msg::SetReviewNote {
            workspace: "a".to_string(),
            note: "bloqueada".to_string(),
        },
    );
    update(
        &mut state,
        Msg::DeleteDraft {
            workspace: "a".to_string(),
            id: "d2".to_string(),
        },
    );
    update(
        &mut state,
        Msg::AddGuideDraft {
            id: "d3".to_string(),
            workspace: "a".to_string(),
            point: "otro".to_string(),
            title: "Otro".to_string(),
            body: "No debe entrar".to_string(),
        },
    );
    assert_eq!(state.workspaces[0].review.note, "conservar");
    assert!(
        state.workspaces[0]
            .review
            .drafts
            .iter()
            .any(|draft| draft.id == "d2")
    );
    assert!(
        !state.workspaces[0]
            .review
            .drafts
            .iter()
            .any(|draft| draft.id == "d3")
    );
    assert!(!view::review_preview(&state).editable);
    state.workspaces[0].review_error = None;

    update(&mut state, Msg::GoHome);
    let effects = update(&mut state, Msg::Reload);
    assert!(matches!(effects.as_slice(), [Effect::LoadRepo { .. }]));
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let noted = update(
        &mut state,
        Msg::SetReviewNote {
            workspace: "a".to_string(),
            note: "tras recarga".to_string(),
        },
    );
    assert_eq!(review_saves(&noted)[0].1.note, "tras recarga");
    let disk = WorkspaceReview {
        note: "conservar".to_string(),
        drafts: state.workspaces[0].review.drafts.clone(),
        read_stops: state.workspaces[0].review.read_stops.clone(),
        guide_request: state.workspaces[0].review.guide_request.clone(),
        ..WorkspaceReview::default()
    };
    let loaded = WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: disk,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![loaded]))));
    assert_eq!(state.workspaces[0].review.note, "tras recarga");
    assert_eq!(state.workspaces[0].review.drafts[0].id, "file-a");
    assert!(
        state.workspaces[0]
            .review
            .drafts
            .iter()
            .any(|draft| draft.id == "d2")
    );
    assert!(
        !state.workspaces[0]
            .review
            .drafts
            .iter()
            .any(|draft| draft.id == "d1")
    );
}
