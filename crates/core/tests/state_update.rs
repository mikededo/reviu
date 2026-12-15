use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use reviu_core::app::diff_rows::{DiffRows, Row};
use reviu_core::app::file_tree::{TreeKind, file_tree};
use reviu_core::app::state::{
    AppState, DiffLayout, DiffStats, Effect, Load, Msg, Notice, Route, ScrollRequest, Settings,
    Tab, ThemeChoice, WorkspaceEntry, update,
};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::review::{ReviewStatus, WorkspaceReview};
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, Repo, RepoPath, Revision, Workspace,
};
use reviu_core::ports::Snapshot;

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

fn open(state: &AppState) -> &reviu_core::app::state::OpenWorkspace {
    state.open.as_ref().expect("open workspace")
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
fn started_sets_repo_loading_and_requests_settings_and_repo() {
    let mut state = AppState::new();
    let cwd = PathBuf::from("/work/repo");
    let effects = update(&mut state, Msg::Started { cwd: cwd.clone() });
    assert_eq!(state.repo, Load::Loading);
    assert_eq!(state.settings_load, Load::Loading);
    assert_eq!(
        effects,
        vec![Effect::LoadSettings, Effect::LoadRepo { cwd }]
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
            Effect::LoadStats {
                repo: repo(),
                workspace: ws("alpha", "alpha-head"),
            },
            Effect::LoadStats {
                repo: repo(),
                workspace: ws("beta", "beta-head"),
            },
            Effect::LoadStats {
                repo: repo(),
                workspace: ws("default", "default-head"),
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
fn stats_loaded_updates_only_the_named_workspace() {
    let mut state = state_with_workspaces(&["a", "b"]);
    let stats = DiffStats {
        files: 2,
        additions: 5,
        deletions: 1,
    };
    let effects = update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            stats: Ok(stats),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(state.workspaces[0].stats, Load::Ready(stats));

    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "b".to_string(),
            stats: Err("nope".to_string()),
        },
    );
    assert_eq!(state.workspaces[1].stats, Load::Failed("nope".to_string()));

    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "missing".to_string(),
            stats: Ok(stats),
        },
    );
    assert_eq!(state.workspaces[0].stats, Load::Ready(stats));
    assert_eq!(state.workspaces[1].stats, Load::Failed("nope".to_string()));
}

#[test]
fn settings_loaded_replaces_settings_and_rebuilds_rows() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["src/a.rs"], "a-head"));
    assert!(matches!(open(&state).rows.rows[2], Row::Line { .. }));

    let settings = Settings {
        theme: ThemeChoice::Dark,
        layout: DiffLayout::Split,
    };
    let effects = update(&mut state, Msg::SettingsLoaded(Ok(settings.clone())));
    assert!(effects.is_empty());
    assert_eq!(state.settings_load, Load::Ready(()));
    assert_eq!(state.settings, settings);
    assert!(matches!(open(&state).rows.rows[2], Row::SplitLine { .. }));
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
        effects,
        vec![Effect::LoadDiff {
            request: 1,
            repo: repo(),
            workspace: ws("a", "a-head"),
            snapshot: Snapshot::Refresh,
        }]
    );
}

#[test]
fn reopening_open_workspace_only_switches_route_and_tab() {
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    update(&mut state, Msg::SetTab(Tab::Guide));
    update(&mut state, Msg::GoHome);

    let before_loading = open(&state).clone();
    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert!(effects.is_empty());
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".to_string(),
            tab: Tab::Code,
        }
    );
    assert_eq!(state.open.as_ref(), Some(&before_loading));

    let request = open(&state).request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff_of(&["a.rs"], "a-head")),
        },
    );
    state.open.as_mut().expect("open").filter = "keep".to_string();
    update(&mut state, Msg::GoHome);
    let before_ready = open(&state).clone();
    let effects = update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert!(effects.is_empty());
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".to_string(),
            tab: Tab::Code,
        }
    );
    assert_eq!(state.open.as_ref(), Some(&before_ready));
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
        effects,
        vec![Effect::LoadDiff {
            request: old_request + 1,
            repo: repo(),
            workspace: ws("b", "b-head"),
            snapshot: Snapshot::Refresh,
        }]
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
    assert!(effects.is_empty());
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
    assert!(update(&mut state, Msg::SetTab(Tab::Guide)).is_empty());
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".to_string(),
            tab: Tab::Guide,
        }
    );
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
    assert!(matches!(open(&state).rows.rows[2], Row::SplitLine { .. }));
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
        vec![Effect::SaveReview {
            repo: repo(),
            workspace: "b".to_string(),
            review: state.workspaces[1].review.clone(),
        }]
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
        Some(ScrollRequest { id: 1, row: second })
    );

    let effects = update(&mut state, Msg::PrevFile { from_row: second });
    assert!(effects.is_empty());
    assert_eq!(
        open(&state).scroll_to,
        Some(ScrollRequest { id: 2, row: first })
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
        vec![Effect::SaveReview {
            repo: repo(),
            workspace: "a".to_string(),
            review: entry.review.clone(),
        }]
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
        vec![Effect::SaveReview {
            repo: repo(),
            workspace: "a".to_string(),
            review: state.workspaces[0].review.clone(),
        }]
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
    assert_eq!(effects.len(), 2);
    for effect in effects {
        let Effect::LoadStats { workspace, .. } = effect else {
            panic!("expected LoadStats");
        };
        update(
            &mut state,
            Msg::StatsLoaded {
                workspace: workspace.name,
                stats: Ok(DiffStats::of(&diff_of(&["a.rs"], "a-head"))),
            },
        );
    }
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    assert!(open(&state).diff.is_loading());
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
