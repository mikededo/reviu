use std::path::{Path, PathBuf};

use reviu_core::app::stack::{Stack, StackLevel};
use reviu_core::app::state::{
    AppState, DiffLayout, DiffStats, Effect, FileKind, Load, Msg, Route, Settings, Tab,
    WorkspaceEntry, update,
};
use reviu_core::app::view::{
    COMPOSER_MAX_WIDTH, COMPOSER_MIN_WIDTH, ComposerAnchor, ComposerLayout, LineTreatment, RowView,
    SideLine, SidebarItem, TreeProgress, composer_layout, composer_reveal_delta, composer_row,
    header, hidden_files, home, longest_line, needs_project, projects, row_count, row_view,
    seen_count, sidebar, tilde_path, tree, tree_progress,
};
use reviu_core::domain::config::Config;
use reviu_core::domain::diff::{Diff, LineKind, parse_git_patch};
use reviu_core::domain::review::{Comment, ReviewStatus, Side, Target, WorkspaceReview};
use reviu_core::domain::workspace::{
    BookmarkLevel, ChangeId, CommitId, DiffRange, HistoryCommit, Repo, RepoPath, Revision,
    Workspace, WorkspaceBookmarks, WorkspaceParent,
};
use reviu_core::ports::ThreadInfo;

fn sidebar_items(state: &AppState) -> Vec<SidebarItem> {
    sidebar(state)
        .into_iter()
        .flat_map(|project| project.rows.into_iter().chain(project.empty))
        .collect()
}

fn added_patch(path: &str) -> String {
    added_patch_with(path, "x")
}

fn added_patch_with(path: &str, content: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/{path}\n\
@@ -0,0 +1 @@\n\
+{content}\n"
    )
}

fn diff_of(paths: &[&str], head: &str) -> Diff {
    let patch: String = paths.iter().map(|path| added_patch(path)).collect();
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new(head),
        },
        files: parse_git_patch(&patch).expect("fixture patch parses"),
    }
}

fn long_diff() -> Diff {
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: parse_git_patch(&format!("{}{}", added_patch("a.rs"), added_patch("b.rs")))
            .expect("fixture patch parses"),
    }
}

fn rich_diff() -> Diff {
    let patch = "\
diff --git a/src/main.rs b/src/main.rs
--- a/src/main.rs
+++ b/src/main.rs
@@ -10,2 +10,3 @@ fn main()
 ctx
-old
+new
+added
diff --git a/img.png b/img.png
new file mode 100644
index 0000000..1111111
Binary files /dev/null and b/img.png differ
diff --git a/old.rs b/new.rs
similarity index 100%
rename from old.rs
rename to new.rs
";
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    }
}

fn no_heading_diff() -> Diff {
    let patch = "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1 +1 @@
-x
+y
";
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    }
}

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

fn ws_with_description(name: &str, head: &str, description: &str) -> Workspace {
    let mut workspace = ws(name, head);
    workspace.head.description = description.to_string();
    workspace
}

fn thread(id: &str, working: bool) -> ThreadInfo {
    ThreadInfo {
        id: id.to_string(),
        title: format!("Thread {id}"),
        working,
        awaiting_user: false,
        url: format!("https://t3.example/{id}"),
        updated_at: "2026-12-15T20:00:00Z".to_string(),
        here: true,
    }
}

fn draft(id: &str, path: &str, made_at: &str) -> Comment {
    Comment {
        id: id.to_string(),
        target: Target::File(RepoPath::new(path)),
        body: "body".to_string(),
        reply_to: None,
        made_at: CommitId::new(made_at),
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

fn open_diff(state: &mut AppState, name: &str, diff: Diff) {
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
fn hidden_files_counts_files_omitted_by_settings_not_the_tree_filter() {
    let mut state = state_with_workspaces(&["a"]);
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Generated,
            hidden: false,
        },
    );
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: false,
        },
    );
    open_diff(
        &mut state,
        "a",
        diff_of(&["src/main.rs", "Cargo.lock", "dist/app.js"], "a-head"),
    );
    update(&mut state, Msg::SetFilter("zzz".to_string()));
    assert!(tree(&state).is_empty());
    assert_eq!(hidden_files(&state), 0);

    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Generated,
            hidden: true,
        },
    );
    assert_eq!(hidden_files(&state), 1);
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: true,
        },
    );
    assert_eq!(hidden_files(&state), 2);
    assert_eq!(tree(&state).len(), 0);

    update(&mut state, Msg::SetFilter("main.rs".to_string()));
    assert_eq!(tree(&state).len(), 2);
    assert_eq!(hidden_files(&state), 2);
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Generated,
            hidden: false,
        },
    );
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: false,
        },
    );
    assert_eq!(hidden_files(&state), 0);
}

#[test]
fn hide_empty_omits_empty_and_unread_non_active_workspaces_from_sidebar_and_home() {
    let entries = vec![
        WorkspaceEntry {
            stats: Load::Ready(DiffStats {
                files: 0,
                additions: 0,
                deletions: 0,
            }),
            ..entry("empty")
        },
        WorkspaceEntry {
            stats: Load::Ready(DiffStats {
                files: 2,
                additions: 1,
                deletions: 1,
            }),
            ..entry("full")
        },
        WorkspaceEntry {
            stats: Load::Loading,
            ..entry("loading")
        },
        WorkspaceEntry {
            stats: Load::Failed("nope".to_string()),
            ..entry("failed")
        },
        WorkspaceEntry {
            stats: Load::Idle,
            ..entry("idle")
        },
    ];
    let mut state = state_with_entries(entries);
    update(&mut state, Msg::SetHideEmpty(true));

    let names: Vec<String> = sidebar_items(&state)
        .into_iter()
        .map(|item| item.name)
        .collect();
    assert_eq!(
        names,
        ["full", "failed"],
        "a failed read stays discoverable"
    );
    let home_model = home(&state);
    assert_eq!(home_model.total, 2);
    assert_eq!(home_model.next.as_deref(), Some("full"));
    assert_eq!(
        home_model
            .cards
            .iter()
            .map(|card| card.name.as_str())
            .collect::<Vec<_>>(),
        vec!["full", "failed"]
    );

    update(&mut state, Msg::OpenWorkspace("empty".to_string()));
    let names: Vec<String> = sidebar_items(&state)
        .into_iter()
        .map(|item| item.name)
        .collect();
    assert_eq!(names, ["empty", "full", "failed"]);
    assert!(sidebar_items(&state)[0].active);
    assert_eq!(home(&state).total, 3);

    update(&mut state, Msg::SetHideEmpty(false));
    assert_eq!(sidebar_items(&state).len(), 5);
}

#[test]
fn sidebar_respects_hidden_flag_and_route_and_reports_status_and_working() {
    let hidden_review = WorkspaceReview {
        hidden: true,
        ..WorkspaceReview::default()
    };
    let state = state_with_entries(vec![
        WorkspaceEntry {
            workspace: ws("a", "a-head"),
            review: WorkspaceReview::default(),
            review_error: None,
            threads: vec![thread("t1", false), thread("t2", true)],
            stats: Load::Idle,
        },
        WorkspaceEntry {
            workspace: ws("hidden", "hidden-head"),
            review: hidden_review,
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
    ]);
    assert_eq!(sidebar_items(&state).len(), 1);
    let item = &sidebar_items(&state)[0];
    assert_eq!(item.name, "a");
    assert_eq!(item.status, ReviewStatus::Unreviewed);
    assert!(item.working);
    assert!(!item.active);
    assert!(!item.hidden);

    let mut showing = state.clone();
    update(&mut showing, Msg::ShowHidden(true));
    let items = sidebar_items(&showing);
    assert_eq!(items.len(), 2);
    assert_eq!(items[1].name, "hidden");
    assert!(items[1].hidden);

    let mut open = state.clone();
    open_diff(&mut open, "a", diff_of(&["a.rs"], "a-head"));
    assert!(sidebar_items(&open)[0].active);
    update(&mut open, Msg::GoHome);
    assert!(!sidebar_items(&open)[0].active);
}

#[test]
fn home_aggregates_visible_workspaces_and_cards() {
    let mut a_review = WorkspaceReview::default();
    a_review.drafts.push(draft("c1", "a.rs", "a-head"));
    let b_review = WorkspaceReview {
        reviewed_at: Some(CommitId::new("b-head")),
        ..WorkspaceReview::default()
    };
    let c_review = WorkspaceReview {
        feedback_sent_at: Some(CommitId::new("c-head")),
        ..WorkspaceReview::default()
    };
    let h_review = WorkspaceReview {
        hidden: true,
        ..WorkspaceReview::default()
    };
    let state = state_with_entries(vec![
        WorkspaceEntry {
            workspace: ws_with_description("a", "a-head", "first line\nsecond"),
            review: a_review,
            review_error: None,
            threads: vec![thread("t1", true)],
            stats: Load::Ready(DiffStats {
                files: 2,
                additions: 10,
                deletions: 3,
            }),
        },
        WorkspaceEntry {
            workspace: ws_with_description("b", "b-head", ""),
            review: b_review.clone(),
            review_error: None,
            threads: Vec::new(),
            stats: Load::Ready(DiffStats {
                files: 1,
                additions: 5,
                deletions: 4,
            }),
        },
        WorkspaceEntry {
            workspace: ws("c", "c-head"),
            review: c_review,
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
        WorkspaceEntry {
            workspace: ws("h", "h-head"),
            review: h_review,
            review_error: None,
            threads: Vec::new(),
            stats: Load::Ready(DiffStats {
                files: 9,
                additions: 100,
                deletions: 100,
            }),
        },
    ]);
    let model = home(&state);
    assert_eq!(model.reviewed, 1);
    assert_eq!(model.total, 3);
    assert_eq!(model.additions, 15);
    assert_eq!(model.deletions, 7);
    assert_eq!(model.drafts, 1);
    assert!(model.has_hidden);
    assert_eq!(model.next, Some("a".to_string()));
    assert_eq!(model.cards.len(), 3);
    assert_eq!(model.cards[0].name, "a");
    assert_eq!(model.cards[0].repo, "reviu");
    assert_eq!(model.cards[0].title, "first line");
    assert_eq!(model.cards[0].status, ReviewStatus::Unreviewed);
    assert!(model.cards[0].working);
    assert_eq!(model.cards[0].drafts, 1);
    assert_eq!(model.cards[1].title, "b");
    assert_eq!(model.cards[1].status, ReviewStatus::Reviewed);
    assert_eq!(model.cards[2].status, ReviewStatus::FeedbackSent);
    assert_eq!(model.cards[2].stats, Load::<DiffStats>::Idle);

    let mut showing = state.clone();
    update(&mut showing, Msg::ShowHidden(true));
    let showing_model = home(&showing);
    assert_eq!(showing_model.reviewed, 1);
    assert_eq!(showing_model.total, 4);
    assert_eq!(showing_model.additions, 115);
    assert_eq!(showing_model.deletions, 107);
    assert_eq!(showing_model.cards.len(), 4);
    assert_eq!(showing_model.next, Some("a".to_string()));
    let home_label = |name: &str| {
        showing_model
            .cards
            .iter()
            .find(|card| card.name == name)
            .unwrap()
            .visibility_label
    };
    assert_eq!(home_label("h"), "Mostrar");
    assert_eq!(home_label("a"), "Ocultar");
    for item in sidebar_items(&showing)
        .into_iter()
        .filter(|item| matches!(item.name.as_str(), "a" | "h"))
    {
        assert_eq!(item.visibility_label, home_label(item.name.as_str()));
    }

    let all_reviewed = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("b", "b-head"),
        review: b_review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }]);
    assert_eq!(home(&all_reviewed).next, None);
}

#[test]
fn inicio_count_waits_for_success_instead_of_treating_failed_reads_as_empty() {
    let make_state = || {
        let mut state = AppState::new();
        update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
        update(
            &mut state,
            Msg::ConfigLoaded(Ok((
                Config {
                    projects: vec![PathBuf::from("/other")],
                    has_projects_key: true,
                    ..Config::default()
                },
                Vec::new(),
            ))),
        );
        state
    };
    let mut repo_failed = make_state();
    update(
        &mut repo_failed,
        Msg::RepoLoaded(Err("cannot read repository".into())),
    );
    update(
        &mut repo_failed,
        Msg::OverviewLoaded {
            path: PathBuf::from("/other"),
            result: Ok((
                Repo {
                    root: PathBuf::from("/other"),
                    name: "other".into(),
                },
                Vec::new(),
            )),
        },
    );
    assert!(home(&repo_failed).settled);
    assert_eq!(home(&repo_failed).inicio_count, None);

    let mut state = make_state();
    update(&mut state, Msg::RepoLoaded(Ok((repo(), Vec::new()))));
    assert_eq!(home(&state).inicio_count, None);
    update(
        &mut state,
        Msg::OverviewLoaded {
            path: PathBuf::from("/other"),
            result: Err("cannot read overview".into()),
        },
    );
    assert!(home(&state).settled);
    assert_eq!(home(&state).inicio_count, None);

    let mut state = make_state();
    update(&mut state, Msg::RepoLoaded(Ok((repo(), Vec::new()))));
    update(
        &mut state,
        Msg::OverviewLoaded {
            path: PathBuf::from("/other"),
            result: Ok((
                Repo {
                    root: PathBuf::from("/other"),
                    name: "other".into(),
                },
                Vec::new(),
            )),
        },
    );
    assert_eq!(home(&state).inicio_count.as_deref(), Some("0/0"));
}

#[test]
fn header_is_none_at_home_and_reads_open_diff_when_ready() {
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: WorkspaceReview {
            drafts: vec![draft("c1", "a.rs", "a-head"), draft("c2", "b.rs", "a-head")],
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: vec![thread("t1", true)],
        stats: Load::Idle,
    }]);
    assert_eq!(header(&state), None);

    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let loading = header(&state).expect("header while loading");
    assert!(!loading.can_review);
    assert_eq!(loading.name, "a");
    assert_eq!(loading.repo, "reviu");
    assert_eq!(loading.status, ReviewStatus::Unreviewed);
    assert!(loading.working);
    assert_eq!(loading.base, "");
    assert_eq!(loading.head, "");
    assert_eq!(loading.files, 0);
    assert_eq!(loading.additions, 0);
    assert_eq!(loading.deletions, 0);
    assert_eq!(loading.drafts, 2);

    let request = state.open.as_ref().expect("open").request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(long_diff()),
        },
    );
    let ready = header(&state).expect("header with diff");
    assert!(ready.can_review);
    assert_eq!(ready.name, "a");
    assert_eq!(ready.repo, "reviu");
    assert_eq!(ready.base, "aaaaaaaaaaaa");
    assert_eq!(ready.head, "cambios locales");
    assert_eq!(ready.base_id, "aaaaaaaaaaaa");
    assert_eq!(ready.head_id, "bbbbbbbbbbbb");
    assert_eq!(ready.files, 2);
    assert_eq!(ready.additions, 2);
    assert_eq!(ready.deletions, 0);
    assert_eq!(ready.drafts, 2);

    update(&mut state, Msg::GoHome);
    assert_eq!(header(&state), None);
}

#[test]
fn header_shows_git_worktree_head_as_real_short_hash_with_local_changes() {
    let base = "fedcba9876543210fedcba9876543210fedcba98";
    let head = "worktree:0123456789abcdef0123456789abcdef01234567:1111111111111111";
    let later = "worktree:0123456789abcdef0123456789abcdef01234567:2222222222222222";
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("main", head),
        review: WorkspaceReview {
            reviewed_at: Some(CommitId::new(head)),
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }]);
    let diff = |head: &str| Diff {
        range: DiffRange {
            base: CommitId::new(base),
            head: CommitId::new(head),
        },
        files: parse_git_patch(&added_patch("a.rs")).expect("fixture patch parses"),
    };
    open_diff(&mut state, "main", diff(head));
    let model = header(&state).expect("header with diff");
    assert_eq!(model.base, "fedcba987654");
    assert_eq!(model.head, "cambios locales");
    assert_eq!(model.base_id, "fedcba987654");
    assert_eq!(model.head_id, "0123456789ab*");
    assert_eq!(model.status, ReviewStatus::Reviewed);

    update(&mut state, Msg::Reload);
    let request = state.open.as_ref().expect("open workspace").request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff(later)),
        },
    );
    let model = header(&state).expect("header after reload");
    assert_eq!(model.head, "cambios locales");
    assert_eq!(model.head_id, "0123456789ab*");
    assert_eq!(model.status, ReviewStatus::NewChanges);

    state.workspaces[0].workspace.head.commit = CommitId::new(head);
    assert_eq!(header(&state).unwrap().head, "0123456789ab*");
    state.workspaces[0].workspace.head.commit = CommitId::new(later);
    state.open.as_mut().unwrap().comparison = reviu_core::app::state::Comparison::Range {
        base: CommitId::new(base),
        head: Some(CommitId::new(later)),
    };
    assert_eq!(header(&state).unwrap().head, "0123456789ab*");
}

#[test]
fn header_shows_sin_commits_for_unborn_git_worktree() {
    let head = "worktree:unborn:abcdef0123456789";
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("main", head),
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }]);
    open_diff(
        &mut state,
        "main",
        Diff {
            range: DiffRange {
                base: CommitId::new("4b825dc642cb6eb9a060e54bf8d69288fbee4904"),
                head: CommitId::new(head),
            },
            files: parse_git_patch(&added_patch("a.rs")).expect("fixture patch parses"),
        },
    );
    let model = header(&state).expect("header with diff");
    assert_eq!(model.base, "4b825dc642cb");
    assert_eq!(model.head, "cambios locales");
    assert_eq!(model.head_id, "Sin commits");
}

#[test]
fn header_totals_and_status_follow_the_accepted_range_while_home_and_sidebar_keep_task_head() {
    use reviu_core::app::state::Comparison;

    let latest = "c".repeat(40);
    let base = "a".repeat(40);
    let past = "b".repeat(40);
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("a", &latest),
        review: WorkspaceReview {
            reviewed_at: Some(CommitId::new(&past)),
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }]);
    let task = diff_of(&["one.rs", "two.rs"], &latest);
    open_diff(&mut state, "a", task);

    let task_header = header(&state).expect("task header");
    assert_eq!(task_header.head, "cambios locales");
    assert_eq!(task_header.head_id, "cccccccccccc");
    assert_eq!(task_header.files, 2);
    assert_eq!(task_header.additions, 2);
    assert_eq!(task_header.deletions, 0);
    assert_eq!(task_header.status, ReviewStatus::NewChanges);
    assert_eq!(sidebar_items(&state)[0].status, ReviewStatus::NewChanges);
    assert_eq!(home(&state).cards[0].status, ReviewStatus::NewChanges);
    assert_eq!(home(&state).additions, 2);

    let history_request = match update(&mut state, Msg::ListRevisions).as_slice() {
        [Effect::LoadRevisions { request, .. }] => *request,
        other => panic!("missing history request {other:?}"),
    };
    update(
        &mut state,
        Msg::RevisionsLoaded {
            request: history_request,
            result: Ok([&past, &base]
                .map(|commit| HistoryCommit {
                    commit: CommitId::new(commit),
                    description: String::new(),
                    parents: Vec::new(),
                })
                .to_vec()),
        },
    );
    let choice = Comparison::Range {
        base: CommitId::new(&base),
        head: Some(CommitId::new(&past)),
    };
    let comparison_request = match update(&mut state, Msg::SelectComparison(choice)).as_slice() {
        [Effect::LoadComparison { request, .. }] => *request,
        other => panic!("missing comparison request {other:?}"),
    };
    let patch = "diff --git a/old.rs b/old.rs\n--- a/old.rs\n+++ b/old.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n keep\n";
    let historical = Diff {
        range: DiffRange {
            base: CommitId::new(&base),
            head: CommitId::new(&past),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    };
    update(
        &mut state,
        Msg::DiffLoaded {
            request: comparison_request,
            result: Ok(historical),
        },
    );
    let range_header = header(&state).expect("range header");
    assert_eq!(range_header.base, "aaaaaaaaaaaa");
    assert_eq!(range_header.head, "bbbbbbbbbbbb");
    assert_eq!(range_header.files, 1);
    assert_eq!(range_header.additions, 1);
    assert_eq!(range_header.deletions, 1);
    assert_eq!(range_header.status, ReviewStatus::Reviewed);
    assert_eq!(sidebar_items(&state)[0].status, ReviewStatus::NewChanges);
    let home_model = home(&state);
    assert_eq!(home_model.cards[0].status, ReviewStatus::NewChanges);
    assert_eq!(home_model.additions, 2);
    assert_eq!(home_model.deletions, 0);
}

#[test]
fn header_names_each_side_from_loaded_bookmarks_parents_and_local_changes() {
    let base = CommitId::new("aaaaaaaaaaaa1111");
    let head = CommitId::new("bbbbbbbbbbbb2222");
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }]);
    open_diff(&mut state, "a", long_diff());
    state.bookmarks.insert(
        "a".to_string(),
        WorkspaceBookmarks {
            base: base.clone(),
            tip: head.clone(),
            levels: vec![BookmarkLevel {
                commit: base.clone(),
                refs: vec!["zeta".to_string(), "alpha".to_string()],
            }],
        },
    );
    let model = header(&state).expect("named header");
    assert_eq!(model.base, "alpha");
    assert_eq!(model.head, "cambios locales");
    assert_eq!(model.base_id, "aaaaaaaaaaaa");
    assert_eq!(model.head_id, "bbbbbbbbbbbb");

    state.bookmarks.clear();
    state.parents.insert(
        "a".to_string(),
        WorkspaceParent {
            name: "padre".to_string(),
            tip: base.clone(),
        },
    );
    let model = header(&state).expect("stacked header");
    assert_eq!(model.base, "padre");

    state.parents.clear();
    state.open.as_mut().expect("open").stack = Some(Stack {
        checkout: head.clone(),
        current: 1,
        levels: vec![
            StackLevel {
                commit: base.clone(),
                label: "trunk".to_string(),
                description: String::new(),
                refs: Vec::new(),
                parent: None,
                branch: false,
            },
            StackLevel {
                commit: head.clone(),
                label: "api".to_string(),
                description: String::new(),
                refs: vec!["api".to_string()],
                parent: Some(0),
                branch: false,
            },
        ],
    });
    let model = header(&state).expect("stack header");
    assert_eq!(model.base, "aaaaaaaaaaaa");
    assert_eq!(model.head, "api");

    state.open.as_mut().unwrap().stack.as_mut().unwrap().levels[0].refs = vec!["main".into()];
    assert_eq!(header(&state).unwrap().base, "main");

    state.open.as_mut().expect("open").stack = None;
    state.workspaces[0].workspace.head.commit = CommitId::new("ffffffffffff3333");
    let model = header(&state).expect("unknown header");
    assert_eq!(model.base, "aaaaaaaaaaaa");
    assert_eq!(model.head, "bbbbbbbbbbbb");
    assert_eq!(model.base_id, "aaaaaaaaaaaa");
    assert_eq!(model.head_id, "bbbbbbbbbbbb");
}

#[test]
fn header_names_the_since_comparison_with_the_dialog_labels() {
    use reviu_core::app::state::Comparison;

    let base = CommitId::new("aaaaaaaaaaaa1111");
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: WorkspaceReview {
            reviewed_at: Some(base.clone()),
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }]);
    open_diff(&mut state, "a", long_diff());
    let open = state.open.as_mut().expect("open");
    open.comparison = Comparison::SinceReview {
        base: base.clone(),
        mark: reviu_core::domain::review::ReviewMark::Reviewed,
    };
    let model = header(&state).expect("since header");
    assert_eq!(model.base, "Desde mi última revisión");
    assert_eq!(model.head, "cambios locales");
    assert_eq!(model.base_id, "aaaaaaaaaaaa");
    assert_eq!(model.head_id, "bbbbbbbbbbbb");
}

#[test]
fn row_view_maps_every_unified_variant_and_handles_missing_states() {
    let mut state = state_with_workspaces(&["a"]);
    assert_eq!(row_count(&state), 0);
    assert_eq!(row_view(&state, 0), None);

    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert_eq!(row_count(&state), 0);
    assert_eq!(row_view(&state, 0), None);

    let request = state.open.as_ref().expect("open").request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(rich_diff()),
        },
    );
    assert_eq!(row_count(&state), 10);
    assert_eq!(row_view(&state, 10), None);
    assert_eq!(
        row_view(&state, 0),
        Some(RowView::FileHeader {
            file: 0,
            path: "src/main.rs".to_string(),
            old_path: None,
            status: reviu_core::domain::diff::FileStatus::Modified,
            additions: 2,
            deletions: 1,
            seen: false,
            collapsed: false,
            selected: false,
            held: false,
            seen_label: None,
            seen_toggle: None,
            markdown: false,
        })
    );
    assert_eq!(
        row_view(&state, 1),
        Some(RowView::HunkHeader {
            omitted: Some(9),
            text: "@@ -10,2 +10,3 @@ fn main()".to_string(),
        })
    );
    assert_eq!(
        row_view(&state, 2),
        Some(RowView::Line {
            kind: LineKind::Context,
            old_no: Some(10),
            new_no: Some(10),
            text: "ctx".to_string(),
            display_offset: Default::default(),
            source_indent: None,
            one_sided: false,
            digits: 2,
            no_newline: false,
            treatment: LineTreatment::Plain,
            marks: Vec::new(),
            move_link: None,
        })
    );
    assert_eq!(
        row_view(&state, 3),
        Some(RowView::Line {
            kind: LineKind::Removed,
            old_no: Some(11),
            new_no: None,
            text: "old".to_string(),
            display_offset: Default::default(),
            source_indent: None,
            one_sided: false,
            digits: 2,
            no_newline: false,
            treatment: LineTreatment::Plain,
            marks: Vec::new(),
            move_link: None,
        })
    );
    assert_eq!(
        row_view(&state, 4),
        Some(RowView::Line {
            kind: LineKind::Added,
            old_no: None,
            new_no: Some(11),
            text: "new".to_string(),
            display_offset: Default::default(),
            source_indent: None,
            one_sided: false,
            digits: 2,
            no_newline: false,
            treatment: LineTreatment::Plain,
            marks: Vec::new(),
            move_link: None,
        })
    );
    assert_eq!(
        row_view(&state, 5),
        Some(RowView::Line {
            kind: LineKind::Added,
            old_no: None,
            new_no: Some(12),
            text: "added".to_string(),
            display_offset: Default::default(),
            source_indent: None,
            one_sided: false,
            digits: 2,
            no_newline: false,
            treatment: LineTreatment::Plain,
            marks: Vec::new(),
            move_link: None,
        })
    );
    assert_eq!(
        row_view(&state, 7),
        Some(RowView::Note {
            file: 1,
            note: reviu_core::app::diff_rows::FileNote::Binary,
        })
    );
    assert_eq!(
        row_view(&state, 8),
        Some(RowView::FileHeader {
            file: 2,
            path: "new.rs".to_string(),
            old_path: Some("old.rs".to_string()),
            status: reviu_core::domain::diff::FileStatus::Renamed,
            additions: 0,
            deletions: 0,
            seen: false,
            collapsed: false,
            selected: false,
            held: false,
            seen_label: None,
            seen_toggle: None,
            markdown: false,
        })
    );
    assert_eq!(
        row_view(&state, 9),
        Some(RowView::Note {
            file: 2,
            note: reviu_core::app::diff_rows::FileNote::RenamedOnly,
        })
    );
}

#[test]
fn row_view_rebuilds_hunk_header_without_trailing_space() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", no_heading_diff());
    assert_eq!(
        row_view(&state, 1),
        Some(RowView::HunkHeader {
            omitted: None,
            text: "@@ -1,1 +1,1 @@".to_string(),
        })
    );
}

#[test]
fn row_view_marks_lines_of_added_and_deleted_files_as_one_sided() {
    let patch = format!(
        "{}diff --git a/gone.rs b/gone.rs\n\
deleted file mode 100644\n\
--- a/gone.rs\n\
+++ /dev/null\n\
@@ -1 +0,0 @@\n\
-y\n",
        added_patch("new.rs")
    );
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        Diff {
            range: DiffRange {
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
            },
            files: parse_git_patch(&patch).expect("fixture patch parses"),
        },
    );
    let one_sided = |state: &AppState, row| match row_view(state, row) {
        Some(RowView::Line { one_sided, .. } | RowView::SplitLine { one_sided, .. }) => one_sided,
        other => panic!("expected a line, got {other:?}"),
    };
    assert!(one_sided(&state, 2));
    assert!(one_sided(&state, 5));
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert!(one_sided(&state, 2));
    assert!(one_sided(&state, 5));

    open_diff(&mut state, "a", no_heading_diff());
    assert!(!one_sided(&state, 2));
}

#[test]
fn row_view_reflects_selection_collapsed_and_seen() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff());
    update(
        &mut state,
        Msg::ClickFile {
            file: 2,
            shift: false,
            toggle: false,
        },
    );
    let Some(RowView::FileHeader { selected, .. }) = row_view(&state, 8) else {
        panic!("expected file header");
    };
    assert!(selected);

    update(&mut state, Msg::ToggleCollapsed(0));
    let Some(RowView::FileHeader { collapsed, .. }) = row_view(&state, 0) else {
        panic!("expected file header");
    };
    assert!(collapsed);
    assert_eq!(row_count(&state), 5);
    assert!(matches!(
        row_view(&state, 1),
        Some(RowView::FileHeader { file: 1, .. })
    ));

    update(&mut state, Msg::ToggleSeen(1));
    let Some(RowView::FileHeader {
        file: 1,
        seen,
        collapsed,
        ..
    }) = row_view(&state, 1)
    else {
        panic!("expected file header");
    };
    assert!(seen);
    assert!(collapsed);
}

#[test]
fn row_view_maps_split_lines_with_old_and_new_numbers() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", rich_diff());
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert_eq!(
        row_view(&state, 2),
        Some(RowView::SplitLine {
            left: Some(SideLine {
                kind: LineKind::Context,
                no: 10,
                text: "ctx".to_string(),
                display_offset: Default::default(),
                source_indent: None,
                no_newline: false,
                treatment: LineTreatment::Plain,
                marks: Vec::new(),
                move_link: None,
            }),
            right: Some(SideLine {
                kind: LineKind::Context,
                no: 10,
                text: "ctx".to_string(),
                display_offset: Default::default(),
                source_indent: None,
                no_newline: false,
                treatment: LineTreatment::Plain,
                marks: Vec::new(),
                move_link: None,
            }),
            one_sided: false,
            digits: 2,
        })
    );
    assert_eq!(
        row_view(&state, 3),
        Some(RowView::SplitLine {
            left: Some(SideLine {
                kind: LineKind::Removed,
                no: 11,
                text: "old".to_string(),
                display_offset: Default::default(),
                source_indent: None,
                no_newline: false,
                treatment: LineTreatment::Plain,
                marks: Vec::new(),
                move_link: None,
            }),
            right: Some(SideLine {
                kind: LineKind::Added,
                no: 11,
                text: "new".to_string(),
                display_offset: Default::default(),
                source_indent: None,
                no_newline: false,
                treatment: LineTreatment::Plain,
                marks: Vec::new(),
                move_link: None,
            }),
            one_sided: false,
            digits: 2,
        })
    );
    assert_eq!(
        row_view(&state, 4),
        Some(RowView::SplitLine {
            left: None,
            right: Some(SideLine {
                kind: LineKind::Added,
                no: 12,
                text: "added".to_string(),
                display_offset: Default::default(),
                source_indent: None,
                no_newline: false,
                treatment: LineTreatment::Plain,
                marks: Vec::new(),
                move_link: None,
            }),
            one_sided: false,
            digits: 2,
        })
    );
    assert_eq!(row_count(&state), 9);
    assert_eq!(row_view(&state, 9), None);
}

#[test]
fn diff_rows_keep_the_file_gutter_width_and_mark_only_the_side_missing_a_newline() {
    let patch = "\
diff --git a/long.txt b/long.txt
--- a/long.txt
+++ b/long.txt
@@ -99998,3 +99998,3 @@
 context
 same
-old
\\ No newline at end of file
+new
";
    let mut diff = diff_of(&[], "a-head");
    diff.files = parse_git_patch(patch).expect("fixture patch parses");
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff);

    assert!(matches!(
        row_view(&state, 2),
        Some(RowView::Line {
            digits: 6,
            no_newline: false,
            ..
        })
    ));
    assert!(matches!(
        row_view(&state, 4),
        Some(RowView::Line {
            digits: 6,
            no_newline: true,
            ..
        })
    ));
    assert!(matches!(
        row_view(&state, 5),
        Some(RowView::Line {
            digits: 6,
            no_newline: false,
            ..
        })
    ));

    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert!(matches!(
        row_view(&state, 4),
        Some(RowView::SplitLine {
            digits: 6,
            left: Some(SideLine {
                no_newline: true,
                ..
            }),
            right: Some(SideLine {
                no_newline: false,
                ..
            }),
            ..
        })
    ));
}

#[test]
fn tree_maps_dirs_files_selection_seen_and_collapse() {
    let mut state = state_with_workspaces(&["a"]);
    assert!(tree(&state).is_empty());
    open_diff(
        &mut state,
        "a",
        diff_of(&["src/a.rs", "README.md"], "a-head"),
    );
    let rows = tree(&state);
    assert_eq!(rows.len(), 3);
    let dir = rows.iter().find(|row| row.path == "src").expect("dir row");
    assert!(dir.dir);
    assert_eq!(dir.depth, 0);
    assert_eq!(dir.name, "src");
    assert!(!dir.collapsed);
    assert_eq!(dir.file, None);
    assert_eq!(dir.status, None);
    assert!(!dir.seen);
    assert!(!dir.selected);

    let file = rows
        .iter()
        .find(|row| row.path == "src/a.rs")
        .expect("file row");
    assert!(!file.dir);
    assert_eq!(file.depth, 1);
    assert_eq!(file.name, "a.rs");
    assert_eq!(file.file, Some(0));
    assert_eq!(
        file.status,
        Some(reviu_core::domain::diff::FileStatus::Added)
    );
    assert!(!file.seen);
    assert!(!file.selected);

    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    let rows = tree(&state);
    assert!(
        rows.iter()
            .find(|row| row.path == "README.md")
            .is_some_and(|row| row.selected)
    );
    assert!(
        !rows
            .iter()
            .find(|row| row.path == "src/a.rs")
            .is_some_and(|row| row.selected)
    );

    update(&mut state, Msg::ToggleSeen(0));
    let rows = tree(&state);
    assert!(
        rows.iter()
            .find(|row| row.path == "src/a.rs")
            .is_some_and(|row| row.seen)
    );

    update(&mut state, Msg::ToggleDir(RepoPath::new("src")));
    let rows = tree(&state);
    assert!(
        rows.iter()
            .find(|row| row.path == "src")
            .is_some_and(|row| row.collapsed)
    );
    assert!(!rows.iter().any(|row| row.path == "src/a.rs"));
}

#[test]
fn tree_rows_carry_file_additions_and_deletions() {
    let mut state = state_with_workspaces(&["a"]);
    let patch = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,2 +1,3 @@
-old
+new
+added
 ctx
";
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    };
    open_diff(&mut state, "a", diff);
    let rows = tree(&state);
    let dir = rows.iter().find(|row| row.path == "src").expect("dir row");
    assert_eq!((dir.additions, dir.deletions), (0, 0));
    let file = rows
        .iter()
        .find(|row| row.path == "src/a.rs")
        .expect("file row");
    assert_eq!((file.additions, file.deletions), (2, 1));
}

#[test]
fn seen_count_uses_full_ready_diff_independent_of_filter_collapse_and_stale_fingerprints() {
    let mut state = state_with_workspaces(&["a"]);
    assert_eq!(seen_count(&state), 0);

    open_diff(
        &mut state,
        "a",
        diff_of(&["src/a.rs", "src/b.rs", "z.rs"], "a-head"),
    );
    update(&mut state, Msg::ToggleSeen(0));
    update(&mut state, Msg::ToggleSeen(1));
    assert_eq!(seen_count(&state), 2);

    update(&mut state, Msg::ToggleDir(RepoPath::new("src")));
    assert!(!tree(&state).iter().any(|row| row.path == "src/a.rs"));
    assert_eq!(seen_count(&state), 2);

    update(&mut state, Msg::SetFilter("z.rs".to_string()));
    assert_eq!(tree(&state).len(), 1);
    assert_eq!(seen_count(&state), 2);

    update(&mut state, Msg::Reload);
    let request = state.open.as_ref().expect("open workspace").request;
    let changed = Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
        },
        files: parse_git_patch(&format!(
            "{}{}{}",
            added_patch_with("src/a.rs", "y"),
            added_patch("src/b.rs"),
            added_patch("z.rs")
        ))
        .expect("fixture patch parses"),
    };
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(changed),
        },
    );
    assert_eq!(seen_count(&state), 1);

    update(&mut state, Msg::SetFilter(String::new()));
    update(&mut state, Msg::ToggleDir(RepoPath::new("src")));
    let rows = tree(&state);
    assert!(
        rows.iter()
            .find(|row| row.path == "src/a.rs")
            .is_some_and(|row| !row.seen)
    );
    assert!(
        rows.iter()
            .find(|row| row.path == "src/b.rs")
            .is_some_and(|row| row.seen)
    );
    assert_eq!(seen_count(&state), 1);
}

#[test]
fn tree_progress_counts_visible_files_and_publishes_the_seen_ratio() {
    let mut state = state_with_workspaces(&["a"]);
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: false,
        },
    );
    assert_eq!(
        tree_progress(&state),
        TreeProgress {
            seen: 0,
            files: 0,
            ratio: 0.0,
        }
    );
    open_diff(
        &mut state,
        "a",
        diff_of(&["src/a.rs", "Cargo.lock", "src/b.rs"], "a-head"),
    );
    assert_eq!(
        tree_progress(&state),
        TreeProgress {
            seen: 0,
            files: 3,
            ratio: 0.0,
        }
    );
    update(&mut state, Msg::ToggleSeen(0));
    assert_eq!(
        tree_progress(&state),
        TreeProgress {
            seen: 1,
            files: 3,
            ratio: 1.0 / 3.0,
        }
    );
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: true,
        },
    );
    update(&mut state, Msg::SetFilter("zzz".to_string()));
    assert_eq!(
        tree_progress(&state),
        TreeProgress {
            seen: 1,
            files: 2,
            ratio: 0.5,
        }
    );
    update(&mut state, Msg::Reload);
    let request = state.open.as_ref().expect("open workspace").request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(Diff {
                range: DiffRange {
                    base: CommitId::new("base"),
                    head: CommitId::new("a-head"),
                },
                files: parse_git_patch(&format!(
                    "{}{}{}",
                    added_patch_with("src/a.rs", "y"),
                    added_patch("Cargo.lock"),
                    added_patch("src/b.rs")
                ))
                .expect("fixture patch parses"),
            }),
        },
    );
    assert_eq!(
        tree_progress(&state),
        TreeProgress {
            seen: 0,
            files: 2,
            ratio: 0.0,
        }
    );
}

#[test]
fn composer_row_follows_the_last_selected_line_in_unified_split_and_folded_diffs() {
    let patch = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,2 +1,3 @@ fn main()
 ctx
-old
+new
+added
";
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        Diff {
            range: DiffRange {
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
            },
            files: parse_git_patch(patch).expect("fixture patch parses"),
        },
    );
    let anchor = |path, side, line| ComposerAnchor {
        workspace: "a",
        base: Some("base"),
        head: Some("a-head"),
        path,
        side,
        line,
        outdated: false,
        draft_id: None,
    };
    assert_eq!(
        composer_row(&state, anchor("src/a.rs", Side::Old, 2)),
        Some(3)
    );
    assert_eq!(
        composer_row(&state, anchor("src/a.rs", Side::New, 1)),
        Some(2)
    );
    assert_eq!(
        composer_row(&state, anchor("src/a.rs", Side::New, 2)),
        Some(4)
    );
    assert_eq!(
        composer_row(&state, anchor("src/a.rs", Side::New, 3)),
        Some(5)
    );
    assert_eq!(
        composer_row(&state, anchor("src/a.rs", Side::New, 99)),
        None
    );
    assert_eq!(composer_row(&state, anchor("src/b.rs", Side::New, 1)), None);
    let mut outdated = anchor("src/a.rs", Side::New, 2);
    outdated.outdated = true;
    assert_eq!(composer_row(&state, outdated), None);
    assert_eq!(
        composer_row(
            &state,
            ComposerAnchor {
                base: Some("other-base"),
                ..anchor("src/a.rs", Side::New, 2)
            }
        ),
        None
    );
    assert_eq!(
        composer_row(
            &state,
            ComposerAnchor {
                workspace: "b",
                ..anchor("src/a.rs", Side::New, 2)
            }
        ),
        None
    );

    update(&mut state, Msg::ToggleCollapsed(0));
    assert_eq!(composer_row(&state, anchor("src/a.rs", Side::New, 2)), None);
    update(&mut state, Msg::ToggleCollapsed(0));
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert_eq!(
        composer_row(&state, anchor("src/a.rs", Side::Old, 2)),
        Some(3)
    );
    assert_eq!(
        composer_row(&state, anchor("src/a.rs", Side::New, 2)),
        Some(3)
    );
    assert_eq!(
        composer_row(&state, anchor("src/a.rs", Side::New, 3)),
        Some(4)
    );
    assert_eq!(composer_row(&state, anchor("src/a.rs", Side::Old, 3)), None);
}

#[test]
fn composer_layout_docks_when_the_panel_leaves_less_than_the_minimum_width() {
    assert_eq!(
        composer_layout(false, false, Some(200.0), 94.0, 448.0, Some(802.0), 16.0),
        ComposerLayout::DockedCenter {
            width: COMPOSER_MAX_WIDTH
        }
    );
    assert_eq!(
        composer_layout(true, false, Some(200.0), 94.0, 448.0, Some(802.0), 16.0),
        ComposerLayout::Inline {
            width: COMPOSER_MAX_WIDTH
        }
    );
    assert_eq!(
        composer_layout(true, true, Some(1600.0), 94.0, 448.0, Some(1302.0), 16.0),
        ComposerLayout::Inline {
            width: COMPOSER_MAX_WIDTH
        }
    );
    let edge = 448.0 + 94.0 + COMPOSER_MIN_WIDTH;
    assert_eq!(
        composer_layout(true, true, Some(edge), 94.0, 448.0, Some(1302.0), 16.0),
        ComposerLayout::Inline {
            width: COMPOSER_MIN_WIDTH
        }
    );
    assert_eq!(
        composer_layout(
            true,
            true,
            Some(edge - 0.01),
            94.0,
            448.0,
            Some(802.0),
            16.0
        ),
        ComposerLayout::DockedLeft { width: 338.0 }
    );
    assert_eq!(
        composer_layout(true, true, Some(482.0), 94.0, 448.0, Some(802.0), 16.0),
        ComposerLayout::DockedLeft { width: 338.0 }
    );
    assert_eq!(
        composer_layout(true, true, Some(341.0), 94.0, 448.0, Some(518.0), 16.0),
        ComposerLayout::DockedCenter { width: 486.0 }
    );
    assert_eq!(
        composer_layout(true, true, Some(341.0), 94.0, 448.0, Some(340.0), 16.0),
        ComposerLayout::DockedCenter {
            width: COMPOSER_MIN_WIDTH
        }
    );
    assert_eq!(
        composer_layout(true, true, Some(341.0), 94.0, 448.0, Some(300.0), 16.0),
        ComposerLayout::DockedCenter { width: 300.0 }
    );
    assert_eq!(
        composer_layout(true, true, Some(341.0), 94.0, 448.0, Some(860.0), 16.0),
        ComposerLayout::DockedLeft { width: 396.0 }
    );
    assert_eq!(
        composer_layout(true, true, Some(341.0), 94.0, 448.0, Some(1300.0), 16.0),
        ComposerLayout::DockedLeft {
            width: COMPOSER_MAX_WIDTH
        }
    );
    for list_width in [0.0, -10.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            composer_layout(true, true, Some(list_width), 94.0, 448.0, Some(802.0), 16.0),
            ComposerLayout::DockedLeft { width: 338.0 },
            "list width {list_width}"
        );
    }
    assert_eq!(
        composer_layout(true, true, Some(1200.0), f64::NAN, 448.0, Some(802.0), 16.0),
        ComposerLayout::DockedLeft { width: 338.0 }
    );
    for panel_width in [0.0, -448.0] {
        assert_eq!(
            composer_layout(
                true,
                true,
                Some(1200.0),
                94.0,
                panel_width,
                Some(802.0),
                16.0
            ),
            ComposerLayout::DockedCenter {
                width: COMPOSER_MAX_WIDTH
            }
        );
    }
    assert_eq!(
        composer_layout(true, true, Some(341.0), 94.0, 448.0, None, 16.0),
        ComposerLayout::DockedCenter {
            width: COMPOSER_MIN_WIDTH
        }
    );
    assert_eq!(
        composer_layout(false, true, Some(1600.0), 94.0, 448.0, Some(1302.0), 16.0),
        ComposerLayout::DockedLeft { width: 720.0 }
    );
}

#[test]
fn composer_reveal_delta_uses_at_rest_bottom_geometry() {
    assert_eq!(composer_reveal_delta(100.0, 100.0, 50.0, 200.0), None);
    assert_eq!(composer_reveal_delta(100.0, 100.0, 50.0, 199.0), Some(1.0));
    assert_eq!(composer_reveal_delta(100.0, 100.0, 50.0, 250.0), None);
    assert_eq!(
        composer_reveal_delta(100.0, 200.0, 50.0, 150.0),
        Some(150.0)
    );
    assert_eq!(composer_reveal_delta(20.0, 200.0, 50.0, 150.0), Some(70.0));
    assert_eq!(
        composer_reveal_delta(-70.0, 200.0, 50.0, 150.0),
        Some(-20.0)
    );
    assert_eq!(composer_reveal_delta(100.0, 0.0, 50.0, 200.0), None);
    assert_eq!(composer_reveal_delta(f64::NAN, 100.0, 50.0, 200.0), None);
    assert_eq!(composer_reveal_delta(100.0, 100.0, 200.0, 200.0), None);
}

#[test]
fn line_row_and_sidebar_item_json_pin_the_ui_field_names() {
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }]);
    let sidebar_json = serde_json::to_string(&sidebar_items(&state)[0]).expect("sidebar json");
    assert_eq!(
        sidebar_json,
        r#"{"name":"a","path":"/repo/a","status":"unreviewed","working":false,"active":false,"hidden":false,"visibility_label":"Ocultar","stats":null,"stacked":false,"parent":null,"more":0,"open":false,"levels":0,"levels_open":false,"level":null}"#
    );

    open_diff(&mut state, "a", rich_diff());
    let line_json =
        serde_json::to_string(&row_view(&state, 4).expect("line row")).expect("line json");
    assert_eq!(
        line_json,
        r#"{"type":"line","kind":"added","old_no":null,"new_no":11,"text":"new","one_sided":false,"digits":2,"no_newline":false}"#
    );
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".to_string(),
            tab: Tab::Code,
        }
    );
}

#[test]
fn only_a_missing_repository_shows_the_project_picker_on_home() {
    let mut state = AppState::new();
    assert!(!needs_project(&state));
    state.repo = Load::Failed("permission denied".into());
    assert!(!needs_project(&state));
    state.repo = Load::Failed(reviu_core::ports::PortError::NotARepo("/tmp".into()).to_string());
    assert!(needs_project(&state));
}

#[test]
fn the_longest_line_leaves_room_for_tabs_and_wide_characters() {
    let file = |line: &str| {
        let patch = format!(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,2 @@\n ab\n+{line}\n"
        );
        parse_git_patch(&patch).unwrap().remove(0)
    };
    assert_eq!(longest_line(&file("abcd")), 4);
    assert_eq!(longest_line(&file("\tcd")), 4);
    assert_eq!(longest_line(&file("漢字漢")), 6);
}

#[test]
fn projects_show_removability_and_keep_the_live_repo_on_config_failure() {
    let mut state = AppState::new();
    update(
        &mut state,
        Msg::ConfigLoaded(Ok((
            Config {
                projects: vec![PathBuf::from("/lim")],
                has_projects_key: true,
                ..Config::default()
            },
            vec![PathBuf::from("/discovered")],
        ))),
    );
    update(&mut state, Msg::RepoLoaded(Ok((repo(), Vec::new()))));
    let fields = |state: &AppState| {
        projects(state)
            .into_iter()
            .map(|item| (item.name, item.active, item.removable))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fields(&state),
        vec![
            ("lim".into(), false, true),
            ("reviu".into(), true, false),
            ("discovered".into(), false, false),
        ]
    );

    let mut failed = AppState::new();
    update(&mut failed, Msg::ConfigLoaded(Err("broken".to_string())));
    update(&mut failed, Msg::RepoLoaded(Ok((repo(), Vec::new()))));
    assert_eq!(fields(&failed), vec![("reviu".into(), true, false)]);
}

#[test]
fn project_paths_write_the_home_folder_as_a_tilde() {
    let home = Some(Path::new("/Users/me"));
    let shown = |path: &str| tilde_path(Path::new(path), home);
    assert_eq!(shown("/Users/me/src/lim"), "~/src/lim");
    assert_eq!(shown("/Users/me"), "~");
    assert_eq!(shown("/Users/me2/lim"), "/Users/me2/lim");
    assert_eq!(shown("/srv/lim"), "/srv/lim");
    assert_eq!(
        tilde_path(Path::new("/Users/me/lim"), None),
        "/Users/me/lim"
    );
    // A HOME of `/` would turn every path into one under `~`.
    assert_eq!(
        tilde_path(Path::new("/srv/lim"), Some(Path::new("/"))),
        "/srv/lim"
    );
}

#[test]
fn change_counts_show_in_full_below_ten_thousand_then_in_three_digits_and_a_unit() {
    for (value, shown) in [
        (0, "0"),
        (1_513, "1513"),
        (9_999, "9999"),
        (10_000, "10k"),
        (12_345, "12.3k"),
        (99_500, "99.5k"),
        (99_949, "99.9k"),
        (99_950, "100k"),
        (99_960, "100k"),
        (118_877, "119k"),
        (195_661, "196k"),
        (999_499, "999k"),
        (999_500, "1M"),
        (1_234_567, "1.23M"),
        (9_950_000, "9.95M"),
        (9_995_000, "10M"),
        (9_996_000, "10M"),
        (12_345_678, "12.3M"),
        (123_456_789, "123M"),
        (999_499_999, "999M"),
        (999_500_000, "1000M"),
        (u32::MAX, "4290M"),
    ] {
        assert_eq!(reviu_core::app::view::short_count(value), shown, "{value}");
    }
}

#[test]
fn row_view_exposes_word_marks_whitespace_lines_and_move_links_in_both_layouts() {
    let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,1 @@\n-\tlet value = 1;\n+\tlet value = 2;\n";
    let mut state = state_with_workspaces(&["a"]);
    let mut diff = diff_of(&[], "a-head");
    diff.files = parse_git_patch(patch).expect("fixture patch parses");
    open_diff(&mut state, "a", diff);
    for layout in [DiffLayout::Unified, DiffLayout::Split] {
        update(&mut state, Msg::SetLayout(layout));
        let line = |row| match row_view(&state, row).expect("row") {
            RowView::Line {
                kind,
                text,
                marks,
                treatment,
                ..
            } => {
                let mark = marks.first().expect("a word mark");
                let display = text.replace('\t', "  ");
                assert_eq!(
                    &display[mark.start..mark.end],
                    if kind == LineKind::Removed { "1" } else { "2" }
                );
                assert_eq!(
                    display,
                    if kind == LineKind::Removed {
                        "  let value = 1;"
                    } else {
                        "  let value = 2;"
                    }
                );
                assert_eq!(treatment, LineTreatment::Plain);
            }
            RowView::SplitLine {
                left: Some(left),
                right: Some(right),
                ..
            } => {
                let side = if left.kind == LineKind::Removed {
                    &left
                } else {
                    &right
                };
                let mark = side.marks.first().expect("a split word mark");
                let display = side.text.replace('\t', "  ");
                assert_eq!(display, "  let value = 1;");
                assert_eq!(&display[mark.start..mark.end], "1");
            }
            other => panic!("expected a line, got {other:?}"),
        };
        if layout == DiffLayout::Unified {
            line(2);
            line(3);
        } else {
            line(2);
        }
    }

    let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,4 @@\n-foo(a, b);\n+foo(\n+    a,\n+    b\n+);\n";
    let mut diff = diff_of(&[], "a-head");
    diff.files = parse_git_patch(patch).expect("fixture patch parses");
    open_diff(&mut state, "a", diff);
    update(&mut state, Msg::SetLayout(DiffLayout::Unified));
    let Some(RowView::Line {
        treatment, marks, ..
    }) = row_view(&state, 2)
    else {
        panic!("removed line");
    };
    assert_eq!(treatment, LineTreatment::Whitespace);
    assert!(marks.is_empty());

    let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,5 +1,5 @@\n-a1\n-a2\n-a3\n ctx\n ctx\n+a1\n+a2\n+a3\n";
    let mut diff = diff_of(&[], "a-head");
    diff.files = parse_git_patch(patch).expect("fixture patch parses");
    open_diff(&mut state, "a", diff);
    update(&mut state, Msg::SetLayout(DiffLayout::Unified));
    let Some(RowView::Line {
        treatment,
        move_link: Some(link),
        ..
    }) = row_view(&state, 2)
    else {
        panic!("moved removed line");
    };
    assert_eq!(treatment, LineTreatment::Moved);
    assert_eq!(link.label, "L3");
    assert_eq!(link.description, "Movido a a.rs:L3");
    assert_eq!(link.path, "a.rs");
    assert_eq!(link.side, Side::Old);
    assert_eq!(link.line, 1);
    assert!(link.clickable);
    let Some(RowView::Line {
        treatment,
        move_link: Some(link),
        ..
    }) = row_view(&state, 7)
    else {
        panic!("moved added line");
    };
    assert_eq!(treatment, LineTreatment::Moved);
    assert_eq!(link.label, "L1");
    assert_eq!(link.description, "Movido desde a.rs:L1");
    assert_eq!(link.side, Side::New);
    assert_eq!(link.line, 3);
}

#[test]
fn move_labels_add_the_parent_folder_only_when_the_name_repeats_in_the_diff() {
    let patch = "diff --git a/src/a/index.ts b/src/a/index.ts
--- a/src/a/index.ts
+++ b/src/a/index.ts
@@ -1,3 +0,0 @@
-one()
-two()
-three()
diff --git a/src/b/index.ts b/src/b/index.ts
new file mode 100644
--- /dev/null
+++ b/src/b/index.ts
@@ -0,0 +1,3 @@
+one()
+two()
+three()
diff --git a/src/c/index.ts b/src/c/index.ts
--- a/src/c/index.ts
+++ b/src/c/index.ts
@@ -1 +1 @@
-old
+new
";
    let mut state = state_with_workspaces(&["a"]);
    let mut diff = diff_of(&[], "a-head");
    diff.files = parse_git_patch(patch).expect("fixture patch parses");
    open_diff(&mut state, "a", diff);
    let mut removed = None;
    let mut added = None;
    for row in 0..reviu_core::app::view::row_count(&state) {
        match row_view(&state, row) {
            Some(RowView::Line {
                move_link: Some(link),
                ..
            }) if link.side == Side::Old => removed = Some(link.label),
            Some(RowView::Line {
                move_link: Some(link),
                ..
            }) if link.side == Side::New => added = Some(link.label),
            _ => {}
        }
    }
    assert_eq!(removed.as_deref(), Some("b/index.ts:1"));
    assert_eq!(added.as_deref(), Some("a/index.ts:1"));
}

#[test]
fn row_view_keeps_a_hidden_targets_shade_and_label_as_plain_text() {
    let patch = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,3 +0,0 @@
-one
-two
-three
diff --git a/Cargo.lock b/Cargo.lock
new file mode 100644
--- /dev/null
+++ b/Cargo.lock
@@ -0,0 +1,3 @@
+one
+two
+three
";
    let mut state = state_with_workspaces(&["a"]);
    let mut diff = diff_of(&[], "a-head");
    diff.files = parse_git_patch(patch).expect("fixture patch parses");
    open_diff(&mut state, "a", diff);
    let Some(RowView::Line {
        treatment,
        move_link: Some(link),
        ..
    }) = row_view(&state, 2)
    else {
        panic!("moved removed line");
    };
    assert_eq!(treatment, LineTreatment::Moved);
    assert_eq!(link.label, "Cargo.lock:1");
    assert_eq!(link.description, "Movido a Cargo.lock:L1");
    assert!(!link.clickable);
}
