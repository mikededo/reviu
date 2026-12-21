use std::path::PathBuf;

use reviu_core::app::state::{
    AppState, CheckoutOutcome, CheckoutRequest, Comparison, Effect, Load, Msg, Route, Settings,
    Tab, WorkspaceEntry, update,
};
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::workspace::{
    BookmarkLevel, ChangeId, CommitId, Repo, Revision, Workspace, WorkspaceBookmarks,
    WorkspaceKind, WorkspaceLayout, WorkspaceParent,
};

fn repo() -> Repo {
    Repo {
        root: PathBuf::from("/repo"),
        name: "reviu".to_string(),
    }
}

fn entry(name: &str, path: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: Workspace {
            name: name.to_string(),
            path: PathBuf::from(path),
            head: Revision {
                commit: CommitId::new(format!("{name}-head")),
                change: ChangeId::new(format!("change-{name}")),
                description: String::new(),
            },
            is_default: name == "default",
            kind: Default::default(),
            active_at: None,
        },
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }
}

fn listing() -> Vec<WorkspaceEntry> {
    vec![
        entry("default", "/repo"),
        entry("feature", "/repo/.workspaces/feature"),
    ]
}

fn loaded(entries: Vec<WorkspaceEntry>) -> AppState {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    state
}

fn request(path: &str, tab: Tab) -> Msg {
    request_with_id(7, path, tab)
}

fn request_with_id(id: u64, path: &str, tab: Tab) -> Msg {
    Msg::OpenCheckout(CheckoutRequest {
        id,
        path: PathBuf::from(path),
        tab,
        fresh_parents: false,
    })
}

fn opened(name: &str) -> Vec<(u64, CheckoutOutcome)> {
    vec![(
        7,
        CheckoutOutcome::Opened {
            workspace: name.to_string(),
        },
    )]
}

fn route(name: &str, tab: Tab) -> Route {
    Route::Workspace {
        name: name.to_string(),
        tab,
    }
}

#[test]
fn a_launch_request_opens_its_workspace_once_the_repo_is_listed() {
    let mut state = AppState::new();
    update(
        &mut state,
        Msg::Started {
            cwd: PathBuf::from("/repo/.workspaces/feature"),
        },
    );

    let effects = update(&mut state, request("/repo/.workspaces/feature", Tab::Guide));
    assert!(effects.is_empty());
    assert_eq!(state.route, Route::Home);

    assert!(state.take_checkout_outcomes().is_empty());

    update(&mut state, Msg::RepoLoaded(Ok((repo(), listing()))));
    assert_eq!(state.route, route("feature", Tab::Guide));
    assert_eq!(state.take_checkout_outcomes(), opened("feature"));
}

#[test]
fn a_path_open_selects_the_checkout_not_a_bookmark_at_the_same_path() {
    let mut bookmark = entry("loose", "/repo");
    bookmark.workspace.kind = WorkspaceKind::Bookmark;
    let mut entries = listing();
    entries.insert(0, bookmark);
    let mut state = loaded(entries);

    update(&mut state, request("/repo", Tab::Files));
    assert_eq!(state.route, route("default", Tab::Files));
    assert_eq!(state.take_checkout_outcomes(), opened("default"));
}

#[test]
fn a_cli_open_after_switching_uses_its_own_parent_reply_and_requested_tab() {
    let mut state = AppState::new();
    let mut entries = listing();
    entries.push(entry("parent", "/repo-parent"));
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    let poll_request = parent_request(&effects);
    let effects = update(
        &mut state,
        Msg::OpenCheckout(CheckoutRequest {
            id: 7,
            path: PathBuf::from("/repo/.workspaces/feature"),
            tab: Tab::Guide,
            fresh_parents: true,
        }),
    );
    let open_request = parent_request(&effects);
    assert_ne!(open_request, poll_request);

    update(
        &mut state,
        Msg::ParentsLoaded {
            root: repo().root,
            request: poll_request,
            result: Ok(Default::default()),
        },
    );
    assert_eq!(state.route, Route::Home);
    assert!(state.take_checkout_outcomes().is_empty());

    let tip = CommitId::new("parent-tip");
    update(
        &mut state,
        Msg::ParentsLoaded {
            root: repo().root,
            request: open_request,
            result: Ok(WorkspaceLayout {
                parents: [(
                    "feature".to_string(),
                    WorkspaceParent {
                        name: "parent".to_string(),
                        tip: tip.clone(),
                    },
                )]
                .into(),
                ..WorkspaceLayout::default()
            }),
        },
    );
    assert_eq!(state.route, route("feature", Tab::Guide));
    assert_eq!(
        state.open.as_ref().expect("open workspace").comparison,
        Comparison::Range {
            base: tip,
            head: None
        },
    );
    assert_eq!(state.take_checkout_outcomes(), opened("feature"));
}

fn parent_request(effects: &[Effect]) -> u64 {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadParents { request, .. } => Some(*request),
            _ => None,
        })
        .expect("parent read")
}

#[test]
fn the_deepest_checkout_holding_the_path_wins_over_the_enclosing_one() {
    let mut state = loaded(listing());

    update(
        &mut state,
        request("/repo/.workspaces/feature/src/main.rs", Tab::Code),
    );
    assert_eq!(state.route, route("feature", Tab::Code));

    update(&mut state, request("/repo/src", Tab::Code));
    assert_eq!(state.route, route("default", Tab::Code));
}

#[test]
fn an_unlisted_checkout_gets_one_fresh_listing_before_it_opens() {
    let mut state = loaded(vec![entry("default", "/repo")]);
    update(&mut state, Msg::OpenWorkspace("default".to_string()));

    let effects = update(&mut state, request("/elsewhere/new", Tab::Guide));
    assert_eq!(
        effects,
        vec![Effect::LoadRepo {
            cwd: PathBuf::from("/repo"),
        }]
    );
    assert_eq!(state.route, route("default", Tab::Code));

    let mut relisted = vec![entry("default", "/repo")];
    relisted.push(entry("new", "/elsewhere/new"));
    update(&mut state, Msg::RepoLoaded(Ok((repo(), relisted))));
    assert_eq!(state.route, route("new", Tab::Guide));
    assert_eq!(state.take_checkout_outcomes(), opened("new"));
}

#[test]
fn a_checkout_missing_after_the_fresh_listing_is_reported_and_dropped() {
    let mut state = loaded(listing());

    update(&mut state, request("/elsewhere/gone", Tab::Code));
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), listing()))));
    assert!(!effects.iter().any(|e| matches!(e, Effect::LoadRepo { .. })));
    assert_eq!(state.route, Route::Home);
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("No se encontró ese workspace en el proyecto")
    );
    assert_eq!(
        state.take_checkout_outcomes(),
        vec![(
            7,
            CheckoutOutcome::NotFound {
                root: PathBuf::from("/repo"),
                listed: vec![
                    (
                        "feature".to_string(),
                        PathBuf::from("/repo/.workspaces/feature")
                    ),
                    ("default".to_string(), PathBuf::from("/repo")),
                ],
            }
        )]
    );

    let mut later = listing();
    later.push(entry("gone", "/elsewhere/gone"));
    update(&mut state, Msg::RepoLoaded(Ok((repo(), later))));
    assert_eq!(state.route, Route::Home);
}

#[test]
fn navigating_while_the_request_waits_cancels_it() {
    let level = Msg::OpenBookmarkLevel {
        project: repo().root,
        workspace: "feature".to_string(),
        commit: CommitId::new("b"),
    };
    for (click, opened) in [
        (Msg::OpenWorkspace("default".to_string()), "default"),
        (level, "feature"),
    ] {
        let mut state = loaded(listing());
        state.bookmarks = [(
            "feature".to_string(),
            WorkspaceBookmarks {
                base: CommitId::new("T"),
                tip: CommitId::new("feature-head"),
                levels: ["b", "feature-head"]
                    .into_iter()
                    .map(|commit| BookmarkLevel {
                        commit: CommitId::new(commit),
                        refs: vec![commit.to_string()],
                    })
                    .collect(),
            },
        )]
        .into();
        update(&mut state, request("/elsewhere/new", Tab::Code));

        update(&mut state, click);
        let mut relisted = listing();
        relisted.push(entry("new", "/elsewhere/new"));
        update(&mut state, Msg::RepoLoaded(Ok((repo(), relisted))));

        assert_eq!(state.route, route(opened, Tab::Code));
        assert_eq!(
            state.take_checkout_outcomes(),
            vec![(7, CheckoutOutcome::Cancelled)],
            "{opened}"
        );
    }
}

#[test]
fn a_newer_request_cancels_the_waiting_one() {
    let mut state = loaded(listing());
    update(&mut state, request_with_id(1, "/elsewhere/new", Tab::Code));

    update(
        &mut state,
        request_with_id(2, "/repo/.workspaces/feature", Tab::Code),
    );

    assert_eq!(
        state.take_checkout_outcomes(),
        vec![
            (1, CheckoutOutcome::Cancelled),
            (
                2,
                CheckoutOutcome::Opened {
                    workspace: "feature".to_string(),
                }
            ),
        ]
    );
}

#[test]
fn a_failed_listing_ends_the_request_with_its_error() {
    let mut state = loaded(listing());
    update(&mut state, request("/elsewhere/new", Tab::Code));

    update(&mut state, Msg::RepoLoaded(Err("jj failed".to_string())));

    assert_eq!(
        state.take_checkout_outcomes(),
        vec![(7, CheckoutOutcome::ListingFailed("jj failed".to_string()))]
    );
}

#[test]
fn asking_for_the_open_workspace_keeps_its_view_and_changes_only_the_tab() {
    let mut state = loaded(listing());
    update(&mut state, Msg::OpenWorkspace("feature".to_string()));
    let request_id = state.open.as_ref().expect("open workspace").request;

    let effects = update(&mut state, request("/repo/.workspaces/feature", Tab::Guide));

    assert_eq!(state.route, route("feature", Tab::Guide));
    assert_eq!(
        state.open.as_ref().expect("open workspace").request,
        request_id
    );
    assert!(!effects.iter().any(|e| matches!(e, Effect::LoadDiff { .. })));
}
