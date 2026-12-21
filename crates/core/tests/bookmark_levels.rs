use std::path::PathBuf;

use reviu_core::app::state::{
    AppState, Comparison, DiffStats, Effect, Load, Msg, WorkspaceEntry, update,
};
use reviu_core::app::view::{SidebarConnectorStart, SidebarConnectors, SidebarItem, sidebar};
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::settings::Settings;
use reviu_core::domain::workspace::{
    ChangeId, CommitId, Repo, Revision, StackNode, Workspace, WorkspaceBookmarks, WorkspaceKind,
    WorkspaceLayout, workspace_layout,
};

fn node(
    commit: &str,
    parents: &[&str],
    refs: &[&str],
    empty: bool,
    workspaces: &[&str],
) -> StackNode {
    StackNode {
        commit: CommitId::new(commit),
        parents: parents
            .iter()
            .map(|parent| CommitId::new(*parent))
            .collect(),
        description: String::new(),
        refs: refs.iter().map(|name| name.to_string()).collect(),
        workspaces: workspaces.iter().map(|name| name.to_string()).collect(),
        empty,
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
        is_default: false,
        kind: Default::default(),
        active_at: None,
    }
}

fn repo() -> Repo {
    Repo {
        root: PathBuf::from("/repo"),
        name: "reviu".to_string(),
    }
}

/// The shop shape: `bank-account` has no workspace, `movement` sits on it with
/// an empty working copy above, `sales` is stacked on `movement`, and `fresh`
/// is an empty workspace on trunk.
fn shop_workspaces() -> Vec<Workspace> {
    vec![ws("movement", "me"), ws("sales", "se"), ws("fresh", "f")]
}

fn shop_nodes() -> Vec<StackNode> {
    vec![
        node("b", &["T"], &["bank-account"], false, &[]),
        node("m", &["b"], &["movement-detail"], false, &[]),
        node("me", &["m"], &[], true, &["movement"]),
        node("s", &["me"], &["sales"], false, &[]),
        node("se", &["s"], &[], true, &["sales"]),
        node("f", &["T"], &[], true, &["fresh"]),
    ]
}

fn shop_layout() -> WorkspaceLayout {
    let workspaces = shop_workspaces();
    workspace_layout(
        &CommitId::new("T"),
        &workspaces,
        &workspaces,
        &shop_nodes(),
    )
}

/// `(commit, refs)` of each level, base first.
fn levels(bookmarks: &WorkspaceBookmarks) -> Vec<(&str, Vec<&str>)> {
    bookmarks
        .levels
        .iter()
        .map(|level| {
            (
                level.commit.as_str(),
                level.refs.iter().map(String::as_str).collect(),
            )
        })
        .collect()
}

#[test]
fn bookmark_levels_run_from_the_workspace_base_up_to_its_head() {
    let layout = shop_layout();
    let movement = &layout.bookmarks["movement"];
    assert_eq!(movement.base, CommitId::new("T"));
    assert_eq!(movement.tip, CommitId::new("m"));
    assert_eq!(
        levels(movement),
        vec![("b", vec!["bank-account"]), ("m", vec!["movement-detail"]),]
    );
}

#[test]
fn a_stacked_workspace_starts_its_levels_at_its_parent_tip() {
    let layout = shop_layout();
    assert_eq!(layout.parents["sales"].name, "movement");
    assert_eq!(layout.parents["sales"].tip, CommitId::new("me"));
    let sales = &layout.bookmarks["sales"];
    assert_eq!(sales.base, CommitId::new("me"));
    assert_eq!(levels(sales), vec![("s", vec!["sales"])]);
}

#[test]
fn a_workspace_without_bookmarks_has_no_levels() {
    let layout = shop_layout();
    assert!(!layout.bookmarks.contains_key("fresh"));
    assert!(!layout.parents.contains_key("fresh"));
}

#[test]
fn several_refs_on_one_commit_are_one_level_with_sorted_names() {
    let workspaces = vec![ws("x", "x")];
    let nodes = vec![node("x", &["T"], &["team/b", "team/a"], false, &["x"])];
    let layout = workspace_layout(&CommitId::new("T"), &workspaces, &workspaces, &nodes);
    assert_eq!(
        levels(&layout.bookmarks["x"]),
        vec![("x", vec!["team/a", "team/b"])]
    );
}

#[test]
fn a_merge_in_the_range_gives_no_levels() {
    let workspaces = vec![ws("merge", "mg")];
    let nodes = vec![
        node("a", &["T"], &["alpha"], false, &[]),
        node("c", &["T"], &["beta"], false, &[]),
        node("mg", &["a", "c"], &[], false, &["merge"]),
    ];
    let layout = workspace_layout(&CommitId::new("T"), &workspaces, &workspaces, &nodes);
    assert!(!layout.bookmarks.contains_key("merge"));
}

fn entry(name: &str, head: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: ws(name, head),
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }
}

/// A live project listing the shop workspaces, with their layout applied.
fn shop_state() -> AppState {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let entries = vec![
        entry("movement", "me"),
        entry("sales", "se"),
        entry("fresh", "f"),
    ];
    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    let layout = shop_layout();
    state.parents = layout.parents;
    state.bookmarks = layout.bookmarks;
    state
}

fn rows(state: &AppState) -> Vec<SidebarItem> {
    sidebar(state)
        .into_iter()
        .find(|project| project.live)
        .expect("live project")
        .rows
}

fn movement_row(state: &AppState) -> SidebarItem {
    rows(state)
        .into_iter()
        .find(|row| row.level.is_none() && row.name == "movement")
        .expect("movement row")
}

fn load_levels(effects: &[Effect]) -> Vec<(CommitId, CommitId, u64)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::LoadLevelStats {
                base,
                head,
                request,
                ..
            } => Some((base.clone(), head.clone(), *request)),
            _ => None,
        })
        .collect()
}

#[test]
fn loose_rows_have_their_own_section_and_never_change_the_checkout_rail_or_empty_group() {
    let baseline = shop_state();
    let before = sidebar(&baseline).into_iter().next().unwrap();
    let mut state = shop_state();
    let mut loose = entry("team/topic", "topic");
    loose.workspace.kind = WorkspaceKind::Bookmark;
    loose.workspace.path = repo().root;
    loose.stats = Load::Ready(DiffStats {
        files: 1,
        additions: 2,
        deletions: 1,
    });
    let mut empty = loose.clone();
    empty.workspace.name = "empty-bookmark".to_string();
    empty.stats = Load::Ready(DiffStats::default());
    let mut hidden = loose.clone();
    hidden.workspace.name = "hidden-bookmark".to_string();
    hidden.review.hidden = true;
    let mut pending = loose.clone();
    pending.workspace.name = "pending-bookmark".to_string();
    pending.stats = Load::Idle;
    state.workspaces.extend([loose, empty, hidden, pending]);
    state.bookmarks.insert(
        "team/topic".to_string(),
        shop_layout().bookmarks["movement"].clone(),
    );
    state
        .open_levels
        .insert((repo().root, "team/topic".to_string()));

    let shown = sidebar(&state).into_iter().next().unwrap();
    assert_eq!(shown.rows, before.rows);
    assert_eq!(shown.rail, before.rail);
    assert_eq!(shown.empty, before.empty);
    assert_eq!(shown.bookmark_rows.len(), 3);
    assert_eq!(shown.bookmark_rows[0].name, "team/topic");
    assert!(shown.bookmark_rows[0].checkout_path.is_none());
    assert_eq!(
        shown.bookmark_rows[1].level.as_ref().unwrap().label,
        "bank-account"
    );
    assert_eq!(
        shown.bookmark_rows[2].level.as_ref().unwrap().label,
        "movement-detail"
    );

    state.show_hidden = true;
    let shown = sidebar(&state).into_iter().next().unwrap();
    assert_eq!(shown.bookmark_rows.last().unwrap().name, "hidden-bookmark");
    assert!(
        !shown
            .bookmark_rows
            .iter()
            .any(|row| row.name == "empty-bookmark")
    );
}

#[test]
fn a_folded_workspace_shows_its_level_count_and_no_sub_rows() {
    let state = shop_state();
    let movement = movement_row(&state);
    assert_eq!(movement.levels, 2);
    assert!(!movement.levels_open);
    assert!(rows(&state).iter().all(|row| row.level.is_none()));
}

#[test]
fn unfolding_puts_one_sub_row_per_level_under_the_workspace_row() {
    let mut state = shop_state();
    update(
        &mut state,
        Msg::ToggleLevels {
            project: repo().root,
            workspace: "movement".to_string(),
        },
    );
    let rows = rows(&state);
    let names: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
    let movement = names
        .iter()
        .position(|name| *name == "movement")
        .expect("row");
    let movement_row = &rows[movement];
    let first = &rows[movement + 1];
    let second = &rows[movement + 2];
    let (first_level, second_level) = (
        first.level.as_ref().unwrap(),
        second.level.as_ref().unwrap(),
    );
    assert_eq!(first_level.label, "bank-account");
    assert_eq!(second_level.label, "movement-detail");
    assert_eq!(second_level.name, "movement-detail");
    assert_eq!(first.parent.as_deref(), Some("movement"));
    assert!(!movement_row.stacked);
    assert!(
        first.stacked && second.stacked,
        "a level hangs from a root workspace as a stacked child does"
    );
    assert_eq!(
        rows[movement + 3].name,
        "sales",
        "stacked child follows the sub-rows"
    );
    assert!(rows[movement].levels_open);
}

/// `(row, start_row, start, turn, last)` of each connector of the live project.
fn connectors(state: &AppState) -> Vec<(usize, usize, SidebarConnectorStart, bool, bool)> {
    let projects = sidebar(state);
    let mut layout = SidebarConnectors::default();
    layout.update(&projects);
    layout
        .for_project(&repo().root)
        .iter()
        .map(|edge| (edge.row, edge.start_row, edge.start, edge.turn, edge.last))
        .collect()
}

#[test]
fn levels_of_a_root_workspace_hang_in_its_child_lane_off_the_rail() {
    use SidebarConnectorStart::*;
    let mut state = shop_state();
    let folded = sidebar(&state)[0].rail.clone();
    update(
        &mut state,
        Msg::ToggleLevels {
            project: repo().root,
            workspace: "movement".to_string(),
        },
    );
    let project = sidebar(&state)
        .into_iter()
        .find(|project| project.live)
        .unwrap();
    let names: Vec<_> = project.rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "movement",
            "movement\u{1}b",
            "movement\u{1}m",
            "sales",
            "fresh"
        ]
    );
    assert_eq!(
        project.rail.len(),
        folded.len(),
        "levels never join the rail"
    );
    // Both levels and the stacked `sales` turn off `movement`'s ring in one
    // lane; no edge reaches the stacked column.
    assert_eq!(
        connectors(&state),
        [
            (1, 0, ParentRingBottom, true, false),
            (2, 1, ElbowBottom, true, false),
            (3, 2, ElbowBottom, true, true),
        ]
    );
}

#[test]
fn a_level_inserted_below_an_open_one_is_a_new_row_and_keeps_the_open_ones() {
    use SidebarConnectorStart::*;
    let mut state = shop_state();
    update(
        &mut state,
        Msg::ToggleLevels {
            project: repo().root,
            workspace: "movement".to_string(),
        },
    );
    let before = rows(&state);
    let mut nodes = shop_nodes();
    nodes[1] = node("m", &["u"], &["movement-detail"], false, &[]);
    nodes.insert(1, node("u", &["b"], &["under"], false, &[]));
    let workspaces = shop_workspaces();
    state.bookmarks =
        workspace_layout(&CommitId::new("T"), &workspaces, &workspaces, &nodes).bookmarks;

    let after = rows(&state);
    let levels: Vec<_> = after
        .iter()
        .filter_map(|row| Some((row.name.as_str(), row.level.as_ref()?.label.as_str())))
        .collect();
    assert_eq!(
        levels,
        [
            ("movement\u{1}b", "bank-account"),
            ("movement\u{1}u", "under"),
            ("movement\u{1}m", "movement-detail"),
        ],
        "each row is keyed by its commit, so `m` keeps its row and label"
    );
    assert!(
        !before.iter().any(|row| row.name == "movement\u{1}u"),
        "the inserted level takes no older row's key"
    );
    assert_eq!(
        connectors(&state),
        [
            (1, 0, ParentRingBottom, true, false),
            (2, 1, ElbowBottom, true, false),
            (3, 2, ElbowBottom, true, false),
            (4, 3, ElbowBottom, true, true),
        ]
    );
}

#[test]
fn each_level_is_read_once_and_then_cached() {
    let mut state = shop_state();
    let root = repo().root;
    let first = update(
        &mut state,
        Msg::ToggleLevels {
            project: root.clone(),
            workspace: "movement".to_string(),
        },
    );
    let requested = load_levels(&first);
    assert_eq!(
        requested
            .iter()
            .map(|(base, head, _)| (base.as_str(), head.as_str()))
            .collect::<Vec<_>>(),
        vec![("T", "b"), ("b", "m")]
    );
    update(
        &mut state,
        Msg::ToggleLevels {
            project: root.clone(),
            workspace: "movement".to_string(),
        },
    );
    let reopened = update(
        &mut state,
        Msg::ToggleLevels {
            project: root.clone(),
            workspace: "movement".to_string(),
        },
    );
    assert!(
        load_levels(&reopened).is_empty(),
        "known pairs are not read again"
    );

    for (base, head, request) in requested {
        update(
            &mut state,
            Msg::LevelStatsLoaded {
                root: root.clone(),
                base,
                head,
                request,
                result: Ok(DiffStats {
                    files: 2,
                    additions: 3,
                    deletions: 1,
                }),
            },
        );
    }
    let rows = rows(&state);
    let bank = rows.iter().find(|row| {
        row.level
            .as_ref()
            .is_some_and(|level| level.label == "bank-account")
    });
    assert_eq!(
        bank.and_then(|row| row.stats),
        Some(DiffStats {
            files: 2,
            additions: 3,
            deletions: 1,
        })
    );
}

#[test]
fn clicking_a_level_opens_its_range_and_the_tip_opens_on_the_working_copy() {
    let mut state = shop_state();
    let root = repo().root;
    update(
        &mut state,
        Msg::ToggleLevels {
            project: root.clone(),
            workspace: "movement".to_string(),
        },
    );
    update(
        &mut state,
        Msg::OpenBookmarkLevel {
            project: root.clone(),
            workspace: "movement".to_string(),
            commit: CommitId::new("b"),
        },
    );
    let open = state.open.as_ref().expect("workspace open");
    assert_eq!(open.name, "movement");
    assert_eq!(
        open.comparison,
        Comparison::Range {
            base: CommitId::new("T"),
            head: Some(CommitId::new("b")),
        }
    );
    let rows = rows(&state);
    let bank = rows
        .iter()
        .find(|row| {
            row.level
                .as_ref()
                .is_some_and(|level| level.label == "bank-account")
        })
        .unwrap();
    let movement = rows
        .iter()
        .find(|row| row.level.is_none() && row.name == "movement")
        .unwrap();
    assert!(bank.active, "the open level takes the selection");
    assert!(!movement.active, "its workspace row does not");

    update(
        &mut state,
        Msg::OpenBookmarkLevel {
            project: root,
            workspace: "movement".to_string(),
            commit: CommitId::new("m"),
        },
    );
    // The checkout is already open: the tip waits as the pending comparison,
    // so the shown diff stays until the tip's read arrives.
    assert_eq!(
        state
            .open
            .as_ref()
            .expect("workspace open")
            .pending_comparison,
        Some(Comparison::Range {
            base: CommitId::new("b"),
            head: None,
        })
    );
}

#[test]
fn a_level_read_for_a_superseded_request_is_ignored() {
    let mut state = shop_state();
    let root = repo().root;
    let requested = load_levels(&update(
        &mut state,
        Msg::ToggleLevels {
            project: root.clone(),
            workspace: "movement".to_string(),
        },
    ));
    let (base, head, request) = requested[0].clone();
    update(
        &mut state,
        Msg::LevelStatsLoaded {
            root: root.clone(),
            base: base.clone(),
            head: head.clone(),
            request: request + 100,
            result: Ok(DiffStats::default()),
        },
    );
    let stale = rows(&state);
    assert!(
        stale
            .iter()
            .find(|row| row
                .level
                .as_ref()
                .is_some_and(|level| level.label == "bank-account"))
            .unwrap()
            .stats
            .is_none()
    );
}
