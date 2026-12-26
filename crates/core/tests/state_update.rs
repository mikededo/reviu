#[path = "state_update/refresh.rs"]
mod background_refresh;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use reviu_core::app::diff_rows::{DiffRows, FileNote, Row};
use reviu_core::app::file_tree::{TreeKind, file_tree};
use reviu_core::app::palette::{Command as PaletteCommand, items as palette_items};
use reviu_core::app::state::{
    AppState, DiffLayout, DiffStats, Effect, FileKind, Load, Msg, Notice, Route, ScrollAlign,
    ScrollRequest, Settings, Tab, ThemeChoice, WorkspaceEntry, refresh_workspaces, update,
    workspace_visible,
};
use reviu_core::app::view::{all_collapsed, hidden_files};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::review::{
    Anchor, Comment, ReviewMark, ReviewStatus, SeenMark, SentComment, Side, Target, WorkspaceReview,
};
use reviu_core::domain::settings::FileRules;
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, HistoryCommit, Repo, RepoPath, Revision, Workspace,
};
use reviu_core::ports::{Snapshot, ThreadInfo};

fn expand_row(
    state: &mut AppState,
    row: usize,
    action: fn(reviu_core::app::state::FoldClick) -> Msg,
) -> Vec<Effect> {
    state
        .fold_at(row)
        .map_or_else(Vec::new, |click| update(state, action(click)))
}

#[test]
fn only_a_new_remote_commit_can_build_and_only_an_install_can_restart() {
    use reviu_core::app::{
        state::UpdateNotice,
        view::{installed_update, update_notice},
    };

    let mut state = AppState::new();
    let current = CommitId::new("running");
    let remote = CommitId::new("remote");
    let checked = |remote| Msg::UpdateChecked {
        current: current.clone(),
        remote,
    };
    update(&mut state, checked(current.clone()));
    assert_eq!(update_notice(&state), None);
    assert!(update(&mut state, Msg::UpdateRequested).is_empty());

    update(&mut state, checked(remote.clone()));
    assert_eq!(update_notice(&state), Some(UpdateNotice::Available));
    let build = vec![Effect::InstallUpdate];
    assert_eq!(update(&mut state, Msg::UpdateRequested), build);
    update(&mut state, checked(current.clone()));
    assert_eq!(update_notice(&state), Some(UpdateNotice::Updating));
    assert!(update(&mut state, Msg::UpdateRequested).is_empty());

    update(&mut state, Msg::UpdateBuildFinished { succeeded: false });
    update(&mut state, checked(remote));
    assert_eq!(update_notice(&state), Some(UpdateNotice::Failed));
    assert_eq!(update(&mut state, Msg::UpdateRequested), build);

    update(
        &mut state,
        Msg::BuildInstalled {
            build: "build-one".into(),
            bundle: "/Applications/Reviu.app".into(),
            commit: None,
        },
    );
    update(&mut state, Msg::UpdateBuildFinished { succeeded: true });
    update(&mut state, checked(current.clone()));
    assert_eq!(update_notice(&state), None);
    assert!(installed_update(&state).is_some());
}

#[test]
fn a_manual_install_preserves_the_running_update_and_its_later_failure() {
    use reviu_core::app::{
        state::{RestartState, UpdateNotice},
        view::{installed_update, update_notice},
    };

    let mut state = AppState::new();
    update(
        &mut state,
        Msg::UpdateChecked {
            current: CommitId::new("running"),
            remote: CommitId::new("new"),
        },
    );
    assert_eq!(
        update(&mut state, Msg::UpdateRequested),
        vec![Effect::InstallUpdate]
    );
    update(
        &mut state,
        Msg::BuildInstalled {
            build: "manual-install".into(),
            bundle: "/test-apps/Reviu.app".into(),
            commit: None,
        },
    );
    assert_eq!(update_notice(&state), Some(UpdateNotice::Updating));
    update(
        &mut state,
        Msg::RestartForUpdate {
            unsaved_editor: true,
            unsaved_settings: false,
            discard_unsaved: false,
        },
    );
    update(&mut state, Msg::UpdateBuildFinished { succeeded: false });
    assert_eq!(update_notice(&state), Some(UpdateNotice::Failed));
    assert_eq!(
        installed_update(&state).unwrap().restart,
        RestartState::UnsavedWork
    );
    assert_eq!(
        update(&mut state, Msg::UpdateRequested),
        vec![Effect::InstallUpdate]
    );
}

#[test]
fn a_restart_goes_back_to_the_open_checkout_but_not_to_home_or_a_loose_bookmark() {
    use reviu_core::app::updates::reopen_after_restart;

    let mut state = state_with_workspaces(&["first", "second"]);
    state.route = Route::Home;
    assert_eq!(reopen_after_restart(&state), None);

    state.route = Route::Workspace {
        name: "second".into(),
        tab: Tab::Guide,
    };
    let checkout = state.workspaces[1]
        .workspace
        .checkout_path()
        .expect("a checkout")
        .to_path_buf();
    assert_eq!(reopen_after_restart(&state), Some((checkout, Tab::Guide)));

    state.workspaces[1].workspace.kind = reviu_core::domain::workspace::WorkspaceKind::Bookmark;
    assert_eq!(reopen_after_restart(&state), None);
}

#[test]
fn a_resumed_build_blocks_a_second_update_and_can_fail_without_an_install() {
    use reviu_core::app::{
        state::UpdateNotice,
        view::{installed_update, update_notice},
    };

    let mut state = AppState::new();
    update(&mut state, Msg::UpdateBuildResumed);
    assert_eq!(update_notice(&state), Some(UpdateNotice::Updating));
    assert!(update(&mut state, Msg::UpdateRequested).is_empty());
    update(&mut state, Msg::UpdateBuildFinished { succeeded: false });
    assert_eq!(update_notice(&state), Some(UpdateNotice::Failed));
    assert!(installed_update(&state).is_none());
}

#[test]
fn a_build_stays_available_until_the_reader_can_restart() {
    use reviu_core::app::{state::RestartState, view::installed_update};

    let mut state = AppState::new();
    let restart = Msg::RestartForUpdate {
        unsaved_editor: false,
        unsaved_settings: false,
        discard_unsaved: false,
    };
    update(&mut state, restart.clone());
    assert!(installed_update(&state).is_none());

    update(
        &mut state,
        Msg::BuildInstalled {
            build: "build-one".into(),
            bundle: "/Applications/Reviu.app".into(),
            commit: None,
        },
    );
    update(&mut state, Msg::SetGuideRules("unsaved rules".into()));
    update(&mut state, restart.clone());
    update(&mut state, Msg::GoHome);
    let notice = installed_update(&state).unwrap();
    assert_eq!(notice.build, "build-one");
    assert_eq!(notice.restart, RestartState::UnsavedWork);

    // Restarting anyway discards them, and keeps discarding them through the
    // checks the close makes after the click.
    update(
        &mut state,
        Msg::RestartForUpdate {
            unsaved_editor: true,
            unsaved_settings: true,
            discard_unsaved: true,
        },
    );
    update(&mut state, restart.clone());
    assert_eq!(
        installed_update(&state).unwrap().restart,
        RestartState::Requested
    );
    update(&mut state, Msg::UpdateRestartCancelled);
    update(&mut state, restart.clone());
    assert_eq!(
        installed_update(&state).unwrap().restart,
        RestartState::UnsavedWork
    );

    update(&mut state, Msg::SetGuideRules(String::new()));
    update(&mut state, restart);
    assert_eq!(
        installed_update(&state).unwrap().restart,
        RestartState::Requested
    );
    update(&mut state, Msg::UpdateRestartCancelled);
    assert_eq!(
        installed_update(&state).unwrap().restart,
        RestartState::Available
    );
}

fn added_patch(path: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/{path}\n\
@@ -0,0 +1 @@\n\
+x\n"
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

fn repo() -> Repo {
    Repo {
        root: PathBuf::from("/repo"),
        name: "reviu".to_string(),
    }
}

fn logged(commit: &str) -> HistoryCommit {
    HistoryCommit {
        commit: CommitId::new(commit),
        description: String::new(),
        parents: Vec::new(),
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

fn open_diff(state: &mut AppState, name: &str, diff: Diff) {
    update(state, Msg::OpenWorkspace(name.to_string()));
    let request = state.open.as_ref().expect("open workspace").request;
    let effects = update(
        state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
    finish_added_outlines(state, effects);
}

fn finish_added_outlines(state: &mut AppState, effects: Vec<Effect>) {
    for effect in effects {
        if let Effect::LoadContext {
            request,
            file,
            diff,
            whole: true,
            ..
        } = effect
            && diff.files[file].status == reviu_core::domain::diff::FileStatus::Added
        {
            update(
                state,
                Msg::OutlineLoaded {
                    request,
                    file,
                    outline: reviu_core::app::test_outline::Outline::from_patch(&diff.files[file]),
                },
            );
        }
    }
}

fn open(state: &AppState) -> &reviu_core::app::state::OpenWorkspace {
    state.open.as_ref().expect("open workspace")
}

#[test]
fn simplified_test_expansion_is_isolated_across_bookmarks_and_their_checkout() {
    use reviu_core::app::view::{RowView, row_view};
    use reviu_core::domain::workspace::WorkspaceKind;

    let mut checkout = entry("default");
    checkout.workspace.path = repo().root;
    let mut branch = entry("branch");
    branch.workspace.path.clone_from(&checkout.workspace.path);
    branch.workspace.kind = WorkspaceKind::Bookmark;
    let mut sibling = entry("sibling");
    sibling.workspace.path.clone_from(&checkout.workspace.path);
    sibling.workspace.kind = WorkspaceKind::Bookmark;
    let mut state = state_with_entries(vec![checkout, branch, sibling]);
    let diff = |head: &str| {
        let mut diff = diff_of(&[], head);
        diff.files = parse_git_patch(
            "diff --git a/a.test.ts b/a.test.ts\nnew file mode 100644\n--- /dev/null\n+++ b/a.test.ts\n@@ -0,0 +1 @@\n+it('added', fn)\n",
        )
        .unwrap();
        diff
    };
    open_diff(&mut state, "branch", diff("branch-head"));
    update(&mut state, Msg::ToggleTest(2));
    assert!(matches!(
        row_view(&state, 2),
        Some(RowView::Test { open: true, .. })
    ));

    for name in ["sibling", "default"] {
        open_diff(&mut state, name, diff(&format!("{name}-head")));
        assert!(matches!(
            row_view(&state, 2),
            Some(RowView::Test { open: false, .. })
        ));
    }
}

#[test]
fn new_state_has_documented_defaults_and_load_helpers() {
    let state = AppState::new();
    assert_eq!(state.repo, Load::Idle);
    assert!(state.workspaces.is_empty());
    assert_eq!(state.route, Route::Home);
    assert_eq!(state.settings, Settings::default());
    assert_eq!(state.settings_load, Load::Idle);
    assert!(!state.show_hidden);
    assert!(state.open.is_none());
    assert!(state.notice.is_none());
    assert_eq!(state.next_request, 0);
    assert_eq!(state.next_scroll, 0);

    assert_eq!(Load::Ready(7).ready(), Some(&7));
    assert_eq!(Load::<u32>::Idle.ready(), None);
    assert_eq!(Load::<u32>::Loading.ready(), None);
    assert_eq!(Load::<u32>::Failed("x".to_string()).ready(), None);
    assert!(!Load::<u32>::Idle.is_loading());
    assert!(Load::<u32>::Loading.is_loading());
    assert!(!Load::<u32>::Ready(1).is_loading());
    assert!(!Load::<u32>::Failed("x".to_string()).is_loading());
}

#[test]
fn started_requests_settings_repository_and_project_config() {
    let mut state = AppState::new();
    let cwd = PathBuf::from("/work/repo");
    let effects = update(&mut state, Msg::Started { cwd: cwd.clone() });
    assert_eq!(state.repo, Load::Loading);
    assert_eq!(state.settings_load, Load::Loading);
    assert_eq!(state.config, Load::Loading);
    assert_eq!(
        effects,
        vec![
            Effect::LoadSettings,
            Effect::LoadRepo { cwd },
            Effect::LoadConfig
        ]
    );
}

#[test]
fn repo_loaded_puts_default_last_and_loads_stats_for_each_workspace() {
    let mut state = AppState::new();
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((
            repo(),
            vec![entry("default"), entry("alpha"), entry("beta")],
        ))),
    );
    assert_eq!(state.repo, Load::Ready(repo()));
    let names: Vec<&str> = state
        .workspaces
        .iter()
        .map(|entry| entry.workspace.name.as_str())
        .collect();
    assert_eq!(names, vec!["alpha", "beta", "default"]);
    assert_eq!(
        effects,
        vec![
            Effect::LoadGuideRules { repo: repo() },
            Effect::LoadStats {
                repo: repo(),
                workspace: ws("alpha", "alpha-head"),
                request: 1,
            },
            Effect::LoadStats {
                repo: repo(),
                workspace: ws("beta", "beta-head"),
                request: 2,
            },
            Effect::LoadStats {
                repo: repo(),
                workspace: ws("default", "default-head"),
                request: 3,
            },
            Effect::LoadParents {
                path: repo().root,
                repo: repo(),
                request: 1,
            },
        ]
    );
    for entry in &state.workspaces {
        assert_eq!(entry.stats, Load::Idle);
    }
}

#[test]
fn repo_loaded_error_sets_failed_repo_and_notice() {
    let mut state = AppState::new();
    let effects = update(&mut state, Msg::RepoLoaded(Err("boom".to_string())));
    assert_eq!(state.repo, Load::Failed("boom".to_string()));
    assert_eq!(
        state.notice,
        Some(Notice {
            text: "No se pudo abrir el repositorio".to_string(),
            error: true,
        })
    );
    assert!(effects.is_empty());
}

#[test]
fn stats_loaded_updates_only_the_named_workspace_counts_and_snapshot_head() {
    let mut state = state_with_workspaces(&["a", "b"]);
    let diff = diff_of(&["a.rs", "b.rs"], "snapshot-head");
    let effects = update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: 1,
            result: Ok(diff.clone()),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(state.workspaces[0].stats, Load::Ready(DiffStats::of(&diff)));
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("snapshot-head")
    );
    assert_eq!(state.workspaces[1].stats, Load::Idle);

    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "b".to_string(),
            request: 2,
            result: Err("nope".to_string()),
        },
    );
    assert_eq!(state.workspaces[1].stats, Load::Failed("nope".to_string()));

    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "missing".to_string(),
            request: 99,
            result: Ok(diff.clone()),
        },
    );
    assert_eq!(state.workspaces[0].stats, Load::Ready(DiffStats::of(&diff)));
    assert_eq!(state.workspaces[1].stats, Load::Failed("nope".to_string()));
}

#[test]
fn settings_loaded_replaces_settings_and_rebuilds_rows() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["src/a.rs"], "a-head"));
    assert!(matches!(
        open(&state).rows.rows.get(2),
        Some(Row::Line { .. })
    ));

    let settings = Settings {
        theme: ThemeChoice::Dark,
        layout: DiffLayout::Split,
        projects: vec![repo()],
        ..Settings::default()
    };
    let effects = update(&mut state, Msg::SettingsLoaded(Ok(settings.clone())));
    assert!(effects.is_empty());
    assert_eq!(state.settings_load, Load::Ready(()));
    assert_eq!(state.settings, settings);
    assert!(matches!(
        open(&state).rows.rows.get(2),
        Some(Row::SplitLine { .. })
    ));
}

#[test]
fn go_home_changes_route_and_keeps_open_workspace() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    let before = open(&state).clone();

    let effects = update(&mut state, Msg::GoHome);
    assert!(effects.is_empty());
    assert_eq!(state.route, Route::Home);
    assert_eq!(state.open.as_ref(), Some(&before));
}

#[test]
fn open_workspace_unknown_changes_nothing() {
    let mut state = state_with_workspaces(&["a"]);
    let effects = update(&mut state, Msg::OpenWorkspace("missing".to_string()));
    assert!(effects.is_empty());
    assert_eq!(state.route, Route::Home);
    assert!(state.open.is_none());

    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    let before = open(&state).clone();
    let effects = update(&mut state, Msg::OpenWorkspace("missing".to_string()));
    assert!(effects.is_empty());
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".to_string(),
            tab: Tab::Code,
        }
    );
    assert_eq!(state.open.as_ref(), Some(&before));
}

#[test]
fn open_workspace_creates_loading_state_and_requests_refresh() {
    let mut state = state_with_workspaces(&["a"]);
    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".to_string(),
            tab: Tab::Code,
        }
    );
    let workspace = open(&state);
    assert_eq!(workspace.name, "a");
    assert_eq!(workspace.request, 1);
    assert_eq!(state.next_request, 1);
    assert_eq!(workspace.diff, Load::Loading);
    assert!(workspace.rows.rows.is_empty());
    assert!(workspace.rows.file_starts.is_empty());
    assert!(workspace.tree.is_empty());
    assert!(workspace.filter.is_empty());
    assert!(workspace.collapsed.is_empty());
    assert!(workspace.collapsed_dirs.is_empty());
    assert!(workspace.selected.is_empty());
    assert_eq!(workspace.select_anchor, None);
    assert_eq!(workspace.scroll_to, None);
    assert_eq!(
        effects.first(),
        Some(&Effect::LoadDiff {
            request: 1,
            repo: repo(),
            workspace: ws("a", "a-head"),
            snapshot: Snapshot::Refresh,
        })
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::LoadDiff { .. }, Effect::Feedback(
            reviu_core::app::state::feedback::FeedbackEffect::Candidates { workspace_path, .. }
        )] if workspace_path == Path::new("/repo/a")
    ));
}

#[test]
fn reopening_workspace_restores_view_and_requests_background_refresh() {
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let first_request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request: first_request,
            result: Ok(diff_of(&["a.rs"], "a-head")),
        },
    );
    state.open.as_mut().expect("open").filter = "keep".to_string();
    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    update(&mut state, Msg::SetTab(Tab::Guide));
    update(&mut state, Msg::GoHome);
    assert_eq!(open(&state).scroll_to, None);
    let before = open(&state).clone();

    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".to_string(),
            tab: Tab::Code,
        }
    );
    let workspace = open(&state);
    assert_eq!(workspace.request, before.request + 1);
    assert_eq!(state.next_request, workspace.request);
    assert!(Arc::ptr_eq(
        workspace.diff.ready().expect("ready diff"),
        before.diff.ready().expect("ready diff")
    ));
    assert_eq!(workspace.filter, before.filter);
    assert_eq!(workspace.selected, before.selected);
    assert_eq!(workspace.select_anchor, before.select_anchor);
    assert_eq!(workspace.collapsed, before.collapsed);
    assert_eq!(workspace.scroll_to, None);
    assert_eq!(
        effects,
        vec![Effect::LoadDiff {
            request: workspace.request,
            repo: repo(),
            workspace: ws("a", "a-head"),
            snapshot: Snapshot::Refresh,
        }]
    );

    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let stale_request = open(&state).request;
    update(&mut state, Msg::GoHome);
    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert_eq!(open(&state).request, stale_request + 1);
    assert!(open(&state).diff.is_loading());
    assert_eq!(effects.len(), 1);
    update(
        &mut state,
        Msg::DiffLoaded {
            request: stale_request,
            result: Ok(diff_of(&["stale.rs"], "stale-head")),
        },
    );
    assert!(open(&state).diff.is_loading());
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("a-head")
    );
}

#[test]
fn opening_another_workspace_replaces_open() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    state.open.as_mut().expect("open").filter = "a".to_string();
    let old_request = open(&state).request;

    let effects = update(&mut state, Msg::OpenWorkspace("b".to_string()));
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "b".to_string(),
            tab: Tab::Code,
        }
    );
    let workspace = open(&state);
    assert_eq!(workspace.name, "b");
    assert_eq!(workspace.request, old_request + 1);
    assert_eq!(workspace.diff, Load::Loading);
    assert!(workspace.rows.rows.is_empty());
    assert!(workspace.tree.is_empty());
    assert!(workspace.filter.is_empty());
    assert_eq!(
        effects.first(),
        Some(&Effect::LoadDiff {
            request: old_request + 1,
            repo: repo(),
            workspace: ws("b", "b-head"),
            snapshot: Snapshot::Refresh,
        })
    );
}

#[test]
fn reload_at_home_returns_load_repo_for_repo_root() {
    let mut state = state_with_workspaces(&["a"]);
    let effects = update(&mut state, Msg::Reload);
    assert_eq!(
        effects,
        vec![Effect::LoadRepo {
            cwd: PathBuf::from("/repo"),
        }]
    );
    assert_eq!(state.repo, Load::Ready(repo()));
}

#[test]
fn reload_in_workspace_keeps_view_state_and_old_rows() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["src/a.rs", "src/b.rs"], "a-head"),
    );
    update(&mut state, Msg::SetFilter("a".to_string()));
    update(&mut state, Msg::ToggleCollapsed(0));
    update(&mut state, Msg::ToggleDir(RepoPath::new("src".to_string())));
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    let before = open(&state).clone();

    let effects = update(&mut state, Msg::Reload);
    let workspace = open(&state);
    assert_eq!(workspace.request, before.request + 1);
    assert_eq!(state.next_request, workspace.request);
    assert!(Arc::ptr_eq(
        workspace.diff.ready().expect("ready diff"),
        before.diff.ready().expect("ready diff")
    ));
    assert!(Arc::ptr_eq(&workspace.rows, &before.rows));
    assert_eq!(workspace.filter, before.filter);
    assert_eq!(workspace.collapsed, before.collapsed);
    assert_eq!(workspace.collapsed_dirs, before.collapsed_dirs);
    assert_eq!(workspace.selected, before.selected);
    assert_eq!(workspace.select_anchor, before.select_anchor);
    assert_eq!(
        effects,
        vec![Effect::LoadDiff {
            request: workspace.request,
            repo: repo(),
            workspace: ws("a", "a-head"),
            snapshot: Snapshot::Refresh,
        }]
    );
}

#[test]
fn reload_in_workspace_without_diff_sets_loading() {
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let first_request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request: first_request,
            result: Err("boom".to_string()),
        },
    );
    assert_eq!(open(&state).diff, Load::Failed("boom".to_string()));

    let effects = update(&mut state, Msg::Reload);
    let workspace = open(&state);
    assert_eq!(workspace.request, first_request + 1);
    assert_eq!(workspace.diff, Load::Loading);
    assert_eq!(
        effects,
        vec![Effect::LoadDiff {
            request: workspace.request,
            repo: repo(),
            workspace: ws("a", "a-head"),
            snapshot: Snapshot::Refresh,
        }]
    );
}

#[test]
fn diff_loaded_is_ignored_without_open_workspace_or_with_stale_request() {
    let mut state = AppState::new();
    let effects = update(
        &mut state,
        Msg::DiffLoaded {
            request: 1,
            result: Ok(diff_of(&["a.rs"], "head")),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(state.repo, Load::Idle);
    assert!(state.open.is_none());

    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let stale = open(&state).request + 10;
    update(
        &mut state,
        Msg::DiffLoaded {
            request: stale,
            result: Ok(diff_of(&["a.rs"], "new-head")),
        },
    );
    assert_eq!(open(&state).diff, Load::Loading);
    assert!(open(&state).rows.rows.is_empty());
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("a-head")
    );
    assert!(state.notice.is_none());

    update(
        &mut state,
        Msg::DiffLoaded {
            request: stale,
            result: Err("stale".to_string()),
        },
    );
    assert_eq!(open(&state).diff, Load::Loading);
    assert!(state.notice.is_none());
}

#[test]
fn partial_rows_are_navigable_but_never_authorize_review_or_survive_a_failed_read() {
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::OpenWorkspace("a".into()));
    let request = open(&state).request;
    let mut review = WorkspaceReview::default();
    review.mark_seen(&diff_of(&["one.rs"], "working").files[0]);
    review.drafts.push(Comment {
        id: "saved".into(),
        target: Target::File(RepoPath::new("one.rs")),
        body: "pending".into(),
        reply_to: None,
        made_at: CommitId::new("working"),
    });
    state.workspaces[0].review = review.clone();
    let preview = |request| Msg::DiffPreview {
        request,
        diff: diff_of(&["one.rs", "two.rs"], "working"),
    };
    update(&mut state, preview(request + 1));
    assert!(open(&state).rows.rows.is_empty());
    update(&mut state, preview(request));
    assert!(open(&state).diff.is_loading());
    update(&mut state, Msg::NextFile { from_row: 0 });
    let second = open(&state).rows.row_of_file(1).expect("second file");
    assert_eq!(open(&state).scroll_to.expect("jump").row, second);
    assert!(update(&mut state, Msg::ToggleSeen(0)).is_empty());
    assert!(update(&mut state, Msg::ToggleDisplayedReview).is_empty());
    use reviu_core::app::view;
    assert!(
        view::tree(&state)
            .iter()
            .all(|row| !row.seen && row.drafts == 0)
    );
    assert!(matches!(
        view::row_view(&state, 0),
        Some(view::RowView::FileHeader { seen: false, .. })
    ));
    assert!(view::drafts(&state).is_empty());
    assert!(!view::review_preview(&state).editable);
    assert!(
        update(
            &mut state,
            Msg::DeleteDraft {
                workspace: "a".into(),
                id: "saved".into()
            }
        )
        .is_empty()
    );
    assert_eq!(state.workspaces[0].review, review);
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("a-head")
    );

    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Err("failed".into()),
        },
    );
    assert!(matches!(open(&state).diff, Load::Failed(_)));
    assert!(open(&state).tree.is_empty());
    assert!(open(&state).rows.rows.is_empty());
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(open(&state).displayed_diff().is_none());
}

#[test]
fn the_complete_diff_folds_seen_files_unless_the_reader_already_chose() {
    let mut state = state_with_workspaces(&["a"]);
    let diff = diff_of(&["default.rs", "opened.rs", "closed.rs"], "working");
    state.workspaces[0].review.mark_seen(&diff.files[0]);
    state.workspaces[0].review.mark_seen(&diff.files[1]);
    update(&mut state, Msg::OpenWorkspace("a".into()));
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffPreview {
            request,
            diff: diff.clone(),
        },
    );
    assert!(open(&state).collapsed.is_empty());
    update(&mut state, Msg::ToggleCollapsed(1));
    update(&mut state, Msg::ToggleCollapsed(1));
    update(&mut state, Msg::ToggleCollapsed(2));
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
    assert_eq!(
        open(&state).collapsed,
        BTreeSet::from([RepoPath::new("default.rs"), RepoPath::new("closed.rs")])
    );
}

#[test]
fn diff_loaded_ready_updates_head_stats_collapsed_rows_tree_and_selection() {
    let diff = diff_of(&["src/a.rs", "src/b.rs"], "new-head");
    let mut review = WorkspaceReview::default();
    review.mark_seen(&diff.files[0]);
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("a", "old-head"),
        review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Failed("old".to_string()),
    }]);
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    {
        let workspace = state.open.as_mut().expect("open");
        workspace.filter = "src".to_string();
        workspace.selected = BTreeSet::from([0, 9]);
        workspace.select_anchor = Some(1);
    }
    let request = open(&state).request;

    let effects = update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff.clone()),
        },
    );
    assert!(effects.iter().any(
        |effect| matches!(effect, Effect::LoadStack { workspace, request: id, .. } if *id == request && workspace.name == "a")
    ));
    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("new-head"));
    assert_eq!(entry.stats, Load::Ready(DiffStats::of(&diff)));

    let workspace = open(&state);
    assert_eq!(workspace.diff, Load::Ready(Arc::new(diff.clone())));
    assert_eq!(
        workspace.collapsed,
        BTreeSet::from([RepoPath::new("src/a.rs".to_string())])
    );
    assert_eq!(
        *workspace.rows,
        DiffRows::build(&diff, state.settings.layout, &workspace.collapsed)
    );
    assert_eq!(
        *workspace.tree,
        file_tree(
            &diff,
            &entry.review,
            &workspace.filter,
            &workspace.collapsed_dirs
        )
    );
    assert_eq!(workspace.selected, BTreeSet::from([0]));
    assert_eq!(workspace.select_anchor, Some(1));
}

#[test]
fn diff_loaded_after_reload_does_not_reset_collapsed_and_filters_stale_selection() {
    let diff = diff_of(&["src/a.rs", "src/b.rs"], "a-head");
    let mut review = WorkspaceReview::default();
    review.mark_seen(&diff.files[0]);
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("a", "a-head"),
        review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }]);
    open_diff(&mut state, "a", diff);
    update(&mut state, Msg::ToggleCollapsed(0));
    assert!(open(&state).collapsed.is_empty());
    {
        let workspace = state.open.as_mut().expect("open");
        workspace.selected = BTreeSet::from([1]);
        workspace.select_anchor = Some(1);
    }

    update(&mut state, Msg::Reload);
    let request = open(&state).request;
    let shorter = diff_of(&["src/a.rs"], "a-head");
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(shorter),
        },
    );
    let workspace = open(&state);
    assert!(workspace.collapsed.is_empty());
    assert!(workspace.selected.is_empty());
    assert_eq!(workspace.select_anchor, None);
}

#[test]
fn diff_loaded_error_fails_only_when_nothing_was_shown() {
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Err("boom".to_string()),
        },
    );
    assert_eq!(open(&state).diff, Load::Failed("boom".to_string()));
    assert!(open(&state).rows.rows.is_empty());
    assert_eq!(
        state.notice,
        Some(Notice {
            text: "No se pudo cargar el diff".to_string(),
            error: true,
        })
    );

    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    let old_diff = open(&state).diff.clone();
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Err("boom".to_string()),
        },
    );
    assert_eq!(open(&state).diff, old_diff);
    assert_eq!(
        state.notice,
        Some(Notice {
            text: "No se pudo cargar el diff".to_string(),
            error: true,
        })
    );
}

#[test]
fn diff_arrival_moves_head_so_status_is_computed_against_on_screen_commit() {
    let mut review = WorkspaceReview::default();
    review.mark_reviewed(&CommitId::new("old-head"));
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("a", "old-head"),
        review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }]);
    assert_eq!(
        state.workspaces[0]
            .review
            .status(&state.workspaces[0].workspace.head.commit),
        ReviewStatus::Reviewed
    );
    open_diff(&mut state, "a", diff_of(&["a.rs"], "new-head"));
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("new-head")
    );
    assert_eq!(
        state.workspaces[0]
            .review
            .status(&state.workspaces[0].workspace.head.commit),
        ReviewStatus::NewChanges
    );
}

#[test]
fn set_tab_changes_tab_only_in_a_workspace() {
    let mut state = state_with_workspaces(&["a"]);
    assert!(update(&mut state, Msg::SetTab(Tab::Guide)).is_empty());
    assert_eq!(state.route, Route::Home);

    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let effects = update(&mut state, Msg::SetTab(Tab::Guide));
    assert!(matches!(effects.as_slice(), [Effect::LoadGuide { .. }]));
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".to_string(),
            tab: Tab::Guide,
        }
    );
}

#[test]
fn settings_defaults_and_file_rule_setters_save_only_once_loaded() {
    let mut idle = AppState::new();
    assert!(!idle.settings.compact_headers);
    assert!(!idle.settings.hide_empty);
    assert!(idle.settings.files.generated);
    assert!(idle.settings.files.lockfiles);
    assert!(!idle.settings.files.tests);
    assert!(update(&mut idle, Msg::SetCompactHeaders(true)).is_empty());
    assert!(
        update(
            &mut idle,
            Msg::SetFileHidden {
                kind: FileKind::Generated,
                hidden: false
            }
        )
        .is_empty()
    );
    assert!(
        update(
            &mut idle,
            Msg::SetFileHidden {
                kind: FileKind::Test,
                hidden: true
            }
        )
        .is_empty()
    );
    assert!(update(&mut idle, Msg::SetHideEmpty(true)).is_empty());
    assert_eq!(
        idle.settings,
        Settings {
            compact_headers: true,
            hide_empty: true,
            files: FileRules {
                generated: false,
                tests: true,
                ..FileRules::default()
            },
            ..Settings::default()
        }
    );

    let mut ready = AppState::new();
    update(&mut ready, Msg::SettingsLoaded(Ok(Settings::default())));
    assert_eq!(
        update(&mut ready, Msg::SetGuideRailOpen(true)),
        vec![Effect::SaveSettings(Settings {
            guide_rail_open: true,
            ..Settings::default()
        })]
    );
    update(&mut ready, Msg::SetGuideRailOpen(false));
    assert_eq!(
        update(&mut ready, Msg::SetWrapCode(false)),
        vec![Effect::SaveSettings(Settings {
            wrap_code: false,
            ..Settings::default()
        })]
    );
    update(&mut ready, Msg::SetWrapCode(true));
    assert_eq!(
        update(&mut ready, Msg::SetCompactHeaders(true)),
        vec![Effect::SaveSettings(Settings {
            compact_headers: true,
            ..Settings::default()
        })]
    );
    assert_eq!(
        update(
            &mut ready,
            Msg::SetFileHidden {
                kind: FileKind::Generated,
                hidden: false
            }
        ),
        vec![Effect::SaveSettings(Settings {
            compact_headers: true,
            files: FileRules {
                generated: false,
                ..FileRules::default()
            },
            ..Settings::default()
        })]
    );
    assert_eq!(
        update(&mut ready, Msg::SetApart(false)),
        vec![Effect::SaveSettings(Settings {
            compact_headers: true,
            files: FileRules {
                generated: false,
                ..FileRules::default()
            },
            set_apart: false,
            ..Settings::default()
        })]
    );
    assert_eq!(
        update(&mut ready, Msg::SetHideEmpty(true)),
        vec![Effect::SaveSettings(Settings {
            compact_headers: true,
            hide_empty: true,
            files: FileRules {
                generated: false,
                ..FileRules::default()
            },
            set_apart: false,
            ..Settings::default()
        })]
    );
}

#[test]
fn hiding_files_filters_diff_tree_palette_jumps_selection_and_review_but_keeps_raw_diff() {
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
    let diff = diff_of(
        &["src/main.rs", "Cargo.lock", "dist/app.js", "src/lib.rs"],
        "a-head",
    );
    open_diff(&mut state, "a", diff.clone());
    let stats = state.workspaces[0].stats.clone();
    assert_eq!(stats, Load::Ready(DiffStats::of(&diff)));

    update(&mut state, Msg::ToggleSeen(1));
    let seen_review = state.workspaces[0].review.clone();
    assert!(seen_review.is_seen(&diff.files[1]));
    assert!(
        open(&state)
            .collapsed
            .contains(&RepoPath::new("Cargo.lock"))
    );

    let effects = update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Generated,
            hidden: true,
        },
    );
    assert_eq!(
        effects,
        vec![Effect::SaveSettings(Settings {
            files: FileRules {
                generated: true,
                lockfiles: false,
                ..FileRules::default()
            },
            ..Settings::default()
        })]
    );
    assert_eq!(hidden_files(&state), 1);
    let effects = update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: true,
        },
    );
    assert_eq!(
        effects,
        vec![Effect::SaveSettings(Settings {
            files: FileRules {
                generated: true,
                lockfiles: true,
                ..FileRules::default()
            },
            ..Settings::default()
        })]
    );
    assert_eq!(hidden_files(&state), 2);
    assert_eq!(state.workspaces[0].stats, stats);
    assert_eq!(state.workspaces[0].review, seen_review);
    assert_eq!(open(&state).diff, Load::Ready(Arc::new(diff.clone())));
    assert!(
        open(&state)
            .collapsed
            .contains(&RepoPath::new("Cargo.lock"))
    );

    let header_files: Vec<usize> = open(&state)
        .rows
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::FileHeader { file } => Some(file),
            _ => None,
        })
        .collect();
    assert_eq!(header_files, vec![3, 0]);
    assert_eq!(open(&state).rows.file_starts, vec![0, 3]);
    assert_eq!(open(&state).rows.row_of_file(1), None);
    assert_eq!(open(&state).rows.row_of_file(2), None);

    let tree_files: Vec<usize> = open(&state)
        .tree
        .iter()
        .filter_map(|row| match &row.kind {
            TreeKind::File { file, .. } => Some(*file),
            _ => None,
        })
        .collect();
    assert_eq!(tree_files, vec![3, 0]);
    assert!(!open(&state).tree.iter().any(|row| {
        row.path == RepoPath::new("Cargo.lock")
            || row.path == RepoPath::new("dist/app.js")
            || row.path == RepoPath::new("dist")
    }));

    let files = palette_items(&state, "@");
    assert_eq!(
        files
            .iter()
            .map(|item| item.command.clone())
            .collect::<Vec<_>>(),
        vec![PaletteCommand::JumpToFile(0), PaletteCommand::JumpToFile(3)]
    );

    let first = open(&state).rows.row_of_file(3).expect("file 3 row");
    let last = open(&state).rows.row_of_file(0).expect("file 0 row");
    update(&mut state, Msg::NextFile { from_row: first });
    assert_eq!(
        open(&state).scroll_to,
        Some(ScrollRequest {
            id: 1,
            row: last,
            align: ScrollAlign::Start,
            delta: None
        })
    );
    update(&mut state, Msg::ScrollApplied(1));
    update(&mut state, Msg::PrevFile { from_row: last });
    assert_eq!(
        open(&state).scroll_to,
        Some(ScrollRequest {
            id: 2,
            row: first,
            align: ScrollAlign::Start,
            delta: None
        })
    );
    update(&mut state, Msg::ScrollApplied(2));
    update(
        &mut state,
        Msg::NextChange {
            from_row: first + 2,
        },
    );
    assert_eq!(
        open(&state).scroll_to,
        Some(ScrollRequest {
            id: 3,
            row: last + 2,
            align: ScrollAlign::Start,
            delta: None
        })
    );
    update(&mut state, Msg::ScrollApplied(3));

    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    let scroll_id = open(&state).scroll_to.expect("plain click scroll").id;
    update(&mut state, Msg::ScrollApplied(scroll_id));
    update(
        &mut state,
        Msg::ClickFile {
            file: 3,
            shift: true,
            toggle: false,
        },
    );
    assert_eq!(open(&state).selected, BTreeSet::from([0, 3]));
    assert_eq!(open(&state).select_anchor, Some(0));
    assert_eq!(open(&state).scroll_to, None);

    let before_hidden_actions = open(&state).clone();
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    update(&mut state, Msg::ToggleCollapsed(1));
    assert!(update(&mut state, Msg::ToggleSeen(2)).is_empty());
    assert_eq!(open(&state), &before_hidden_actions);

    let effects = update(&mut state, Msg::MarkSelectedSeen);
    let review = state.workspaces[0].review.clone();
    assert!(review.is_seen(&diff.files[0]));
    assert!(review.is_seen(&diff.files[1]));
    assert!(!review.is_seen(&diff.files[2]));
    assert!(review.is_seen(&diff.files[3]));
    assert_eq!(
        effects,
        vec![Effect::SaveReview {
            repo: repo(),
            workspace: "a".to_string(),
            review: review.clone(),
        }]
    );

    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Generated,
            hidden: false,
        },
    );
    assert_eq!(hidden_files(&state), 1);
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: false,
        },
    );
    assert_eq!(hidden_files(&state), 0);
    assert_eq!(open(&state).selected, BTreeSet::from([0, 3]));
    assert_eq!(state.workspaces[0].review, review);
    let all_headers: Vec<usize> = open(&state)
        .rows
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::FileHeader { file } => Some(file),
            _ => None,
        })
        .collect();
    assert_eq!(all_headers, vec![2, 3, 0, 1]);
}

#[test]
fn hidden_files_keep_visible_selection_by_path_across_cache_and_diff_updates() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(
        &mut state,
        "a",
        diff_of(
            &["Cargo.lock", "src/a.rs", "dist/app.js", "src/b.rs"],
            "a-head",
        ),
    );
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Generated,
            hidden: true,
        },
    );
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: true,
        },
    );
    update(
        &mut state,
        Msg::ClickFile {
            file: 3,
            shift: false,
            toggle: false,
        },
    );
    assert_eq!(open(&state).selected, BTreeSet::from([3]));
    assert_eq!(open(&state).select_anchor, Some(3));

    update(&mut state, Msg::OpenWorkspace("b".to_string()));
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let workspace = open(&state);
    assert_eq!(workspace.name, "a");
    assert_eq!(workspace.selected, BTreeSet::from([3]));
    assert_eq!(workspace.select_anchor, Some(3));
    let headers: Vec<usize> = workspace
        .rows
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::FileHeader { file } => Some(file),
            _ => None,
        })
        .collect();
    assert_eq!(headers, vec![1, 3]);

    let request = workspace.request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff_of(
                &["src/b.rs", "Cargo.lock", "src/a.rs", "dist/app.js"],
                "a-head",
            )),
        },
    );
    let workspace = open(&state);
    assert_eq!(workspace.selected, BTreeSet::from([0]));
    assert_eq!(workspace.select_anchor, Some(0));
    let headers: Vec<usize> = workspace
        .rows
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::FileHeader { file } => Some(file),
            _ => None,
        })
        .collect();
    assert_eq!(headers, vec![2, 0]);
    let tree_files: Vec<(String, usize)> = workspace
        .tree
        .iter()
        .filter_map(|row| match &row.kind {
            TreeKind::File { file, .. } => Some((row.path.as_str().to_string(), *file)),
            _ => None,
        })
        .collect();
    assert_eq!(
        tree_files,
        vec![("src/a.rs".to_string(), 2), ("src/b.rs".to_string(), 0)]
    );
    assert_eq!(hidden_files(&state), 2);
}

#[test]
fn set_layout_updates_settings_rebuilds_rows_and_saves() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    let effects = update(&mut state, Msg::SetLayout(DiffLayout::Split));
    let expected = Settings {
        layout: DiffLayout::Split,
        ..Settings::default()
    };
    assert_eq!(state.settings, expected);
    assert!(matches!(
        open(&state).rows.rows.get(2),
        Some(Row::SplitLine { .. })
    ));
    assert_eq!(effects, vec![Effect::SaveSettings(expected)]);

    let mut home = AppState::new();
    update(&mut home, Msg::SettingsLoaded(Ok(Settings::default())));
    let effects = update(&mut home, Msg::SetLayout(DiffLayout::Split));
    assert_eq!(
        effects,
        vec![Effect::SaveSettings(Settings {
            layout: DiffLayout::Split,
            ..Settings::default()
        })]
    );
}

#[test]
fn settings_changes_are_session_only_until_settings_are_loaded() {
    let mut idle = AppState::new();
    assert_eq!(idle.settings_load, Load::Idle);
    assert!(update(&mut idle, Msg::SetTheme(ThemeChoice::Dark)).is_empty());
    assert!(update(&mut idle, Msg::SetLayout(DiffLayout::Split)).is_empty());
    assert_eq!(
        idle.settings,
        Settings {
            theme: ThemeChoice::Dark,
            layout: DiffLayout::Split,
            ..Settings::default()
        }
    );

    let mut loading = AppState::new();
    update(
        &mut loading,
        Msg::Started {
            cwd: PathBuf::from("/work"),
        },
    );
    assert_eq!(loading.settings_load, Load::Loading);
    assert!(update(&mut loading, Msg::SetTheme(ThemeChoice::Light)).is_empty());
    assert_eq!(loading.settings.theme, ThemeChoice::Light);

    let mut failed = AppState::new();
    update(&mut failed, Msg::SettingsLoaded(Err("broken".to_string())));
    assert_eq!(failed.settings_load, Load::Failed("broken".to_string()));
    assert_eq!(
        failed.notice,
        Some(Notice {
            text: "No se pudo cargar la configuración".to_string(),
            error: true,
        })
    );
    assert!(update(&mut failed, Msg::SetTheme(ThemeChoice::Dark)).is_empty());
    assert!(update(&mut failed, Msg::SetLayout(DiffLayout::Split)).is_empty());
    assert_eq!(
        failed.settings,
        Settings {
            theme: ThemeChoice::Dark,
            layout: DiffLayout::Split,
            ..Settings::default()
        }
    );

    let mut ready = AppState::new();
    update(&mut ready, Msg::SettingsLoaded(Ok(Settings::default())));
    let expected = Settings {
        theme: ThemeChoice::Dark,
        ..Settings::default()
    };
    assert_eq!(
        update(&mut ready, Msg::SetTheme(ThemeChoice::Dark)),
        vec![Effect::SaveSettings(expected)]
    );
}

#[test]
fn review_load_failure_notifies_keeps_workspace_readable_and_blocks_its_writes() {
    let entries = vec![
        WorkspaceEntry {
            review_error: Some("review broken".to_string()),
            ..entry("a")
        },
        entry("b"),
    ];
    let mut state = state_with_entries(entries);
    assert_eq!(
        state.notice,
        Some(Notice {
            text: "No se pudo cargar la revisión".to_string(),
            error: true,
        })
    );

    let diff = diff_of(&["a.rs"], "a-head");
    open_diff(&mut state, "a", diff.clone());
    assert_eq!(open(&state).diff, Load::Ready(Arc::new(diff.clone())));

    let effects = update(&mut state, Msg::ToggleSeen(0));
    assert!(effects.is_empty());
    assert!(!state.workspaces[0].review.is_seen(&diff.files[0]));
    assert!(open(&state).collapsed.is_empty());

    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    let effects = update(&mut state, Msg::MarkSelectedSeen);
    assert!(effects.is_empty());
    assert!(!state.workspaces[0].review.is_seen(&diff.files[0]));
    assert!(open(&state).collapsed.is_empty());

    let effects = update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );
    assert!(effects.is_empty());
    assert_eq!(state.workspaces[0].review.reviewed_at, None);

    let effects = update(
        &mut state,
        Msg::SetHidden {
            workspace: "a".to_string(),
            hidden: true,
        },
    );
    assert!(effects.is_empty());
    assert!(!state.workspaces[0].review.hidden);
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".to_string(),
            tab: Tab::Code,
        }
    );

    let effects = update(
        &mut state,
        Msg::SetReviewed {
            workspace: "b".to_string(),
            reviewed: true,
        },
    );
    assert_eq!(
        state.workspaces[1].review.reviewed_at,
        Some(CommitId::new("b-head"))
    );
    assert_eq!(
        effects,
        vec![
            Effect::SaveReview {
                repo: repo(),
                workspace: "b".to_string(),
                review: state.workspaces[1].review.clone(),
            },
            Effect::SettleGuide {
                repo: repo(),
                workspace: state.workspaces[1].workspace.clone(),
                reviewed_head: Some(CommitId::new("b-head")),
                days: 14,
            },
        ]
    );
}

#[test]
fn successful_review_reload_clears_error_and_restores_writes() {
    let mut state = state_with_entries(vec![WorkspaceEntry {
        review_error: Some("review broken".to_string()),
        ..entry("a")
    }]);
    let diff = diff_of(&["a.rs"], "a-head");
    open_diff(&mut state, "a", diff.clone());
    assert!(
        update(
            &mut state,
            Msg::SetReviewed {
                workspace: "a".to_string(),
                reviewed: true,
            },
        )
        .is_empty()
    );

    update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry("a")]))));
    assert_eq!(state.workspaces[0].review_error, None);

    let effects = update(&mut state, Msg::ToggleSeen(0));
    assert!(state.workspaces[0].review.is_seen(&diff.files[0]));
    assert_eq!(
        effects,
        vec![Effect::SaveReview {
            repo: repo(),
            workspace: "a".to_string(),
            review: state.workspaces[0].review.clone(),
        }]
    );
}

#[test]
fn set_theme_updates_settings_and_saves_without_rebuilding_rows() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    let rows = open(&state).rows.clone();
    let effects = update(&mut state, Msg::SetTheme(ThemeChoice::Dark));
    let expected = Settings {
        theme: ThemeChoice::Dark,
        ..Settings::default()
    };
    assert_eq!(state.settings, expected);
    assert!(Arc::ptr_eq(&open(&state).rows, &rows));
    assert_eq!(effects, vec![Effect::SaveSettings(expected)]);
}

#[test]
fn set_filter_and_toggle_dir_rebuild_the_tree() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["src/a.rs", "lib/b.rs"], "a-head"),
    );

    let effects = update(&mut state, Msg::SetFilter("src/a".to_string()));
    assert!(effects.is_empty());
    let workspace = open(&state);
    assert_eq!(workspace.filter, "src/a");
    assert_eq!(
        *workspace.tree,
        file_tree(
            workspace.diff.ready().expect("diff"),
            &state.workspaces[0].review,
            "src/a",
            &workspace.collapsed_dirs
        )
    );
    assert!(!workspace.tree.iter().any(|row| row.name == "b.rs"));

    update(&mut state, Msg::SetFilter(String::new()));
    update(&mut state, Msg::ToggleDir(RepoPath::new("src".to_string())));
    let workspace = open(&state);
    assert!(
        workspace
            .collapsed_dirs
            .contains(&RepoPath::new("src".to_string()))
    );
    assert!(workspace.tree.iter().any(|row| {
        row.path == RepoPath::new("src".to_string())
            && matches!(row.kind, TreeKind::Dir { collapsed: true })
    }));
    assert!(!workspace.tree.iter().any(|row| row.name == "a.rs"));

    update(&mut state, Msg::ToggleDir(RepoPath::new("src".to_string())));
    let workspace = open(&state);
    assert!(workspace.collapsed_dirs.is_empty());
    assert!(workspace.tree.iter().any(|row| row.name == "a.rs"));
}

#[test]
fn a_large_file_waits_behind_a_note_until_shown_and_again_when_its_patch_changes() {
    fn patch(lines: usize) -> Diff {
        let added: String = (0..lines).map(|line| format!("+{line}\n")).collect();
        let big = format!(
            "diff --git a/big.pen b/big.pen\nnew file mode 100644\n--- /dev/null\n+++ b/big.pen\n@@ -0,0 +1,{lines} @@\n{added}"
        );
        Diff {
            range: DiffRange {
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
            },
            files: parse_git_patch(&format!("{}{big}", added_patch("a.rs")))
                .expect("fixture patch parses"),
        }
    }
    fn reload(state: &mut AppState, diff: Diff) {
        update(state, Msg::Reload);
        let request = open(state).request;
        update(
            state,
            Msg::DiffLoaded {
                request,
                result: Ok(diff),
            },
        );
    }
    fn big_rows(state: &AppState) -> Vec<Row> {
        open(state)
            .rows
            .rows
            .iter()
            .filter(|row| match row {
                Row::FileHeader { file }
                | Row::Note { file, .. }
                | Row::Line { file, .. }
                | Row::HunkHeader { file, .. } => *file == 1,
                _ => false,
            })
            .collect()
    }
    // The header offers the button only while its body is the held note.
    fn offers_show(state: &AppState) -> bool {
        use reviu_core::app::view::{RowView, row_view};
        let header = open(state)
            .rows
            .rows
            .iter()
            .position(|row| row == Row::FileHeader { file: 1 })
            .expect("header row");
        matches!(
            row_view(state, header),
            Some(RowView::FileHeader { held: true, .. })
        )
    }
    let held = vec![
        Row::FileHeader { file: 1 },
        Row::Note {
            file: 1,
            note: FileNote::Large { lines: 3 },
        },
    ];

    let mut state = state_with_workspaces(&["a", "b"]);
    assert_eq!(state.settings.large_diff_lines, 5_000);
    let effects = update(&mut state, Msg::SetLargeDiffLines(2));
    assert!(
        matches!(effects.as_slice(), [Effect::SaveSettings(saved)] if saved.large_diff_lines == 2)
    );
    open_diff(&mut state, "a", patch(3));
    assert_eq!(big_rows(&state), held);
    assert!(offers_show(&state));
    assert!(
        open(&state)
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, Row::Line { file: 0, .. })),
        "a small file shows as before"
    );

    assert!(update(&mut state, Msg::ShowLargeFile(1)).is_empty());
    assert!(!offers_show(&state));
    assert_eq!(
        big_rows(&state).len(),
        2 + 3,
        "header, hunk and three lines"
    );
    // The same patch again keeps it shown, as does another tab.
    reload(&mut state, patch(3));
    assert_eq!(big_rows(&state).len(), 5);
    update(&mut state, Msg::SetTab(Tab::Guide));
    update(&mut state, Msg::SetTab(Tab::Code));
    assert_eq!(big_rows(&state).len(), 5);
    // Collapsing still wins over a shown file.
    update(&mut state, Msg::ToggleCollapsed(1));
    assert_eq!(big_rows(&state), vec![Row::FileHeader { file: 1 }]);
    update(&mut state, Msg::ToggleCollapsed(1));

    // A changed patch is a new one: it waits again.
    reload(&mut state, patch(4));
    assert_eq!(
        big_rows(&state),
        vec![
            Row::FileHeader { file: 1 },
            Row::Note {
                file: 1,
                note: FileNote::Large { lines: 4 },
            },
        ]
    );
    // The old patch back is not the one asked for any more.
    reload(&mut state, patch(3));
    assert_eq!(big_rows(&state), held);
    // A folded file has no body to show.
    update(&mut state, Msg::ToggleCollapsed(1));
    assert!(!offers_show(&state));
    update(&mut state, Msg::ToggleCollapsed(1));
    assert!(offers_show(&state));
    // Next change stops at the note: the file's changes are behind it.
    let note_row = open(&state)
        .rows
        .rows
        .iter()
        .position(|row| matches!(row, Row::Note { file: 1, .. }))
        .expect("note row");
    let rows = open(&state).rows.clone();
    let diff = open(&state).diff.ready().expect("diff").clone();
    assert_eq!(rows.next_change(&diff, note_row - 1), Some(note_row));
    assert_eq!(rows.prev_change(&diff, note_row + 1), Some(note_row));
    reload(&mut state, patch(4));
    // At the limit a file shows; 0 holds back none.
    update(&mut state, Msg::SetLargeDiffLines(4));
    assert_eq!(big_rows(&state).len(), 2 + 4);
    update(&mut state, Msg::SetLargeDiffLines(3));
    assert_eq!(big_rows(&state).len(), 2);
    update(&mut state, Msg::SetLargeDiffLines(0));
    assert_eq!(big_rows(&state).len(), 2 + 4);
}

#[test]
fn leaving_a_workspace_ends_its_reveals() {
    let added: String = (0..3).map(|line| format!("+{line}\n")).collect();
    let big = parse_git_patch(&format!(
        "diff --git a/big.pen b/big.pen\nnew file mode 100644\n--- /dev/null\n+++ b/big.pen\n@@ -0,0 +1,3 @@\n{added}"
    ))
    .expect("fixture patch parses");
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
        },
        files: big,
    };
    let held = |state: &AppState| {
        open(state)
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, Row::Note { file: 0, .. }))
    };
    // Home keeps the workspace open behind it; another workspace caches it.
    for away in ["home", "b"] {
        let mut state = state_with_workspaces(&["a", "b"]);
        update(&mut state, Msg::SetLargeDiffLines(2));
        open_diff(&mut state, "a", diff.clone());
        update(&mut state, Msg::ShowLargeFile(0));
        assert!(!held(&state));
        if away == "home" {
            update(&mut state, Msg::GoHome);
            assert!(held(&state), "the rows Home keeps hold it back too");
        } else {
            open_diff(&mut state, "b", diff_of(&["b.rs"], "b-head"));
        }
        update(&mut state, Msg::OpenWorkspace("a".into()));
        assert!(held(&state), "{away}: the reveal outlived the visit");
    }
}

#[test]
fn another_comparison_of_the_same_workspace_keeps_an_unchanged_reveal() {
    use reviu_core::app::state::Comparison;
    let added: String = (0..3).map(|line| format!("+{line}\n")).collect();
    let big = |base: &str| {
        Diff {
        range: DiffRange {
            base: CommitId::new(base),
            head: CommitId::new("a-head"),
        },
        files: parse_git_patch(&format!(
            "diff --git a/big.pen b/big.pen\nnew file mode 100644\n--- /dev/null\n+++ b/big.pen\n@@ -0,0 +1,3 @@\n{added}"
        ))
        .expect("fixture patch parses"),
    }
    };
    let held = |state: &AppState| {
        open(state)
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, Row::Note { file: 0, .. }))
    };
    let deliver = |state: &mut AppState, diff: Diff| {
        let request = open(state).request;
        update(
            state,
            Msg::DiffLoaded {
                request,
                result: Ok(diff),
            },
        );
    };
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::SetLargeDiffLines(2));
    open_diff(&mut state, "a", big("base"));
    update(&mut state, Msg::ShowLargeFile(0));
    let reviewed = CommitId::new("b".repeat(40));
    state.workspaces[0].review.reviewed_at = Some(reviewed.clone());
    update(
        &mut state,
        Msg::SelectComparison(Comparison::SinceReview {
            base: reviewed.clone(),
            mark: ReviewMark::Reviewed,
        }),
    );
    deliver(&mut state, big(reviewed.as_str()));
    assert!(matches!(
        open(&state).comparison,
        Comparison::SinceReview { .. }
    ));
    assert!(!held(&state), "the same patch since the review");
    update(&mut state, Msg::SelectComparison(Comparison::Task));
    deliver(&mut state, big("base"));
    assert!(!held(&state), "the task picked again");
    update(
        &mut state,
        Msg::SelectComparison(Comparison::SinceReview {
            base: reviewed.clone(),
            mark: ReviewMark::Reviewed,
        }),
    );
    deliver(&mut state, big(reviewed.as_str()));
    // The sidebar row of the workspace on screen opens its task again.
    update(&mut state, Msg::OpenWorkspace("a".into()));
    deliver(&mut state, big("base"));
    assert_eq!(open(&state).comparison, Comparison::Task);
    assert!(!held(&state), "back on the task");
}

#[test]
fn a_cached_task_shown_while_it_reloads_keeps_a_reveal_the_fresh_task_matches() {
    use reviu_core::app::state::Comparison;
    let big = |base: &str, text: &str| {
        let added: String = (0..3).map(|line| format!("+{text}{line}\n")).collect();
        Diff {
            range: DiffRange {
                base: CommitId::new(base),
                head: CommitId::new("a-head"),
            },
            files: parse_git_patch(&format!(
                "diff --git a/big.pen b/big.pen\nnew file mode 100644\n--- /dev/null\n+++ b/big.pen\n@@ -0,0 +1,3 @@\n{added}"
            ))
            .expect("fixture patch parses"),
        }
    };
    let held = |state: &AppState| {
        open(state)
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, Row::Note { file: 0, .. }))
    };
    let deliver = |state: &mut AppState, diff: Diff| {
        let request = open(state).request;
        update(
            state,
            Msg::DiffLoaded {
                request,
                result: Ok(diff),
            },
        );
    };
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::SetLargeDiffLines(2));
    open_diff(&mut state, "a", big("base", "old"));
    let reviewed = CommitId::new("b".repeat(40));
    state.workspaces[0].review.reviewed_at = Some(reviewed.clone());
    update(
        &mut state,
        Msg::SelectComparison(Comparison::SinceReview {
            base: reviewed.clone(),
            mark: ReviewMark::Reviewed,
        }),
    );
    deliver(&mut state, big(reviewed.as_str(), "new"));
    assert!(matches!(
        open(&state).comparison,
        Comparison::SinceReview { .. }
    ));
    update(&mut state, Msg::ShowLargeFile(0));
    update(&mut state, Msg::SelectComparison(Comparison::Task));
    deliver(&mut state, big("base", "new"));
    assert_eq!(open(&state).comparison, Comparison::Task);
    assert!(!held(&state));
}

#[test]
fn toggle_collapsed_toggles_file_path_and_rebuilds_rows() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["a.rs", "b.rs"], "a-head"));

    let effects = update(&mut state, Msg::ToggleCollapsed(0));
    assert!(effects.is_empty());
    let workspace = open(&state);
    assert!(
        workspace
            .collapsed
            .contains(&RepoPath::new("a.rs".to_string()))
    );
    assert_eq!(
        *workspace.rows,
        DiffRows::build(
            workspace.diff.ready().expect("diff"),
            state.settings.layout,
            &workspace.collapsed
        )
    );
    assert!(
        !workspace
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, Row::Line { file: 0, .. }))
    );

    update(&mut state, Msg::ToggleCollapsed(0));
    let workspace = open(&state);
    assert!(workspace.collapsed.is_empty());
    assert!(
        workspace
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, Row::Line { file: 0, .. }))
    );
    let rows = workspace.rows.clone();
    update(&mut state, Msg::ToggleCollapsed(99));
    assert!(Arc::ptr_eq(&open(&state).rows, &rows));
}

#[test]
fn set_all_collapsed_covers_visible_files_and_keeps_the_read_file_in_view() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["a.rs", "Cargo.lock", "b.rs"], "a-head"),
    );
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: true,
        },
    );
    let b = open(&state).rows.row_of_file(2).expect("b.rs header");
    assert!(!all_collapsed(&state));

    update(
        &mut state,
        Msg::SetAllCollapsed {
            collapsed: true,
            from_row: Some(b + 1),
        },
    );
    let workspace = open(&state);
    assert_eq!(
        workspace.collapsed,
        BTreeSet::from([RepoPath::new("a.rs"), RepoPath::new("b.rs")])
    );
    assert!(all_collapsed(&state));
    assert_eq!(
        workspace.scroll_to.as_ref().map(|scroll| scroll.row),
        workspace.rows.row_of_file(2)
    );

    update(
        &mut state,
        Msg::SetAllCollapsed {
            collapsed: false,
            from_row: None,
        },
    );
    assert!(open(&state).collapsed.is_empty());
    assert!(!all_collapsed(&state));
}

#[test]
fn click_file_plain_selects_only_file_and_scrolls_to_header() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["a.rs", "b.rs", "c.rs"], "a-head"),
    );

    let effects = update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    assert!(effects.is_empty());
    let workspace = open(&state);
    assert_eq!(workspace.selected, BTreeSet::from([1]));
    assert_eq!(workspace.select_anchor, Some(1));
    assert_eq!(
        workspace.scroll_to,
        Some(ScrollRequest {
            id: 1,
            row: workspace.rows.row_of_file(1).expect("file row"),
            align: ScrollAlign::Start,
            delta: None
        })
    );
    assert_eq!(state.next_scroll, 1);

    update(
        &mut state,
        Msg::ClickFile {
            file: 2,
            shift: false,
            toggle: false,
        },
    );
    let workspace = open(&state);
    assert_eq!(workspace.selected, BTreeSet::from([2]));
    assert_eq!(workspace.select_anchor, Some(2));
    assert_eq!(
        workspace.scroll_to,
        Some(ScrollRequest {
            id: 2,
            row: workspace.rows.row_of_file(2).expect("file row"),
            align: ScrollAlign::Start,
            delta: None
        })
    );
}

#[test]
fn click_file_shift_selects_range_in_both_directions_and_keeps_anchor() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["a.rs", "b.rs", "c.rs", "d.rs", "e.rs"], "a-head"),
    );
    update(
        &mut state,
        Msg::ClickFile {
            file: 2,
            shift: false,
            toggle: false,
        },
    );
    let scroll_id = open(&state).scroll_to.expect("scroll").id;
    update(&mut state, Msg::ScrollApplied(scroll_id));
    assert_eq!(open(&state).scroll_to, None);

    let effects = update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: true,
            toggle: false,
        },
    );
    assert!(effects.is_empty());
    let workspace = open(&state);
    assert_eq!(workspace.selected, BTreeSet::from([0, 1, 2]));
    assert_eq!(workspace.select_anchor, Some(2));
    assert_eq!(workspace.scroll_to, None);

    update(
        &mut state,
        Msg::ClickFile {
            file: 4,
            shift: true,
            toggle: false,
        },
    );
    let workspace = open(&state);
    assert_eq!(workspace.selected, BTreeSet::from([2, 3, 4]));
    assert_eq!(workspace.select_anchor, Some(2));
    assert_eq!(workspace.scroll_to, None);
}

#[test]
fn shift_click_uses_tree_order_and_excludes_filtered_or_folded_files() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["z.rs", "b/b.rs", "a/a.txt", "a/a.rs"], "a-head"),
    );
    let click = |state: &mut AppState, file, shift| {
        update(
            state,
            Msg::ClickFile {
                file,
                shift,
                toggle: false,
            },
        );
    };
    click(&mut state, 1, false);
    click(&mut state, 0, true);
    assert_eq!(open(&state).selected, BTreeSet::from([0, 1]));

    click(&mut state, 3, false);
    click(&mut state, 0, true);
    assert_eq!(open(&state).selected, BTreeSet::from([0, 1, 2, 3]));
    update(&mut state, Msg::SetFilter(".rs".into()));
    click(&mut state, 0, true);
    assert_eq!(open(&state).selected, BTreeSet::from([0, 1, 3]));

    update(&mut state, Msg::SetFilter(String::new()));
    update(&mut state, Msg::ToggleDir(RepoPath::new("b")));
    click(&mut state, 0, true);
    assert_eq!(open(&state).selected, BTreeSet::from([0, 2, 3]));
    update(&mut state, Msg::ToggleDir(RepoPath::new("a")));
    click(&mut state, 0, true);
    assert_eq!(open(&state).selected, BTreeSet::from([0]));
    assert_eq!(open(&state).select_anchor, Some(0));
}

#[test]
fn click_file_shift_without_anchor_selects_one_file_without_scrolling() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["a.rs", "b.rs", "c.rs"], "a-head"),
    );
    let effects = update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: true,
            toggle: false,
        },
    );
    assert!(effects.is_empty());
    let workspace = open(&state);
    assert_eq!(workspace.selected, BTreeSet::from([1]));
    assert_eq!(workspace.select_anchor, Some(1));
    assert_eq!(workspace.scroll_to, None);
    assert_eq!(state.next_scroll, 0);
}

#[test]
fn click_file_toggle_adds_and_removes_and_sets_anchor_without_scrolling() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["a.rs", "b.rs", "c.rs"], "a-head"),
    );

    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: true,
        },
    );
    let workspace = open(&state);
    assert_eq!(workspace.selected, BTreeSet::from([0]));
    assert_eq!(workspace.select_anchor, Some(0));
    assert_eq!(workspace.scroll_to, None);

    update(
        &mut state,
        Msg::ClickFile {
            file: 2,
            shift: false,
            toggle: true,
        },
    );
    let workspace = open(&state);
    assert_eq!(workspace.selected, BTreeSet::from([0, 2]));
    assert_eq!(workspace.select_anchor, Some(2));
    assert_eq!(workspace.scroll_to, None);

    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: true,
        },
    );
    let workspace = open(&state);
    assert_eq!(workspace.selected, BTreeSet::from([2]));
    assert_eq!(workspace.select_anchor, Some(0));
    assert_eq!(workspace.scroll_to, None);
    assert_eq!(state.next_scroll, 0);
}

#[test]
fn toggle_seen_collapses_when_seen_expands_when_unseen_and_saves() {
    let mut state = state_with_workspaces(&["a"]);
    let diff = diff_of(&["a.rs", "b.rs"], "a-head");
    open_diff(&mut state, "a", diff.clone());

    let effects = update(&mut state, Msg::ToggleSeen(0));
    let workspace = open(&state);
    let review = state.workspaces[0].review.clone();
    assert!(review.is_seen(&diff.files[0]));
    assert!(!review.is_seen(&diff.files[1]));
    assert!(
        workspace
            .collapsed
            .contains(&RepoPath::new("a.rs".to_string()))
    );
    assert_eq!(
        effects,
        vec![Effect::SaveReview {
            repo: repo(),
            workspace: "a".to_string(),
            review: review.clone(),
        }]
    );
    assert_eq!(
        *workspace.rows,
        DiffRows::build(&diff, state.settings.layout, &workspace.collapsed)
    );
    assert_eq!(
        *workspace.tree,
        file_tree(&diff, &review, &workspace.filter, &workspace.collapsed_dirs)
    );
    assert!(
        !workspace
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, Row::Line { file: 0, .. }))
    );
    assert!(workspace.tree.iter().any(|row| {
        row.path == RepoPath::new("a.rs".to_string())
            && matches!(row.kind, TreeKind::File { seen: true, .. })
    }));
    assert!(
        workspace
            .tree
            .iter()
            .any(|row| row.path == RepoPath::new("b.rs".to_string())
                && matches!(row.kind, TreeKind::File { seen: false, .. }))
    );

    let effects = update(&mut state, Msg::ToggleSeen(0));
    let workspace = open(&state);
    let review = state.workspaces[0].review.clone();
    assert!(!review.is_seen(&diff.files[0]));
    assert!(
        !workspace
            .collapsed
            .contains(&RepoPath::new("a.rs".to_string()))
    );
    assert_eq!(
        effects,
        vec![Effect::SaveReview {
            repo: repo(),
            workspace: "a".to_string(),
            review: review.clone(),
        }]
    );
    assert!(
        workspace
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, Row::Line { file: 0, .. }))
    );
    assert!(workspace.tree.iter().any(|row| {
        row.path == RepoPath::new("a.rs".to_string())
            && matches!(row.kind, TreeKind::File { seen: false, .. })
    }));
}

#[test]
fn mark_selected_seen_marks_every_selected_and_ignores_empty_selection() {
    let mut state = state_with_workspaces(&["a"]);
    let diff = diff_of(&["a.rs", "b.rs", "c.rs"], "a-head");
    open_diff(&mut state, "a", diff.clone());
    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    update(
        &mut state,
        Msg::ClickFile {
            file: 2,
            shift: false,
            toggle: true,
        },
    );

    let effects = update(&mut state, Msg::MarkSelectedSeen);
    let review = state.workspaces[0].review.clone();
    assert!(review.is_seen(&diff.files[0]));
    assert!(!review.is_seen(&diff.files[1]));
    assert!(review.is_seen(&diff.files[2]));
    assert_eq!(
        effects,
        vec![Effect::SaveReview {
            repo: repo(),
            workspace: "a".to_string(),
            review: review.clone(),
        }]
    );
    let workspace = open(&state);
    assert_eq!(
        *workspace.rows,
        DiffRows::build(&diff, state.settings.layout, &workspace.collapsed)
    );
    assert_eq!(
        *workspace.tree,
        file_tree(&diff, &review, &workspace.filter, &workspace.collapsed_dirs)
    );

    state.open.as_mut().expect("open").selected.clear();
    let before = state.workspaces[0].review.clone();
    let effects = update(&mut state, Msg::MarkSelectedSeen);
    assert!(effects.is_empty());
    assert_eq!(state.workspaces[0].review, before);
}

#[test]
fn next_and_prev_change_set_scroll_and_do_nothing_at_ends() {
    let mut state = state_with_workspaces(&["a"]);
    let diff = diff_of(&["a.rs", "b.rs"], "a-head");
    open_diff(&mut state, "a", diff.clone());
    let expected_next = open(&state)
        .rows
        .next_change(&diff, 0)
        .expect("next change");
    let last_row = open(&state).rows.rows.len();

    let effects = update(&mut state, Msg::NextChange { from_row: 0 });
    assert!(effects.is_empty());
    assert_eq!(
        open(&state).scroll_to,
        Some(ScrollRequest {
            id: 1,
            row: expected_next,
            align: ScrollAlign::Start,
            delta: None
        })
    );
    assert_eq!(state.next_scroll, 1);

    let expected_prev = open(&state)
        .rows
        .prev_change(&diff, expected_next + 1)
        .expect("prev change");
    let effects = update(
        &mut state,
        Msg::PrevChange {
            from_row: expected_next + 1,
        },
    );
    assert!(effects.is_empty());
    assert_eq!(
        open(&state).scroll_to,
        Some(ScrollRequest {
            id: 2,
            row: expected_prev,
            align: ScrollAlign::Start,
            delta: None
        })
    );

    update(&mut state, Msg::ScrollApplied(2));
    let effects = update(&mut state, Msg::NextChange { from_row: last_row });
    assert!(effects.is_empty());
    assert_eq!(open(&state).scroll_to, None);
    assert_eq!(state.next_scroll, 2);

    let effects = update(&mut state, Msg::PrevChange { from_row: 0 });
    assert!(effects.is_empty());
    assert_eq!(open(&state).scroll_to, None);
    assert_eq!(state.next_scroll, 2);
}

#[test]
fn next_and_prev_file_scroll_to_adjacent_file_headers() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["a.rs", "b.rs", "c.rs"], "a-head"),
    );
    let first = open(&state).rows.row_of_file(0).expect("file 0");
    let second = open(&state).rows.row_of_file(1).expect("file 1");
    let third = open(&state).rows.row_of_file(2).expect("file 2");

    let effects = update(&mut state, Msg::NextFile { from_row: first });
    assert!(effects.is_empty());
    assert_eq!(
        open(&state).scroll_to,
        Some(ScrollRequest {
            id: 1,
            row: second,
            align: ScrollAlign::Start,
            delta: None
        })
    );

    let effects = update(&mut state, Msg::PrevFile { from_row: second });
    assert!(effects.is_empty());
    assert_eq!(
        open(&state).scroll_to,
        Some(ScrollRequest {
            id: 2,
            row: first,
            align: ScrollAlign::Start,
            delta: None
        })
    );

    update(&mut state, Msg::ScrollApplied(2));
    let effects = update(&mut state, Msg::PrevFile { from_row: first });
    assert!(effects.is_empty());
    assert_eq!(open(&state).scroll_to, None);

    let effects = update(&mut state, Msg::NextFile { from_row: third });
    assert!(effects.is_empty());
    assert_eq!(open(&state).scroll_to, None);

    let effects = update(&mut state, Msg::NextFile { from_row: 999 });
    assert!(effects.is_empty());
    assert_eq!(open(&state).scroll_to, None);
    assert_eq!(state.next_scroll, 2);
}

#[test]
fn scroll_applied_clears_only_matching_id() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["a.rs", "b.rs"], "a-head"));
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    let id = open(&state).scroll_to.expect("scroll").id;

    let effects = update(&mut state, Msg::ScrollApplied(id + 1));
    assert!(effects.is_empty());
    assert!(open(&state).scroll_to.is_some());

    let effects = update(&mut state, Msg::ScrollApplied(id));
    assert!(effects.is_empty());
    assert_eq!(open(&state).scroll_to, None);
}

#[test]
fn set_reviewed_marks_and_unmarks_against_head_and_saves() {
    let mut state = state_with_workspaces(&["a"]);

    let effects = update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );
    let entry = &state.workspaces[0];
    assert_eq!(entry.review.reviewed_at, Some(CommitId::new("a-head")));
    assert_eq!(
        entry.review.status(&entry.workspace.head.commit),
        ReviewStatus::Reviewed
    );
    assert_eq!(
        effects,
        vec![
            Effect::SaveReview {
                repo: repo(),
                workspace: "a".to_string(),
                review: entry.review.clone(),
            },
            Effect::SettleGuide {
                repo: repo(),
                workspace: entry.workspace.clone(),
                reviewed_head: Some(CommitId::new("a-head")),
                days: 14,
            },
        ]
    );

    let effects = update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: false,
        },
    );
    assert_eq!(state.workspaces[0].review.reviewed_at, None);
    assert_eq!(
        effects,
        vec![
            Effect::SaveReview {
                repo: repo(),
                workspace: "a".to_string(),
                review: state.workspaces[0].review.clone(),
            },
            Effect::SettleGuide {
                repo: repo(),
                workspace: state.workspaces[0].workspace.clone(),
                reviewed_head: None,
                days: 14,
            },
        ]
    );

    let before = state.workspaces[0].review.clone();
    let effects = update(
        &mut state,
        Msg::SetReviewed {
            workspace: "missing".to_string(),
            reviewed: true,
        },
    );
    assert!(effects.is_empty());
    assert_eq!(state.workspaces[0].review, before);
}

#[test]
fn set_hidden_updates_review_saves_and_sends_open_workspace_home() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));

    let effects = update(
        &mut state,
        Msg::SetHidden {
            workspace: "a".to_string(),
            hidden: true,
        },
    );
    let entry = &state.workspaces[0];
    assert!(entry.review.hidden);
    assert_eq!(state.route, Route::Home);
    assert_eq!(
        effects,
        vec![Effect::SaveReview {
            repo: repo(),
            workspace: "a".to_string(),
            review: entry.review.clone(),
        }]
    );

    let mut state = state_with_workspaces(&["a", "b"]);
    update(&mut state, Msg::OpenWorkspace("b".to_string()));
    let effects = update(
        &mut state,
        Msg::SetHidden {
            workspace: "a".to_string(),
            hidden: true,
        },
    );
    assert!(state.workspaces[0].review.hidden);
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "b".to_string(),
            tab: Tab::Code,
        }
    );
    assert_eq!(
        effects,
        vec![Effect::SaveReview {
            repo: repo(),
            workspace: "a".to_string(),
            review: state.workspaces[0].review.clone(),
        }]
    );

    let effects = update(
        &mut state,
        Msg::SetHidden {
            workspace: "a".to_string(),
            hidden: false,
        },
    );
    assert!(!state.workspaces[0].review.hidden);
    assert_eq!(
        effects,
        vec![Effect::SaveReview {
            repo: repo(),
            workspace: "a".to_string(),
            review: state.workspaces[0].review.clone(),
        }]
    );
}

#[test]
fn show_hidden_sets_flag_without_effects() {
    let mut state = AppState::new();
    assert!(!state.show_hidden);
    let effects = update(&mut state, Msg::ShowHidden(true));
    assert!(effects.is_empty());
    assert!(state.show_hidden);
    let effects = update(&mut state, Msg::ShowHidden(false));
    assert!(effects.is_empty());
    assert!(!state.show_hidden);
}

#[test]
fn saved_failure_sets_notice_and_dismiss_clears_it() {
    let mut state = AppState::new();
    assert!(update(&mut state, Msg::Saved(Ok(()))).is_empty());
    assert!(state.notice.is_none());

    assert!(update(&mut state, Msg::Saved(Err("disk full".to_string()))).is_empty());
    assert_eq!(
        state.notice,
        Some(Notice {
            text: "No se pudo guardar".to_string(),
            error: true,
        })
    );

    assert!(update(&mut state, Msg::Saved(Ok(()))).is_empty());
    assert!(state.notice.is_some());

    assert!(update(&mut state, Msg::DismissNotice).is_empty());
    assert!(state.notice.is_none());
}

#[test]
fn diff_stats_of_sums_files_additions_and_deletions() {
    let patch = format!(
        "{}diff --git a/m.rs b/m.rs\n--- a/m.rs\n+++ b/m.rs\n@@ -1,2 +1,2 @@\n keep\n-old\n+new\n",
        added_patch("a.rs")
    );
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("head"),
        },
        files: parse_git_patch(&patch).expect("fixture patch parses"),
    };
    assert_eq!(
        DiffStats::of(&diff),
        DiffStats {
            files: 2,
            additions: 2,
            deletions: 1,
        }
    );
}

#[test]
fn full_flow_leaves_no_loading_after_results_arrive() {
    let mut state = AppState::new();
    update(
        &mut state,
        Msg::Started {
            cwd: PathBuf::from("/work"),
        },
    );
    assert!(state.repo.is_loading());
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a"), entry("b")]))),
    );
    assert_eq!(state.repo, Load::Ready(repo()));
    let stats: Vec<_> = effects
        .iter()
        .filter(|effect| matches!(effect, Effect::LoadStats { .. }))
        .cloned()
        .collect();
    assert_eq!(stats.len(), 2);
    for effect in stats {
        let Effect::LoadStats {
            workspace, request, ..
        } = effect
        else {
            panic!("expected LoadStats");
        };
        let workspace_name = workspace.name;
        let result = Ok(diff_of(&["a.rs"], workspace.head.commit.as_str()));
        update(
            &mut state,
            Msg::StatsLoaded {
                workspace: workspace_name,
                request,
                result,
            },
        );
    }
    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert!(!open(&state).diff.is_loading());
    assert!(matches!(
        effects.as_slice(),
        [
            Effect::LoadDiff {
                snapshot: Snapshot::Refresh,
                ..
            },
            Effect::Feedback(_)
        ]
    ));
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff_of(&["a.rs"], "a-head")),
        },
    );
    assert!(!state.repo.is_loading());
    assert!(!open(&state).diff.is_loading());
    assert!(
        state
            .workspaces
            .iter()
            .all(|entry| !entry.stats.is_loading())
    );
    assert!(
        state
            .workspaces
            .iter()
            .all(|entry| entry.stats.ready().is_some())
    );
}

fn stats_requests(effects: &[Effect]) -> Vec<(String, u64)> {
    effects
        .iter()
        .filter_map(|effect| {
            let Effect::LoadStats {
                workspace, request, ..
            } = effect
            else {
                return None;
            };
            Some((workspace.name.clone(), *request))
        })
        .collect()
}

#[test]
fn home_stats_diff_is_reused_for_ready_open_and_background_refresh() {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a"), entry("b")]))),
    );
    let requests = stats_requests(&effects);
    let (_, request) = requests
        .iter()
        .find(|(name, _)| name == "a")
        .expect("stats request for a");
    let diff = diff_of(&["a.rs", "b.rs"], "snapshot-head");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: *request,
            result: Ok(diff.clone()),
        },
    );
    assert_eq!(state.workspaces[0].stats, Load::Ready(DiffStats::of(&diff)));
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("snapshot-head")
    );

    let workspace_entry = state.workspaces[0].workspace.clone();
    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let workspace = open(&state);
    assert_eq!(workspace.name, "a");
    assert_eq!(
        workspace.diff.ready().map(|diff| diff.as_ref()),
        Some(&diff)
    );
    assert!(!workspace.rows.rows.is_empty());
    assert!(!workspace.tree.is_empty());
    assert_eq!(
        effects.first(),
        Some(&Effect::LoadDiff {
            request: workspace.request,
            repo: repo(),
            workspace: workspace_entry,
            snapshot: Snapshot::Refresh,
        })
    );
    let diff_arc = workspace.diff.ready().expect("ready diff").clone();

    update(&mut state, Msg::OpenWorkspace("b".to_string()));
    assert_eq!(open(&state).name, "b");
    assert!(open(&state).diff.is_loading());

    let workspace_entry = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == "a")
        .expect("a")
        .workspace
        .clone();
    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let workspace = open(&state);
    assert!(workspace.diff.ready().is_some());
    assert!(Arc::ptr_eq(
        workspace.diff.ready().expect("ready diff"),
        &diff_arc
    ));
    assert_eq!(
        effects,
        vec![Effect::LoadDiff {
            request: workspace.request,
            repo: repo(),
            workspace: workspace_entry,
            snapshot: Snapshot::Refresh,
        }]
    );
}

#[test]
fn home_stats_empty_diff_restores_ready_open() {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry("a")]))));
    let (_, request) = stats_requests(&effects)[0].clone();
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("snapshot-head"),
        },
        files: Vec::new(),
    };
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request,
            result: Ok(diff.clone()),
        },
    );

    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let workspace = open(&state);
    assert_eq!(
        workspace.diff.ready().map(|diff| diff.as_ref()),
        Some(&diff)
    );
    assert!(workspace.rows.rows.is_empty());
    assert!(workspace.rows.file_starts.is_empty());
    assert!(workspace.tree.is_empty());
    assert_eq!(
        effects.first(),
        Some(&Effect::LoadDiff {
            request: workspace.request,
            repo: repo(),
            workspace: state.workspaces[0].workspace.clone(),
            snapshot: Snapshot::Refresh,
        })
    );
}

#[test]
fn switching_workspaces_restores_view_state_and_discards_pending_scroll() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["a.rs", "b.rs", "c.rs"], "a-head"),
    );
    update(&mut state, Msg::SetFilter("a.rs".to_string()));
    update(&mut state, Msg::ToggleCollapsed(1));
    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    update(
        &mut state,
        Msg::ClickFile {
            file: 2,
            shift: false,
            toggle: true,
        },
    );
    let before = open(&state).clone();
    assert_eq!(before.selected, BTreeSet::from([0, 2]));
    assert_eq!(before.select_anchor, Some(2));
    assert!(before.scroll_to.is_some());
    let diff_arc = before.diff.ready().expect("ready diff").clone();

    let effects = update(&mut state, Msg::OpenWorkspace("b".to_string()));
    let opened_b = open(&state);
    assert_eq!(opened_b.name, "b");
    assert!(opened_b.diff.is_loading());
    assert_eq!(
        effects.first(),
        Some(&Effect::LoadDiff {
            request: opened_b.request,
            repo: repo(),
            workspace: ws("b", "b-head"),
            snapshot: Snapshot::Refresh,
        })
    );

    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let workspace = open(&state);
    assert_eq!(workspace.name, "a");
    assert!(workspace.diff.ready().is_some());
    assert!(Arc::ptr_eq(
        workspace.diff.ready().expect("ready diff"),
        &diff_arc
    ));
    assert_eq!(workspace.filter, before.filter);
    assert_eq!(workspace.selected, before.selected);
    assert_eq!(workspace.select_anchor, before.select_anchor);
    assert_eq!(workspace.collapsed, before.collapsed);
    assert_eq!(workspace.collapsed_dirs, before.collapsed_dirs);
    assert_eq!(workspace.scroll_to, None);
    assert_eq!(
        effects,
        vec![Effect::LoadDiff {
            request: workspace.request,
            repo: repo(),
            workspace: ws("a", "a-head"),
            snapshot: Snapshot::Refresh,
        }]
    );
}

#[test]
fn recent_ready_cache_is_bounded() {
    let entries: Vec<WorkspaceEntry> = (1..=9).map(|index| entry(&format!("w{index}"))).collect();
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    for (name, request) in stats_requests(&effects) {
        update(
            &mut state,
            Msg::StatsLoaded {
                workspace: name.clone(),
                request,
                result: Ok(diff_of(&["f.rs"], &format!("{name}-head"))),
            },
        );
    }

    update(&mut state, Msg::OpenWorkspace("w1".to_string()));
    assert_eq!(open(&state).name, "w1");
    assert!(open(&state).diff.is_loading());

    update(&mut state, Msg::OpenWorkspace("w9".to_string()));
    assert_eq!(open(&state).name, "w9");
    assert!(open(&state).diff.ready().is_some());
}

#[test]
fn identical_refresh_preserves_rows_tree_and_view_state() {
    let mut state = state_with_workspaces(&["a"]);
    let diff = diff_of(&["src/a.rs", "src/b.rs"], "a-head");
    open_diff(&mut state, "a", diff.clone());
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    update(&mut state, Msg::ToggleSeen(0));
    update(&mut state, Msg::SetFilter("src".to_string()));
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    let before = open(&state).clone();
    assert!(before.scroll_to.is_some());
    assert!(
        before
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, Row::SplitLine { .. }))
    );

    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    update(&mut state, Msg::SetFilter("src".to_string()));
    assert!(Arc::ptr_eq(&open(&state).rows, &before.rows));
    assert!(Arc::ptr_eq(&open(&state).tree, &before.tree));

    update(&mut state, Msg::Reload);
    let request = open(&state).request;
    assert_eq!(request, before.request + 1);
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff.clone()),
        },
    );
    let workspace = open(&state);
    assert!(Arc::ptr_eq(
        workspace.diff.ready().expect("ready diff"),
        before.diff.ready().expect("ready diff")
    ));
    assert!(Arc::ptr_eq(&workspace.rows, &before.rows));
    assert!(Arc::ptr_eq(&workspace.tree, &before.tree));
    assert_eq!(workspace.filter, before.filter);
    assert_eq!(workspace.collapsed, before.collapsed);
    assert_eq!(workspace.collapsed_dirs, before.collapsed_dirs);
    assert_eq!(workspace.selected, before.selected);
    assert_eq!(workspace.select_anchor, before.select_anchor);
    assert_eq!(workspace.scroll_to, before.scroll_to);
    assert!(
        workspace
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, Row::SplitLine { .. }))
    );
    assert!(workspace.tree.iter().any(|row| {
        row.path == RepoPath::new("src/a.rs")
            && matches!(row.kind, TreeKind::File { seen: true, .. })
    }));
}

#[test]
fn cached_restore_uses_current_layout_and_review_state() {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry("a")]))));
    let (_, request) = stats_requests(&effects)[0].clone();
    let diff = diff_of(&["src/a.rs", "src/b.rs"], "snapshot-head");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request,
            result: Ok(diff.clone()),
        },
    );
    state.workspaces[0].review.mark_seen(&diff.files[0]);
    update(&mut state, Msg::SetLayout(DiffLayout::Split));

    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let workspace = open(&state);
    assert!(workspace.diff.ready().is_some());
    assert!(
        workspace
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, Row::SplitLine { .. }))
    );
    assert!(workspace.collapsed.contains(&RepoPath::new("src/a.rs")));
    assert!(workspace.tree.iter().any(|row| {
        row.path == RepoPath::new("src/a.rs")
            && matches!(row.kind, TreeKind::File { seen: true, .. })
    }));
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("snapshot-head")
    );
}

#[test]
fn changed_diff_remaps_selection_and_anchor_by_path_and_drops_removed_paths() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["a.rs", "b.rs", "c.rs"], "a-head"),
    );
    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    update(
        &mut state,
        Msg::ClickFile {
            file: 2,
            shift: false,
            toggle: true,
        },
    );
    assert_eq!(open(&state).selected, BTreeSet::from([0, 2]));
    assert_eq!(open(&state).select_anchor, Some(2));

    update(&mut state, Msg::Reload);
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff_of(&["c.rs", "x.rs", "a.rs"], "a-head")),
        },
    );
    let workspace = open(&state);
    assert_eq!(workspace.selected, BTreeSet::from([0, 2]));
    assert_eq!(workspace.select_anchor, Some(0));

    update(&mut state, Msg::Reload);
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff_of(&["b.rs"], "a-head")),
        },
    );
    let workspace = open(&state);
    assert!(workspace.selected.is_empty());
    assert_eq!(workspace.select_anchor, None);
}

#[test]
fn pending_stats_stay_live_until_newer_diff_is_accepted_then_late_replies_are_ignored() {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry("a")]))));
    let (_, stats_request) = stats_requests(&effects)[0].clone();

    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let open_request = open(&state).request;
    assert!(open(&state).diff.is_loading());
    let old = diff_of(&["old.rs"], "old-head");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: stats_request,
            result: Ok(old.clone()),
        },
    );
    assert_eq!(state.workspaces[0].stats, Load::Ready(DiffStats::of(&old)));
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("old-head")
    );
    assert!(open(&state).diff.is_loading());

    let newer = diff_of(&["new1.rs", "new2.rs"], "new-head");
    update(
        &mut state,
        Msg::DiffLoaded {
            request: open_request,
            result: Ok(newer.clone()),
        },
    );
    assert_eq!(
        state.workspaces[0].stats,
        Load::Ready(DiffStats::of(&newer))
    );
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("new-head")
    );

    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: stats_request,
            result: Ok(diff_of(&["stale.rs"], "stale-head")),
        },
    );
    assert_eq!(
        state.workspaces[0].stats,
        Load::Ready(DiffStats::of(&newer))
    );
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("new-head")
    );
    assert_eq!(
        open(&state).diff.ready().map(|diff| diff.as_ref()),
        Some(&newer)
    );

    update(&mut state, Msg::Reload);
    let reload_request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request: open_request,
            result: Ok(diff_of(&["stale.rs"], "stale-head")),
        },
    );
    assert_eq!(
        open(&state).diff.ready().map(|diff| diff.as_ref()),
        Some(&newer)
    );
    assert_eq!(
        state.workspaces[0].stats,
        Load::Ready(DiffStats::of(&newer))
    );
    assert_eq!(reload_request, open_request + 1);
}

#[test]
fn repo_reload_clears_cache_and_rejects_old_stats_and_diff_requests() {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a"), entry("b")]))),
    );
    let requests = stats_requests(&effects);
    let (_, old_request_a) = requests
        .iter()
        .find(|(name, _)| name == "a")
        .expect("stats request for a")
        .clone();
    let (_, old_request_b) = requests
        .iter()
        .find(|(name, _)| name == "b")
        .expect("stats request for b")
        .clone();
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: old_request_a,
            result: Ok(diff_of(&["a.rs"], "a-head")),
        },
    );
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "b".to_string(),
            request: old_request_b,
            result: Ok(diff_of(&["b.rs"], "b-head")),
        },
    );
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let old_open_request = open(&state).request;
    assert!(open(&state).diff.ready().is_some());
    update(&mut state, Msg::GoHome);

    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a"), entry("b")]))),
    );
    let new_requests = stats_requests(&effects);
    let (_, new_request_a) = new_requests
        .iter()
        .find(|(name, _)| name == "a")
        .expect("new stats request for a")
        .clone();
    assert_ne!(new_request_a, old_request_a);

    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: old_request_a,
            result: Ok(diff_of(&["old.rs"], "old-head")),
        },
    );
    assert_eq!(state.workspaces[0].stats, Load::Idle);

    let before_open = open(&state).diff.clone();
    update(
        &mut state,
        Msg::DiffLoaded {
            request: old_open_request,
            result: Ok(diff_of(&["stale.rs"], "stale-head")),
        },
    );
    assert_eq!(open(&state).diff, before_open);

    let fresh = diff_of(&["fresh.rs"], "fresh-head");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: new_request_a,
            result: Ok(fresh.clone()),
        },
    );
    assert_eq!(
        state.workspaces[0].stats,
        Load::Ready(DiffStats::of(&fresh))
    );
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("fresh-head")
    );

    update(&mut state, Msg::OpenWorkspace("b".to_string()));
    assert_eq!(open(&state).name, "b");
    assert!(open(&state).diff.is_loading());
}

#[test]
fn repo_change_drops_open_and_cached_workspace_data() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    let other_repo = Repo {
        root: PathBuf::from("/other"),
        name: "reviu".to_string(),
    };
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((other_repo.clone(), vec![entry("a")]))),
    );
    assert!(state.open.is_none());
    assert_eq!(state.repo, Load::Ready(other_repo));
    let (_, request) = stats_requests(&effects)[0].clone();
    let fresh = diff_of(&["fresh.rs"], "snapshot-head");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request,
            result: Ok(fresh.clone()),
        },
    );
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert_eq!(
        open(&state).diff.ready().map(|diff| diff.as_ref()),
        Some(&fresh)
    );
}

#[test]
fn reload_at_home_after_failed_repo_load_uses_original_cwd() {
    let mut state = AppState::new();
    let cwd = PathBuf::from("/work/project");
    update(&mut state, Msg::Started { cwd: cwd.clone() });
    update(&mut state, Msg::RepoLoaded(Err("missing".to_string())));
    let effects = update(&mut state, Msg::Reload);
    assert_eq!(effects, vec![Effect::LoadRepo { cwd }]);
}

#[test]
fn retry_after_failed_home_reload_uses_the_selected_project_not_the_launch_directory() {
    let mut state = AppState::new();
    update(
        &mut state,
        Msg::Started {
            cwd: "/launch".into(),
        },
    );
    let selected = Repo {
        root: "/selected".into(),
        name: "selected".into(),
    };
    update(
        &mut state,
        Msg::RepoLoaded(Ok((selected.clone(), vec![entry("a")]))),
    );
    update(&mut state, Msg::Reload);
    update(
        &mut state,
        Msg::RepoLoaded(Err("workspace listing failed".into())),
    );

    assert_eq!(
        update(&mut state, Msg::Reload),
        vec![Effect::LoadRepo { cwd: selected.root }],
    );
}

fn diff_effects(effects: &[Effect]) -> Vec<(u64, String, Snapshot)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::LoadDiff {
                request,
                workspace,
                snapshot,
                ..
            } => Some((*request, workspace.name.clone(), *snapshot)),
            _ => None,
        })
        .collect()
}

#[test]
fn repo_loaded_preserves_review_edits_made_during_reload_by_identity() {
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    let displayed = diff_of(&["a.rs"], "displayed-head");
    open_diff(&mut state, "a", displayed.clone());
    update(&mut state, Msg::GoHome);
    let effects = update(&mut state, Msg::Reload);
    assert_eq!(
        effects,
        vec![Effect::LoadRepo {
            cwd: PathBuf::from("/repo"),
        }]
    );
    update(&mut state, Msg::OpenWorkspace("a".to_string()));

    update(&mut state, Msg::ToggleSeen(0));
    update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );
    update(
        &mut state,
        Msg::SetHidden {
            workspace: "b".to_string(),
            hidden: true,
        },
    );

    let external_a = WorkspaceReview {
        seen: BTreeMap::from([(RepoPath::new("other.rs"), SeenMark::Legacy(7))]),
        ..WorkspaceReview::default()
    };
    let external_b = WorkspaceReview {
        reviewed_at: Some(CommitId::new("b-external-head")),
        hidden: false,
        ..WorkspaceReview::default()
    };
    let loaded = vec![
        WorkspaceEntry {
            workspace: ws("a", "external-list-head"),
            review: external_a,
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
        WorkspaceEntry {
            workspace: ws("b", "b-external-head"),
            review: external_b,
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
        entry("c"),
    ];
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), loaded))));
    let workspace = open(&state);
    assert_eq!(workspace.name, "a");
    assert_eq!(
        workspace.diff.ready().map(|diff| diff.as_ref()),
        Some(&displayed)
    );
    assert_eq!(
        diff_effects(&effects),
        vec![(workspace.request, "a".to_string(), Snapshot::Refresh)]
    );

    let entry_a = &state.workspaces[0];
    assert_eq!(
        entry_a.workspace.head.commit,
        CommitId::new("displayed-head")
    );
    assert_eq!(
        entry_a.review.reviewed_at,
        Some(CommitId::new("displayed-head"))
    );
    assert_eq!(
        entry_a.review.seen.get(&RepoPath::new("other.rs")),
        Some(&SeenMark::Legacy(7))
    );
    assert_eq!(
        entry_a.review.seen.get(&RepoPath::new("a.rs")),
        Some(&SeenMark::of(&displayed.files[0]))
    );

    let entry_b = &state.workspaces[1];
    assert!(entry_b.review.hidden);
    assert_eq!(
        entry_b.review.reviewed_at,
        Some(CommitId::new("b-external-head"))
    );
    assert_eq!(
        entry_b.workspace.head.commit,
        CommitId::new("b-external-head")
    );
    assert_eq!(state.workspaces[2].workspace.name, "c");
}

#[test]
fn repo_loaded_accepts_external_review_changes_made_before_the_load() {
    let mut state = state_with_entries(vec![entry("a")]);
    update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );
    let effects = update(&mut state, Msg::Reload);
    assert!(matches!(effects.as_slice(), [Effect::LoadRepo { .. }]));
    let loaded = WorkspaceEntry {
        workspace: ws("a", "external-head"),
        review: WorkspaceReview {
            reviewed_at: Some(CommitId::new("external-head")),
            hidden: true,
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![loaded]))));
    let entry = &state.workspaces[0];
    assert_eq!(
        entry.review.reviewed_at,
        Some(CommitId::new("external-head"))
    );
    assert!(entry.review.hidden);
    assert_eq!(entry.workspace.head.commit, CommitId::new("external-head"));
}

#[test]
fn repo_loaded_error_keeps_pending_optimistic_edits_and_reports_failure() {
    let mut state = state_with_entries(vec![entry("a")]);
    update(&mut state, Msg::Reload);
    update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );
    update(
        &mut state,
        Msg::SetHidden {
            workspace: "a".to_string(),
            hidden: true,
        },
    );
    update(&mut state, Msg::RepoLoaded(Err("broken".to_string())));
    assert_eq!(state.repo, Load::Failed("broken".to_string()));
    assert_eq!(
        state.notice,
        Some(Notice {
            text: "No se pudo abrir el repositorio".to_string(),
            error: true,
        })
    );
    assert_eq!(
        state.workspaces[0].review.reviewed_at,
        Some(CommitId::new("a-head"))
    );
    assert!(state.workspaces[0].review.hidden);
}

#[test]
fn repo_loaded_warm_open_refreshes_and_keeps_displayed_head_until_diff_arrives() {
    let displayed = diff_of(&["a.rs"], "displayed-head");
    let review = WorkspaceReview {
        reviewed_at: Some(CommitId::new("displayed-head")),
        ..WorkspaceReview::default()
    };
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("a", "old-list-head"),
        review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }]);
    open_diff(&mut state, "a", displayed.clone());
    update(&mut state, Msg::SetFilter("a".to_string()));
    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    let before = open(&state).clone();
    let old_request = before.request;

    let loaded = WorkspaceEntry {
        workspace: ws("a", "new-list-head"),
        review: WorkspaceReview {
            reviewed_at: Some(CommitId::new("displayed-head")),
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![loaded]))));
    let refresh_request = {
        let workspace = open(&state);
        assert_eq!(workspace.request, old_request + 1);
        assert!(Arc::ptr_eq(
            workspace.diff.ready().expect("ready diff"),
            before.diff.ready().expect("ready diff")
        ));
        assert_eq!(workspace.filter, before.filter);
        assert_eq!(workspace.selected, before.selected);
        workspace.request
    };
    assert_eq!(
        diff_effects(&effects),
        vec![(refresh_request, "a".to_string(), Snapshot::Refresh)]
    );
    let Effect::LoadDiff {
        workspace: requested,
        ..
    } = effects
        .iter()
        .find(|effect| matches!(effect, Effect::LoadDiff { .. }))
        .expect("refresh request")
    else {
        unreachable!();
    };
    assert_eq!(requested.head.commit, CommitId::new("new-list-head"));

    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("displayed-head"));
    assert_eq!(
        entry.review.status(&entry.workspace.head.commit),
        ReviewStatus::Reviewed
    );

    let stats_request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadStats {
                workspace, request, ..
            } if workspace.name == "a" => Some(*request),
            _ => None,
        })
        .expect("stats request");
    let newer = diff_of(&["new.rs"], "new-head");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: stats_request,
            result: Ok(newer.clone()),
        },
    );
    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("displayed-head"));
    assert_eq!(
        entry.review.status(&entry.workspace.head.commit),
        ReviewStatus::Reviewed
    );
    assert_eq!(entry.stats, Load::Ready(DiffStats::of(&newer)));

    update(
        &mut state,
        Msg::DiffLoaded {
            request: refresh_request,
            result: Ok(newer),
        },
    );
    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("new-head"));
    assert_eq!(
        entry.review.status(&entry.workspace.head.commit),
        ReviewStatus::NewChanges
    );
}

#[test]
fn repo_loaded_cold_open_keeps_request_and_refreshes_matching_workspace() {
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let stale_request = open(&state).request;
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry("a")]))));
    let refresh_request = {
        let workspace = open(&state);
        assert_eq!(workspace.name, "a");
        assert!(workspace.diff.is_loading());
        assert_eq!(workspace.request, stale_request + 1);
        workspace.request
    };
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".to_string(),
            tab: Tab::Code,
        }
    );
    assert_eq!(
        diff_effects(&effects),
        vec![(refresh_request, "a".to_string(), Snapshot::Refresh)]
    );

    update(
        &mut state,
        Msg::DiffLoaded {
            request: stale_request,
            result: Ok(diff_of(&["stale.rs"], "stale-head")),
        },
    );
    assert!(open(&state).diff.is_loading());
    let fresh = diff_of(&["fresh.rs"], "fresh-head");
    update(
        &mut state,
        Msg::DiffLoaded {
            request: refresh_request,
            result: Ok(fresh.clone()),
        },
    );
    assert_eq!(
        open(&state).diff.ready().map(|diff| diff.as_ref()),
        Some(&fresh)
    );
}

#[test]
fn repo_loaded_removed_active_workspace_goes_home_without_refresh() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry("b")]))));
    assert!(state.open.is_none());
    assert_eq!(state.route, Route::Home);
    assert!(diff_effects(&effects).is_empty());
    assert_eq!(state.workspaces.len(), 1);
    assert_eq!(state.workspaces[0].workspace.name, "b");
}

#[test]
fn reload_retries_failed_repo_from_workspace_route() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    update(&mut state, Msg::RepoLoaded(Err("gone".to_string())));
    assert_eq!(state.repo, Load::Failed("gone".to_string()));
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".to_string(),
            tab: Tab::Code,
        }
    );
    let effects = update(&mut state, Msg::Reload);
    assert_eq!(
        effects,
        vec![Effect::LoadRepo {
            cwd: PathBuf::from("/repo"),
        }]
    );
}

#[test]
fn rapid_switch_preserves_pending_home_stats_and_restores_cached_workspace() {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let names = ["a", "b", "w1", "w2", "w3", "w4", "w5", "w6", "w7", "w8"];
    let entries: Vec<WorkspaceEntry> = names.iter().map(|name| entry(name)).collect();
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    let requests = stats_requests(&effects);
    let (_, stats_a) = requests
        .iter()
        .find(|(name, _)| name == "a")
        .expect("stats request for a")
        .clone();

    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert!(open(&state).diff.is_loading());
    update(&mut state, Msg::OpenWorkspace("b".to_string()));
    assert_eq!(open(&state).name, "b");
    assert!(open(&state).diff.is_loading());

    let diff_a = diff_of(&["a.rs", "b.rs"], "a-head");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: stats_a,
            result: Ok(diff_a.clone()),
        },
    );
    assert_eq!(
        state.workspaces[0].stats,
        Load::Ready(DiffStats::of(&diff_a))
    );
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("a-head")
    );

    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let workspace = open(&state);
    assert_eq!(workspace.name, "a");
    assert_eq!(
        workspace.diff.ready().map(|diff| diff.as_ref()),
        Some(&diff_a)
    );
    assert_eq!(
        diff_effects(&effects),
        vec![(workspace.request, "a".to_string(), Snapshot::Refresh)]
    );

    let review = WorkspaceReview {
        reviewed_at: Some(CommitId::new("a-head")),
        ..WorkspaceReview::default()
    };
    let loaded: Vec<WorkspaceEntry> = names
        .iter()
        .map(|name| WorkspaceEntry {
            workspace: ws(name, &format!("{name}-head")),
            review: if *name == "a" {
                review.clone()
            } else {
                WorkspaceReview::default()
            },
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        })
        .collect();
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), loaded))));
    let requests: Vec<(String, u64)> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::LoadStats {
                workspace, request, ..
            } => Some((workspace.name.clone(), *request)),
            _ => None,
        })
        .collect();
    let (_, stats_a) = requests
        .iter()
        .find(|(name, _)| name == "a")
        .expect("refreshed stats request for a")
        .clone();
    let newer = diff_of(&["c.rs", "d.rs"], "new-head");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: stats_a,
            result: Ok(newer.clone()),
        },
    );
    for (name, request) in requests.iter().filter(|(name, _)| name != "a").take(8) {
        update(
            &mut state,
            Msg::StatsLoaded {
                workspace: name.clone(),
                request: *request,
                result: Ok(diff_of(&["other.rs"], &format!("{name}-head"))),
            },
        );
    }

    update(&mut state, Msg::GoHome);
    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("new-head"));
    assert_eq!(entry.stats, Load::Ready(DiffStats::of(&newer)));
    assert_eq!(
        entry.review.status(&entry.workspace.head.commit),
        ReviewStatus::NewChanges
    );
}

#[test]
fn repo_loaded_into_parent_root_drops_review_journal_from_nested_repo() {
    let nested = Repo {
        root: PathBuf::from("/work/app/nested"),
        name: "app".to_string(),
    };
    let parent = Repo {
        root: PathBuf::from("/work/app"),
        name: "app".to_string(),
    };
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    update(&mut state, Msg::RepoLoaded(Ok((nested, vec![entry("a")]))));
    assert_eq!(
        update(&mut state, Msg::Reload),
        vec![Effect::LoadRepo {
            cwd: PathBuf::from("/work/app/nested"),
        }]
    );
    update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );
    update(
        &mut state,
        Msg::SetHidden {
            workspace: "a".to_string(),
            hidden: true,
        },
    );

    let external_review = WorkspaceReview {
        reviewed_at: Some(CommitId::new("external-head")),
        ..WorkspaceReview::default()
    };
    let loaded = WorkspaceEntry {
        workspace: ws("a", "parent-head"),
        review: external_review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    update(
        &mut state,
        Msg::RepoLoaded(Ok((parent.clone(), vec![loaded]))),
    );
    let entry = &state.workspaces[0];
    assert_eq!(
        entry.review.reviewed_at,
        Some(CommitId::new("external-head"))
    );
    assert!(!entry.review.hidden);

    let reloaded = WorkspaceEntry {
        workspace: ws("a", "parent-head"),
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    update(&mut state, Msg::RepoLoaded(Ok((parent, vec![reloaded]))));
    let entry = &state.workspaces[0];
    assert_eq!(entry.review.reviewed_at, None);
    assert!(!entry.review.hidden);
}

#[test]
fn review_mutations_are_rejected_while_repo_is_failed() {
    let mut state = state_with_workspaces(&["a"]);
    let diff = diff_of(&["a.rs", "b.rs"], "a-head");
    open_diff(&mut state, "a", diff);
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    update(&mut state, Msg::ToggleCollapsed(0));
    let before_review = state.workspaces[0].review.clone();
    let before_route = state.route.clone();
    let before_collapsed = open(&state).collapsed.clone();
    let before_selected = open(&state).selected.clone();

    update(&mut state, Msg::RepoLoaded(Err("gone".to_string())));
    assert_eq!(state.repo, Load::Failed("gone".to_string()));
    assert!(update(&mut state, Msg::ToggleSeen(0)).is_empty());
    assert!(update(&mut state, Msg::MarkSelectedSeen).is_empty());
    assert!(
        update(
            &mut state,
            Msg::SetReviewed {
                workspace: "a".to_string(),
                reviewed: true,
            },
        )
        .is_empty()
    );
    assert!(
        update(
            &mut state,
            Msg::SetHidden {
                workspace: "a".to_string(),
                hidden: true,
            },
        )
        .is_empty()
    );
    assert_eq!(state.workspaces[0].review, before_review);
    assert_eq!(state.route, before_route);
    assert_eq!(open(&state).collapsed, before_collapsed);
    assert_eq!(open(&state).selected, before_selected);

    assert_eq!(
        update(&mut state, Msg::Reload),
        vec![Effect::LoadRepo {
            cwd: PathBuf::from("/repo"),
        }]
    );
    assert!(
        update(
            &mut state,
            Msg::SetHidden {
                workspace: "a".to_string(),
                hidden: true,
            },
        )
        .is_empty()
    );
    assert_eq!(state.workspaces[0].review, before_review);
    assert_eq!(state.route, before_route);
}

#[test]
fn stats_loaded_during_reload_keeps_displayed_head_and_newer_head_after_going_home() {
    let displayed = diff_of(&["a.rs", "b.rs"], "displayed-head");
    let review = WorkspaceReview {
        reviewed_at: Some(CommitId::new("displayed-head")),
        ..WorkspaceReview::default()
    };
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("a", "old-list-head"),
        review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }]);
    open_diff(&mut state, "a", displayed);
    update(&mut state, Msg::SetFilter("b.rs".to_string()));
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    let before = open(&state).clone();

    let loaded = WorkspaceEntry {
        workspace: ws("a", "new-list-head"),
        review: WorkspaceReview {
            reviewed_at: Some(CommitId::new("displayed-head")),
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![loaded]))));
    let refresh_request = diff_effects(&effects)
        .into_iter()
        .find(|(_, name, _)| name == "a")
        .map(|(request, _, _)| request)
        .expect("workspace refresh");
    let stats_request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadStats {
                workspace, request, ..
            } if workspace.name == "a" => Some(*request),
            _ => None,
        })
        .expect("stats request");
    let newer = diff_of(&["b.rs", "new.rs"], "new-head");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: stats_request,
            result: Ok(newer.clone()),
        },
    );
    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("displayed-head"));
    assert_eq!(
        entry.review.status(&entry.workspace.head.commit),
        ReviewStatus::Reviewed
    );
    assert_eq!(entry.stats, Load::Ready(DiffStats::of(&newer)));

    update(&mut state, Msg::GoHome);
    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("new-head"));
    assert_eq!(
        entry.review.status(&entry.workspace.head.commit),
        ReviewStatus::NewChanges
    );
    assert_eq!(entry.stats, Load::Ready(DiffStats::of(&newer)));

    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let workspace = open(&state);
    assert_eq!(
        workspace.diff.ready().map(|diff| diff.as_ref()),
        Some(&newer)
    );
    assert_eq!(workspace.filter, before.filter);
    assert_eq!(workspace.selected, BTreeSet::from([0]));
    assert_eq!(workspace.select_anchor, Some(0));
    let reopened_request = workspace.request;
    assert_eq!(
        diff_effects(&effects),
        vec![(reopened_request, "a".to_string(), Snapshot::Refresh)]
    );

    update(
        &mut state,
        Msg::DiffLoaded {
            request: refresh_request,
            result: Ok(diff_of(&["stale.rs"], "stale-head")),
        },
    );
    assert_eq!(
        open(&state).diff.ready().map(|diff| diff.as_ref()),
        Some(&newer)
    );
    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("new-head"));
    assert_eq!(entry.stats, Load::Ready(DiffStats::of(&newer)));
}

#[test]
fn stats_loaded_during_reload_keeps_newer_head_and_view_when_switching_to_b() {
    let displayed = diff_of(&["a.rs", "b.rs"], "displayed-head");
    let review = WorkspaceReview {
        reviewed_at: Some(CommitId::new("displayed-head")),
        ..WorkspaceReview::default()
    };
    let mut state = state_with_entries(vec![
        WorkspaceEntry {
            workspace: ws("a", "old-list-head"),
            review,
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
        entry("b"),
    ]);
    open_diff(&mut state, "a", displayed);
    update(&mut state, Msg::SetFilter("b.rs".to_string()));
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    let before = open(&state).clone();

    let loaded = vec![
        WorkspaceEntry {
            workspace: ws("a", "new-list-head"),
            review: WorkspaceReview {
                reviewed_at: Some(CommitId::new("displayed-head")),
                ..WorkspaceReview::default()
            },
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
        entry("b"),
    ];
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), loaded))));
    let refresh_request = diff_effects(&effects)
        .into_iter()
        .find(|(_, name, _)| name == "a")
        .map(|(request, _, _)| request)
        .expect("workspace refresh");
    let stats_request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadStats {
                workspace, request, ..
            } if workspace.name == "a" => Some(*request),
            _ => None,
        })
        .expect("stats request");
    let newer = diff_of(&["b.rs", "new.rs"], "new-head");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: stats_request,
            result: Ok(newer.clone()),
        },
    );

    update(&mut state, Msg::OpenWorkspace("b".to_string()));
    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("new-head"));
    assert_eq!(
        entry.review.status(&entry.workspace.head.commit),
        ReviewStatus::NewChanges
    );
    assert_eq!(entry.stats, Load::Ready(DiffStats::of(&newer)));
    assert_eq!(open(&state).name, "b");
    assert!(open(&state).diff.is_loading());

    update(
        &mut state,
        Msg::DiffLoaded {
            request: refresh_request,
            result: Ok(diff_of(&["stale.rs"], "stale-head")),
        },
    );
    assert!(open(&state).diff.is_loading());
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: stats_request,
            result: Ok(diff_of(&["stale.rs"], "stale-head")),
        },
    );
    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("new-head"));
    assert_eq!(entry.stats, Load::Ready(DiffStats::of(&newer)));

    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let workspace = open(&state);
    assert_eq!(workspace.name, "a");
    assert_eq!(
        workspace.diff.ready().map(|diff| diff.as_ref()),
        Some(&newer)
    );
    assert_eq!(workspace.filter, before.filter);
    assert_eq!(workspace.selected, BTreeSet::from([0]));
    assert_eq!(workspace.select_anchor, Some(0));
    assert_eq!(
        diff_effects(&effects),
        vec![(workspace.request, "a".to_string(), Snapshot::Refresh)]
    );
}

#[test]
fn home_reload_drops_checkout_state_when_a_workspace_name_is_reused() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["old.rs"], "old-head"));
    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    let old_request = open(&state).request;
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::Reload);

    let mut replacement = entry("a");
    replacement.workspace.path = PathBuf::from("/another/a");
    replacement.review.note = "Retained by workspace name".into();
    update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![replacement]))));
    update(&mut state, Msg::OpenWorkspace("a".into()));
    update(
        &mut state,
        Msg::DiffLoaded {
            request: old_request,
            result: Ok(diff_of(&["late.rs"], "old-head")),
        },
    );

    assert_eq!(open(&state).diff, Load::Loading);
    assert!(open(&state).selected.is_empty());
    assert_eq!(
        state.workspaces[0].review.note,
        "Retained by workspace name"
    );
}

#[test]
fn failed_feedback_retries_build_saves_for_failed_workspaces_only() {
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    state.workspaces[0].review.note = "Keep me".into();
    let failed = BTreeSet::from(["a".to_string(), "missing".to_string()]);
    assert_eq!(
        state.failed_feedback_retries(&failed),
        vec![Effect::SaveReview {
            repo: repo(),
            workspace: "a".into(),
            review: state.workspaces[0].review.clone(),
        }]
    );
    assert!(state.failed_feedback_retries(&BTreeSet::new()).is_empty());
    let idle = AppState::new();
    assert!(idle.failed_feedback_retries(&failed).is_empty());
}

#[test]
fn home_reload_recovery_guard_retains_the_checkout_and_suppresses_its_reads() {
    let mut state = state_with_entries(vec![entry("a")]);
    open_diff(&mut state, "a", diff_of(&["old.rs"], "a-head"));
    update(&mut state, Msg::GoHome);
    let old_path = state.workspaces[0].workspace.path.clone();
    let mut replacement = entry("a");
    replacement.workspace.path = PathBuf::from("/repo/replacement");
    let mut entries = vec![replacement.clone(), entry("b")];
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    let kept = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == "a")
        .expect("retained checkout");
    assert_eq!(kept.workspace.path, old_path);
    assert!(
        state
            .workspaces
            .iter()
            .any(|entry| entry.workspace.name == "b")
    );
    assert!(effects.iter().all(|effect| {
        !matches!(
            effect,
            Effect::LoadStats { workspace, .. } if workspace.name == "a"
        )
    }));
    assert!(effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::LoadStats { workspace, .. } if workspace.name == "b"
        )
    }));
    assert!(update(&mut state, Msg::OpenWorkspace("a".into())).is_empty());
    assert!(update(&mut state, Msg::Reload).is_empty());

    let mut released = vec![replacement, entry("b")];
    state.retain_compositions(&mut released, |_| false);
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), released))));
    let current = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == "a")
        .expect("replacement checkout");
    assert_eq!(current.workspace.path, PathBuf::from("/repo/replacement"));
    assert!(effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::LoadStats { workspace, .. } if workspace.name == "a"
        )
    }));
}

#[test]
fn hide_empty_keeps_a_recovery_entry_listed_since_no_read_will_decide_it() {
    let mut state = state_with_entries(vec![entry("a")]);
    state.settings.hide_empty = true;
    let mut replacement = entry("a");
    replacement.workspace.path = PathBuf::from("/repo/replacement");
    let mut entries = vec![replacement, entry("b")];
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");
    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));

    let shown: Vec<_> = state
        .workspaces
        .iter()
        .inspect(|entry| assert!(!entry.stats.is_settled(), "no read has answered yet"))
        .filter(|entry| workspace_visible(&state, Path::new("/repo"), entry))
        .map(|entry| entry.workspace.name.as_str())
        .collect();
    assert_eq!(shown, ["a"], "only the entry whose read is due waits");
}

#[test]
fn retained_repo_root_survives_a_listing_failure() {
    let mut state = state_with_workspaces(&["a"]);
    let root = PathBuf::from("/repo");
    assert!(state.retains_repo_root(&root));
    assert!(!state.retains_repo_root(Path::new("/other")));
    update(
        &mut state,
        Msg::RepoLoaded(Err("temporary listing failure".into())),
    );
    assert_eq!(state.repo, Load::Failed("temporary listing failure".into()));
    assert!(state.retains_repo_root(&root));
    assert_eq!(state.workspaces[0].workspace.name, "a");
}

#[test]
fn resume_repo_reload_finishes_the_original_repository_request_after_opening_a_workspace() {
    let mut state = state_with_workspaces(&["a"]);
    let cwd = PathBuf::from("/repo");
    assert_eq!(
        update(&mut state, Msg::Reload),
        vec![Effect::LoadRepo { cwd: cwd.clone() }]
    );
    assert!(
        update(&mut state, Msg::OpenWorkspace("a".into()))
            .iter()
            .any(|effect| matches!(effect, Effect::LoadDiff { .. }))
    );
    update(
        &mut state,
        Msg::SetReviewNote {
            workspace: "a".into(),
            note: "Keep me".into(),
        },
    );
    assert_eq!(
        update(&mut state, Msg::ResumeRepoReload { cwd: cwd.clone() }),
        vec![Effect::LoadRepo { cwd }]
    );
    assert!(state.background_listing().is_none());
    update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry("a")]))));
    assert_eq!(state.workspaces[0].review.note, "Keep me");
    assert!(state.background_listing().is_some());
}

#[test]
fn workspace_reload_or_abandon_clears_a_pending_repository_reload_mark() {
    let mut state = state_with_workspaces(&["a"]);
    let cwd = PathBuf::from("/repo");
    update(&mut state, Msg::Reload);
    update(&mut state, Msg::OpenWorkspace("a".into()));
    let effects = update(&mut state, Msg::Reload);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadDiff { .. }))
    );
    assert!(state.background_listing().is_some());
    assert!(update(&mut state, Msg::ResumeRepoReload { cwd }).is_empty());

    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::Reload);
    assert!(state.background_listing().is_none());
    state.abandon_repo_reload();
    assert!(state.background_listing().is_some());
}

#[test]
fn home_reload_keeps_the_cached_diff_of_a_recovery_workspace() {
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    let old = diff_of(&["a.rs"], "a-head");
    open_diff(&mut state, "a", old.clone());
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::OpenWorkspace("b".into()));
    update(&mut state, Msg::GoHome);
    let mut entries = vec![entry("b")];
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    assert!(effects.iter().all(|effect| {
        !matches!(
            effect,
            Effect::LoadStats { workspace, .. } if workspace.name == "a"
        )
    }));
    let reopen = update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(
        reopen.is_empty(),
        "recovery workspace tried to read its unavailable checkout: {reopen:?}"
    );
    assert_eq!(
        open(&state).diff.ready().map(|diff| diff.as_ref()),
        Some(&old)
    );
}

#[test]
fn repo_listing_error_keeps_the_recovery_workspace_cached_diff() {
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    let old = diff_of(&["a.rs"], "a-head");
    open_diff(&mut state, "a", old.clone());
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::OpenWorkspace("b".into()));
    update(&mut state, Msg::GoHome);
    let mut entries = vec![entry("b")];
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");
    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    update(&mut state, Msg::RepoLoaded(Err("listing failed".into())));
    assert_eq!(state.repo, Load::Failed("listing failed".into()));
    let mut entries = vec![entry("b")];
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");
    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    let reopen = update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(
        reopen.is_empty(),
        "recovery workspace tried to read its unavailable checkout: {reopen:?}"
    );
    assert_eq!(
        open(&state).diff.ready().map(|diff| diff.as_ref()),
        Some(&old)
    );
}

#[test]
fn recovery_suppresses_a_pending_comparison_and_clears_its_spinner() {
    use reviu_core::app::state::Comparison;
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    open_diff(&mut state, "a", diff_of(&["one.rs"], "current"));
    let base = CommitId::new("a".repeat(40));
    state.workspaces[0].review.reviewed_at = Some(base.clone());
    let choice = Comparison::SinceReview {
        base,
        mark: ReviewMark::Reviewed,
    };
    update(&mut state, Msg::SelectComparison(choice.clone()));
    assert_eq!(open(&state).pending_comparison.as_ref(), Some(&choice));
    let mut entries = vec![entry("b")];
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    assert_eq!(open(&state).pending_comparison, None);
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadComparison { .. }))
    );
}

#[test]
fn repo_listing_error_keeps_all_cached_diffs_for_the_next_reconciliation() {
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    let old = diff_of(&["a.rs"], "a-head");
    open_diff(&mut state, "a", old.clone());
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::OpenWorkspace("b".into()));
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::RepoLoaded(Err("listing failed".into())));
    let mut entries = vec![entry("b")];
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");
    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    let reopen = update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(
        reopen.is_empty(),
        "recovery workspace tried to read its unavailable checkout: {reopen:?}"
    );
    assert_eq!(
        open(&state).diff.ready().map(|diff| diff.as_ref()),
        Some(&old)
    );
}

#[test]
fn recovery_suppresses_a_cold_read_and_marks_the_diff_failed() {
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    update(&mut state, Msg::Reload);
    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert_eq!(open(&state).diff, Load::Loading);
    let mut entries = vec![entry("a"), entry("b")];
    entries[0].workspace.path = PathBuf::from("/repo/replacement");
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");
    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    assert_eq!(
        open(&state).diff,
        Load::Failed("El workspace ya no está disponible".into())
    );
}

#[test]
fn recovery_keeps_a_cached_diff_only_when_the_checkout_path_matches() {
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    let old = diff_of(&["a.rs"], "a-head");
    open_diff(&mut state, "a", old);
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::OpenWorkspace("b".into()));
    update(&mut state, Msg::GoHome);
    let mut listing = vec![entry("b")];
    state.retain_compositions(&mut listing, |workspace| workspace.name == "a");
    update(&mut state, Msg::RepoLoaded(Ok((repo(), listing))));
    let mut replacement = entry("a");
    replacement.workspace.path = PathBuf::from("/repo/replacement");
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![replacement, entry("b")]))),
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadStats { workspace, .. }
            if workspace.name == "a" && workspace.path == Path::new("/repo/replacement")
    )));
    let reopen = update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(
        matches!(
            reopen.as_slice(),
            [Effect::LoadDiff { workspace, .. }, Effect::Feedback(_)]
                if workspace.path == Path::new("/repo/replacement")
        ),
        "replacement checkout did not trigger a read: {reopen:?}"
    );
    assert!(open(&state).diff.is_loading());
}

#[test]
fn home_reload_stats_are_reused_when_reopening_open_workspace() {
    let displayed = diff_of(&["a.rs", "b.rs"], "displayed-head");
    let review = WorkspaceReview {
        reviewed_at: Some(CommitId::new("displayed-head")),
        ..WorkspaceReview::default()
    };
    let mut state = state_with_entries(vec![WorkspaceEntry {
        workspace: ws("a", "old-list-head"),
        review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }]);
    open_diff(&mut state, "a", displayed);
    update(&mut state, Msg::SetFilter("b.rs".to_string()));
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    let before = open(&state).clone();

    update(&mut state, Msg::GoHome);
    assert_eq!(
        update(&mut state, Msg::Reload),
        vec![Effect::LoadRepo {
            cwd: PathBuf::from("/repo"),
        }]
    );
    let loaded = WorkspaceEntry {
        workspace: ws("a", "new-list-head"),
        review: WorkspaceReview {
            reviewed_at: Some(CommitId::new("displayed-head")),
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![loaded]))));
    assert!(diff_effects(&effects).is_empty());
    let stats_request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadStats {
                workspace, request, ..
            } if workspace.name == "a" => Some(*request),
            _ => None,
        })
        .expect("stats request");
    let newer = diff_of(&["b.rs", "new.rs"], "new-head");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: stats_request,
            result: Ok(newer.clone()),
        },
    );
    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("new-head"));
    assert_eq!(
        entry.review.status(&entry.workspace.head.commit),
        ReviewStatus::NewChanges
    );
    assert_eq!(entry.stats, Load::Ready(DiffStats::of(&newer)));

    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let workspace = open(&state);
    assert_eq!(
        workspace.diff.ready().map(|diff| diff.as_ref()),
        Some(&newer)
    );
    assert_eq!(workspace.filter, before.filter);
    assert_eq!(workspace.selected, BTreeSet::from([0]));
    assert_eq!(workspace.select_anchor, Some(0));
    assert_eq!(
        diff_effects(&effects),
        vec![(workspace.request, "a".to_string(), Snapshot::Refresh)]
    );
    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("new-head"));
    assert_eq!(
        entry.review.status(&entry.workspace.head.commit),
        ReviewStatus::NewChanges
    );

    update(&mut state, Msg::GoHome);
    let entry = &state.workspaces[0];
    assert_eq!(entry.workspace.head.commit, CommitId::new("new-head"));
    assert_eq!(
        entry.review.status(&entry.workspace.head.commit),
        ReviewStatus::NewChanges
    );
    assert_eq!(entry.stats, Load::Ready(DiffStats::of(&newer)));
}

#[test]
fn comparing_revisions_is_atomic_and_does_not_replace_the_task_cache() {
    use reviu_core::app::state::Comparison;
    let mut state = state_with_workspaces(&["a"]);
    let latest = "c".repeat(40);
    let base = "a".repeat(40);
    let past = "b".repeat(40);
    let task = diff_of(&["one.rs", "two.rs"], &latest);
    open_diff(&mut state, "a", task.clone());
    let initial_stats = state.workspaces[0].stats.clone();
    let request = match update(&mut state, Msg::ListRevisions).as_slice() {
        [Effect::LoadRevisions { request, .. }] => *request,
        other => panic!("missing history request {other:?}"),
    };
    let choice = Comparison::Range {
        base: CommitId::new(&base),
        head: Some(CommitId::new(&past)),
    };
    assert!(update(&mut state, Msg::SelectComparison(choice.clone())).is_empty());
    update(
        &mut state,
        Msg::RevisionsLoaded {
            request,
            result: Ok(vec![logged(&past), logged(&base)]),
        },
    );
    let select = |state: &mut AppState| match update(state, Msg::SelectComparison(choice.clone()))
        .as_slice()
    {
        [Effect::LoadComparison { request, .. }] => *request,
        other => panic!("missing comparison request {other:?}"),
    };
    let failed = select(&mut state);
    update(
        &mut state,
        Msg::DiffLoaded {
            request: failed,
            result: Err("missing revision".to_owned()),
        },
    );
    assert_eq!(open(&state).comparison, Comparison::Task);
    assert_eq!(open(&state).diff.ready().expect("task").as_ref(), &task);
    let request = select(&mut state);
    let mut historical = diff_of(&["old.rs"], &past);
    historical.range.base = CommitId::new(&base);
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(historical.clone()),
        },
    );
    assert_eq!(open(&state).comparison, choice);
    assert_eq!(
        open(&state).diff.ready().expect("range").as_ref(),
        &historical
    );
    assert_eq!(state.workspaces[0].stats, initial_stats);
    assert_eq!(state.workspaces[0].workspace.head.commit.as_str(), latest);
    let retry = update(&mut state, Msg::Reload);
    let [Effect::LoadComparison { request, .. }] = retry.as_slice() else {
        panic!("reload lost comparison")
    };
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    update(
        &mut state,
        Msg::DiffLoaded {
            request: *request,
            result: Ok(historical),
        },
    );
    assert_eq!(open(&state).comparison, Comparison::Task);
    assert_eq!(
        open(&state)
            .diff
            .ready()
            .expect("full task restored")
            .as_ref(),
        &task
    );
}

#[test]
fn since_review_rejects_missing_or_synthetic_last_review() {
    use reviu_core::app::state::Comparison;
    let latest = "c".repeat(40);
    let base = "d".repeat(40);
    let task = diff_of(&["one.rs"], &latest);

    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", task.clone());
    let choice = Comparison::SinceReview {
        base: CommitId::new(&base),
        mark: ReviewMark::Reviewed,
    };
    assert!(update(&mut state, Msg::SelectComparison(choice)).is_empty());
    assert_eq!(open(&state).comparison, Comparison::Task);
    assert_eq!(open(&state).diff.ready().expect("task").as_ref(), &task);
    assert!(
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.error && notice.text.contains("revisión"))
    );

    let synthetic = "worktree:abc:123";
    let mut state = state_with_entries(vec![WorkspaceEntry {
        review: WorkspaceReview {
            reviewed_at: Some(CommitId::new(synthetic)),
            ..WorkspaceReview::default()
        },
        ..entry("a")
    }]);
    open_diff(&mut state, "a", task.clone());
    let choice = Comparison::SinceReview {
        base: CommitId::new(synthetic),
        mark: ReviewMark::Reviewed,
    };
    assert!(update(&mut state, Msg::SelectComparison(choice)).is_empty());
    assert_eq!(open(&state).comparison, Comparison::Task);
    assert_eq!(open(&state).diff.ready().expect("task").as_ref(), &task);
}

#[test]
fn late_history_replies_do_not_change_the_active_workspace() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    let first = match update(&mut state, Msg::ListRevisions).as_slice() {
        [Effect::LoadRevisions { request, .. }] => *request,
        other => panic!("missing first history request {other:?}"),
    };
    let second = match update(&mut state, Msg::ListRevisions).as_slice() {
        [Effect::LoadRevisions { request, .. }] => *request,
        other => panic!("missing second history request {other:?}"),
    };
    assert_ne!(first, second);

    let older = logged(&"a".repeat(40));
    update(
        &mut state,
        Msg::RevisionsLoaded {
            request: first,
            result: Ok(vec![older]),
        },
    );
    assert!(open(&state).revisions.is_loading());

    let newer = logged(&"b".repeat(40));
    update(
        &mut state,
        Msg::RevisionsLoaded {
            request: second,
            result: Ok(vec![newer.clone()]),
        },
    );
    assert_eq!(open(&state).revisions, Load::Ready(vec![newer]));
    assert_eq!(open(&state).revisions_request, None);

    let third = match update(&mut state, Msg::ListRevisions).as_slice() {
        [Effect::LoadRevisions { request, .. }] => *request,
        other => panic!("missing third history request {other:?}"),
    };
    update(&mut state, Msg::GoHome);
    update(
        &mut state,
        Msg::RevisionsLoaded {
            request: third,
            result: Err("late".to_string()),
        },
    );
    assert!(state.notice.is_none());

    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert_eq!(open(&state).revisions, Load::Idle);
    assert_eq!(open(&state).revisions_request, None);

    let failed = match update(&mut state, Msg::ListRevisions).as_slice() {
        [Effect::LoadRevisions { request, .. }] => *request,
        other => panic!("missing failing history request {other:?}"),
    };
    update(
        &mut state,
        Msg::RevisionsLoaded {
            request: failed,
            result: Err("history down".to_string()),
        },
    );
    assert!(
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.error && notice.text.contains("historial"))
    );
    assert!(
        matches!(
            update(
                &mut state,
                Msg::SelectComparison(reviu_core::app::state::Comparison::Task)
            )
            .as_slice(),
            [Effect::LoadDiff { .. }]
        ),
        "history failure must not block returning to the full task"
    );
}

#[test]
fn historical_comparison_accepts_drafts_matching_the_displayed_range() {
    use reviu_core::app::state::Comparison;
    let latest = "c".repeat(40);
    let base = "a".repeat(40);
    let past = "b".repeat(40);
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["src/a.rs"], &latest));
    let history = match update(&mut state, Msg::ListRevisions).as_slice() {
        [Effect::LoadRevisions { request, .. }] => *request,
        other => panic!("missing history request {other:?}"),
    };
    update(
        &mut state,
        Msg::RevisionsLoaded {
            request: history,
            result: Ok(vec![logged(&past), logged(&base)]),
        },
    );
    let choice = Comparison::Range {
        base: CommitId::new(&base),
        head: Some(CommitId::new(&past)),
    };
    let request = match update(&mut state, Msg::SelectComparison(choice.clone())).as_slice() {
        [Effect::LoadComparison { request, .. }] => *request,
        other => panic!("missing comparison request {other:?}"),
    };
    let mut historical = diff_of(&["src/a.rs"], &past);
    historical.range.base = CommitId::new(&base);
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(historical),
        },
    );
    assert_eq!(open(&state).comparison, choice);

    let effects = update(
        &mut state,
        Msg::AddFileDraft {
            id: "draft-historical".to_string(),
            workspace: "a".to_string(),
            base: CommitId::new(&base),
            head: CommitId::new(&past),
            path: RepoPath::new("src/a.rs"),
            body: "historical note".to_string(),
        },
    );
    assert_eq!(effects.len(), 1);
    assert!(
        state.workspaces[0]
            .review
            .drafts
            .iter()
            .any(|draft| draft.id == "draft-historical")
    );

    assert!(
        update(
            &mut state,
            Msg::AddFileDraft {
                id: "draft-stale".to_string(),
                workspace: "a".to_string(),
                base: CommitId::new(&base),
                head: CommitId::new(&latest),
                path: RepoPath::new("src/a.rs"),
                body: "stale".to_string(),
            },
        )
        .is_empty()
    );
}

#[test]
fn returning_to_task_restores_selection_by_path_after_a_range() {
    use reviu_core::app::state::Comparison;
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["one.rs", "two.rs"], "current"));
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    let base = CommitId::new("a".repeat(40));
    state.workspaces[0].review.reviewed_at = Some(base.clone());
    update(
        &mut state,
        Msg::SelectComparison(Comparison::SinceReview {
            base: base.clone(),
            mark: ReviewMark::Reviewed,
        }),
    );
    let request = open(&state).request;
    let mut diff = diff_of(&["one.rs"], "current");
    diff.range.base = base;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
    assert!(open(&state).selected.is_empty());
    let mut at_home = state.clone();
    update(&mut at_home, Msg::GoHome);
    update(&mut at_home, Msg::Reload);
    let mut entries = at_home.workspaces.clone();
    entries.extend(["b", "c", "d", "e", "f", "g", "h", "i"].map(entry));
    let effects = update(&mut at_home, Msg::RepoLoaded(Ok((repo(), entries))));
    for (workspace, request) in stats_requests(&effects) {
        update(
            &mut at_home,
            Msg::StatsLoaded {
                workspace,
                request,
                result: Ok(diff_of(&["one.rs", "two.rs"], "current")),
            },
        );
    }
    update(&mut at_home, Msg::OpenWorkspace("a".to_string()));
    assert!(open(&at_home).selected.contains(&1));
    update(&mut state, Msg::SelectComparison(Comparison::Task));
    update(&mut state, Msg::ListRevisions);
    let history = open(&state).revisions_request.expect("pending list");
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff_of(&["two.rs", "one.rs"], "refreshed")),
        },
    );
    assert_eq!(
        open(&state).selected.iter().copied().collect::<Vec<_>>(),
        [0]
    );
    assert_eq!(open(&state).revisions_request, Some(history));
    update(
        &mut state,
        Msg::RevisionsLoaded {
            request: history,
            result: Ok(vec![]),
        },
    );
    assert_eq!(open(&state).revisions, Load::Ready(vec![]));
}

#[test]
fn home_reload_keeps_pending_comparison_paired_with_its_request() {
    use reviu_core::app::state::Comparison;
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["one.rs"], "current"));
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::Reload);
    update(&mut state, Msg::OpenWorkspace("a".into()));
    let base = CommitId::new("a".repeat(40));
    state.workspaces[0].review.reviewed_at = Some(base.clone());
    let choice = Comparison::SinceReview {
        base: base.clone(),
        mark: ReviewMark::Reviewed,
    };
    update(&mut state, Msg::SelectComparison(choice.clone()));
    let before = open(&state).request;
    let entries = state.workspaces.clone();
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    let after = open(&state).request;
    assert_ne!(before, after);
    assert_eq!(open(&state).pending_comparison.as_ref(), Some(&choice));
    assert!(effects.iter().any(
        |e| matches!(e, Effect::LoadComparison {request,base:id,..} if *request==after && id==&base)
    ));
}

#[test]
fn historical_review_targets_the_visible_head_and_invalidates_old_navigation() {
    use reviu_core::app::state::Comparison;
    let mut state = state_with_workspaces(&["a"]);
    let past = "b".repeat(40);
    let base = "a".repeat(40);
    let current = "c".repeat(40);
    open_diff(&mut state, "a", diff_of(&["one.rs", "two.rs"], &current));
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    let old_rows = open(&state).rows.clone();
    assert!(open(&state).scroll_to.is_some());
    let [Effect::LoadRevisions { request, .. }] = update(&mut state, Msg::ListRevisions)[..] else {
        panic!("missing history")
    };
    update(
        &mut state,
        Msg::RevisionsLoaded {
            request,
            result: Ok(vec![logged(&past), logged(&base)]),
        },
    );
    update(
        &mut state,
        Msg::SelectComparison(Comparison::Range {
            base: CommitId::new(&base),
            head: Some(CommitId::new(&past)),
        }),
    );
    let request = open(&state).request;
    let mut historical = diff_of(&["one.rs", "two.rs"], &past);
    historical.range.base = CommitId::new(&base);
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(historical),
        },
    );
    assert!(open(&state).scroll_to.is_none());
    assert!(!Arc::ptr_eq(&old_rows, &open(&state).rows));
    update(&mut state, Msg::ToggleDisplayedReview);
    let entry = &state.workspaces[0];
    assert_eq!(entry.review.reviewed_at, Some(CommitId::new(&past)));
    assert_eq!(entry.workspace.head.commit.as_str(), current);
    assert_eq!(
        entry.review.status(&entry.workspace.head.commit),
        ReviewStatus::NewChanges
    );
    assert!(
        palette_items(&state, "")
            .iter()
            .any(|item| item.command == PaletteCommand::ToggleReviewed
                && item.title == "Quitar la marca de revisada")
    );
    update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".into(),
            reviewed: true,
        },
    );
    assert_eq!(
        state.workspaces[0].review.reviewed_at,
        Some(CommitId::new(&current))
    );
}

#[test]
fn failed_cold_open_cannot_mark_an_undisplayed_revision_reviewed() {
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::OpenWorkspace("a".into()));
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Err("missing".into()),
        },
    );
    assert!(update(&mut state, Msg::ToggleDisplayedReview).is_empty());
    assert!(state.workspaces[0].review.reviewed_at.is_none());
    assert!(
        !palette_items(&state, "")
            .iter()
            .any(|item| item.command == PaletteCommand::ToggleReviewed)
    );
    assert!(
        !update(
            &mut state,
            Msg::SetReviewed {
                workspace: "a".into(),
                reviewed: true
            }
        )
        .is_empty()
    );
}

#[test]
fn stack_discovery_keeps_the_task_until_confirmation_and_rejects_late_replies() {
    use reviu_core::app::stack::{Stack, StackLevel};
    use reviu_core::app::state::Comparison;
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "current"));
    let request = open(&state).request;
    let stack = Stack {
        checkout: CommitId::new("current"),
        current: 2,
        levels: ["base", "auth", "api"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| StackLevel {
                commit: CommitId::new(name),
                label: name.into(),
                description: String::new(),
                refs: Vec::new(),
                parent: index.checked_sub(1),
                branch: false,
            })
            .collect(),
    };
    let reply = Msg::StackLoaded {
        request,
        stack: Some(stack),
    };
    assert!(update(&mut state, reply.clone()).is_empty());
    assert_eq!(open(&state).comparison, Comparison::Task);
    let select = Msg::SelectComparison(Comparison::Range {
        base: CommitId::new("auth"),
        head: None,
    });
    let mut refresh = state.clone();
    update(&mut refresh, Msg::Reload);
    let next = open(&refresh).request;
    assert!(open(&refresh).stack.is_none());
    assert!(open(&refresh).diff.ready().is_some());
    assert!(update(&mut refresh, select.clone()).is_empty());
    assert_eq!(open(&refresh).request, next);
    update(
        &mut refresh,
        Msg::DiffLoaded {
            request: next,
            result: Ok(diff_of(&["b.rs"], "rebased")),
        },
    );
    assert!(open(&refresh).stack.is_none());
    assert!(update(&mut refresh, select.clone()).is_empty());
    let Msg::StackLoaded { stack, .. } = reply.clone() else {
        unreachable!()
    };
    update(
        &mut refresh,
        Msg::StackLoaded {
            request: next,
            stack,
        },
    );
    assert!(open(&refresh).stack.is_none());
    assert!(
        matches!(update(&mut state,select.clone()).as_slice(),[Effect::LoadComparison {base,head:None,..}] if base.as_str()=="auth")
    );
    assert_eq!(open(&state).comparison, Comparison::Task);
    update(&mut state, Msg::GoHome);
    open_diff(&mut state, "b", diff_of(&["b.rs"], "other"));
    update(&mut state, reply);
    assert!(open(&state).stack.is_none());
    assert!(update(&mut state, select).is_empty());
}

#[test]
fn refreshing_a_task_preserves_picker_history_requested_during_the_refresh() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["one.rs"], "before"));
    update(&mut state, Msg::Reload);
    let refresh = open(&state).request;
    update(&mut state, Msg::ListRevisions);
    let request = open(&state).revisions_request.expect("list");
    let revisions = vec![logged("after")];
    update(
        &mut state,
        Msg::RevisionsLoaded {
            request,
            result: Ok(revisions.clone()),
        },
    );
    update(
        &mut state,
        Msg::DiffLoaded {
            request: refresh,
            result: Ok(diff_of(&["one.rs"], "after")),
        },
    );
    assert_eq!(open(&state).revisions, Load::Ready(revisions));
}

#[test]
fn refresh_workspaces_does_not_churn_dirty_git_synthetic_head() {
    let mut listed_entry = entry("a");
    listed_entry.workspace.head.commit = CommitId::new("abc123");
    let mut state = state_with_entries(vec![listed_entry]);
    let synthetic = CommitId::new("worktree:abc123:0123456789abcdef");
    state.workspaces[0].workspace.head.commit = synthetic.clone();
    let diff = diff_of(&["a.rs"], synthetic.as_str());
    state.workspaces[0].stats = Load::Ready(DiffStats::of(&diff));
    let before = state.clone();

    let listed = vec![WorkspaceEntry {
        workspace: ws("a", "abc123"),
        review: WorkspaceReview {
            hidden: true,
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Failed("stale".to_string()),
    }];
    assert_eq!(refresh_workspaces(&mut state, &repo(), listed), None);
    assert_eq!(state, before);
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("worktree:abc123:0123456789abcdef")
    );
}

#[test]
fn refresh_workspaces_loads_stats_only_for_new_entries_and_prunes_removed_ones() {
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    let effects = refresh_workspaces(
        &mut state,
        &repo(),
        vec![entry("default"), entry("a"), entry("c")],
    )
    .expect("listing change");
    let names: Vec<&str> = state
        .workspaces
        .iter()
        .map(|entry| entry.workspace.name.as_str())
        .collect();
    assert_eq!(names, vec!["a", "c", "default"]);
    assert_eq!(
        stats_requests(&effects),
        vec![("c".to_string(), 3), ("default".to_string(), 4)]
    );

    let diff_a = diff_of(&["a.rs"], "a-new");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: 1,
            result: Ok(diff_a.clone()),
        },
    );
    assert_eq!(
        state.workspaces[0].stats,
        Load::Ready(DiffStats::of(&diff_a))
    );

    let before = state.clone();
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "b".to_string(),
            request: 2,
            result: Ok(diff_of(&["b.rs"], "b-new")),
        },
    );
    assert_eq!(state, before);
}

#[test]
fn refresh_workspaces_ignores_listing_during_pending_manual_reload() {
    let mut state = state_with_entries(vec![entry("a")]);
    update(&mut state, Msg::Reload);
    let before = state.clone();
    assert_eq!(
        refresh_workspaces(&mut state, &repo(), vec![entry("a"), entry("b")]),
        None
    );
    assert_eq!(state, before);
}

#[test]
fn refresh_workspaces_ignores_listing_for_another_repo() {
    let mut state = state_with_entries(vec![entry("a")]);
    let before = state.clone();
    let other = Repo {
        root: PathBuf::from("/other"),
        name: "other".to_string(),
    };
    assert_eq!(
        refresh_workspaces(&mut state, &other, vec![entry("b")]),
        None
    );
    assert_eq!(state, before);
}

#[test]
fn refresh_workspaces_preserves_in_memory_review_errors_threads_and_stats() {
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    let review = WorkspaceReview {
        reviewed_at: Some(CommitId::new("reviewed")),
        hidden: true,
        seen: BTreeMap::from([(RepoPath::new("a.rs"), SeenMark::Legacy(11))]),
        drafts: vec![Comment {
            id: "draft-1".to_string(),
            target: Target::File(RepoPath::new("a.rs")),
            body: "pending note".to_string(),
            reply_to: None,
            made_at: CommitId::new("reviewed"),
        }],
        ..WorkspaceReview::default()
    };
    let threads = vec![ThreadInfo {
        id: "thread-1".to_string(),
        title: "Agent".to_string(),
        working: true,
        awaiting_user: false,
        url: "https://example.test/thread-1".to_string(),
        updated_at: "2026-12-15T20:00:00Z".to_string(),
        here: true,
    }];
    let old_stats = Load::Ready(DiffStats {
        files: 1,
        additions: 2,
        deletions: 3,
    });
    state.workspaces[0].review = review.clone();
    state.workspaces[0].review_error = Some("review read failed".to_string());
    state.workspaces[0].threads = threads.clone();
    state.workspaces[0].stats = old_stats.clone();
    let old_b_review = state.workspaces[1].review.clone();

    let listed = vec![
        WorkspaceEntry {
            workspace: ws("a", "new-head"),
            review: WorkspaceReview::default(),
            review_error: Some("listed error".to_string()),
            threads: Vec::new(),
            stats: Load::Failed("listed stats".to_string()),
        },
        WorkspaceEntry {
            workspace: ws("b", "b-head"),
            review: WorkspaceReview {
                hidden: true,
                ..WorkspaceReview::default()
            },
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
    ];
    let effects = refresh_workspaces(&mut state, &repo(), listed).expect("listing change");
    assert_eq!(stats_requests(&effects), vec![("a".to_string(), 3)]);
    assert!(
        effects
            .iter()
            .all(|effect| !matches!(effect, Effect::SaveReview { .. }))
    );
    let entry_a = &state.workspaces[0];
    assert_eq!(entry_a.workspace.head.commit, CommitId::new("new-head"));
    assert_eq!(entry_a.review, review);
    assert_eq!(entry_a.review_error.as_deref(), Some("review read failed"));
    assert_eq!(entry_a.threads, threads);
    assert_eq!(entry_a.stats, old_stats);
    assert_eq!(state.workspaces[1].review, old_b_review);
}

#[test]
fn refresh_workspaces_preserves_open_view_filter_selection_and_displayed_head() {
    let mut state = state_with_entries(vec![entry("a")]);
    let displayed = diff_of(&["src/a.rs", "src/b.rs"], "displayed-head");
    open_diff(&mut state, "a", displayed);
    update(&mut state, Msg::SetFilter("b.rs".to_string()));
    update(&mut state, Msg::ToggleCollapsed(0));
    update(&mut state, Msg::ToggleDir(RepoPath::new("src".to_string())));
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    let open_before = open(&state).clone();
    let listed = vec![
        WorkspaceEntry {
            workspace: ws("a", "new-head"),
            review: WorkspaceReview {
                hidden: true,
                ..WorkspaceReview::default()
            },
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
        entry("b"),
    ];
    let effects = refresh_workspaces(&mut state, &repo(), listed).expect("listing change");
    assert_eq!(open(&state), &open_before);
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".to_string(),
            tab: Tab::Code,
        }
    );
    let entry_a = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == "a")
        .expect("a");
    assert_eq!(
        entry_a.workspace.head.commit,
        CommitId::new("displayed-head")
    );
    assert!(!entry_a.review.hidden);
    assert_eq!(stats_requests(&effects), vec![("b".to_string(), 2)]);
}

#[test]
fn refresh_workspaces_schedules_stats_for_changed_active_historical_view() {
    use reviu_core::app::state::Comparison;
    let mut state = state_with_entries(vec![entry("a")]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "head-1"));
    let comparison = Comparison::Range {
        base: CommitId::new("base"),
        head: Some(CommitId::new("head-1")),
    };
    state.open.as_mut().expect("open").comparison = comparison.clone();
    let listed = vec![WorkspaceEntry {
        workspace: ws("a", "head-2"),
        ..entry("a")
    }];
    let effects = refresh_workspaces(&mut state, &repo(), listed).expect("listing change");
    assert_eq!(stats_requests(&effects), vec![("a".to_string(), 2)]);
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("head-2")
    );
    assert_eq!(open(&state).comparison, comparison);
}

#[test]
fn refresh_workspaces_path_replacement_returns_home_and_evicts_cached_view() {
    use reviu_core::app::state::Comparison;
    let mut state = state_with_entries(vec![entry("a")]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "head-1"));
    state.open.as_mut().expect("open").comparison = Comparison::Range {
        base: CommitId::new("base"),
        head: Some(CommitId::new("head-1")),
    };
    let first = refresh_workspaces(
        &mut state,
        &repo(),
        vec![WorkspaceEntry {
            workspace: ws("a", "head-2"),
            ..entry("a")
        }],
    )
    .expect("head change");
    let (_, request) = stats_requests(&first)[0].clone();
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request,
            result: Ok(diff_of(&["cached.rs"], "head-2")),
        },
    );
    state.open.as_mut().expect("open").comparison = Comparison::Task;

    let mut replaced = entry("a");
    replaced.workspace.path = PathBuf::from("/repo/a-renamed");
    let effects = refresh_workspaces(&mut state, &repo(), vec![replaced]).expect("replacement");
    assert_eq!(state.route, Route::Home);
    assert!(state.open.is_none());
    assert_eq!(
        state.workspaces[0].workspace.path,
        PathBuf::from("/repo/a-renamed")
    );
    assert_eq!(stats_requests(&effects), vec![("a".to_string(), 3)]);
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert!(open(&state).diff.is_loading());
}

#[test]
fn refresh_workspaces_discards_stale_stats_and_preserves_unchanged_requests() {
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    let listed = vec![
        WorkspaceEntry {
            workspace: ws("a", "a-new"),
            ..entry("a")
        },
        entry("b"),
    ];
    let effects = refresh_workspaces(&mut state, &repo(), listed).expect("changed a");
    assert_eq!(stats_requests(&effects), vec![("a".to_string(), 3)]);

    let before = state.clone();
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: 1,
            result: Ok(diff_of(&["old.rs"], "old-head")),
        },
    );
    assert_eq!(state, before);

    let newer = diff_of(&["new.rs"], "a-new");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: 3,
            result: Ok(newer.clone()),
        },
    );
    assert_eq!(
        state.workspaces[0].stats,
        Load::Ready(DiffStats::of(&newer))
    );
    let diff_b = diff_of(&["b.rs"], "b-new");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "b".to_string(),
            request: 2,
            result: Ok(diff_b.clone()),
        },
    );
    assert_eq!(
        state.workspaces[1].stats,
        Load::Ready(DiffStats::of(&diff_b))
    );
}

#[test]
fn folded_files_start_collapsed_expand_once_and_refresh_keeps_them_open() {
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::SetApart(false));
    let folded = RepoPath::new("src/a.test.ts");
    open_diff(
        &mut state,
        "a",
        diff_of(&["src/a.test.ts", "src/main.rs"], "a-head"),
    );
    assert!(!open(&state).collapsed.contains(&folded));
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Test,
            hidden: true,
        },
    );
    let workspace = open(&state);
    assert!(workspace.collapsed.contains(&folded));
    assert!(!workspace.collapsed.contains(&RepoPath::new("src/main.rs")));
    assert_eq!(workspace.rows.row_of_file(0), Some(0));
    assert_eq!(workspace.rows.row_of_file(1), Some(1));

    update(&mut state, Msg::ToggleCollapsed(0));
    let workspace = open(&state);
    assert!(!workspace.collapsed.contains(&folded));
    let main_row = workspace.rows.row_of_file(1).expect("main file row");
    assert!(main_row > 1, "folded file stayed collapsed after toggle");

    let request = workspace.request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff_of(&["src/a.test.ts", "src/main.rs"], "a-head")),
        },
    );
    let workspace = open(&state);
    assert!(!workspace.collapsed.contains(&folded));
    assert_eq!(workspace.rows.row_of_file(1), Some(main_row));

    let new_folded = RepoPath::new("src/b.spec.ts");
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff_of(
                &["src/a.test.ts", "src/b.spec.ts", "src/main.rs"],
                "a-head",
            )),
        },
    );
    let workspace = open(&state);
    assert!(!workspace.collapsed.contains(&folded));
    assert!(workspace.collapsed.contains(&new_folded));

    update(&mut state, Msg::SetApart(true));
    assert_eq!(hidden_files(&state), 2);
    assert_eq!(open(&state).rows.row_of_file(0), None);
    update(&mut state, Msg::SetApart(false));
    let workspace = open(&state);
    assert!(
        workspace
            .collapsed
            .contains(&RepoPath::new("src/a.test.ts"))
    );
    assert!(workspace.collapsed.contains(&new_folded));
    assert_eq!(hidden_files(&state), 0);
}

fn loaded_with_stats(workspaces: &[(&str, &[&str])]) -> AppState {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let entries = workspaces.iter().map(|(name, _)| entry(name)).collect();
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    for (name, request) in stats_requests(&effects) {
        let (_, files) = workspaces
            .iter()
            .find(|(listed, _)| *listed == name)
            .expect("a listed workspace");
        let head = format!("{name}-head");
        update(
            &mut state,
            Msg::StatsLoaded {
                workspace: name,
                request,
                result: Ok(diff_of(files, &head)),
            },
        );
    }
    state.settings.hide_empty = true;
    state
}

fn moved(name: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: ws(name, &format!("{name}-moved")),
        ..entry(name)
    }
}

fn shown(state: &AppState) -> Vec<String> {
    reviu_core::app::view::sidebar(state)
        .into_iter()
        .find(|project| project.live)
        .expect("a live project")
        .rows
        .into_iter()
        .map(|item| item.name)
        .collect()
}

#[test]
fn a_recovery_workspace_never_hides_behind_remembered_empty_stats() {
    let mut state = loaded_with_stats(&[("a", &[]), ("b", &["b.rs"])]);
    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a"), entry("b")]))),
    );
    let mut entries = vec![entry("b")];
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");

    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));

    assert_eq!(shown(&state), ["b", "a"]);
}

#[test]
fn an_open_workspace_whose_checkout_moved_gets_no_fallback() {
    let mut state = loaded_with_stats(&[("a", &[]), ("b", &["b.rs"])]);
    open_diff(&mut state, "a", diff_of(&[], "a-head"));

    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![moved("a"), entry("b")]))),
    );

    let open_entry = &state.workspaces[0];
    assert_eq!(open_entry.workspace.head.commit, CommitId::new("a-head"));
    assert_eq!(state.known_stats(&repo().root, open_entry), None);
}

#[test]
fn a_head_moved_by_a_poll_gets_no_fallback_on_the_next_reload() {
    let mut state = loaded_with_stats(&[("a", &[]), ("b", &["b.rs"])]);
    refresh_workspaces(&mut state, &repo(), vec![moved("a"), entry("b")]);

    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![moved("a"), entry("b")]))),
    );

    assert_eq!(state.known_stats(&repo().root, &state.workspaces[0]), None);
}

#[test]
fn a_read_that_lands_before_the_open_diff_refreshes_is_remembered_under_its_own_head() {
    use reviu_core::app::state::Comparison;
    let mut state = loaded_with_stats(&[("a", &["a.rs"]), ("b", &["b.rs"])]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    // A historical view lets the poll read the moved head's stats; back on
    // the task, the open diff still shows the old head when the read lands.
    state.open.as_mut().expect("open").comparison = Comparison::Range {
        base: CommitId::new("base"),
        head: Some(CommitId::new("a-head")),
    };
    let effects = refresh_workspaces(&mut state, &repo(), vec![moved("a"), entry("b")])
        .expect("a refresh of the live repository");
    let (workspace, request) = stats_requests(&effects)
        .into_iter()
        .find(|(name, _)| name == "a")
        .expect("a stats read for the moved workspace");
    state.open.as_mut().expect("open").comparison = Comparison::Task;
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace,
            request,
            result: Ok(diff_of(&[], "a-moved")),
        },
    );

    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a"), entry("b")]))),
    );

    let listed = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == "a")
        .expect("a listed workspace");
    assert_eq!(state.known_stats(&repo().root, listed), None);
}

#[test]
fn reopening_a_cached_diff_does_not_undo_a_failed_read() {
    let mut state = loaded_with_stats(&[("a", &[]), ("b", &["b.rs"])]);
    open_diff(&mut state, "a", diff_of(&[], "a-head"));
    update(&mut state, Msg::GoHome);
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a"), entry("b")]))),
    );
    let (workspace, request) = stats_requests(&effects)
        .into_iter()
        .find(|(name, _)| name == "a")
        .expect("a stats read for the retained task");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace,
            request,
            result: Err("jj failed".into()),
        },
    );
    update(&mut state, Msg::OpenWorkspace("a".into()));
    update(&mut state, Msg::GoHome);

    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a"), entry("b")]))),
    );

    let listed = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == "a")
        .expect("a listed workspace");
    assert_eq!(state.known_stats(&repo().root, listed), None);
}

fn read_from_worktree(files: &[&str]) -> AppState {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry("a")]))));
    let (workspace, request) = stats_requests(&effects).remove(0);
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace,
            request,
            result: Ok(diff_of(files, "worktree:a-head:00000000000000ff")),
        },
    );
    update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry("a")]))));
    state
}

#[test]
fn an_empty_read_of_a_dirty_git_worktree_never_hides_it_on_the_next_listing() {
    let state = read_from_worktree(&[]);

    assert_eq!(state.known_stats(&repo().root, &state.workspaces[0]), None);
}

#[test]
fn a_dirty_git_worktree_with_changes_keeps_its_counts_on_the_next_listing() {
    let state = read_from_worktree(&["a.rs"]);

    assert_eq!(
        state
            .known_stats(&repo().root, &state.workspaces[0])
            .map(|stats| stats.files),
        Some(1)
    );
}

fn poll_with_recovery(state: &mut AppState, mut listed: Vec<WorkspaceEntry>) -> Vec<Effect> {
    state.retain_compositions(&mut listed, |workspace| workspace.name == "a");
    refresh_workspaces(state, &repo(), listed).unwrap_or_default()
}

#[test]
fn a_checkout_back_from_recovery_before_its_first_read_gets_a_tracked_read() {
    let mut state = state_with_workspaces(&["a", "b"]);
    state.settings.hide_empty = true;
    poll_with_recovery(&mut state, vec![entry("b")]);

    let effects = poll_with_recovery(&mut state, vec![entry("a"), entry("b")]);

    let (workspace, request) = stats_requests(&effects)
        .into_iter()
        .find(|(name, _)| name == "a")
        .expect("a tracked stats read for the returned checkout");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace,
            request,
            result: Err("jj failed".into()),
        },
    );
    let returned = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == "a")
        .expect("the returned checkout");
    assert!(returned.stats.is_settled(), "a failed read settles it");
    assert!(shown(&state).contains(&"a".to_string()));
}

#[test]
fn hide_empty_keeps_a_recovery_entry_listed_even_after_an_empty_read() {
    let mut state = loaded_with_stats(&[("a", &[]), ("b", &["b.rs"])]);

    let mut entries = vec![entry("b")];
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");
    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));

    assert_eq!(shown(&state), ["b", "a"]);
    let home = reviu_core::app::view::home(&state);
    assert!(home.cards.iter().any(|card| card.name == "a"));
}

#[test]
fn settings_applied_before_started_are_not_read_again_and_hide_unread_rows_from_the_first_listing()
{
    let mut state = AppState::new();
    update(
        &mut state,
        Msg::SettingsLoaded(Ok(Settings {
            hide_empty: true,
            ..Settings::default()
        })),
    );

    let effects = update(
        &mut state,
        Msg::Started {
            cwd: PathBuf::from("/repo"),
        },
    );

    assert!(!effects.contains(&Effect::LoadSettings));
    assert!(state.settings.hide_empty);
    update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry("a")]))));
    assert!(
        shown(&state).is_empty(),
        "a is unread, so it is not listed yet"
    );
}

fn load_modified_test(state: &mut AppState, patch: &str, source: &str) {
    let mut diff = diff_of(&[], "a-head");
    diff.files = parse_git_patch(&format!(
        "diff --git a/a.test.ts b/a.test.ts\n--- a/a.test.ts\n+++ b/a.test.ts\n{patch}"
    ))
    .unwrap();
    update(state, Msg::OpenWorkspace("a".into()));
    let request = open(state).request;
    let effects = update(
        state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
    finish_modified_outline(state, source, effects);
}

fn finish_modified_outline(state: &mut AppState, source: &str, effects: Vec<Effect>) {
    use reviu_core::app::{context::expand, test_outline::Outline};

    for effect in effects {
        if let Effect::LoadContext {
            request,
            file,
            diff,
            whole: true,
            ..
        } = effect
        {
            update(
                state,
                Msg::OutlineLoaded {
                    request,
                    file,
                    outline: Outline::from_context(expand(&diff.files[file], 0, source).unwrap()),
                },
            );
        }
    }
}

fn long_test_patch(distance: usize) -> (String, String) {
    let before = "   before();\n".repeat(7);
    let between = "   between();\n".repeat(distance);
    let after = "   after();\n".repeat(7);
    let patch = format!(
        "@@ -2,{} +2,{} @@\n{before}+  first();\n{between}+  second();\n{after} }})\n",
        15 + distance,
        17 + distance
    );
    let source =
        format!("it('focused', () => {{\n{before}{between}{after}}})\n").replace("\n ", "\n");
    (patch, source)
}

#[test]
fn compact_test_gap_expansion_survives_a_workspace_switch() {
    use reviu_core::app::view::diff_target;

    let mut state = state_with_workspaces(&["a", "b"]);
    let (patch, source) = long_test_patch(5);
    load_modified_test(&mut state, &patch, &source);
    update(&mut state, Msg::ToggleTest(2));
    assert!(matches!(
        open(&state).rows.rows.get(3),
        Some(Row::TestGap { .. })
    ));
    expand_row(&mut state, 3, Msg::ExpandContext);
    assert_eq!(diff_target(&state, 3, Side::New).unwrap().line, 1);

    open_diff(&mut state, "b", diff_of(&["b.rs"], "b-head"));
    let effects = update(&mut state, Msg::OpenWorkspace("a".into()));
    finish_modified_outline(&mut state, &source, effects);
    assert_eq!(
        diff_target(&state, 3, Side::New).map(|target| target.line),
        Some(1)
    );
}

#[test]
fn compact_test_drag_cannot_cross_a_hidden_gap() {
    use reviu_core::app::view::{diff_target, range_target};

    let mut state = state_with_workspaces(&["a"]);
    let (patch, source) = long_test_patch(9);
    load_modified_test(&mut state, &patch, &source);
    update(&mut state, Msg::ToggleTest(2));
    let line_row = |state: &AppState, number| {
        (0..open(state).rows.rows.len())
            .find(|&row| {
                diff_target(state, row, Side::New).is_some_and(|target| target.line == number)
            })
            .unwrap()
    };
    let before = line_row(&state, 12);
    let after = line_row(&state, 16);
    assert!(range_target(&state, before, after, Side::New).is_none());
    assert!(range_target(&state, after, before, Side::New).is_none());
    expand_row(&mut state, before + 1, Msg::ExpandContext);
    assert_eq!(
        range_target(&state, before, line_row(&state, 16), Side::New)
            .unwrap()
            .line,
        16
    );
}

#[test]
fn an_open_test_can_show_just_its_changes_and_keep_draft_lines_visible() {
    use reviu_core::app::state::TestBody;
    use reviu_core::app::view::{RowView, diff_target, row_view};

    let (patch, source) = long_test_patch(5);
    let mut state = state_with_workspaces(&["a"]);
    load_modified_test(&mut state, &patch, &source);
    update(&mut state, Msg::ToggleTest(2));

    let visible_lines = |state: &AppState| {
        (3..open(state).rows.rows.len())
            .filter_map(|row| diff_target(state, row, Side::New).map(|target| target.line))
            .collect::<Vec<_>>()
    };
    let is_five_line_gap = |state: &AppState, row| {
        matches!(
            row_view(state, row),
            Some(RowView::HunkHeader {
                omitted: Some(5),
                ..
            })
        )
    };
    assert_eq!(visible_lines(&state), (6..=18).collect::<Vec<_>>());
    assert!(is_five_line_gap(&state, 3));
    let tail = open(&state).rows.rows.len() - 1;
    assert!(is_five_line_gap(&state, tail));
    assert_eq!(tail, 17, "the changes share one visible run");
    assert!(expand_row(&mut state, tail, Msg::ExpandContext).is_empty());
    assert_eq!(visible_lines(&state), (6..=23).collect::<Vec<_>>());

    let focused = open(&state).rows.clone();
    update(&mut state, Msg::SetTestBody(TestBody::Full));
    assert_eq!(visible_lines(&state), (1..=23).collect::<Vec<_>>());
    let diff = open(&state).diff.ready().unwrap();
    assert_eq!(
        open(&state)
            .rows
            .restore_after_rebuild(&focused, diff, 7)
            .unwrap()
            .row,
        11
    );
    update(
        &mut state,
        Msg::AddDraft {
            workspace: "a".into(),
            id: "untouched".into(),
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
            path: RepoPath::new("a.test.ts"),
            side: Side::Old,
            start: 1,
            end: 1,
            body: "Check".into(),
        },
    );
    assert_eq!(state.workspaces[0].review.drafts.len(), 1);
    update(&mut state, Msg::SetTestBody(TestBody::Changes));
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert_eq!(
        visible_lines(&state),
        (1..=4).chain(6..=23).collect::<Vec<_>>()
    );
    assert_eq!(diff_target(&state, 3, Side::Old).unwrap().line, 1);
}

#[test]
fn blank_lines_belong_to_adjacent_tests_without_changing_their_anchors() {
    use reviu_core::app::state::TestBody;
    use reviu_core::app::view::{RowView, diff_target, row_view};
    use reviu_core::domain::diff::LineKind;

    let source = "// header\n\n \t\nit('a', () => {\n  old();\n})\n   \n\nit('b', oldFn)\n";
    let body = " \n- \t\n+  \n it('a', () => {\n-  old();\n+  new();\n })\n-   \n+    \n \n-it('b', oldFn)\n+it('b', newFn)\n";
    for (outside_patch, outside_source) in
        [("", ""), ("-let x = 1;\n+let x = 2;\n", "let x = 1;\n")]
    {
        let len = 8 + u32::from(!outside_patch.is_empty());
        let mut state = state_with_workspaces(&["a"]);
        load_modified_test(
            &mut state,
            &format!("@@ -2,{len} +2,{len} @@\n{body}{outside_patch}"),
            &format!("{source}{outside_source}"),
        );
        let tests = (2..open(&state).rows.rows.len())
            .filter_map(|row| match row_view(&state, row)? {
                RowView::Test { title, .. } => Some(title),
                _ => None,
            })
            .collect::<Vec<_>>();
        if outside_patch.is_empty() {
            assert_eq!(tests, ["a", "b"]);
        } else {
            assert_eq!(tests, ["a", "b", "Fuera de los tests"]);
        }
        let outline = open(&state)
            .rows
            .file(open(&state).diff.ready().unwrap(), 0)
            .unwrap();
        let a = &outline.hunks[0].lines;
        assert_eq!(a.iter().filter(|l| l.kind == LineKind::Added).count(), 3);
        assert_eq!(a.iter().filter(|l| l.kind == LineKind::Removed).count(), 3);

        update(&mut state, Msg::ToggleTest(2));
        for mode in [TestBody::Changes, TestBody::Full] {
            update(&mut state, Msg::SetTestBody(mode));
            for side in [Side::Old, Side::New] {
                let lines = (3..open(&state).rows.rows.len())
                    .filter_map(|row| diff_target(&state, row, side).map(|target| target.line))
                    .collect::<Vec<_>>();
                assert_eq!(lines, (2..=8).collect::<Vec<_>>(), "{mode:?} {side:?}");
            }
        }
    }
}

#[test]
fn a_shared_blank_uses_the_new_test_owner_for_drafts_on_either_side() {
    use reviu_core::app::view::{RowView, diff_target, row_view};

    for (side, number) in [(Side::Old, 3), (Side::New, 4)] {
        let mut state = state_with_workspaces(&["a"]);
        load_modified_test(
            &mut state,
            "@@ -2,3 +2,4 @@\n-it('a', oldFn)\n+it('a', newFn)\n+it('x', fn)\n  \n it('b', fn)\n",
            "// header\nit('a', oldFn)\n \nit('b', fn)\n",
        );
        update(
            &mut state,
            Msg::AddDraft {
                workspace: "a".into(),
                id: "blank".into(),
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
                path: RepoPath::new("a.test.ts"),
                side,
                start: number,
                end: number,
                body: "Check the separator".into(),
            },
        );
        let tests = (2..open(&state).rows.rows.len())
            .filter_map(|row| match row_view(&state, row)? {
                RowView::Test { title, open, .. } => Some((title, open)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(tests, [("a".into(), false), ("x".into(), true)]);

        update(&mut state, Msg::ToggleTest(2));
        for (side, number) in [(Side::Old, 3), (Side::New, 4)] {
            let matching_rows = (3..open(&state).rows.rows.len())
                .filter(|&row| {
                    diff_target(&state, row, side).is_some_and(|target| target.line == number)
                })
                .count();
            assert_eq!(matching_rows, 1);
        }
    }
}

#[test]
fn a_renamed_test_dedents_shared_context_using_its_own_declaration() {
    use reviu_core::app::view::{RowView, row_view};

    let mut state = state_with_workspaces(&["a"]);
    load_modified_test(
        &mut state,
        "@@ -2,3 +2,3 @@\n-  it('old', () => {\n+  it('new', () => {\n     check();\n   })\n",
        "describe('suite', () => {\n  it('old', () => {\n    check();\n  })\n})\n",
    );
    update(&mut state, Msg::SetStripTestIndent(true));
    for title in ["new", "old"] {
        let header = (2..open(&state).rows.rows.len())
            .find(|&row| matches!(row_view(&state, row), Some(RowView::Test { title: name, .. }) if name == title))
            .unwrap();
        update(&mut state, Msg::ToggleTest(header));
        for (row, number, expected) in [(header + 2, 3, "  check();"), (header + 3, 4, "})")] {
            update(&mut state, Msg::SetLayout(DiffLayout::Unified));
            assert!(
                matches!(row_view(&state, row), Some(RowView::Line {text, old_no: Some(old), new_no: Some(new), ..})
                if text == expected && old == number && new == number),
                "{title}: {:?}",
                row_view(&state, row)
            );
            update(&mut state, Msg::SetLayout(DiffLayout::Split));
            assert!(
                matches!(row_view(&state, row), Some(RowView::SplitLine {left: Some(left), right: Some(right), ..})
                if left.text == expected && right.text == expected && left.no == number && right.no == number),
                "{title}: {:?}",
                row_view(&state, row)
            );
        }
        update(&mut state, Msg::ToggleTest(header));
    }
}

#[test]
fn test_indent_only_removes_the_common_whitespace_prefix() {
    use reviu_core::app::view::{RowView, row_view};

    let mut state = state_with_workspaces(&["a"]);
    load_modified_test(
        &mut state,
        "@@ -2,2 +2,4 @@\n   it('nested', () => {\n+\t  check(1);\n+ \t  check(2);\n   })\n",
        "describe('suite', () => {\n  it('nested', () => {\n  })\n})\n",
    );
    update(&mut state, Msg::ToggleTest(2));
    update(&mut state, Msg::SetStripTestIndent(true));
    for (row, expected, span) in [(4, "\t  check(1);", (4, 9)), (5, "   check(2);", (3, 8))] {
        let Some(RowView::Line {
            text,
            display_offset,
            ..
        }) = row_view(&state, row)
        else {
            panic!("expected a test body line at {row}");
        };
        assert_eq!(text, expected);
        assert_eq!(display_offset.span(4, 9), Some(span));
    }
}

#[test]
fn removing_test_indent_projects_text_and_spans_without_moving_targets() {
    use reviu_core::app::view::{RowView, diff_target, row_view};

    let mut state = state_with_workspaces(&["a"]);
    load_modified_test(
        &mut state,
        "@@ -2,3 +2,3 @@\n  it('nested', () => {\n- \treturn 1;\n+ \treturn 2;\n  })\n",
        "describe('suite', () => {\n it('nested', () => {\n \treturn 1;\n })\n})\n",
    );
    update(&mut state, Msg::ToggleTest(2));
    let before = diff_target(&state, 5, Side::New).unwrap();
    assert_eq!(before.line, 3);
    assert!(
        matches!(row_view(&state, 5), Some(RowView::Line {text, ..}) if text == " \treturn 2;")
    );

    update(&mut state, Msg::SetStripTestIndent(true));
    let Some(RowView::Line {
        text,
        display_offset,
        source_indent,
        new_no,
        ..
    }) = row_view(&state, 5)
    else {
        panic!("no added line in the open test");
    };
    assert_eq!(text, " return 2;");
    assert_eq!(source_indent.as_deref(), Some(" \t"));
    let (start, end) = display_offset.span(2, 8).unwrap();
    assert_eq!(&text[start..end], "return");
    assert_eq!(display_offset.span(0, 1), None);
    assert_eq!(new_no, Some(3));
    assert_eq!(diff_target(&state, 5, Side::New), Some(before));

    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert!(
        matches!(row_view(&state, 4), Some(RowView::SplitLine {left: Some(left), right: Some(right), ..})
        if left.no == 3 && left.text == " return 1;" && right.no == 3 && right.text == " return 2;")
    );

    update(&mut state, Msg::SetSimplifiedTests(false));
    assert!((0..open(&state).rows.rows.len()).any(|row| matches!(row_view(&state, row),
        Some(RowView::SplitLine {right: Some(right), ..}) if right.no == 3 && right.text == " \treturn 2;")));
}

#[test]
fn unchanged_sibling_draft_is_valid_and_reveal_reopens_its_test() {
    use reviu_core::app::view::{diff_target, drafts};
    use reviu_core::domain::review::Anchor;
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.drafts.push(Comment {
        id: "mine".into(),
        body: "Check".into(),
        reply_to: None,
        made_at: CommitId::new("a-head"),
        target: Target::Lines(Anchor {
            path: RepoPath::new("a.test.ts"),
            side: Side::New,
            start: 2,
            end: 2,
            excerpt: "it('a', fn)".into(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
    });
    load_modified_test(
        &mut state,
        "@@ -2,2 +2,2 @@\n it('a', fn)\n-it('b', fn)\n+it('c', fn)\n",
        "// header\nit('a', fn)\nit('b', fn)\n",
    );
    state.workspaces[0].review.drafts.push(Comment {
        id: "outside".into(),
        body: "Header".into(),
        reply_to: None,
        made_at: CommitId::new("a-head"),
        target: Target::Lines(Anchor {
            path: RepoPath::new("a.test.ts"),
            side: Side::Old,
            start: 1,
            end: 1,
            excerpt: "// header".into(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
    });
    assert!(drafts(&state).iter().all(|draft| !draft.outdated));
    assert_eq!(diff_target(&state, 3, Side::New).unwrap().line, 2);
    update(&mut state, Msg::ToggleTest(2));
    assert!(matches!(
        open(&state).rows.rows.get(2),
        Some(Row::Test { open: false, .. })
    ));
    update(
        &mut state,
        Msg::RevealDraft {
            workspace: "a".into(),
            id: "mine".into(),
        },
    );
    let row = open(&state).scroll_to.unwrap().row;
    assert_eq!(diff_target(&state, row, Side::New).unwrap().line, 2);
    update(
        &mut state,
        Msg::RevealDraft {
            workspace: "a".into(),
            id: "outside".into(),
        },
    );
    let row = open(&state).scroll_to.unwrap().row;
    assert_eq!(diff_target(&state, row, Side::Old).unwrap().line, 1);
    assert!(matches!(
        open(&state).rows.rows.get(2),
        Some(Row::Test { open: true, .. })
    ));
    assert_eq!(open(&state).rows.rows.len(), row + 1);
    let outside = row - 1;
    update(&mut state, Msg::ToggleTest(outside));
    assert!(matches!(
        open(&state).rows.rows.get(outside),
        Some(Row::Test { open: false, .. })
    ));
    update(
        &mut state,
        Msg::RevealDraft {
            workspace: "a".into(),
            id: "outside".into(),
        },
    );
    assert_eq!(open(&state).scroll_to.unwrap().row, row);
    assert_eq!(diff_target(&state, row, Side::Old).unwrap().line, 1);
}

#[test]
fn outside_draft_spans_an_opposite_side_test_in_split_view() {
    use reviu_core::app::view::diff_target;
    for (side, patch, source) in [
        (
            Side::Old,
            "@@ -2 +2,2 @@\n+it('x', fn)\n two\n",
            "one\ntwo\n",
        ),
        (
            Side::New,
            "@@ -2,2 +2 @@\n-it('x', fn)\n two\n",
            "one\nit('x', fn)\ntwo\n",
        ),
    ] {
        let mut state = state_with_workspaces(&["a"]);
        update(&mut state, Msg::SetLayout(DiffLayout::Split));
        load_modified_test(&mut state, patch, source);
        update(
            &mut state,
            Msg::AddDraft {
                workspace: "a".into(),
                id: "span".into(),
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
                path: RepoPath::new("a.test.ts"),
                side,
                start: 1,
                end: 2,
                body: "Check".into(),
            },
        );
        update(
            &mut state,
            Msg::RevealDraft {
                workspace: "a".into(),
                id: "span".into(),
            },
        );
        let first = open(&state).scroll_to.unwrap().row;
        assert_eq!(first, 4);
        assert_eq!(open(&state).rows.rows.len(), first + 2);
        for i in 0..2 {
            assert_eq!(
                diff_target(&state, first + i, side).unwrap().line,
                i as u32 + 1
            );
        }
        let hunk = |row| match open(&state).rows.rows.get(row).unwrap() {
            Row::SplitLine { hunk, .. } => hunk,
            _ => panic!(),
        };
        assert_ne!(hunk(first), hunk(first + 1));
    }
}

#[test]
fn a_move_jump_waits_for_a_test_outline_and_lands_on_the_line() {
    use reviu_core::app::view::{RowView, row_view};
    let patch = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,3 +0,0 @@
-fn moved_one() {}
-fn moved_two() {}
-fn moved_three() {}
diff --git a/b.test.ts b/b.test.ts
new file mode 100644
--- /dev/null
+++ b/b.test.ts
@@ -0,0 +1,5 @@
+it('case', () => {
+  fn moved_one() {}
+  fn moved_two() {}
+  fn moved_three() {}
+});
";
    let mut state = state_with_workspaces(&["a"]);
    let mut diff = diff_of(&[], "a-head");
    diff.files = parse_git_patch(patch).expect("fixture patch parses");
    update(&mut state, Msg::OpenWorkspace("a".into()));
    let request = open(&state).request;
    let effects = update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
    let click = |path: &str, line| Msg::RevealMove {
        workspace: "a".into(),
        path: RepoPath::new("a.rs"),
        side: Side::Old,
        line: 1,
        destination: (RepoPath::new(path), Side::New, line),
    };
    update(&mut state, click("c.rs", 9));
    assert!(
        open(&state).scroll_to.is_none(),
        "a label from an earlier diff does not follow the new link"
    );
    update(&mut state, click("b.test.ts", 2));
    finish_added_outlines(&mut state, effects);
    let scroll = open(&state)
        .scroll_to
        .expect("outline arrival replays the move");
    let Some(RowView::Line {
        kind: reviu_core::domain::diff::LineKind::Added,
        new_no: Some(2),
        text,
        ..
    }) = row_view(&state, scroll.row)
    else {
        panic!("not the moved line: {:?}", row_view(&state, scroll.row));
    };
    assert_eq!(text, "  fn moved_one() {}");
}

#[test]
fn pending_outline_reveal_yields_to_newer_navigation() {
    use reviu_core::domain::review::Anchor;
    let reveal = |id: &str| Msg::RevealDraft {
        workspace: "a".into(),
        id: id.into(),
    };
    for trigger in [
        "none", "leave", "guide", "code", "disable", "refresh", "checkout",
    ] {
        let mut state = state_with_workspaces(&["a", "b"]);
        let path = RepoPath::new("a.test.ts");
        for (id, target) in [
            (
                "line",
                Target::Lines(Anchor {
                    path: path.clone(),
                    side: Side::New,
                    start: 1,
                    end: 1,
                    excerpt: "x".into(),
                    following_lines: Vec::new(),
                    context_base: None,
                    old_path: None,
                }),
            ),
            (
                "guide",
                Target::Guide {
                    point: "overview".into(),
                    title: "Overview".into(),
                },
            ),
            ("file", Target::File(path)),
        ] {
            state.workspaces[0].review.drafts.push(Comment {
                id: id.into(),
                target,
                body: "Check".into(),
                reply_to: None,
                made_at: CommitId::new("a-head"),
            });
        }
        update(&mut state, Msg::OpenWorkspace("a".into()));
        let request = open(&state).request;
        let mut diff = diff_of(&["a.test.ts"], "a-head");
        let mut replies = update(
            &mut state,
            Msg::DiffLoaded {
                request,
                result: Ok(diff.clone()),
            },
        );
        update(&mut state, reveal("line"));
        assert_eq!(open(&state).scroll_to.unwrap().row, 0);
        match trigger {
            "none" => (),
            "leave" => {
                update(&mut state, Msg::SetTab(Tab::Files));
            }
            "guide" => {
                update(&mut state, reveal("guide"));
                assert!(matches!(
                    state.route,
                    Route::Workspace {
                        tab: Tab::Guide,
                        ..
                    }
                ));
            }
            "code" => {
                update(&mut state, reveal("file"));
            }
            "disable" => {
                update(&mut state, Msg::SetSimplifiedTests(false));
                replies.extend(update(&mut state, Msg::SetSimplifiedTests(true)));
            }
            "refresh" => {
                diff.range.base = CommitId::new("other");
                replies.extend(update(
                    &mut state,
                    Msg::DiffLoaded {
                        request,
                        result: Ok(diff),
                    },
                ));
            }
            "checkout" => {
                update(&mut state, Msg::OpenWorkspace("b".into()));
                replies.extend(update(&mut state, Msg::OpenWorkspace("a".into())));
            }
            _ => unreachable!(),
        }
        update(&mut state, Msg::SetTab(Tab::Code));
        let before = open(&state).scroll_to;
        finish_added_outlines(&mut state, replies);
        assert_eq!(open(&state).rows.rows.len(), 4, "{trigger}");
        if trigger == "none" {
            assert_eq!(open(&state).scroll_to.unwrap().row, 3);
        } else {
            assert_eq!(open(&state).scroll_to, before, "{trigger}");
        }
    }
}

#[test]
fn outside_drafts_merge_verified_context_and_disappear_with_the_last_draft() {
    use reviu_core::app::view::{RowView, diff_target, row_view};
    let mut state = state_with_workspaces(&["a"]);
    load_modified_test(
        &mut state,
        "@@ -7 +7 @@\n-it('old', fn)\n+it('new', fn)\n",
        "one\ntwo\nthree\nfour\nfive\nsix\nit('old', fn)\n",
    );
    let header = open(&state).rows.rows.len();
    let add = |state: &mut AppState, line| {
        update(
            state,
            Msg::AddDraft {
                workspace: "a".into(),
                id: format!("d{line}"),
                base: CommitId::new("base"),
                head: CommitId::new("a-head"),
                path: RepoPath::new("a.test.ts"),
                side: Side::New,
                start: line,
                end: line,
                body: "Check".into(),
            },
        );
    };
    add(&mut state, 4);
    assert!(
        matches!(row_view(&state, header), Some(RowView::Test { title, status: "modified", open: true, .. }) if title == "Fuera de los tests")
    );
    let before = open(&state).rows.clone();
    add(&mut state, 1);
    let first = header + 1;
    let rows = &open(&state).rows;
    assert_eq!(rows.rows.len(), first + 6);
    assert_eq!(diff_target(&state, first, Side::New).unwrap().line, 1);
    assert_eq!(
        rows.restore_after_rebuild(&before, open(&state).diff.ready().unwrap(), first)
            .unwrap()
            .row,
        first + 1
    );
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    let rows = &open(&state).rows;
    let Some(Row::SplitLine { hunk, .. }) = rows.rows.get(first) else {
        panic!()
    };
    for i in 0..6 {
        assert_eq!(
            rows.rows.get(first + i),
            Some(Row::SplitLine {
                file: 0,
                hunk,
                left: Some(i),
                right: Some(i)
            })
        );
        assert_eq!(
            diff_target(&state, first + i, Side::Old).unwrap().line,
            i as u32 + 1
        );
    }
    for (id, len) in [("d4", first + 3), ("d1", header)] {
        update(
            &mut state,
            Msg::DeleteDraft {
                workspace: "a".into(),
                id: id.into(),
            },
        );
        assert_eq!(open(&state).rows.rows.len(), len);
    }
}

#[test]
fn stale_outside_draft_does_not_expose_context_or_open_unrelated_changes() {
    use reviu_core::app::view::drafts;
    use reviu_core::domain::review::Anchor;
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.drafts.push(Comment {
        id: "stale".into(),
        body: "Check".into(),
        reply_to: None,
        made_at: CommitId::new("earlier"),
        target: Target::Lines(Anchor {
            path: RepoPath::new("a.test.ts"),
            side: Side::New,
            start: 1,
            end: 1,
            excerpt: "previous header".into(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
    });
    load_modified_test(&mut state, "@@ -2 +2 @@\n-old\n+new\n", "header\nold\n");
    assert!(drafts(&state)[0].outdated);
    assert!(matches!(
        open(&state).rows.rows.get(2),
        Some(Row::Test { open: false, .. })
    ));
    update(&mut state, Msg::ToggleTest(2));
    assert_eq!(open(&state).rows.rows.len(), 5);
}

#[test]
fn pending_split_anchor_uses_the_old_line_when_the_new_side_disappears() {
    use reviu_core::app::view::{RowView, row_view};
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    update(&mut state, Msg::SetSimplifiedTests(false));
    let mut diff = diff_of(&[], "a-head");
    diff.files=parse_git_patch("diff --git a/a.test.ts b/a.test.ts\n--- a/a.test.ts\n+++ b/a.test.ts\n@@ -2 +2 @@\n-it('old', fn)\n+it('new', fn)\n").unwrap();
    open_diff(&mut state, "a", diff.clone());
    let raw = open(&state).rows.clone();
    update(&mut state, Msg::SetSimplifiedTests(true));
    let pending = open(&state).rows.clone();
    let mut anchor = None;
    let header = pending
        .restore_reading(&raw, &diff, &diff, 2, &mut anchor)
        .unwrap();
    load_modified_test(
        &mut state,
        "@@ -2 +1,0 @@\n-it('old', fn)\n",
        "// header\nit('old', fn)\n",
    );
    let current = open(&state);
    let restored = current
        .rows
        .restore_reading(
            &pending,
            &diff,
            current.diff.ready().unwrap(),
            header.row,
            &mut anchor,
        )
        .unwrap();
    assert!(matches!(row_view(&state,restored.row),Some(RowView::Test{title,..}) if title=="old"));
}

#[test]
fn outside_only_changes_keep_separate_runs_in_split_view() {
    use reviu_core::app::view::{RowView, row_view};
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    load_modified_test(
        &mut state,
        "@@ -2,2 +2,2 @@\n-old\n it('same', fn)\n+new\n",
        "// header\nold\nit('same', fn)\n",
    );
    assert!(
        matches!(row_view(&state,2),Some(RowView::Test{title,..}) if title=="Fuera de los tests")
    );
    update(&mut state, Msg::ToggleTest(2));
    let rows = &open(&state).rows.rows;
    assert_eq!(rows.len(), 5);
    assert!(matches!(
        rows.get(3),
        Some(Row::SplitLine {
            left: Some(_),
            right: None,
            ..
        })
    ));
    assert!(matches!(
        rows.get(4),
        Some(Row::SplitLine {
            left: None,
            right: Some(_),
            ..
        })
    ));
}

#[test]
fn test_expansion_belongs_to_the_checkout() {
    let mut state = state_with_workspaces(&["a", "b"]);
    let mut diff = diff_of(&[], "a-head");
    diff.files =
        parse_git_patch(&added_patch("a.test.ts").replace("+x", "+it('one', fn)")).unwrap();
    open_diff(&mut state, "a", diff.clone());
    update(&mut state, Msg::ToggleTest(2));
    diff.range.head = CommitId::new("b-head");
    open_diff(&mut state, "b", diff);
    assert!(matches!(
        open(&state).rows.rows.get(2),
        Some(Row::Test { open: false, .. })
    ));
    let effects = update(&mut state, Msg::OpenWorkspace("a".into()));
    finish_added_outlines(&mut state, effects);
    assert!(matches!(
        open(&state).rows.rows.get(2),
        Some(Row::Test { open: true, .. })
    ));
}

#[test]
fn outline_reads_share_a_bound_and_refill_as_workers_finish() {
    let mut state = state_with_workspaces(&["a"]);
    let mut diff = diff_of(&[], "a-head");
    let mut patch = added_patch("added.test.ts").replace("+x", "+it('added', fn)");
    patch.push_str("diff --git a/deleted.test.ts b/deleted.test.ts\ndeleted file mode 100644\n--- a/deleted.test.ts\n+++ /dev/null\n@@ -1 +0,0 @@\n-it('deleted', fn)\n");
    patch.extend((0..12).map(|i|format!("diff --git a/z{i}.test.ts b/z{i}.test.ts\n--- a/z{i}.test.ts\n+++ b/z{i}.test.ts\n@@ -1 +1 @@\n-old\n+new\n")));
    diff.files = parse_git_patch(&patch).unwrap();
    update(&mut state, Msg::OpenWorkspace("a".into()));
    let request = open(&state).request;
    let reads = |effects: Vec<Effect>| {
        effects
            .into_iter()
            .filter_map(|e| match e {
                Effect::LoadContext {
                    request,
                    file,
                    whole: true,
                    ..
                } => Some((request, file)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let started = reads(update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    ));
    assert_eq!(open(&state).rows.rows.len(), 14);
    assert_eq!(started.len(), 4);
    assert!(started.iter().any(|&(_, file)| file == 0));
    assert!(started.iter().any(|&(_, file)| file == 1));
    let (request, file) = started[0];
    let next = reads(update(
        &mut state,
        Msg::OutlineLoaded {
            request,
            file,
            outline: None,
        },
    ));
    assert_eq!(next.len(), 1);
    assert!(!started.iter().any(|(_, file)| *file == next[0].1));
}

#[test]
fn test_rows_keep_draft_targets_open_and_user_choices_across_refreshes() {
    use reviu_core::app::view::{RowView, diff_target, row_view};
    use reviu_core::domain::review::Anchor;
    let mut state = state_with_workspaces(&["a"]);
    let path = "a.test.ts";
    state.workspaces[0].review.drafts.push(Comment {
        id: "mine".into(),
        body: "Check".into(),
        reply_to: None,
        made_at: CommitId::new("a-head"),
        target: Target::Lines(Anchor {
            path: RepoPath::new(path),
            side: Side::New,
            start: 1,
            end: 1,
            excerpt: "it('z', fn)".into(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
    });
    let mut diff = diff_of(&[path], "a-head");
    diff.files = parse_git_patch(
        &added_patch(path)
            .replace("+1 @@", "+1,3 @@")
            .replace("+x", "+it('z', fn)\n+it('b', fn)\n+it('a', fn)"),
    )
    .unwrap();
    open_diff(&mut state, "a", diff.clone());
    assert!(matches!(row_view(&state,2),Some(RowView::Test{title,open:false,..}) if title=="a"));
    assert!(matches!(
        row_view(&state, 4),
        Some(RowView::Test { open: true, .. })
    ));
    assert_eq!(diff_target(&state, 5, Side::New).unwrap().line, 1);
    let compact = open(&state).rows.clone();
    update(
        &mut state,
        Msg::SetTestBody(reviu_core::app::state::TestBody::Full),
    );
    assert_eq!(open(&state).rows, compact);
    update(
        &mut state,
        Msg::SetTestBody(reviu_core::app::state::TestBody::Changes),
    );
    let rows = &open(&state).rows;
    assert_eq!(rows.next_change(&diff, 2), Some(3));
    assert_eq!(rows.prev_change(&diff, 4), Some(3));
    update(&mut state, Msg::ToggleTest(2));
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert!(matches!(
        row_view(&state, 3),
        Some(RowView::SplitLine { .. })
    ));
    assert_eq!(diff_target(&state, 3, Side::New).unwrap().line, 3);
    let request = open(&state).request;
    diff.range.head = CommitId::new("new-head");
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff.clone()),
        },
    );
    assert!(matches!(
        row_view(&state, 2),
        Some(RowView::Test { open: true, .. })
    ));
    let outline = open(&state).rows.clone();
    update(&mut state, Msg::SetSimplifiedTests(false));
    assert_eq!(
        open(&state)
            .rows
            .restore_after_rebuild(&outline, &diff, 3)
            .unwrap()
            .row,
        4
    );
    assert_eq!(
        outline
            .restore_after_rebuild(&open(&state).rows, &diff, 3)
            .unwrap()
            .row,
        4
    );
    assert_eq!(
        *open(&state).rows,
        DiffRows::build(&diff, DiffLayout::Split, &BTreeSet::new())
    );
    assert_eq!(state.workspaces[0].review.drafts.len(), 1);
    let mut loaded = state.settings.clone();
    loaded.simplified_tests = true;
    update(&mut state, Msg::SettingsLoaded(Ok(loaded.clone())));
    assert_eq!(open(&state).rows, outline);
    loaded.files.tests = true;
    loaded.set_apart = false;
    update(&mut state, Msg::SettingsLoaded(Ok(loaded.clone())));
    assert_eq!(open(&state).rows.rows.len(), 1);
    loaded.set_apart = true;
    update(&mut state, Msg::SettingsLoaded(Ok(loaded)));
    assert!(open(&state).rows.rows.is_empty());
}

#[test]
fn test_context_is_request_scoped_and_never_replaces_manual_context() {
    use reviu_core::app::context::expand;
    use reviu_core::app::test_outline::TestSort;
    use reviu_core::app::view::{RowView, row_view};
    let mut state = state_with_workspaces(&["a"]);
    let mut diff = diff_of(&[], "a-head");
    diff.files=parse_git_patch("diff --git a/a.test.ts b/a.test.ts\n--- a/a.test.ts\n+++ b/a.test.ts\n@@ -2 +2 @@\n-it('a', fn)\n+it('z', fn)\n").unwrap();
    update(&mut state, Msg::OpenWorkspace("a".into()));
    let request = open(&state).request;
    let load = |state: &mut AppState, diff: Diff| {
        update(
            state,
            Msg::DiffLoaded {
                request,
                result: Ok(diff),
            },
        )
        .into_iter()
        .find_map(|e| match e {
            Effect::LoadContext {
                request,
                whole: true,
                ..
            } => Some(request),
            _ => None,
        })
        .unwrap()
    };
    let stale = load(&mut state, diff.clone());
    diff.range.base = CommitId::new("different");
    let current = load(&mut state, diff.clone());
    update(
        &mut state,
        Msg::OutlineLoaded {
            request: stale,
            file: 0,
            outline: None,
        },
    );
    assert_eq!(open(&state).rows.rows.len(), 1);
    let expanded = expand(&diff.files[0], 0, "// comment\nit('a', fn)\n").unwrap();
    update(
        &mut state,
        Msg::OutlineLoaded {
            request: current,
            file: 0,
            outline: reviu_core::app::test_outline::Outline::from_context(expanded.clone()),
        },
    );
    assert!(matches!(row_view(&state,2),Some(RowView::Test{title,..}) if title=="a"));
    update(&mut state, Msg::SortTests(TestSort::Status));
    assert!(matches!(row_view(&state,2),Some(RowView::Test{title,..}) if title=="z"));
    assert!(open(&state).rows.expanded.is_empty());
    update(&mut state, Msg::SetSimplifiedTests(false));
    let effects = expand_row(&mut state, 1, Msg::ExpandContext);
    let [
        Effect::LoadContext {
            request,
            whole: false,
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("manual expansion")
    };
    update(
        &mut state,
        Msg::ContextLoaded {
            request: *request,
            file: 0,
            result: Ok(expanded),
        },
    );
    let manual = open(&state).rows.clone();
    update(&mut state, Msg::SetSimplifiedTests(true));
    update(&mut state, Msg::SetSimplifiedTests(false));
    assert_eq!(open(&state).rows, manual);
    update(&mut state, Msg::SetSimplifiedTests(true));
    diff.range.base = CommitId::new("missing");
    let failed = load(&mut state, diff);
    update(
        &mut state,
        Msg::OutlineLoaded {
            request: failed,
            file: 0,
            outline: None,
        },
    );
    assert!(matches!(
        row_view(&state, 1),
        Some(RowView::HunkHeader { .. })
    ));
}

#[test]
fn rebuild_keeps_the_reader_in_its_copy_of_a_renamed_test() {
    use reviu_core::app::view::diff_target;
    // Rows by title: a (removed) at 2, b (added) at 6, z at 10. Both copies
    // of the renamed test show the unchanged line 3.
    for (fold_first, reader) in [(false, 8), (true, 5)] {
        let mut state = state_with_workspaces(&["a"]);
        load_modified_test(
            &mut state,
            "@@ -2,6 +2,6 @@\n-it('a', () => {\n+it('b', () => {\n   same\n });\n it('z', () => {\n-  old\n+  new\n });\n",
            "// top\nit('a', () => {\n  same\n});\nit('z', () => {\n  old\n});\n",
        );
        for row in [4, 3, 2] {
            update(&mut state, Msg::ToggleTest(row));
        }
        if fold_first {
            update(&mut state, Msg::ToggleTest(2));
        }
        assert_eq!(diff_target(&state, reader, Side::New).unwrap().line, 3);
        let before = open(&state).rows.clone();
        let z = before
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| matches!(row, Row::Test { .. }))
            .last()
            .unwrap()
            .0;
        update(&mut state, Msg::ToggleTest(z));
        let after = open(&state).rows.clone();
        let diff = open(&state).diff.ready().unwrap();
        let restored = after
            .restore_reading(&before, diff, diff, reader, &mut None)
            .unwrap();
        assert_eq!(restored.row, reader, "fold_first: {fold_first}");
        assert!(restored.keep_inset);
    }
}

#[test]
fn since_review_picks_the_later_usable_review_or_feedback_base() {
    use reviu_core::app::state::Comparison;
    use reviu_core::domain::review::FeedbackThread;

    let reviewed = CommitId::new("a".repeat(40));
    let feedback = CommitId::new("b".repeat(40));
    let dirty = CommitId::new("worktree:abcdef0123456789abcdef0123456789abcdef01:1234567890abcdef");
    let receipt = FeedbackThread {
        id: "thread".into(),
        title: "Hilo".into(),
        url: "https://example.test/thread".into(),
        workspace_path: "/repo/a".into(),
    };
    let state_with = |review: WorkspaceReview| {
        let mut state = state_with_entries(vec![WorkspaceEntry {
            review,
            ..entry("a")
        }]);
        open_diff(&mut state, "a", diff_of(&["one.rs"], "latest"));
        state
    };
    let selected = |review: WorkspaceReview, base: &CommitId| {
        let mut state = state_with(review);
        let mark = if base == &feedback {
            ReviewMark::Feedback
        } else {
            ReviewMark::Reviewed
        };
        let choice = Comparison::SinceReview {
            base: base.clone(),
            mark,
        };
        let effects = update(&mut state, Msg::SelectComparison(choice.clone()));
        (
            effects.iter().any(
                |effect| matches!(effect, Effect::LoadComparison { base: id, .. } if id == base),
            ),
            state
                .open
                .as_ref()
                .is_some_and(|open| open.pending_comparison == Some(choice)),
        )
    };

    let mut feedback_only = WorkspaceReview::default();
    feedback_only.mark_feedback_sent(&feedback, &receipt);
    assert!(selected(feedback_only.clone(), &feedback).0);
    let mut state = state_with(feedback_only);
    let choice = Comparison::SinceReview {
        base: feedback.clone(),
        mark: ReviewMark::Feedback,
    };
    update(&mut state, Msg::SelectComparison(choice));
    let request = open(&state).request;
    state.workspaces[0]
        .review
        .mark_feedback_sent(&reviewed, &receipt);
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Err("missing base".into()),
        },
    );
    assert!(
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.error && notice.text.contains("el último feedback"))
    );

    let mut reviewed_only = WorkspaceReview::default();
    reviewed_only.mark_reviewed(&reviewed);
    assert!(selected(reviewed_only, &reviewed).0);

    let old_both = WorkspaceReview {
        reviewed_at: Some(reviewed.clone()),
        feedback_sent_at: Some(feedback.clone()),
        ..WorkspaceReview::default()
    };
    assert!(selected(old_both.clone(), &reviewed).0);
    assert!(!selected(old_both, &feedback).0);

    let mut feedback_last = WorkspaceReview::default();
    feedback_last.mark_reviewed(&reviewed);
    feedback_last.mark_feedback_sent(&feedback, &receipt);
    assert!(selected(feedback_last.clone(), &feedback).0);
    assert!(!selected(feedback_last, &reviewed).0);

    let mut reviewed_last = WorkspaceReview::default();
    reviewed_last.mark_feedback_sent(&feedback, &receipt);
    reviewed_last.mark_reviewed(&reviewed);
    assert!(selected(reviewed_last, &reviewed).0);

    let mut dirty_review = WorkspaceReview::default();
    dirty_review.mark_reviewed(&dirty);
    dirty_review.mark_feedback_sent(&feedback, &receipt);
    assert!(selected(dirty_review.clone(), &feedback).0);
    assert!(!selected(dirty_review, &dirty).0);

    let mut dirty_feedback = WorkspaceReview::default();
    dirty_feedback.mark_reviewed(&reviewed);
    dirty_feedback.mark_feedback_sent(&dirty, &receipt);
    assert!(selected(dirty_feedback.clone(), &reviewed).0);
    assert!(!selected(dirty_feedback, &dirty).0);

    let mut both_dirty = WorkspaceReview::default();
    both_dirty.mark_reviewed(&dirty);
    both_dirty.mark_feedback_sent(&dirty, &receipt);
    assert!(!selected(both_dirty.clone(), &dirty).0);
    let mut state = state_with(both_dirty);
    assert_eq!(
        update(
            &mut state,
            Msg::SelectComparison(Comparison::SinceReview {
                base: dirty,
                mark: ReviewMark::Reviewed
            })
        ),
        Vec::new()
    );
}

fn added_file_with(path: &str, content: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+{content}\n"
    )
}

fn diff_from_patch(patch: &str) -> Diff {
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("head"),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    }
}

fn added_lines_patch(lines: &[&str]) -> String {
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
}

#[test]
fn a_changed_seen_file_shows_its_label_toggle_gap_and_new_lines() {
    let before = diff_from_patch(&added_lines_patch(&[
        "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9",
    ]));
    let after = diff_from_patch(&added_lines_patch(&[
        "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10",
    ]));
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after.clone());

    let header = reviu_core::app::view::row_view(&state, 0).expect("file header");
    match header {
        reviu_core::app::view::RowView::FileHeader {
            seen,
            seen_label,
            seen_toggle,
            ..
        } => {
            assert!(!seen);
            assert_eq!(seen_label.as_deref(), Some("1 línea nueva"));
            assert_eq!(seen_toggle, Some("Ver todo"));
        }
        other => panic!("expected file header, got {other:?}"),
    }
    let gap_row = open(&state).rows.seen_gap_row(None).expect("seen gap row");
    assert!(
        !open(&state)
            .rows
            .rows
            .iter()
            .any(|row| { matches!(row, Row::Line { line, .. } if line < 7) })
    );

    expand_row(&mut state, gap_row, Msg::ExpandSeen);
    assert!(!open(&state).rows.has_seen_gap(None));
    assert_eq!(
        open(&state)
            .rows
            .rows
            .iter()
            .filter(|row| matches!(row, Row::Line { .. }))
            .count(),
        11
    );

    update(&mut state, Msg::ToggleSeenView(0));
    assert!(!open(&state).rows.has_seen_gap(None));
    match reviu_core::app::view::row_view(&state, 0).expect("file header") {
        reviu_core::app::view::RowView::FileHeader {
            seen_label,
            seen_toggle,
            ..
        } => {
            assert_eq!(seen_label.as_deref(), Some("1 línea nueva"));
            assert_eq!(seen_toggle, Some("Ver solo lo nuevo"));
        }
        other => panic!("expected file header, got {other:?}"),
    }
}

#[test]
fn a_seen_file_with_only_removed_lines_says_so_in_the_header() {
    let before = diff_from_patch(&added_lines_patch(&[
        "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7",
    ]));
    let after = diff_from_patch(&added_lines_patch(&["l0", "l1", "l4", "l5", "l6", "l7"]));
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after);
    match reviu_core::app::view::row_view(&state, 0).expect("file header") {
        reviu_core::app::view::RowView::FileHeader {
            seen,
            seen_label,
            seen_toggle,
            ..
        } => {
            assert!(!seen);
            assert_eq!(seen_label.as_deref(), Some("2 quitadas"));
            assert_eq!(seen_toggle, Some("Ver todo"));
        }
        other => panic!("expected file header, got {other:?}"),
    }
    assert!(open(&state).rows.has_seen_gap(None));
}

#[test]
fn next_changed_file_visits_only_changed_seen_files_and_wraps() {
    let before_patch: String = ["a.rs", "b.rs", "c.rs", "d.rs"]
        .iter()
        .map(|path| added_file_with(path, "old"))
        .collect();
    let after_patch: String = ["a.rs", "b.rs", "c.rs", "d.rs"]
        .iter()
        .map(|path| added_file_with(path, "new"))
        .collect();
    let before = diff_from_patch(&before_patch);
    let after = diff_from_patch(&after_patch);
    let mut state = state_with_workspaces(&["a"]);
    for file in &before.files {
        if matches!(file.path.as_str(), "b.rs" | "d.rs") {
            state.workspaces[0].review.mark_seen(file);
        }
    }
    open_diff(&mut state, "a", after.clone());

    let row_of = |state: &AppState, path: &str| {
        let file = after
            .files
            .iter()
            .position(|file| file.path.as_str() == path)
            .expect("file index");
        open(state).rows.row_of_file(file).expect("file row")
    };
    let a = row_of(&state, "a.rs");
    let b = row_of(&state, "b.rs");
    let d = row_of(&state, "d.rs");

    update(&mut state, Msg::NextChangedFile { from_row: a });
    assert_eq!(open(&state).scroll_to.expect("scroll").row, b);
    update(&mut state, Msg::NextChangedFile { from_row: b });
    assert_eq!(open(&state).scroll_to.expect("scroll").row, d);
    update(&mut state, Msg::NextChangedFile { from_row: d });
    assert_eq!(open(&state).scroll_to.expect("scroll").row, b);
}

#[test]
fn next_changed_file_does_nothing_when_no_seen_file_changed() {
    let after = diff_from_patch(&added_file_with("a.rs", "new"));
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", after);
    update(&mut state, Msg::NextChangedFile { from_row: 0 });
    assert_eq!(open(&state).scroll_to, None);
}

fn added_lines_file(path: &str, lines: &[&str]) -> String {
    let mut patch = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
        lines.len()
    );
    for line in lines {
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    patch
}

fn seen_fixture() -> (Diff, Diff) {
    let before = diff_from_patch(&added_lines_file(
        "f.rs",
        &["l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9"],
    ));
    let mut after = diff_from_patch(&added_lines_file(
        "f.rs",
        &[
            "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10",
        ],
    ));
    after.range.head = CommitId::new("after-head");
    (before, after)
}

fn folded_three_hunks_fixture() -> (Diff, Diff, String) {
    let before = diff_from_patch(concat!(
        "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n",
        "@@ -1,5 +1,5 @@ fn first()\n-old0\n+new0\n keep0\n keep0b\n keep0c\n keep0d\n",
        "@@ -20,5 +20,5 @@ fn second()\n-old1\n+new1\n keep1\n keep1b\n keep1c\n keep1d\n",
    ));
    let after = diff_from_patch(concat!(
        "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n",
        "@@ -1,5 +1,5 @@ fn first()\n-old0\n+new0\n keep0\n keep0b\n keep0c\n keep0d\n",
        "@@ -20,5 +20,5 @@ fn second()\n-old1\n+new1\n keep1\n keep1b\n keep1c\n keep1d\n",
        "@@ -40,5 +40,6 @@ fn third()\n-old2\n+new2\n+added2\n keep2\n keep2b\n keep2c\n keep2d\n",
    ));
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
    (before, after, lines.join("\n"))
}

#[test]
fn adjacent_fold_rows_merge_with_both_controls_heading_and_whole_stretches() {
    use reviu_core::app::context::{ExpandedFile, expand};
    use reviu_core::app::view::{RowView, row_view};

    let (before, after, source) = folded_three_hunks_fixture();
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after.clone());
    let row = open(&state)
        .rows
        .rows
        .iter()
        .position(|row| matches!(row, Row::Fold { .. }))
        .expect("merged fold row");
    match row_view(&state, row).expect("fold row view") {
        RowView::Fold {
            context,
            context_omitted,
            seen,
            text,
        } => {
            assert!(context);
            assert_eq!(context_omitted, Some(29));
            assert_eq!(seen, Some(12));
            assert!(text.ends_with("fn third()"), "{text}");
            assert!(!text.contains("fn first()"), "{text}");
            assert!(!text.contains("fn second()"), "{text}");
        }
        other => panic!("expected a fold row, got {other:?}"),
    }

    // One expanded state reveals every seen gap in the run.
    let mut revealed = state.clone();
    assert!(expand_row(&mut revealed, row, Msg::ExpandSeen).is_empty());
    assert!(!open(&revealed).rows.has_seen_gap(None));

    // The context control expands every context gap in the run at once.
    let effects = expand_row(&mut state, row, Msg::ExpandContext);
    let [
        Effect::LoadContextGaps {
            request,
            file,
            gaps,
            previous,
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("expected one multi-gap context request, got {effects:?}");
    };
    assert_eq!((*file, gaps.as_slice()), (0, [1, 2].as_slice()));
    let mut expanded = previous.clone().unwrap_or_else(|| ExpandedFile {
        file: Arc::new(after.files[0].clone()),
        total: 0,
        syntax_key: 0,
    });
    for gap in gaps {
        expanded = expand(expanded.file.as_ref(), *gap, &source).expect("context expands");
    }
    update(
        &mut state,
        Msg::ContextLoaded {
            request: *request,
            file: *file,
            result: Ok(expanded),
        },
    );
    let mut remaining_seen = 0;
    for index in 0..open(&state).rows.rows.len() {
        match row_view(&state, index).expect("row view") {
            RowView::Fold {
                context,
                context_omitted,
                seen,
                ..
            } => {
                assert!(!context, "context control remains after opening it");
                assert_eq!(context_omitted, None);
                remaining_seen += seen.unwrap_or(0);
            }
            RowView::SeenGap { omitted } => remaining_seen += omitted,
            _ => {}
        }
    }
    assert_eq!(remaining_seen, 12);
    while let Some(row) = open(&state).rows.seen_gap_row(None) {
        assert!(expand_row(&mut state, row, Msg::ExpandSeen).is_empty());
    }
    assert!(!open(&state).rows.has_seen_gap(None));
}

#[test]
fn the_tail_fold_joins_its_adjacent_seen_fold_and_opens_with_the_context_control() {
    use reviu_core::app::context::expand;
    use reviu_core::app::view::{RowView, row_view};

    let before = diff_from_patch(concat!(
        "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n",
        "@@ -10,9 +10,9 @@ fn end()\n-old\n+new\n keep\n ctx1\n ctx2\n ctx3\n ctx4\n ctx5\n ctx6\n ctx7\n",
    ));
    let after = diff_from_patch(concat!(
        "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n",
        "@@ -1,0 +1,1 @@ fn top()\n+topnew\n",
        "@@ -10,9 +10,9 @@ fn end()\n-old\n+new\n keep\n ctx1\n ctx2\n ctx3\n ctx4\n ctx5\n ctx6\n ctx7\n",
    ));
    let mut lines: Vec<String> = (1..=25).map(|line| format!("line{line}")).collect();
    for (number, text) in [
        (10, "old"),
        (11, "keep"),
        (12, "ctx1"),
        (13, "ctx2"),
        (14, "ctx3"),
        (15, "ctx4"),
        (16, "ctx5"),
        (17, "ctx6"),
        (18, "ctx7"),
    ] {
        lines[number - 1] = text.to_string();
    }
    let source = lines.join("\n");
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after.clone());
    let row = open(&state)
        .rows
        .rows
        .iter()
        .position(|row| matches!(row, Row::Fold { .. }))
        .expect("tail joins the seen fold");
    match row_view(&state, row).expect("fold row view") {
        RowView::Fold {
            context,
            context_omitted,
            seen,
            text,
        } => {
            assert!(context, "tail has no context control");
            assert_eq!(context_omitted, None, "the tail length is not known yet");
            assert_eq!(seen, Some(10));
            assert!(text.ends_with("fn end()"), "{text}");
        }
        other => panic!("expected a fold row, got {other:?}"),
    }
    let queued = state.fold_at(row).expect("fold identity");
    let effects = expand_row(&mut state, row, Msg::ExpandContext);
    let [
        Effect::LoadContextGaps {
            request,
            gaps,
            previous,
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("expected context and tail requests, got {effects:?}");
    };
    assert_eq!(gaps.as_slice(), [1, 2]);
    let mut expanded = previous
        .clone()
        .unwrap_or_else(|| reviu_core::app::context::ExpandedFile {
            file: Arc::new(after.files[0].clone()),
            total: 0,
            syntax_key: 0,
        });
    for gap in gaps {
        expanded = expand(expanded.file.as_ref(), *gap, &source).expect("context expands");
    }
    update(
        &mut state,
        Msg::ContextLoaded {
            request: *request,
            file: 0,
            result: Ok(expanded),
        },
    );
    assert!(
        (0..open(&state).rows.rows.len()).any(|row| {
            matches!(
                row_view(&state, row),
                Some(RowView::Line {
                    new_no: Some(25),
                    ..
                })
            )
        }),
        "the tail lines did not open"
    );
    let opened = state.clone();
    assert!(update(&mut state, Msg::ExpandContext(queued)).is_empty());
    assert_eq!(state, opened, "a late context click opened the seen lines");
}

#[test]
fn stale_fold_clicks_follow_their_hidden_line_and_do_not_open_a_replacement() {
    let (before, after, _) = folded_three_hunks_fixture();
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after.clone());
    let row = open(&state).rows.seen_gap_row(None).expect("first fold");
    let click = state.fold_at(row).expect("source identity");
    let mut shifted = after;
    shifted.files.insert(
        0,
        diff_from_patch(&added_lines_file("earlier.rs", &["line"]))
            .files
            .remove(0),
    );
    open_diff(&mut state, "a", shifted);
    assert_ne!(open(&state).rows.seen_gap_row(None), Some(row));
    assert!(update(&mut state, Msg::ExpandSeen(click.clone())).is_empty());
    assert!(!open(&state).rows.has_seen_gap(None));
    let revealed = state.clone();
    assert!(update(&mut state, Msg::ExpandContext(click)).is_empty());
    assert_eq!(state, revealed);
}

#[test]
fn a_draft_inside_a_folded_run_splits_it_into_two_folds() {
    let names = (1..=25)
        .map(|line| format!("line {line}"))
        .collect::<Vec<_>>();
    let mut lines = names.iter().map(String::as_str).collect::<Vec<_>>();
    let before = diff_from_patch(&added_lines_file("f.rs", &lines));
    lines.push("new line");
    let after = diff_from_patch(&added_lines_file("f.rs", &lines));
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    let mut without_draft = state.clone();
    open_diff(&mut without_draft, "a", after.clone());
    let folds = |state: &AppState| {
        open(state)
            .rows
            .rows
            .iter()
            .enumerate()
            .filter_map(|(row, _)| state.fold_at(row).map(|click| (row, click.identity.line)))
            .collect::<Vec<_>>()
    };
    let original = folds(&without_draft);
    assert_eq!(original.len(), 1);
    state.workspaces[0].review.drafts.push(Comment {
        id: "d1".into(),
        target: Target::Lines(Anchor {
            path: RepoPath::new("f.rs"),
            side: Side::New,
            start: 12,
            end: 12,
            excerpt: "line 12".into(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
        body: "note".into(),
        reply_to: None,
        made_at: CommitId::new("head"),
    });
    open_diff(&mut state, "a", after);
    let row = (0..open(&state).rows.rows.len())
        .find(|&row| {
            reviu_core::app::view::diff_target(&state, row, Side::New)
                .is_some_and(|target| target.line == 12 && target.path == "f.rs")
        })
        .expect("commented line stays visible");
    let split = folds(&state);
    assert_eq!(split.len(), 2);
    assert_eq!(split[0].1, original[0].1);
    assert!(split[0].0 < row && row < split[1].0);
}

#[test]
fn opened_seen_gaps_survive_layout_and_unrelated_refresh_and_refold_for_only_new() {
    let before = diff_from_patch(&added_lines_file(
        "f.rs",
        &["l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9"],
    ));
    let after = diff_from_patch(
        &(added_lines_file(
            "f.rs",
            &[
                "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10",
            ],
        ) + &added_lines_file("g.rs", &["g0"])),
    );
    let refreshed = diff_from_patch(
        &(added_lines_file(
            "f.rs",
            &[
                "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10",
            ],
        ) + &added_lines_file("g.rs", &["g1"])),
    );
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after.clone());
    let gap_row = open(&state).rows.seen_gap_row(Some(0)).expect("seen gap");
    assert!(expand_row(&mut state, gap_row, Msg::ExpandSeen).is_empty());
    assert!(!open(&state).rows.has_seen_gap(None));

    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert!(!open(&state).rows.has_seen_gap(None));

    update(&mut state, Msg::Reload);
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(refreshed),
        },
    );
    assert!(
        !open(&state).rows.has_seen_gap(None),
        "an opened gap survives a refresh that does not change its file"
    );

    update(&mut state, Msg::ToggleSeenView(0));
    assert!(!open(&state).rows.has_seen_gap(None));
    update(&mut state, Msg::ToggleSeenView(0));
    assert!(
        open(&state).rows.has_seen_gap(Some(0)),
        "going back to only what is new folds everything again"
    );
}

#[test]
fn an_opened_seen_gap_stays_open_when_its_hunk_shifts_one_line() {
    let patch = |start, count| {
        let mut patch = format!(
            "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n@@ -{},0 +{start},{count} @@\n",
            start - 1
        );
        for i in 0..count {
            patch.push_str(&format!("+l{i}\n"));
        }
        diff_from_patch(&patch)
    };
    let before = patch(10, 10);
    let after = patch(10, 11);
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after);
    let gap = open(&state).rows.seen_gap_row(None).unwrap();
    expand_row(&mut state, gap, Msg::ExpandSeen);
    refresh_seen_diff(&mut state, patch(11, 11));
    assert!(!open(&state).rows.has_seen_gap(None));
}

fn refresh_seen_diff(state: &mut AppState, diff: Diff) {
    update(state, Msg::Reload);
    let request = open(state).request;
    update(
        state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
}

#[test]
fn opening_a_seen_gap_works_on_a_cached_recovery_view_without_a_read() {
    let (before, after) = seen_fixture();
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after.clone());
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::OpenWorkspace("b".into()));
    update(&mut state, Msg::GoHome);
    let mut entries = vec![entry("b")];
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");
    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    let reopen = update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(reopen.is_empty(), "recovery read: {reopen:?}");
    let gap_row = open(&state)
        .rows
        .seen_gap_row(None)
        .expect("gap in cached recovery view");
    let effects = expand_row(&mut state, gap_row, Msg::ExpandSeen);
    assert!(effects.is_empty(), "opening a gap needs no read");
    assert!(!open(&state).rows.has_seen_gap(None));
}

#[test]
fn outside_task_marks_keep_their_own_record_and_changing_comparison_rebuilds_rows() {
    use reviu_core::app::state::Comparison;
    use reviu_core::app::view::{RowView, row_view};

    let (before, after) = seen_fixture();
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after.clone());
    let task_seen = state.workspaces[0].review.seen.clone();
    assert!(!task_seen.is_empty());

    let base = CommitId::new("a".repeat(40));
    state.workspaces[0].review.reviewed_at = Some(base.clone());
    update(
        &mut state,
        Msg::SelectComparison(Comparison::SinceReview {
            base: base.clone(),
            mark: ReviewMark::Reviewed,
        }),
    );
    let request = open(&state).request;
    let mut comparison = after.clone();
    comparison.range.base = base;
    let rows_before = open(&state).rows.clone();
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(comparison.clone()),
        },
    );
    assert!(
        !Arc::ptr_eq(&rows_before, &open(&state).rows),
        "changing comparison rebuilt rows even with the same patch"
    );
    assert!(!open(&state).rows.has_seen_gap(None));
    match row_view(&state, 0).expect("file header") {
        RowView::FileHeader {
            seen,
            seen_label,
            seen_toggle,
            ..
        } => {
            assert!(!seen);
            assert_eq!(seen_label, None);
            assert_eq!(seen_toggle, None);
        }
        other => panic!("expected file header, got {other:?}"),
    }

    update(&mut state, Msg::ToggleSeen(0));
    let entry = &state.workspaces[0];
    let path = RepoPath::new("f.rs");
    assert_eq!(entry.review.seen, task_seen, "task record untouched");
    assert_eq!(
        entry.review.seen_outside.get(&path),
        Some(&comparison.files[0].content_fingerprint)
    );
    assert!(entry.review.is_seen_outside(&comparison.files[0]));
    match row_view(&state, 0).expect("file header") {
        RowView::FileHeader {
            seen,
            seen_label,
            seen_toggle,
            ..
        } => {
            assert!(seen);
            assert_eq!(seen_label, None);
            assert_eq!(seen_toggle, None);
        }
        other => panic!("expected file header, got {other:?}"),
    }

    update(&mut state, Msg::ToggleSeen(0));
    let entry = &state.workspaces[0];
    assert!(!entry.review.seen_outside.contains_key(&path));
    assert_eq!(entry.review.seen, task_seen);

    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: true,
        },
    );
    update(&mut state, Msg::MarkSelectedSeen);
    assert_eq!(state.workspaces[0].review.seen, task_seen);
    assert_eq!(
        state.workspaces[0].review.seen_outside.get(&path),
        Some(&comparison.files[0].content_fingerprint)
    );

    state.workspaces[0]
        .review
        .seen
        .insert(path.clone(), SeenMark::of(&comparison.files[0]));
    update(&mut state, Msg::ToggleSeen(0));
    assert!(
        !state.workspaces[0].review.seen.contains_key(&path),
        "unmarking outside removes a task mark of the same content"
    );
}

#[test]
fn repairing_a_review_keeps_held_task_and_comparison_seen_marks() {
    let (task, comparison) = seen_fixture();
    let mut state = state_with_workspaces(&["a"]);
    let held = &mut state.workspaces[0];
    held.review_error = Some("unreadable".into());
    held.review.mark_seen(&task.files[0]);
    held.review.mark_seen_outside(&comparison.files[0]);

    let mut listed = vec![entry("a")];
    let saved = state.merge_repaired_reviews(&repo(), &mut listed, |name| name == "a");
    assert!(saved.contains("a"));
    assert!(listed[0].review.is_seen(&task.files[0]));
    assert!(!listed[0].review.is_seen(&comparison.files[0]));
    assert!(listed[0].review.is_seen_outside(&comparison.files[0]));
}

#[test]
fn outside_marks_replay_over_a_review_reload_without_touching_the_task_record() {
    use reviu_core::app::state::Comparison;
    let (_before, after) = seen_fixture();
    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    open_diff(&mut state, "a", after.clone());
    let task_seen = state.workspaces[0].review.seen.clone();
    update(&mut state, Msg::GoHome);
    let effects = update(&mut state, Msg::Reload);
    assert!(matches!(effects.as_slice(), [Effect::LoadRepo { .. }]));
    update(&mut state, Msg::OpenWorkspace("a".into()));
    let base = CommitId::new("a".repeat(40));
    state.open.as_mut().expect("open").comparison = Comparison::SinceReview {
        base,
        mark: ReviewMark::Reviewed,
    };
    update(&mut state, Msg::ToggleSeen(0));

    let external = WorkspaceReview {
        seen: task_seen.clone(),
        ..WorkspaceReview::default()
    };
    let mut listed = vec![entry("a"), entry("b")];
    listed[0].review = external.clone();
    update(&mut state, Msg::RepoLoaded(Ok((repo(), listed))));
    let entry = &state.workspaces[0];
    assert_eq!(entry.review.seen, task_seen);
    assert_eq!(
        entry.review.seen_outside.get(&RepoPath::new("f.rs")),
        Some(&after.files[0].content_fingerprint)
    );
}

#[test]
fn a_review_reload_with_another_mark_rebuilds_rows_and_the_header() {
    use reviu_core::app::view::{RowView, row_view};
    let (before, after) = seen_fixture();
    let mut state = state_with_entries(vec![entry("a")]);
    open_diff(&mut state, "a", after.clone());
    assert!(matches!(
        row_view(&state, 0),
        Some(RowView::FileHeader {
            seen_label: None,
            ..
        })
    ));
    let rows_before = open(&state).rows.clone();
    let mut listed = state.workspaces.clone();
    listed[0].review.mark_seen(&before.files[0]);
    update(&mut state, Msg::RepoLoaded(Ok((repo(), listed))));
    assert!(!Arc::ptr_eq(&rows_before, &open(&state).rows));
    match row_view(&state, 0).expect("file header") {
        RowView::FileHeader {
            seen_label,
            seen_toggle,
            ..
        } => {
            assert_eq!(seen_label.as_deref(), Some("1 línea nueva"));
            assert_eq!(seen_toggle, Some("Ver todo"));
        }
        other => panic!("expected file header, got {other:?}"),
    }
    assert!(open(&state).rows.has_seen_gap(None));
}

#[test]
fn drafts_and_editors_rebuild_only_files_with_folds_and_reveal_their_lines() {
    let before = diff_from_patch(&added_lines_file(
        "f.rs",
        &["l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9"],
    ));
    let after = diff_from_patch(
        &(added_lines_file(
            "f.rs",
            &[
                "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10",
            ],
        ) + &added_lines_file("g.rs", &["g0"])),
    );
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after.clone());
    let add = |state: &mut AppState, id: &str, path: &str, line: u32| {
        update(
            state,
            Msg::AddDraft {
                workspace: "a".into(),
                id: id.into(),
                base: CommitId::new("base"),
                head: CommitId::new("head"),
                path: RepoPath::new(path),
                side: Side::New,
                start: line,
                end: line,
                body: "Check".into(),
            },
        );
    };
    let visible = |state: &AppState, line: u32| {
        (0..open(state).rows.rows.len()).any(|row| {
            reviu_core::app::view::diff_target(state, row, Side::New)
                .is_some_and(|target| target.path == "f.rs" && target.line == line)
        })
    };

    let before_g = open(&state).rows.clone();
    add(&mut state, "g1", "g.rs", 1);
    assert!(
        Arc::ptr_eq(&before_g, &open(&state).rows),
        "a draft on a file without folds does not rebuild"
    );

    add(&mut state, "f1", "f.rs", 1);
    assert!(!Arc::ptr_eq(&before_g, &open(&state).rows));
    assert!(visible(&state, 1), "the hidden drafted line is revealed");

    let before_edit = open(&state).rows.clone();
    update(
        &mut state,
        Msg::EditDraft {
            workspace: "a".into(),
            id: "f1".into(),
            body: "Changed".into(),
        },
    );
    assert!(
        Arc::ptr_eq(&before_edit, &open(&state).rows),
        "editing the body does not change the rows, even in a file with folds"
    );
    assert!(
        visible(&state, 1),
        "the edited draft still reveals its line"
    );

    update(
        &mut state,
        Msg::DeleteDraft {
            workspace: "a".into(),
            id: "f1".into(),
        },
    );
    assert!(
        !visible(&state, 1),
        "deleting the draft folds the line again"
    );
    let token = state.draft_undo_token().expect("undo token");
    update(&mut state, Msg::UndoDraftDelete(token));
    assert!(visible(&state, 1), "undoing restores the revealed line");

    let lines = reviu_core::app::diff_rows::ComposerLines {
        range: after.range.clone(),
        path: RepoPath::new("f.rs"),
        side: Side::New,
        lines: 2..=2,
    };
    let before_editor = open(&state).rows.clone();
    update(
        &mut state,
        Msg::SetLineComposerSession {
            session: 7,
            lines: lines.clone(),
        },
    );
    assert!(!Arc::ptr_eq(&before_editor, &open(&state).rows));
    assert!(visible(&state, 2));
    update(&mut state, Msg::SetComposerSession { session: None });
    assert!(!visible(&state, 2));
    let before_g_editor = open(&state).rows.clone();
    update(
        &mut state,
        Msg::SetLineComposerSession {
            session: 8,
            lines: reviu_core::app::diff_rows::ComposerLines {
                range: after.range.clone(),
                path: RepoPath::new("g.rs"),
                side: Side::New,
                lines: 1..=1,
            },
        },
    );
    assert!(
        Arc::ptr_eq(&before_g_editor, &open(&state).rows),
        "an editor on a file without folds does not rebuild"
    );
    update(&mut state, Msg::SetComposerSession { session: None });
}

#[test]
fn refreshing_an_unrelated_file_keeps_manual_collapse_and_expansion() {
    let before = diff_from_patch(
        &(added_lines_file("f.rs", &["f0", "f1", "f2", "f3", "f4"])
            + &added_lines_file("g.rs", &["g0"])),
    );
    let after = diff_from_patch(
        &(added_lines_file("f.rs", &["f0", "f1", "f2", "f3", "f4", "f5"])
            + &added_lines_file("g.rs", &["g0"])),
    );
    let next = diff_from_patch(
        &(added_lines_file("f.rs", &["f0", "f1", "f2", "f3", "f4", "f5", "f6"])
            + &added_lines_file("g.rs", &["g0"])),
    );
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after);
    let g = RepoPath::new("g.rs");
    update(&mut state, Msg::ToggleCollapsed(1));
    assert!(open(&state).collapsed.contains(&g));
    update(&mut state, Msg::Reload);
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(next.clone()),
        },
    );
    assert!(
        open(&state).collapsed.contains(&g),
        "manual collapse survives an unrelated refresh"
    );
    update(&mut state, Msg::ToggleCollapsed(1));
    assert!(!open(&state).collapsed.contains(&g));
    update(&mut state, Msg::Reload);
    let request = open(&state).request;
    let mut next2 = next.clone();
    next2.files[0] = parse_git_patch(&added_lines_file(
        "f.rs",
        &["f0", "f1", "f2", "f3", "f4", "f5", "f6", "f7"],
    ))
    .unwrap()
    .remove(0);
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(next2),
        },
    );
    assert!(
        !open(&state).collapsed.contains(&g),
        "manual expansion survives an unrelated refresh"
    );
}

#[test]
fn a_seen_file_whose_content_changed_opens_through_refresh_and_background() {
    use reviu_core::app::view::{RowView, row_view};
    let (before, after) = seen_fixture();
    let f = RepoPath::new("f.rs");

    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", before.clone());
    assert!(open(&state).collapsed.contains(&f));
    update(&mut state, Msg::Reload);
    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(after.clone()),
        },
    );
    assert!(!open(&state).collapsed.contains(&f));
    match row_view(&state, 0).expect("header") {
        RowView::FileHeader { seen_label, .. } => {
            assert_eq!(seen_label.as_deref(), Some("1 línea nueva"));
        }
        other => panic!("expected header, got {other:?}"),
    }

    let mut state = state_with_entries(vec![entry("a"), entry("b")]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", before.clone());
    assert!(open(&state).collapsed.contains(&f));
    update(&mut state, Msg::GoHome);
    let Some((_, request)) = stats_requests(&state.background_reads(0))
        .into_iter()
        .find(|(name, _)| name == "a")
    else {
        panic!("background read for a");
    };
    state
        .accept_background(Msg::StatsLoaded {
            workspace: "a".into(),
            request,
            result: Ok(after.clone()),
        })
        .expect("updated cached diff");
    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(!open(&state).collapsed.contains(&f));
    match row_view(&state, 0).expect("header") {
        RowView::FileHeader { seen_label, .. } => {
            assert_eq!(seen_label.as_deref(), Some("1 línea nueva"));
        }
        other => panic!("expected header, got {other:?}"),
    }
}

#[test]
fn a_manually_collapsed_changed_seen_file_stays_closed_on_an_unrelated_refresh() {
    let (before, mut after) = seen_fixture();
    after
        .files
        .extend(parse_git_patch(&added_lines_file("g.rs", &["first"])).unwrap());
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after.clone());
    update(&mut state, Msg::ToggleCollapsed(0));
    let path = RepoPath::new("f.rs");
    assert!(open(&state).collapsed.contains(&path));
    after.files[1] = parse_git_patch(&added_lines_file("g.rs", &["updated"]))
        .unwrap()
        .remove(0);
    refresh_seen_diff(&mut state, after.clone());
    assert!(open(&state).collapsed.contains(&path));
    refresh_seen_diff(&mut state, after);
    assert!(open(&state).collapsed.contains(&path));
}

#[test]
fn a_seen_file_opens_on_change_even_under_a_fold_rule() {
    let (mut before, mut after) = seen_fixture();
    let path = RepoPath::new("Cargo.lock");
    before.files[0].path = path.clone();
    after.files[0].path = path.clone();
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::SetApart(false));
    assert_eq!(
        state.settings.rule_for(path.as_str()),
        reviu_core::domain::settings::FileRule::Fold
    );
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", before);
    assert!(open(&state).collapsed.contains(&path));
    refresh_seen_diff(&mut state, after);
    assert!(!open(&state).collapsed.contains(&path));
    assert!(open(&state).rows.has_seen_gap(None));
}

#[test]
fn range_target_rejects_a_range_across_a_seen_gap_but_allows_it_within_a_run() {
    use reviu_core::app::view::{diff_target, range_target};
    let before_lines: Vec<String> = (0..30).map(|i| format!("l{i}")).collect();
    let mut after_lines = before_lines.clone();
    after_lines.insert(5, "newA".into());
    after_lines.insert(25, "newB".into());
    let before_refs: Vec<&str> = before_lines.iter().map(String::as_str).collect();
    let after_refs: Vec<&str> = after_lines.iter().map(String::as_str).collect();
    let before = diff_from_patch(&added_lines_file("f.rs", &before_refs));
    let after = diff_from_patch(&added_lines_file("f.rs", &after_refs));
    let mut state = state_with_workspaces(&["a"]);
    state.workspaces[0].review.mark_seen(&before.files[0]);
    open_diff(&mut state, "a", after);
    assert!(open(&state).rows.has_seen_gap(None));
    let line_row = |line: u32| {
        (0..open(&state).rows.rows.len())
            .find(|&row| {
                diff_target(&state, row, Side::New).is_some_and(|target| target.line == line)
            })
            .unwrap_or_else(|| panic!("line {line} is not visible"))
    };
    let before_gap = line_row(9);
    let after_gap = line_row(23);
    assert!(range_target(&state, before_gap, after_gap, Side::New).is_none());
    assert!(range_target(&state, after_gap, before_gap, Side::New).is_none());
    let run_start = line_row(8);
    let run_end = line_row(9);
    assert_eq!(
        range_target(&state, run_start, run_end, Side::New)
            .expect("range within a visible run")
            .line,
        9
    );
}

#[test]
fn a_changed_seen_file_is_open_on_the_first_read_even_under_a_fold_rule() {
    let (mut before, mut after) = seen_fixture();
    let path = RepoPath::new("Cargo.lock");
    before.files[0].path = path.clone();
    after.files[0].path = path.clone();
    for (diff, folded) in [(before.clone(), true), (after, false)] {
        let mut state = state_with_workspaces(&["a"]);
        update(&mut state, Msg::SetApart(false));
        state.workspaces[0].review.mark_seen(&before.files[0]);
        open_diff(&mut state, "a", diff);
        assert_eq!(open(&state).collapsed.contains(&path), folded);
    }
}

#[test]
fn revealing_a_sent_comment_opens_the_fold_that_hides_its_line() {
    let (before, after) = seen_fixture();
    for layout in [DiffLayout::Unified, DiffLayout::Split] {
        let mut state = state_with_workspaces(&["a"]);
        update(&mut state, Msg::SetLayout(layout));
        let review = &mut state.workspaces[0].review;
        review.mark_seen(&before.files[0]);
        review.sent_comments.push(SentComment {
            id: "sent".into(),
            comment: Comment {
                id: "draft".into(),
                target: Target::Lines(Anchor {
                    path: RepoPath::new("f.rs"),
                    side: Side::New,
                    start: 3,
                    end: 3,
                    excerpt: "l2".into(),
                    following_lines: Vec::new(),
                    context_base: None,
                    old_path: None,
                }),
                body: "body".into(),
                reply_to: None,
                made_at: before.range.head.clone(),
            },
            head: before.range.head.clone(),
            thread: "thread".into(),
        });
        state.workspaces[0].workspace.head.commit = after.range.head.clone();
        open_diff(&mut state, "a", after.clone());
        update(
            &mut state,
            Msg::RevealSent {
                workspace: "a".into(),
                id: "sent".into(),
            },
        );
        let row = open(&state).scroll_to.expect("scrolls").row;
        assert!(
            matches!(
                open(&state).rows.rows.get(row),
                Some(Row::Line { line: 2, .. } | Row::SplitLine { right: Some(2), .. })
            ),
            "{layout:?}: {:?}",
            open(&state).rows.rows.get(row)
        );
    }
}
