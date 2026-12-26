use std::path::PathBuf;
use std::sync::Arc;

use reviu_core::app::diff_map::{MAP_BUCKETS, diff_map};
use reviu_core::app::state::{AppState, Load, Msg, Settings, WorkspaceEntry, update};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::review::{Anchor, Comment, SentComment, Side, Target, WorkspaceReview};
use reviu_core::domain::workspace::{ChangeId, CommitId, DiffRange, Repo, Revision, Workspace};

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

fn entry(name: &str, review: WorkspaceReview) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: ws(name, &format!("{name}-head")),
        review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }
}

fn added_patch(path: &str, lines: usize) -> String {
    let mut patch = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{lines} @@\n"
    );
    for index in 0..lines {
        patch.push_str(&format!("+line {index}\n"));
    }
    patch
}

fn diff_of(paths: &[(&str, usize)], head: &str) -> Diff {
    let patch: String = paths
        .iter()
        .map(|(path, lines)| added_patch(path, *lines))
        .collect();
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new(head),
        },
        files: parse_git_patch(&patch).expect("fixture patch parses"),
    }
}

fn state_with(entries: Vec<WorkspaceEntry>) -> AppState {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    state
}

fn open(state: &mut AppState, name: &str, diff: Diff) {
    update(state, Msg::OpenWorkspace(name.to_string()));
    let request = state.open.as_ref().expect("open workspace").request;
    update(
        state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
}

#[test]
fn buckets_cover_a_huge_diff_and_keep_one_changed_line_visible() {
    const LINES: usize = 140_000;
    let mut patch = String::with_capacity(LINES * 3);
    patch.push_str(
        "diff --git a/huge.rs b/huge.rs\n--- a/huge.rs\n+++ b/huge.rs\n@@ -1,139999 +1,140000 @@\n",
    );
    for index in 0..139_999 {
        if index == 123_456 {
            patch.push_str("+changed\n");
        }
        patch.push_str(" ctx\n");
    }
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("head"),
        },
        files: parse_git_patch(&patch).expect("large patch parses"),
    };
    let mut state = state_with(vec![entry("a", WorkspaceReview::default())]);
    open(&mut state, "a", diff);
    let rows = state.open.as_ref().expect("open").rows.rows.len();
    assert!(rows > LINES);
    let map = diff_map(&state).expect("map");
    assert_eq!(map.rows, rows);
    assert_eq!(map.buckets.len(), MAP_BUCKETS);
    let changed: Vec<usize> = map
        .buckets
        .iter()
        .enumerate()
        .filter(|(_, bucket)| bucket.added)
        .map(|(index, _)| index)
        .collect();
    assert_eq!(changed.len(), 1, "one added line marks one bucket");
    let changed_row = 1 + 1 + 123_456;
    assert_eq!(changed[0], changed_row * MAP_BUCKETS / rows);
    assert!(map.buckets.iter().all(|bucket| !bucket.removed));
}

#[test]
fn comments_mark_the_lines_and_the_file_header_when_hidden() {
    let diff = diff_of(&[("a.rs", 3), ("b.rs", 2)], "a-head");
    let mut review = WorkspaceReview::default();
    review.sent_comments.push(SentComment {
        id: "sent".into(),
        comment: Comment {
            id: "sent-comment".into(),
            target: Target::Lines(Anchor {
                path: reviu_core::domain::workspace::RepoPath::new("a.rs"),
                side: Side::New,
                start: 2,
                end: 2,
                excerpt: "line 1".into(),
                following_lines: Vec::new(),
                context_base: None,
                old_path: None,
            }),
            body: "sent".into(),
            reply_to: None,
            made_at: CommitId::new("a-head"),
        },
        head: CommitId::new("a-head"),
        thread: "thread".into(),
    });
    let mut state = state_with(vec![entry("a", review)]);
    open(&mut state, "a", diff);
    update(
        &mut state,
        Msg::AddFileDraft {
            id: "file-draft".into(),
            workspace: "a".into(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: reviu_core::domain::workspace::RepoPath::new("b.rs"),
            body: "file".into(),
        },
    );
    update(
        &mut state,
        Msg::AddDraft {
            id: "line-draft".into(),
            workspace: "a".into(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: reviu_core::domain::workspace::RepoPath::new("a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            body: "draft".into(),
        },
    );
    let rows = state.open.as_ref().expect("open").rows.clone();
    let a_start = rows.row_of_file(0).expect("a header");
    let b_start = rows.row_of_file(1).expect("b header");
    let map = diff_map(&state).expect("map");
    // Small diff: one bucket per row.
    assert_eq!(map.buckets.len(), rows.rows.len());
    assert!(
        !map.buckets[a_start].comment,
        "a visible line comment sits on its line, not the header"
    );
    assert!(map.buckets[a_start + 1 + 1].comment, "a.rs line 1 draft");
    assert!(
        map.buckets[a_start + 1 + 2].comment,
        "a.rs line 2 sent comment"
    );
    assert!(
        map.buckets[b_start].comment,
        "file target marks b.rs header"
    );

    update(&mut state, Msg::ToggleCollapsed(0));
    let map = diff_map(&state).expect("collapsed map");
    assert!(
        map.buckets[0].comment,
        "collapsed a.rs holds both line comments"
    );
    assert!(map.buckets[0].added);
    assert_eq!(
        map.buckets.iter().filter(|bucket| bucket.comment).count(),
        2
    );
}

#[test]
fn map_comments_follow_the_same_path_as_reveal_after_a_rename() {
    use reviu_core::app::view::review_preview;
    use reviu_core::domain::workspace::RepoPath;

    let old = RepoPath::new("old.rs");
    let new = RepoPath::new("new.rs");
    let mut diff = diff_of(&[("new.rs", 2)], "a-head");
    diff.files[0].old_path = Some(old.clone());
    let mut review = WorkspaceReview::default();
    for (id, path) in [("before", old), ("after", new)] {
        review.drafts.push(Comment {
            id: id.into(),
            target: Target::File(path),
            body: "An invented comment".into(),
            reply_to: None,
            made_at: CommitId::new("a-head"),
        });
    }
    let mut state = state_with(vec![entry("a", review)]);
    open(&mut state, "a", diff);
    let comments = review_preview(&state).files;
    assert!(comments[0].items[0].revealable);
    assert!(!comments[1].items[0].revealable);
    assert!(diff_map(&state).unwrap().buckets[0].comment);

    update(
        &mut state,
        Msg::DeleteDraft {
            workspace: "a".into(),
            id: "after".into(),
        },
    );
    assert!(
        diff_map(&state)
            .unwrap()
            .buckets
            .iter()
            .all(|bucket| !bucket.comment)
    );
}

#[test]
fn sent_marks_follow_verified_code_instead_of_stale_line_numbers() {
    let path = reviu_core::domain::workspace::RepoPath::new("a.rs");
    let diff = diff_of(&[("a.rs", 4)], "a-head");
    let mut review = WorkspaceReview::default();
    for (id, excerpt) in [("moved", "line 2"), ("gone", "no longer here")] {
        review.sent_comments.push(SentComment {
            id: id.into(),
            comment: Comment {
                id: id.into(),
                target: Target::Lines(Anchor {
                    path: path.clone(),
                    side: Side::New,
                    start: 1,
                    end: 1,
                    excerpt: excerpt.into(),
                    following_lines: Vec::new(),
                    context_base: None,
                    old_path: None,
                }),
                body: "An invented comment".into(),
                reply_to: None,
                made_at: CommitId::new("earlier"),
            },
            head: CommitId::new("earlier"),
            thread: "thread".into(),
        });
    }
    let mut state = state_with(vec![entry("a", review)]);
    open(&mut state, "a", diff);
    let map = diff_map(&state).unwrap();
    let markers: Vec<_> = map
        .buckets
        .iter()
        .enumerate()
        .filter_map(|(row, bucket)| bucket.comment.then_some(row))
        .collect();
    assert_eq!(
        markers,
        [0, 4],
        "outdated uses the header; the moved anchor follows line 3"
    );
}

#[test]
fn identical_workspace_names_and_row_counts_do_not_reuse_another_projects_map() {
    let first = diff_of(&[("a.rs", 3)], "default-head");
    let mut review = WorkspaceReview::default();
    review.mark_seen(&first.files[0]);
    let mut state = state_with(vec![entry("default", review)]);
    open(&mut state, "default", first.clone());
    update(&mut state, Msg::ToggleCollapsed(0));
    let original = diff_map(&state).unwrap();
    assert!(original.buckets.iter().all(|bucket| bucket.seen));

    let mut second = entry("default", WorkspaceReview::default());
    second.workspace.path = PathBuf::from("/other/default");
    update(
        &mut state,
        Msg::RepoLoaded(Ok((
            Repo {
                root: PathBuf::from("/other"),
                name: "other".into(),
            },
            vec![second],
        ))),
    );
    if state
        .open
        .as_ref()
        .and_then(|open| open.diff.ready())
        .is_none()
    {
        open(&mut state, "default", first);
    }
    let map = diff_map(&state).unwrap();
    assert_eq!(original.rows, map.rows);
    assert!(map.buckets.iter().all(|bucket| !bucket.seen));
}

#[test]
fn seen_files_dim_their_rows_and_rebuild_after_a_seen_change() {
    let diff = diff_of(&[("a.rs", 2), ("b.rs", 2)], "a-head");
    let mut review = WorkspaceReview::default();
    review.mark_seen(&diff.files[0]);
    let mut state = state_with(vec![entry("a", review)]);
    open(&mut state, "a", diff);
    let rows = state.open.as_ref().expect("open").rows.clone();
    let a_start = rows.row_of_file(0).expect("a");
    let b_start = rows.row_of_file(1).expect("b");
    let before = diff_map(&state).expect("map");
    assert!(
        (a_start..b_start).all(|row| before.buckets[row].seen),
        "the seen file stays dimmed"
    );
    assert!(
        (b_start..rows.rows.len()).all(|row| !before.buckets[row].seen),
        "the unseen file is not dimmed"
    );

    update(&mut state, Msg::ToggleSeen(1));
    let after = diff_map(&state).expect("map");
    let rows_after = state.open.as_ref().expect("open").rows.clone();
    assert_ne!(before, after);
    assert!(
        (0..rows_after.rows.len()).all(|row| after.buckets[row].seen),
        "both files are seen now"
    );
}

#[test]
fn map_buckets_are_reused_when_nothing_changed() {
    let diff = diff_of(&[("a.rs", 2), ("b.rs", 2)], "a-head");
    let mut state = state_with(vec![entry("a", WorkspaceReview::default())]);
    open(&mut state, "a", diff);
    let first = diff_map(&state).expect("map");
    let second = diff_map(&state).expect("map");
    assert!(Arc::ptr_eq(&first, &second));
    update(&mut state, Msg::SetFilter("a.rs".into()));
    let filtered = diff_map(&state).expect("map");
    assert!(
        Arc::ptr_eq(&first, &filtered),
        "a tree filter rebuilds no map"
    );
    update(&mut state, Msg::ToggleSeen(0));
    let changed = diff_map(&state).expect("map");
    assert!(!Arc::ptr_eq(&first, &changed));
}

#[test]
fn empty_and_loading_diffs_have_no_map() {
    let mut state = state_with(vec![entry("a", WorkspaceReview::default())]);
    assert!(diff_map(&state).is_none());
    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(diff_map(&state).is_none(), "loading diff has no map");
    let request = state.open.as_ref().expect("open").request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(Diff {
                range: DiffRange {
                    base: CommitId::new("base"),
                    head: CommitId::new("a-head"),
                },
                files: Vec::new(),
            }),
        },
    );
    assert_eq!(diff_map(&state).expect("empty map").rows, 0);
}
