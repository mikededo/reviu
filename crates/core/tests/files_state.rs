#[path = "support/project_ports.rs"]
mod project_ports;

use project_ports::{NoConfig, NoLauncher, SameVcs};

use std::path::{Path, PathBuf};
use std::sync::Arc;

use reviu_core::app::repo_tree::{RepoFiles, RepoRowKind};
use reviu_core::app::state::{
    AppState, Comparison, Effect, FilesMsg, Load, Msg, Route, Settings, Tab, WorkspaceEntry, update,
};
use reviu_core::domain::diff::Diff;
use reviu_core::domain::files::{BlameLine, FileBlame, FileContent, FileText};
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, Repo, RepoPath, Revision, Workspace, WorkspaceKind,
};
use reviu_core::ports::{AnswerStore, NoPullRequests, Snapshot};

fn repo() -> Repo {
    Repo {
        root: PathBuf::from("/repo"),
        name: "reviu".to_string(),
    }
}

fn ws(name: &str, path: &str) -> Workspace {
    Workspace {
        name: name.to_string(),
        path: PathBuf::from(path),
        head: Revision {
            commit: CommitId::new(format!("{name}-head")),
            change: ChangeId::new(format!("change-{name}")),
            description: format!("{name} description"),
        },
        is_default: name == "default",
        kind: Default::default(),
        active_at: None,
    }
}

fn entry(name: &str, path: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: ws(name, path),
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }
}

fn base_state() -> AppState {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    update(
        &mut state,
        Msg::RepoLoaded(Ok((
            repo(),
            vec![
                entry("a", "/repo/a"),
                entry("b", "/repo/b"),
                entry("default", "/repo/default"),
            ],
        ))),
    );
    state
}

fn open_workspace(state: &mut AppState, name: &str) {
    update(state, Msg::OpenWorkspace(name.to_string()));
    let request = state.open.as_ref().expect("open workspace").request;
    update(
        state,
        Msg::DiffLoaded {
            request,
            result: Ok(Diff {
                range: DiffRange {
                    base: CommitId::new("base"),
                    head: CommitId::new(format!("{name}-head")),
                },
                files: Vec::new(),
            }),
        },
    );
}

fn files(paths: &[&str]) -> Arc<RepoFiles> {
    Arc::new(RepoFiles::new(
        paths.iter().map(|path| RepoPath::new(*path)).collect(),
    ))
}

fn list_effect(effects: &[Effect]) -> Option<(u64, Snapshot)> {
    effects.iter().find_map(|effect| match effect {
        Effect::ListFiles {
            request, snapshot, ..
        } => Some((*request, *snapshot)),
        _ => None,
    })
}

fn read_effect(effects: &[Effect]) -> Option<(u64, RepoPath)> {
    effects.iter().find_map(|effect| match effect {
        Effect::ReadFile { request, path, .. } => Some((*request, path.clone())),
        _ => None,
    })
}

fn listed(state: &mut AppState, request: u64, paths: &[&str]) {
    update(
        state,
        Msg::Files(FilesMsg::Listed {
            request,
            result: Ok(files(paths)),
        }),
    );
}

fn read_text(state: &mut AppState, request: u64, path: &str, text: &str) {
    update(
        state,
        Msg::Files(FilesMsg::Read {
            request,
            path: RepoPath::new(path),
            result: Ok(FileContent::Text(FileText::new(text.to_string()))),
        }),
    );
}

#[test]
fn first_visit_loads_and_reentering_keeps_the_list_and_dedups_inflight_list() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    assert_eq!(
        effects,
        vec![Effect::ListFiles {
            workspace: ws("a", "/repo/a"),
            request: 1,
            snapshot: Snapshot::Refresh,
        }]
    );
    let browser = state.file_browser().expect("browser");
    assert_eq!(browser.files, Load::Loading);
    assert!(browser.rows.is_empty());

    assert!(update(&mut state, Msg::SetTab(Tab::Files)).is_empty());
    update(&mut state, Msg::SetTab(Tab::Code));
    assert!(update(&mut state, Msg::SetTab(Tab::Files)).is_empty());

    listed(&mut state, 1, &["src/lib.rs", "README.md"]);
    let browser = state.file_browser().expect("browser");
    assert!(matches!(browser.files, Load::Ready(_)));
    assert_eq!(browser.rows.len(), 2);

    update(&mut state, Msg::SetTab(Tab::Code));
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    assert_eq!(
        list_effect(&effects),
        Some((2, Snapshot::Refresh)),
        "a later visit keeps the list and starts a new refresh"
    );
    assert!(matches!(
        state.file_browser().expect("browser").files,
        Load::Ready(_)
    ));
    listed(&mut state, 2, &["src/lib.rs", "README.md"]);
    assert_eq!(state.file_browser().expect("browser").rows.len(), 2);
}

#[test]
fn open_reopen_close_and_step_use_their_own_requests_and_expand_ancestors() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    assert_eq!(list_effect(&effects), Some((1, Snapshot::Refresh)));
    listed(
        &mut state,
        list_effect(&effects).expect("list request").0,
        &["src/app/views/host.rs", "src/app/model.rs", "README.md"],
    );
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("src/app/views/host.rs"))),
    );
    let (read, path) = read_effect(&effects).expect("read");
    assert_eq!(read, 2);
    assert_eq!(path, RepoPath::new("src/app/views/host.rs"));
    let browser = state.file_browser().expect("browser");
    assert_eq!(browser.tabs.len(), 1);
    assert_eq!(
        browser.active.as_ref().map(RepoPath::as_str),
        Some("src/app/views/host.rs")
    );
    for folder in ["src", "src/app", "src/app/views"] {
        assert!(browser.expanded.contains(&RepoPath::new(folder)));
    }
    let rows = &browser.rows;
    assert!(rows.iter().any(|row| {
        row.path == RepoPath::new("src/app/views/host.rs") && row.kind == RepoRowKind::File
    }));
    read_text(&mut state, read, "src/app/views/host.rs", "first\n");
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active")
            .content,
        Load::Ready(Arc::new(FileContent::Text(FileText::new("first\n".into()))))
    );

    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("src/app/views/host.rs"))),
    );
    let (reopen, _) = read_effect(&effects).expect("reopen read");
    assert_ne!(reopen, read);
    let browser = state.file_browser().expect("browser");
    assert_eq!(browser.tabs.len(), 1, "reopening keeps one tab");
    assert!(
        matches!(
            browser.active_file().expect("active").content,
            Load::Ready(_)
        ),
        "already read content stays on screen while it is read again"
    );
    update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("src/app/model.rs"))),
    );
    let browser = state.file_browser().expect("browser");
    assert_eq!(browser.tabs.len(), 2);
    assert_eq!(
        browser.active.as_ref().map(RepoPath::as_str),
        Some("src/app/model.rs")
    );

    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Close(RepoPath::new("src/app/model.rs"))),
    );
    let (close_read, close_path) = read_effect(&effects).expect("read newly active");
    assert_eq!(close_path, RepoPath::new("src/app/views/host.rs"));
    assert_ne!(close_read, reopen);
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active
            .as_ref()
            .map(RepoPath::as_str),
        Some("src/app/views/host.rs")
    );

    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Close(RepoPath::new("src/app/views/host.rs"))),
    );
    assert!(read_effect(&effects).is_none());
    let browser = state.file_browser().expect("browser");
    assert!(browser.tabs.is_empty());
    assert!(browser.active.is_none());
}

#[test]
fn close_inactive_keeps_active_and_three_tabs_pick_next_or_previous() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    listed(
        &mut state,
        list_effect(&effects).expect("list").0,
        &["a.rs", "b.rs", "c.rs"],
    );
    for path in ["a.rs", "b.rs", "c.rs"] {
        update(&mut state, Msg::Files(FilesMsg::Open(RepoPath::new(path))));
    }
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active
            .as_ref()
            .map(RepoPath::as_str),
        Some("c.rs")
    );

    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Close(RepoPath::new("a.rs"))),
    );
    assert!(
        read_effect(&effects).is_none(),
        "closing inactive does not read"
    );
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active
            .as_ref()
            .map(RepoPath::as_str),
        Some("c.rs")
    );

    update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("b.rs"))),
    );
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Close(RepoPath::new("b.rs"))),
    );
    assert_eq!(
        read_effect(&effects).map(|(_, path)| path),
        Some(RepoPath::new("c.rs")),
        "closing the middle activates the tab that takes its index"
    );
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Close(RepoPath::new("c.rs"))),
    );
    assert!(read_effect(&effects).is_none());
}

#[test]
fn step_moves_between_open_files_wrapping_both_ways() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    listed(
        &mut state,
        list_effect(&effects).expect("list").0,
        &["a.rs", "b.rs"],
    );
    for path in ["a.rs", "b.rs"] {
        update(&mut state, Msg::Files(FilesMsg::Open(RepoPath::new(path))));
    }
    update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("a.rs"))),
    );
    let effects = update(&mut state, Msg::Files(FilesMsg::Step(1)));
    assert_eq!(
        read_effect(&effects).map(|(_, path)| path),
        Some(RepoPath::new("b.rs"))
    );
    let effects = update(&mut state, Msg::Files(FilesMsg::Step(1)));
    assert_eq!(
        read_effect(&effects).map(|(_, path)| path),
        Some(RepoPath::new("a.rs"))
    );
    let effects = update(&mut state, Msg::Files(FilesMsg::Step(-1)));
    assert_eq!(
        read_effect(&effects).map(|(_, path)| path),
        Some(RepoPath::new("b.rs"))
    );
}

#[test]
fn tab_views_show_shortest_distinguishing_parent_run_only_for_duplicate_names() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    listed(
        &mut state,
        list_effect(&effects).expect("list").0,
        &[
            "a/x/host.rs",
            "b/x/host.rs",
            "c/y/host.rs",
            "unique/other.rs",
        ],
    );
    for path in [
        "a/x/host.rs",
        "b/x/host.rs",
        "c/y/host.rs",
        "unique/other.rs",
    ] {
        update(&mut state, Msg::Files(FilesMsg::Open(RepoPath::new(path))));
    }
    let views = state.file_browser().expect("browser").tab_views();
    assert_eq!(
        views
            .iter()
            .map(|view| (view.name.as_str(), view.folder.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("host.rs", "a/x"),
            ("host.rs", "b/x"),
            ("host.rs", "y"),
            ("other.rs", ""),
        ]
    );
}

#[test]
fn failures_keep_what_is_on_screen_and_never_set_a_notice() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    let request = list_effect(&effects).expect("list").0;
    update(
        &mut state,
        Msg::Files(FilesMsg::Listed {
            request,
            result: Err("boom".into()),
        }),
    );
    assert_eq!(
        state.file_browser().expect("browser").files,
        Load::Failed("boom".into())
    );
    assert!(state.notice.is_none());

    let effects = update(&mut state, Msg::Reload);
    let request = list_effect(&effects).expect("reload list").0;
    listed(&mut state, request, &["a.rs"]);
    let ready = state.file_browser().expect("browser").files.clone();
    let effects = update(&mut state, Msg::Reload);
    let request = list_effect(&effects).expect("reload list").0;
    update(
        &mut state,
        Msg::Files(FilesMsg::Listed {
            request,
            result: Err("still broken".into()),
        }),
    );
    assert_eq!(state.file_browser().expect("browser").files, ready);
    assert!(state.notice.is_none());

    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("a.rs"))),
    );
    let (request, _) = read_effect(&effects).expect("open read");
    update(
        &mut state,
        Msg::Files(FilesMsg::Read {
            request,
            path: RepoPath::new("a.rs"),
            result: Err("read failed".into()),
        }),
    );
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active")
            .content,
        Load::Failed("read failed".into())
    );
    assert!(state.notice.is_none());

    let effects = update(&mut state, Msg::Reload);
    let (request, _) = read_effect(&effects).expect("reload read");
    read_text(&mut state, request, "a.rs", "body\n");
    let content = state
        .file_browser()
        .expect("browser")
        .active_file()
        .expect("active")
        .content
        .clone();
    let effects = update(&mut state, Msg::Reload);
    let (request, _) = read_effect(&effects).expect("reload read");
    update(
        &mut state,
        Msg::Files(FilesMsg::Read {
            request,
            path: RepoPath::new("a.rs"),
            result: Err("read failed".into()),
        }),
    );
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active")
            .content,
        content
    );
    assert!(state.notice.is_none());
}

#[test]
fn a_changed_listing_rebuilds_rows_but_keeps_open_tabs_and_missing_files() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    listed(
        &mut state,
        list_effect(&effects).expect("list").0,
        &["a.rs", "old.rs"],
    );
    update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("old.rs"))),
    );
    let effects = update(&mut state, Msg::Reload);
    let request = list_effect(&effects).expect("list").0;
    update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("old.rs"))),
    );
    listed(&mut state, request, &["a.rs", "new.rs"]);
    let browser = state.file_browser().expect("browser");
    assert_eq!(browser.tabs.len(), 1);
    assert_eq!(browser.tabs[0].path, RepoPath::new("old.rs"));
    assert!(
        browser
            .rows
            .iter()
            .all(|row| row.path != RepoPath::new("old.rs"))
    );

    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("old.rs"))),
    );
    assert!(
        read_effect(&effects).is_some(),
        "existing tab is still acceptable"
    );
    let (read, _) = read_effect(&effects).expect("read");
    update(
        &mut state,
        Msg::Files(FilesMsg::Read {
            request: read,
            path: RepoPath::new("old.rs"),
            result: Ok(FileContent::Missing),
        }),
    );
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active")
            .content,
        Load::Ready(Arc::new(FileContent::Missing))
    );
}

#[test]
fn reload_adds_list_and_active_read_after_the_diff_effect() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    listed(
        &mut state,
        list_effect(&effects).expect("list").0,
        &["a.rs"],
    );
    update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("a.rs"))),
    );
    let effects = update(&mut state, Msg::Reload);
    assert!(matches!(effects[0], Effect::LoadDiff { .. }));
    assert!(matches!(effects[1], Effect::ListFiles { .. }));
    assert!(matches!(effects[2], Effect::ReadFile { .. }));
    let list_request = list_effect(&effects).expect("list").0;
    let read_request = read_effect(&effects).expect("read").0;
    assert!(list_request != read_request);
    assert!(list_request != state.open.as_ref().expect("open").request);
}

#[test]
fn switching_workspace_routes_late_replies_to_the_browser_that_asked() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    let a_list = list_effect(&effects).expect("a list").0;

    open_workspace(&mut state, "b");
    assert!(matches!(
        state.route,
        Route::Workspace { tab: Tab::Code, .. }
    ));
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    let b_list = list_effect(&effects).expect("b list").0;
    assert_ne!(a_list, b_list);

    listed(&mut state, a_list, &["a.rs", "late.rs"]);
    assert_eq!(
        state.file_browser().expect("b browser").rows.len(),
        0,
        "a stale reply cannot land in another workspace's browser"
    );
    listed(&mut state, b_list, &["b.rs"]);
    assert_eq!(state.file_browser().expect("b browser").rows.len(), 1);

    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert_eq!(
        state.file_browser().expect("a browser").rows.len(),
        2,
        "the old browser received its reply while the reader was elsewhere"
    );
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    let newer = list_effect(&effects).expect("newer list").0;
    assert_ne!(newer, a_list);
    let effects = update(&mut state, Msg::Reload);
    let newest = list_effect(&effects).expect("newest list").0;
    listed(&mut state, newer, &["stale.rs"]);
    assert_eq!(
        state.file_browser().expect("a browser").rows.len(),
        2,
        "a superseded listing reply is dropped"
    );
    listed(&mut state, newest, &["fresh.rs"]);
    assert_eq!(state.file_browser().expect("a browser").rows.len(), 1);
}

#[test]
fn a_bookmark_sharing_the_checkout_path_gets_its_own_tree_tabs_and_new_head() {
    let mut state = AppState::new();
    let checkout = entry("default", "/repo");
    let mut bookmark = entry("bookmark", "/repo");
    bookmark.workspace.kind = WorkspaceKind::Bookmark;
    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![checkout.clone(), bookmark.clone()]))),
    );

    open_workspace(&mut state, "default");
    let request = list_effect(&update(&mut state, Msg::SetTab(Tab::Files)))
        .unwrap()
        .0;
    listed(&mut state, request, &["checkout.rs"]);
    update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("checkout.rs"))),
    );

    open_workspace(&mut state, "bookmark");
    let request = list_effect(&update(&mut state, Msg::SetTab(Tab::Files)))
        .unwrap()
        .0;
    assert!(state.file_browser().unwrap().tabs.is_empty());
    listed(&mut state, request, &["bookmark.rs"]);
    assert_eq!(
        state.file_browser().unwrap().rows[0].path.as_str(),
        "bookmark.rs"
    );

    update(&mut state, Msg::SetTab(Tab::Code));
    let stale = list_effect(&update(&mut state, Msg::SetTab(Tab::Files)))
        .unwrap()
        .0;
    bookmark.workspace.head.commit = CommitId::new("moved-bookmark");
    let effects = state
        .accept_background(Msg::RepoLoaded(Ok((repo(), vec![checkout, bookmark]))))
        .unwrap();
    listed(&mut state, stale, &["bookmark.rs"]);
    assert!(state.file_browser().unwrap().rows.is_empty());
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::ListFiles { workspace, request, .. }
            if workspace.head.commit.as_str() == "moved-bookmark" && *request != 0
    )));

    update(&mut state, Msg::OpenWorkspace("default".into()));
    assert_eq!(
        state.file_browser().unwrap().tabs[0].path.as_str(),
        "checkout.rs"
    );
}

#[test]
fn an_open_bookmark_file_settles_if_its_path_becomes_a_directory() {
    let mut state = AppState::new();
    let mut bookmark = entry("bookmark", "/repo");
    bookmark.workspace.kind = WorkspaceKind::Bookmark;
    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![bookmark.clone()]))),
    );
    open_workspace(&mut state, "bookmark");
    let list = list_effect(&update(&mut state, Msg::SetTab(Tab::Files)))
        .unwrap()
        .0;
    listed(&mut state, list, &["docs"]);
    let path = RepoPath::new("docs");
    let old = read_effect(&update(
        &mut state,
        Msg::Files(FilesMsg::Open(path.clone())),
    ))
    .unwrap()
    .0;
    read_text(&mut state, old, "docs", "old text");
    let stale = read_effect(&update(
        &mut state,
        Msg::Files(FilesMsg::Open(path.clone())),
    ))
    .unwrap()
    .0;

    bookmark.workspace.head.commit = CommitId::new("moved-bookmark");
    let effects = state
        .accept_background(Msg::RepoLoaded(Ok((repo(), vec![bookmark]))))
        .unwrap();
    let moved = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::ReadFile {
                workspace,
                request,
                path: file,
            } if workspace.head.commit.as_str() == "moved-bookmark" && *file == path => {
                Some(*request)
            }
            _ => None,
        })
        .expect("the moved bookmark reloads the open file through a tracked request");
    assert_ne!(moved, 0);
    read_text(&mut state, stale, "docs", "stale text");
    assert!(matches!(
        state.file_browser().unwrap().active_file().unwrap().content,
        Load::Loading
    ));

    update(
        &mut state,
        Msg::Files(FilesMsg::Read {
            request: moved,
            path,
            result: Err("docs is not a regular file or symlink".into()),
        }),
    );
    assert!(matches!(
        &state.file_browser().unwrap().active_file().unwrap().content,
        Load::Failed(message) if message.contains("not a regular file")
    ));
}

#[test]
fn same_checkout_survives_reload_while_replaced_checkout_and_other_repo_drop_browsers() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    listed(
        &mut state,
        list_effect(&effects).expect("list").0,
        &["a.rs"],
    );
    update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("a.rs"))),
    );
    update(&mut state, Msg::Files(FilesMsg::Filter("a".into())));
    assert_eq!(state.file_browser().expect("browser").tabs.len(), 1);

    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((
            repo(),
            vec![entry("a", "/repo/a"), entry("b", "/repo/b")],
        ))),
    );
    assert!(list_effect(&effects).is_some());
    let browser = state.file_browser().expect("retained browser");
    assert_eq!(browser.tabs.len(), 1);
    assert_eq!(browser.filter, "a");

    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((
            repo(),
            vec![entry("a", "/repo/replacement"), entry("b", "/repo/b")],
        ))),
    );
    assert!(list_effect(&effects).is_none());
    assert!(state.file_browser().is_none());
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    let request = list_effect(&effects).expect("new browser list").0;
    listed(&mut state, request, &["new.rs"]);
    assert!(state.file_browser().expect("new browser").tabs.is_empty());

    let other = Repo {
        root: PathBuf::from("/other"),
        name: "other".to_string(),
    };
    update(
        &mut state,
        Msg::RepoLoaded(Ok((other, vec![entry("a", "/other/a")]))),
    );
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    let request = list_effect(&effects).expect("other repo list").0;
    listed(&mut state, request, &["other.rs"]);
    assert!(state.file_browser().expect("other browser").tabs.is_empty());
}

#[test]
fn recovery_workspaces_are_never_listed_or_read() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    listed(
        &mut state,
        list_effect(&effects).expect("list").0,
        &["a.rs"],
    );
    update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("a.rs"))),
    );

    let mut entries = vec![entry("b", "/repo/b")];
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    assert!(list_effect(&effects).is_none());
    assert!(read_effect(&effects).is_none());
}

#[test]
fn background_pass_lists_with_skip_and_reads_active_file_with_zero_requests() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    listed(
        &mut state,
        list_effect(&effects).expect("list").0,
        &["a.rs"],
    );
    let idle = background_files(&mut state);
    assert_eq!(idle.len(), 1);
    assert!(matches!(idle[0], Effect::ListFiles { request: 0, .. }));
    update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("a.rs"))),
    );

    let reads = state.background_reads(0);
    assert_eq!(
        reads
            .iter()
            .filter(|effect| matches!(effect, Effect::ListFiles { .. }))
            .collect::<Vec<_>>(),
        vec![&Effect::ListFiles {
            workspace: ws("a", "/repo/a"),
            request: 0,
            snapshot: Snapshot::Skip,
        }]
    );
    assert!(reads.iter().any(|effect| matches!(
        effect,
        Effect::ReadFile { request: 0, path, .. } if path == &RepoPath::new("a.rs")
    )));

    update(&mut state, Msg::SetTab(Tab::Code));
    assert!(background_files(&mut state).is_empty());
}

#[test]
fn background_skips_the_file_list_when_the_head_is_unchanged_and_nothing_snapshots() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    listed(
        &mut state,
        list_effect(&effects).expect("list").0,
        &["a.rs"],
    );
    // A fixed range does not snapshot, so an unchanged head has nothing new to list.
    state.open.as_mut().expect("open").comparison = Comparison::Range {
        base: CommitId::new("base"),
        head: Some(CommitId::new("past")),
    };

    assert!(
        background_files(&mut state)
            .iter()
            .all(|effect| !matches!(effect, Effect::ListFiles { .. }))
    );

    let workspace = state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == "a")
        .expect("workspace a");
    workspace.workspace.head.commit = CommitId::new("a-next");
    assert_eq!(
        list_effect(&background_files(&mut state)),
        Some((0, Snapshot::Refresh))
    );
}

fn background_files(state: &mut AppState) -> Vec<Effect> {
    state
        .background_reads(0)
        .into_iter()
        .filter(|effect| matches!(effect, Effect::ListFiles { .. } | Effect::ReadFile { .. }))
        .collect()
}

#[test]
fn background_replies_publish_only_changes_and_ignore_foreground_reads_in_flight() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    let request = list_effect(&effects).expect("list").0;
    let original_files = files(&["a.rs"]);
    update(
        &mut state,
        Msg::Files(FilesMsg::Listed {
            request,
            result: Ok(original_files.clone()),
        }),
    );
    let stored_files = match &state.file_browser().expect("browser").files {
        Load::Ready(files) => files.clone(),
        other => panic!("expected ready files, got {other:?}"),
    };
    assert!(
        state
            .accept_background(Msg::Files(FilesMsg::Listed {
                request: 0,
                result: Ok(files(&["a.rs"])),
            }))
            .is_none()
    );
    assert!(Arc::ptr_eq(
        &stored_files,
        match &state.file_browser().expect("browser").files {
            Load::Ready(files) => files,
            other => panic!("expected ready files, got {other:?}"),
        }
    ));
    assert!(
        state
            .accept_background(Msg::Files(FilesMsg::Listed {
                request: 0,
                result: Err("background failure".into()),
            }))
            .is_none()
    );
    assert!(
        state
            .accept_background(Msg::Files(FilesMsg::Listed {
                request: 0,
                result: Ok(files(&["a.rs", "b.rs"])),
            }))
            .is_some()
    );
    assert_eq!(state.file_browser().expect("browser").rows.len(), 2);

    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("a.rs"))),
    );
    let (read, _) = read_effect(&effects).expect("read");
    let content = FileContent::Text(FileText::new("one\n".into()));
    update(
        &mut state,
        Msg::Files(FilesMsg::Read {
            request: read,
            path: RepoPath::new("a.rs"),
            result: Ok(content.clone()),
        }),
    );
    let stored_content = state
        .file_browser()
        .expect("browser")
        .active_file()
        .expect("active")
        .content
        .clone();
    assert!(
        state
            .accept_background(Msg::Files(FilesMsg::Read {
                request: 0,
                path: RepoPath::new("a.rs"),
                result: Ok(content.clone()),
            }))
            .is_none()
    );
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active")
            .content,
        stored_content
    );
    assert!(
        state
            .accept_background(Msg::Files(FilesMsg::Read {
                request: 0,
                path: RepoPath::new("a.rs"),
                result: Err("background read failure".into()),
            }))
            .is_none()
    );
    let changed = FileContent::Text(FileText::new("two\n".into()));
    assert!(
        state
            .accept_background(Msg::Files(FilesMsg::Read {
                request: 0,
                path: RepoPath::new("a.rs"),
                result: Ok(changed.clone()),
            }))
            .is_some()
    );
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active")
            .content,
        Load::Ready(Arc::new(changed.clone()))
    );

    let effects = update(&mut state, Msg::Reload);
    let (read, _) = read_effect(&effects).expect("foreground read");
    let (list, _) = list_effect(&effects).expect("foreground list");
    assert!(list > 0 && read > 0);
    assert!(
        state
            .accept_background(Msg::Files(FilesMsg::Read {
                request: 0,
                path: RepoPath::new("a.rs"),
                result: Ok(FileContent::Text(FileText::new("theirs\n".into()))),
            }))
            .is_none()
    );
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active")
            .content,
        Load::Ready(Arc::new(changed))
    );

    let before_rows = state.file_browser().expect("browser").rows.clone();
    assert!(
        state
            .accept_background(Msg::Files(FilesMsg::Listed {
                request: 0,
                result: Ok(files(&["different.rs"])),
            }))
            .is_none()
    );
    assert_eq!(state.file_browser().expect("browser").rows, before_rows);
}

fn sample_blame() -> FileBlame {
    FileBlame::new(
        vec![0, 1],
        vec![
            BlameLine {
                commit: Some(CommitId::new("aaaa")),
                author: "Ana".into(),
                time: Some(10),
                summary: "first".into(),
            },
            BlameLine {
                commit: None,
                author: String::new(),
                time: None,
                summary: String::new(),
            },
        ],
    )
}

fn blame_effect(effects: &[Effect]) -> Option<(u64, RepoPath)> {
    effects.iter().find_map(|effect| match effect {
        Effect::Blame { request, path, .. } => Some((*request, path.clone())),
        _ => None,
    })
}

#[test]
fn blame_asks_only_for_open_text_when_idle_or_failed_and_applies_to_its_tab() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    listed(
        &mut state,
        list_effect(&effects).expect("list").0,
        &["a.rs", "b.rs"],
    );
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("a.rs"))),
    );
    let (read, _) = read_effect(&effects).expect("read");
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Blame(RepoPath::new("a.rs"))),
    );
    assert!(blame_effect(&effects).is_none(), "content is still loading");
    read_text(&mut state, read, "a.rs", "one\ntwo\n");
    assert!(matches!(
        state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active")
            .blame,
        Load::Idle
    ));

    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Blame(RepoPath::new("b.rs"))),
    );
    assert!(blame_effect(&effects).is_none(), "not an open tab");
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Blame(RepoPath::new("missing.rs"))),
    );
    assert!(blame_effect(&effects).is_none());

    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Blame(RepoPath::new("a.rs"))),
    );
    let (request, path) = blame_effect(&effects).expect("blame requested");
    assert_eq!(path, RepoPath::new("a.rs"));
    assert!(matches!(&effects[..], [Effect::Blame { text, .. }] if text == "one\ntwo\n"));
    assert!(request > read);
    let warning = state.notice.clone();
    {
        let tab = state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active");
        assert_eq!(tab.blame, Load::Loading);
    }
    assert!(
        update(
            &mut state,
            Msg::Files(FilesMsg::Blame(RepoPath::new("a.rs")))
        )
        .is_empty(),
        "already loading"
    );

    update(
        &mut state,
        Msg::Files(FilesMsg::Blamed {
            request: request + 99,
            path: RepoPath::new("a.rs"),
            result: Ok(sample_blame()),
        }),
    );
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active")
            .blame,
        Load::Loading
    );

    update(
        &mut state,
        Msg::Files(FilesMsg::Blamed {
            request,
            path,
            result: Ok(sample_blame()),
        }),
    );
    let tab = state
        .file_browser()
        .expect("browser")
        .active_file()
        .expect("active");
    assert_eq!(tab.blame, Load::Ready(Arc::new(sample_blame())));
    assert_eq!(state.notice, warning);
    assert!(
        update(
            &mut state,
            Msg::Files(FilesMsg::Blame(RepoPath::new("a.rs")))
        )
        .is_empty(),
        "ready blame is not asked again"
    );

    let effects = update(&mut state, Msg::Reload);
    let (read, _) = read_effect(&effects).expect("reload read");
    read_text(&mut state, read, "a.rs", "changed\n");
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Blame(RepoPath::new("a.rs"))),
    );
    let (failed_request, _) = blame_effect(&effects).expect("blame reset by a different text");
    update(
        &mut state,
        Msg::Files(FilesMsg::Blamed {
            request: failed_request,
            path: RepoPath::new("a.rs"),
            result: Err("unavailable".into()),
        }),
    );
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active")
            .blame,
        Load::Failed("unavailable".into())
    );
    assert!(state.notice.is_none());
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Blame(RepoPath::new("a.rs"))),
    );
    assert!(
        blame_effect(&effects).is_some(),
        "a failed blame can be asked again"
    );
}

#[test]
fn blame_is_not_asked_for_binary_files_and_closing_drops_it() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    listed(
        &mut state,
        list_effect(&effects).expect("list").0,
        &["b.rs"],
    );
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("b.rs"))),
    );
    let (read, _) = read_effect(&effects).expect("read");
    update(
        &mut state,
        Msg::Files(FilesMsg::Read {
            request: read,
            path: RepoPath::new("b.rs"),
            result: Ok(FileContent::Binary),
        }),
    );
    assert!(
        update(
            &mut state,
            Msg::Files(FilesMsg::Blame(RepoPath::new("b.rs")))
        )
        .is_empty()
    );
    assert!(matches!(
        state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active")
            .blame,
        Load::Idle
    ));

    let effects = update(&mut state, Msg::Reload);
    let (read2, _) = read_effect(&effects).expect("read text");
    read_text(&mut state, read2, "b.rs", "uno\n");
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Blame(RepoPath::new("b.rs"))),
    );
    let (request, _) = blame_effect(&effects).expect("blame");
    update(
        &mut state,
        Msg::Files(FilesMsg::Blame(RepoPath::new("b.rs"))),
    );
    update(
        &mut state,
        Msg::Files(FilesMsg::Close(RepoPath::new("b.rs"))),
    );
    assert!(state.file_browser().expect("browser").tabs.is_empty());
    let reopened = update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("b.rs"))),
    );
    let (read, _) = read_effect(&reopened).expect("reopen");
    read_text(&mut state, read, "b.rs", "dos\ntres\n");
    let retry = update(
        &mut state,
        Msg::Files(FilesMsg::Blame(RepoPath::new("b.rs"))),
    );
    let (new_request, _) = blame_effect(&retry).expect("new blame");
    assert_ne!(request, new_request);

    update(
        &mut state,
        Msg::Files(FilesMsg::Blamed {
            request,
            path: RepoPath::new("b.rs"),
            result: Ok(sample_blame()),
        }),
    );
    assert_eq!(
        state.file_browser().unwrap().active_file().unwrap().blame,
        Load::Loading
    );
}

#[test]
fn equal_background_reads_keep_blame_but_reload_invalidates_it() {
    let mut state = base_state();
    open_workspace(&mut state, "a");
    let effects = update(&mut state, Msg::SetTab(Tab::Files));
    listed(
        &mut state,
        list_effect(&effects).expect("list").0,
        &["a.rs"],
    );
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Open(RepoPath::new("a.rs"))),
    );
    let (read, _) = read_effect(&effects).expect("read");
    read_text(&mut state, read, "a.rs", "one\ntwo\n");
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Blame(RepoPath::new("a.rs"))),
    );
    let (request, _) = blame_effect(&effects).expect("blame");
    update(
        &mut state,
        Msg::Files(FilesMsg::Blamed {
            request,
            path: RepoPath::new("a.rs"),
            result: Ok(sample_blame()),
        }),
    );

    assert!(
        state
            .accept_background(Msg::Files(FilesMsg::Read {
                request: 0,
                path: RepoPath::new("a.rs"),
                result: Ok(FileContent::Text(FileText::new("one\ntwo\n".into()))),
            }))
            .is_none()
    );
    assert_eq!(
        state.file_browser().unwrap().active_file().unwrap().blame,
        Load::Ready(Arc::new(sample_blame()))
    );
    let effects = update(&mut state, Msg::Reload);
    let (reload_read, _) = read_effect(&effects).expect("reload read");
    read_text(&mut state, reload_read, "a.rs", "one\ntwo\n");
    assert_eq!(
        state.file_browser().unwrap().active_file().unwrap().blame,
        Load::Idle
    );

    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Blame(RepoPath::new("a.rs"))),
    );
    let (request, _) = blame_effect(&effects).expect("blame after reload");
    assert!(
        state
            .accept_background(Msg::Files(FilesMsg::Read {
                request: 0,
                path: RepoPath::new("a.rs"),
                result: Ok(FileContent::Text(FileText::new("changed\ntwo\n".into()))),
            }))
            .is_some()
    );
    update(
        &mut state,
        Msg::Files(FilesMsg::Blamed {
            request,
            path: RepoPath::new("a.rs"),
            result: Ok(sample_blame()),
        }),
    );
    assert_eq!(
        state
            .file_browser()
            .expect("browser")
            .active_file()
            .expect("active")
            .blame,
        Load::Idle
    );
    let effects = update(
        &mut state,
        Msg::Files(FilesMsg::Blame(RepoPath::new("a.rs"))),
    );
    let (request, path) = blame_effect(&effects).expect("blame for changed text");
    update(
        &mut state,
        Msg::Files(FilesMsg::Blamed {
            request,
            path,
            result: Ok(FileBlame::uncommitted("only one line")),
        }),
    );
    assert!(matches!(
        state.file_browser().unwrap().active_file().unwrap().blame,
        Load::Failed(_)
    ));
}

struct FakeVcs {
    paths: Vec<RepoPath>,
    content: FileContent,
    snapshots: std::sync::Mutex<Vec<Snapshot>>,
    blame: FileBlame,
}

impl reviu_core::ports::Vcs for FakeVcs {
    fn repo(&self, _cwd: &Path) -> Result<Repo, reviu_core::ports::PortError> {
        Ok(repo())
    }

    fn workspaces(&self, _repo: &Repo) -> Result<Vec<Workspace>, reviu_core::ports::PortError> {
        Ok(Vec::new())
    }

    fn diff(
        &self,
        _repo: &Repo,
        _ws: &Workspace,
        _snapshot: Snapshot,
    ) -> Result<Diff, reviu_core::ports::PortError> {
        Ok(Diff {
            range: DiffRange {
                base: CommitId::new("base"),
                head: CommitId::new("head"),
            },
            files: Vec::new(),
        })
    }

    fn list_files(
        &self,
        _ws: &Workspace,
        snapshot: Snapshot,
    ) -> Result<Vec<RepoPath>, reviu_core::ports::PortError> {
        self.snapshots.lock().expect("snapshots").push(snapshot);
        Ok(self.paths.clone())
    }

    fn read_file(
        &self,
        _ws: &Workspace,
        _path: &RepoPath,
    ) -> Result<FileContent, reviu_core::ports::PortError> {
        Ok(self.content.clone())
    }

    fn blame(
        &self,
        _ws: &Workspace,
        _path: &RepoPath,
        text: &str,
    ) -> Result<FileBlame, reviu_core::ports::PortError> {
        assert_eq!(text, "displayed text\n");
        Ok(self.blame.clone())
    }
}

struct EmptyStore;

impl reviu_core::ports::AnswerStore for EmptyStore {}

impl reviu_core::ports::ReviewStore for EmptyStore {
    fn load(
        &self,
        _repo: &Repo,
        _workspace: &str,
    ) -> Result<WorkspaceReview, reviu_core::ports::PortError> {
        Ok(WorkspaceReview::default())
    }

    fn save(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _review: &WorkspaceReview,
    ) -> Result<(), reviu_core::ports::PortError> {
        Ok(())
    }
}

impl reviu_core::ports::GuideStore for EmptyStore {
    fn load(
        &self,
        _repo: &Repo,
        _workspace: &str,
    ) -> Result<Option<reviu_core::domain::guide::Guide>, reviu_core::ports::PortError> {
        Ok(None)
    }

    fn save(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _guide: &reviu_core::domain::guide::Guide,
    ) -> Result<(), reviu_core::ports::PortError> {
        Ok(())
    }

    fn images_dir(&self, _repo: &Repo, _workspace: &str) -> PathBuf {
        PathBuf::new()
    }

    fn settle(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _reviewed_head: Option<&CommitId>,
        _days: u32,
        _verify: &dyn Fn(&CommitId) -> Result<bool, reviu_core::ports::PortError>,
    ) -> Result<bool, reviu_core::ports::PortError> {
        Ok(false)
    }

    fn settle_gone(
        &self,
        _repo: &Repo,
        _live: &[String],
        _days: u32,
        _verify: &dyn Fn() -> Result<Vec<String>, reviu_core::ports::PortError>,
    ) -> Result<(), reviu_core::ports::PortError> {
        Ok(())
    }
}

impl reviu_core::ports::Threads for EmptyStore {
    fn for_workspace(
        &self,
        _workspace_path: &Path,
    ) -> Result<Vec<reviu_core::ports::ThreadInfo>, reviu_core::ports::PortError> {
        Ok(Vec::new())
    }

    fn candidates(
        &self,
        _repo: &Repo,
        _workspace_path: &Path,
    ) -> Result<Vec<reviu_core::ports::ThreadInfo>, reviu_core::ports::PortError> {
        Ok(Vec::new())
    }

    fn send(&self, _thread_id: &str, _message: &str) -> Result<(), reviu_core::ports::PortError> {
        Ok(())
    }

    fn start(
        &self,
        _repo: &Repo,
        _title: &str,
        _message: &str,
    ) -> Result<reviu_core::ports::ThreadInfo, reviu_core::ports::PortError> {
        Err(reviu_core::ports::PortError::InvalidData("unused".into()))
    }
}

impl reviu_core::ports::SettingsStore for EmptyStore {
    fn load(&self) -> Result<Settings, reviu_core::ports::PortError> {
        Ok(Settings::default())
    }

    fn save(&self, _settings: &Settings) -> Result<(), reviu_core::ports::PortError> {
        Ok(())
    }

    fn guide_rules(&self, _repo: &Repo) -> Result<String, reviu_core::ports::PortError> {
        Ok(String::new())
    }

    fn save_guide_rules(
        &self,
        _repo: &Repo,
        _rules: &str,
    ) -> Result<(), reviu_core::ports::PortError> {
        Ok(())
    }
}

#[test]
fn run_effect_lists_files_and_reads_content() {
    use reviu_core::app::state::{Ports, run_effect};
    use std::sync::Arc;

    let content = FileContent::Text(FileText::new("hi\n".into()));
    let vcs = Arc::new(FakeVcs {
        paths: vec![RepoPath::new("b.rs"), RepoPath::new("a.rs")],
        content: content.clone(),
        snapshots: std::sync::Mutex::new(Vec::new()),
        blame: sample_blame(),
    });
    let store = Arc::new(EmptyStore);
    let ports = Ports {
        vcs: vcs.clone(),
        reviews: store.clone(),
        guides: store.clone(),
        answers: store.clone() as Arc<dyn AnswerStore>,
        threads: store.clone(),
        settings: store,
        config: Arc::new(NoConfig),
        launcher: Arc::new(NoLauncher),
        vcs_for: Arc::new(SameVcs(vcs.clone())),
        pull_requests: Arc::new(NoPullRequests),
    };
    let workspace = ws("a", "/repo/a");
    let message = run_effect(
        &ports,
        Effect::ListFiles {
            workspace: workspace.clone(),
            request: 9,
            snapshot: Snapshot::Skip,
        },
    );
    match message {
        Msg::Files(FilesMsg::Listed {
            request: 9,
            result: Ok(files),
        }) => {
            assert!(files.contains(&RepoPath::new("a.rs")));
            assert!(files.contains(&RepoPath::new("b.rs")));
        }
        other => panic!("unexpected message {other:?}"),
    }
    assert_eq!(
        *vcs.snapshots.lock().expect("snapshots"),
        vec![Snapshot::Skip]
    );
    let message = run_effect(
        &ports,
        Effect::ReadFile {
            workspace: workspace.clone(),
            request: 10,
            path: RepoPath::new("a.rs"),
        },
    );
    assert_eq!(
        message,
        Msg::Files(FilesMsg::Read {
            request: 10,
            path: RepoPath::new("a.rs"),
            result: Ok(content),
        })
    );
    let message = run_effect(
        &ports,
        Effect::Blame {
            workspace,
            request: 11,
            path: RepoPath::new("a.rs"),
            text: "displayed text\n".into(),
        },
    );
    assert_eq!(
        message,
        Msg::Files(FilesMsg::Blamed {
            request: 11,
            path: RepoPath::new("a.rs"),
            result: Ok(sample_blame()),
        })
    );
}
