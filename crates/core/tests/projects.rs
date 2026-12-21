use std::path::{Path, PathBuf};

use reviu_core::app::palette::{Command, PaletteGroup, PaletteMsg};
use reviu_core::app::projects::project_paths;
use reviu_core::app::state::{
    AppState, Comparison, DiffStats, Effect, Load, Msg, Route, Settings, WorkspaceEntry,
    refresh_workspaces, update,
};
use reviu_core::app::view::{ProjectState, SidebarProject, sidebar};
use reviu_core::domain::config::{Config, LaunchApp};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::review::{ReviewStatus, WorkspaceReview};
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, Repo, Revision, Workspace, WorkspaceLayout, WorkspaceParent,
};
use reviu_core::ports::Snapshot;

fn path(name: &str) -> PathBuf {
    PathBuf::from("/src").join(name)
}

fn repo(name: &str) -> Repo {
    Repo {
        name: name.into(),
        root: path(name),
    }
}

fn entry(project: &str, name: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: Workspace {
            name: name.into(),
            path: path(project).join(name),
            head: Revision {
                commit: CommitId::new(format!("{project}-head")),
                change: ChangeId::new("change"),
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

fn loaded_projects(declared: &[&str], discovered: &[&str]) -> Msg {
    Msg::ConfigLoaded(Ok((
        Config {
            projects: declared.iter().map(|name| path(name)).collect(),
            has_projects_key: true,
            editor: Some("Zed".into()),
            ..Config::default()
        },
        discovered.iter().map(|name| path(name)).collect(),
    )))
}

fn live(state: &mut AppState, project: &str, entries: Vec<WorkspaceEntry>) -> Vec<Effect> {
    update(state, Msg::RepoLoaded(Ok((repo(project), entries))))
}

fn overview(state: &mut AppState, project: &str, entries: Vec<WorkspaceEntry>) -> Vec<Effect> {
    update(
        state,
        Msg::OverviewLoaded {
            path: path(project),
            result: Ok((repo(project), entries)),
        },
    )
}

fn open(project: &str, workspace: &str) -> Msg {
    Msg::OpenProjectWorkspace {
        project: path(project),
        workspace: workspace.into(),
    }
}

fn project_slots(state: &AppState) -> Vec<(&Path, bool)> {
    state
        .projects
        .iter()
        .map(|slot| (slot.path.as_path(), slot.declared))
        .collect()
}

fn adds(effects: &[Effect]) -> Vec<&Path> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::AddProject(path) => Some(path.as_path()),
            _ => None,
        })
        .collect()
}

fn parent_request(effects: &[Effect], root: &str) -> Option<u64> {
    let mut reads = effects.iter().filter_map(|effect| match effect {
        Effect::LoadParents {
            path: key,
            repo,
            request,
        } if *key == path(root) && repo.root == *key => Some(*request),
        _ => None,
    });
    let request = reads.next();
    assert!(
        reads.next().is_none(),
        "multiple parents requests for {root}: {effects:?}"
    );
    request
}

fn parents(root: &str, request: u64, edges: &[(&str, &str, &str)]) -> Msg {
    Msg::ParentsLoaded {
        root: path(root),
        request,
        result: Ok(WorkspaceLayout {
            parents: edges
                .iter()
                .map(|&(child, parent, base)| {
                    (
                        child.to_owned(),
                        WorkspaceParent {
                            name: parent.to_owned(),
                            tip: CommitId::new(base),
                        },
                    )
                })
                .collect(),
            ..WorkspaceLayout::default()
        }),
    }
}

fn answer_parent_stats(state: &mut AppState, effects: &[Effect], files_of: &[(&str, u32)]) {
    for effect in effects {
        let Effect::LoadParentStats {
            repo,
            workspace,
            request,
            ..
        } = effect
        else {
            continue;
        };
        let Some((_, count)) = files_of.iter().find(|(name, _)| *name == workspace.name) else {
            continue;
        };
        update(
            state,
            Msg::ParentStatsLoaded {
                root: repo.root.clone(),
                workspace: workspace.name.clone(),
                request: *request,
                result: Ok(files(*count)),
            },
        );
    }
}

fn parents_failed(root: &str, request: u64) -> Msg {
    Msg::ParentsLoaded {
        root: path(root),
        request,
        result: Err("parents unavailable".into()),
    }
}

fn poll(state: &mut AppState, root: &str, listing: &[WorkspaceEntry]) -> Vec<Effect> {
    state
        .accept_background(Msg::RepoLoaded(Ok((repo(root), listing.to_vec()))))
        .unwrap_or_default()
}

fn rows(project: &SidebarProject) -> Vec<(&str, bool, u32, bool)> {
    project
        .rows
        .iter()
        .map(|row| (row.name.as_str(), row.stacked, row.more, row.open))
        .collect()
}

fn files(files: u32) -> DiffStats {
    DiffStats {
        files,
        additions: files,
        deletions: 0,
    }
}

fn task_diff(base: &str) -> Diff {
    Diff {
        range: DiffRange {
            base: CommitId::new(base),
            head: CommitId::new("head"),
        },
        files: parse_git_patch("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\n+y\n")
            .unwrap(),
    }
}

#[test]
fn sidebar_rail_lists_project_roots_the_empty_group_and_unfolded_empty_rows() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["live"], &[]));
    let mut root = entry("live", "root");
    root.stats = Load::Ready(files(1));
    let mut child = entry("live", "child");
    child.stats = Load::Ready(files(1));
    let mut other = entry("live", "other");
    other.stats = Load::Ready(files(1));
    let mut clean = entry("live", "clean");
    clean.stats = Load::Ready(files(0));
    let effects = live(&mut state, "live", vec![root, child, other, clean]);
    let request = parent_request(&effects, "live").unwrap();
    let reads = update(
        &mut state,
        parents("live", request, &[("child", "root", "base-tip")]),
    );
    answer_parent_stats(&mut state, &reads, &[("child", 1)]);
    let model = &sidebar(&state)[0];
    assert_eq!(
        model
            .rows
            .iter()
            .map(|row| (row.name.as_str(), row.stacked))
            .collect::<Vec<_>>(),
        [("root", false), ("child", true), ("other", false)]
    );
    assert_eq!(model.rail, [0, 2, 3]);
    assert_eq!(model.empty[0].name, "clean");

    update(&mut state, Msg::ToggleEmpty(path("live")));
    assert_eq!(sidebar(&state)[0].rail, [0, 2, 3, 4]);
    update(&mut state, Msg::SetHideEmpty(true));
    assert_eq!(sidebar(&state)[0].rail, [0, 2]);
    update(&mut state, Msg::SetHideEmpty(false));
    update(&mut state, Msg::ToggleProject(path("live")));
    let folded = &sidebar(&state)[0];
    assert!(folded.folded);
    assert_eq!(folded.rail, [0, 2, 3, 4]);
}

#[test]
fn sidebar_flattens_only_the_unfolded_branch_and_keeps_project_order() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    let names = ["leaf", "first", "base", "middle", "second", "top"];
    let live_effects = live(
        &mut state,
        "live",
        names.iter().map(|name| entry("live", name)).collect(),
    );
    let other_effects = overview(
        &mut state,
        "other",
        names.iter().map(|name| entry("other", name)).collect(),
    );
    let edges = [
        ("leaf", "top", "tip4"),
        ("first", "base", "tip1"),
        ("middle", "base", "tip1"),
        ("second", "base", "tip1"),
        ("top", "middle", "tip2"),
    ];
    for (project, effects) in [("live", live_effects), ("other", other_effects)] {
        update(
            &mut state,
            parents(project, parent_request(&effects, project).unwrap(), &edges),
        );
    }
    let folded = [
        ("base", false, 0, false),
        ("first", true, 0, false),
        ("middle", true, 2, false),
        ("second", true, 0, false),
    ];
    let model = sidebar(&state);
    assert_eq!(rows(&model[0]), folded);
    assert_eq!(rows(&model[1]), folded);
    let toggle = Msg::ToggleStack {
        project: path("live"),
        workspace: "middle".into(),
    };
    update(&mut state, toggle.clone());
    let model = sidebar(&state);
    assert_eq!(
        rows(&model[0]),
        [
            ("base", false, 0, false),
            ("first", true, 0, false),
            ("middle", true, 2, true),
            ("top", true, 0, false),
            ("leaf", true, 0, false),
            ("second", true, 0, false),
        ]
    );
    assert_eq!(
        model[0]
            .rows
            .iter()
            .map(|row| (row.name.as_str(), row.parent.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("base", None),
            ("first", Some("base")),
            ("middle", Some("base")),
            ("top", Some("middle")),
            ("leaf", Some("top")),
            ("second", Some("base")),
        ]
    );
    assert_eq!(rows(&model[1]), folded);
    update(&mut state, toggle);
    assert_eq!(rows(&sidebar(&state)[0]), folded);
}

#[test]
fn empty_and_hidden_parents_promote_their_children_without_counting_them_twice() {
    let mut state = AppState::new();
    let mut entries: Vec<_> = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|name| entry("live", name))
        .collect();
    entries[0].stats = Load::Ready(files(1));
    entries[3].review.hidden = true;
    let listing = live(&mut state, "live", entries);
    let effects = update(
        &mut state,
        parents(
            "live",
            parent_request(&listing, "live").unwrap(),
            &[
                ("b", "a", "tip-a"),
                ("c", "b", "tip-b"),
                ("e", "d", "tip-d"),
            ],
        ),
    );
    for effect in effects {
        let Effect::LoadParentStats {
            repo,
            workspace,
            request,
            ..
        } = effect
        else {
            panic!("expected a parent stats request")
        };
        let stats = files(u32::from(workspace.name != "b"));
        update(
            &mut state,
            Msg::ParentStatsLoaded {
                root: repo.root,
                workspace: workspace.name,
                request,
                result: Ok(stats),
            },
        );
    }
    let model = &sidebar(&state)[0];
    assert_eq!(
        rows(model),
        [
            ("a", false, 0, false),
            ("c", false, 0, false),
            ("e", false, 0, false)
        ]
    );
    assert_eq!(
        model
            .empty
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        ["b"]
    );
}

#[test]
fn parent_stats_are_keyed_to_the_resolved_project_and_never_replace_home_stats() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    let mut read = |root| {
        let mut child = entry(root, "child");
        child.stats = Load::Ready(files(9));
        let list = vec![entry(root, "parent"), child];
        let effects = if root == "live" {
            live(&mut state, root, list)
        } else {
            overview(&mut state, root, list)
        };
        parent_request(&effects, root).unwrap()
    };
    let live_read = read("live");
    let other_read = read("other");
    let live_stats = update(
        &mut state,
        parents("live", live_read, &[("child", "parent", "live-base")]),
    );
    let other_stats = update(
        &mut state,
        parents("other", other_read, &[("child", "parent", "other-base")]),
    );
    for (effects, root, base, count) in [
        (other_stats, "other", "other-base", 2),
        (live_stats, "live", "live-base", 3),
    ] {
        assert!(
            matches!(effects.as_slice(), [Effect::LoadParentStats { repo, workspace, base: id, .. }] if repo.root == path(root) && workspace.path == path(&format!("{root}/child")) && id.as_str() == base)
        );
        let Effect::LoadParentStats { request, .. } = effects[0] else {
            unreachable!()
        };
        update(
            &mut state,
            Msg::ParentStatsLoaded {
                root: path("unknown"),
                workspace: "child".into(),
                request,
                result: Ok(files(99)),
            },
        );
        assert_eq!(
            sidebar(&state)
                .iter()
                .find(|model| model.path == path(root))
                .unwrap()
                .rows[1]
                .stats,
            None
        );
        update(
            &mut state,
            Msg::ParentStatsLoaded {
                root: path(root),
                workspace: "child".into(),
                request,
                result: Ok(files(count)),
            },
        );
    }
    let model = sidebar(&state);
    assert_eq!(model[0].rows[1].stats, Some(files(3)));
    assert_eq!(model[1].rows[1].stats, Some(files(2)));
    assert_eq!(state.workspaces[1].stats, Load::Ready(files(9)));

    let workspaces = state.workspaces.clone();
    let old = live(&mut state, "live", workspaces);
    let changed = update(
        &mut state,
        parents(
            "live",
            parent_request(&old, "live").unwrap(),
            &[("child", "parent", "new-base")],
        ),
    );
    let extract = |effects: &[Effect], expected: &str| {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::LoadParentStats { base, request, .. } if base.as_str() == expected => {
                    Some(*request)
                }
                _ => None,
            })
            .unwrap()
    };
    for (request, count) in [
        (extract(&old, "live-base"), 98),
        (extract(&changed, "new-base"), 4),
    ] {
        update(
            &mut state,
            Msg::ParentStatsLoaded {
                root: path("live"),
                workspace: "child".into(),
                request,
                result: Ok(files(count)),
            },
        );
    }
    assert_eq!(sidebar(&state)[0].rows[1].stats, Some(files(4)));
    let workspaces = state.workspaces.clone();
    let late = live(&mut state, "live", workspaces);
    let promoted = live(
        &mut state,
        "other",
        vec![entry("other", "parent"), entry("other", "child")],
    );
    assert!(
        update(
            &mut state,
            parents(
                "live",
                parent_request(&late, "live").unwrap(),
                &[("child", "parent", "late")]
            )
        )
        .is_empty()
    );
    assert_eq!(state.parents["child"].tip.as_str(), "other-base");
    assert!(
        update(
            &mut state,
            parents_failed("other", parent_request(&promoted, "other").unwrap())
        )
        .is_empty()
    );
    assert_eq!(state.parents["child"].tip.as_str(), "other-base");
}

#[test]
fn refreshing_a_rebased_child_rediscovers_parents_without_changing_the_open_range() {
    let mut state = AppState::new();
    let mut list = vec![
        entry("live", "old"),
        entry("live", "new"),
        entry("live", "child"),
    ];
    let effects = live(&mut state, "live", list.clone());
    update(
        &mut state,
        parents(
            "live",
            parent_request(&effects, "live").unwrap(),
            &[("child", "old", "old-tip")],
        ),
    );
    update(&mut state, open("live", "child"));
    let comparison = state.open.as_ref().unwrap().comparison.clone();
    list[2].workspace.head.commit = CommitId::new("rebased");
    let request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadStats {
                workspace, request, ..
            } if workspace.name == "child" => Some(*request),
            _ => None,
        })
        .unwrap();
    let mut diff = task_diff("trunk");
    diff.range.head = list[2].workspace.head.commit.clone();
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "child".into(),
            request,
            result: Ok(diff),
        },
    );
    let changed = state
        .accept_background(Msg::RepoLoaded(Ok((repo("live"), list.clone()))))
        .unwrap();
    let refresh = parent_request(&changed, "live").unwrap();
    let repeat = state.accept_background(Msg::RepoLoaded(Ok((repo("live"), list))));
    assert!(
        repeat
            .into_iter()
            .flatten()
            .all(|effect| !matches!(effect, Effect::LoadParents { .. }))
    );

    let refreshed = update(
        &mut state,
        parents("live", refresh, &[("child", "new", "new-tip")]),
    );
    assert!(refreshed.iter().any(|effect| matches!(effect, Effect::LoadParentStats { workspace, base, .. } if workspace.name == "child" && base.as_str() == "new-tip")));
    assert!(!refreshed.iter().any(|effect| matches!(
        effect,
        Effect::LoadDiff { .. } | Effect::LoadComparison { .. }
    )));
    assert_eq!(state.parents["child"].name, "new");
    assert_eq!(state.open.as_ref().unwrap().comparison, comparison);
}

#[test]
fn failed_poll_keeps_the_graph_without_retrying_until_a_new_head_or_reload() {
    let mut state = AppState::new();
    let mut listing = vec![entry("live", "parent"), entry("live", "child")];
    let initial = live(&mut state, "live", listing.clone());
    update(
        &mut state,
        parents(
            "live",
            parent_request(&initial, "live").unwrap(),
            &[("child", "parent", "original")],
        ),
    );

    for head in ["first-change", "second-change"] {
        listing[1].workspace.head.commit = CommitId::new(head);
        let request = parent_request(&poll(&mut state, "live", &listing), "live").unwrap();
        assert!(update(&mut state, parents_failed("live", request)).is_empty());
        assert_eq!(state.parents["child"].tip.as_str(), "original");
        for _ in 0..3 {
            assert!(parent_request(&poll(&mut state, "live", &listing), "live").is_none());
        }
    }

    assert!(update(&mut state, Msg::Reload).contains(&Effect::LoadRepo { cwd: path("live") }));
    let reloaded = live(&mut state, "live", listing);
    update(
        &mut state,
        parents_failed("live", parent_request(&reloaded, "live").unwrap()),
    );
    update(&mut state, open("live", "child"));
    assert!(parent_request(&update(&mut state, Msg::Reload), "live").is_some());
}

#[test]
fn a_parent_that_reappears_after_a_failed_read_restores_its_pruned_edge() {
    let mut state = AppState::new();
    let child = entry("live", "child");
    let listing = vec![entry("live", "parent"), child.clone()];
    let initial = live(&mut state, "live", listing.clone());
    let edges = &[("child", "parent", "parent-tip")];
    update(
        &mut state,
        parents("live", parent_request(&initial, "live").unwrap(), edges),
    );
    assert!(sidebar(&state)[0].rows[1].stacked);

    let removed = poll(&mut state, "live", &[child]);
    assert!(state.parents.is_empty());
    assert!(!sidebar(&state)[0].rows[0].stacked);
    update(
        &mut state,
        parents_failed("live", parent_request(&removed, "live").unwrap()),
    );

    let returned = poll(&mut state, "live", &listing);
    update(
        &mut state,
        parents("live", parent_request(&returned, "live").unwrap(), edges),
    );
    assert!(sidebar(&state)[0].rows[1].stacked);
}

#[test]
fn a_slow_poll_applies_before_issuing_one_follow_up_for_the_latest_heads() {
    let mut state = AppState::new();
    let mut listing = vec![entry("live", "parent"), entry("live", "child")];
    let initial = live(&mut state, "live", listing.clone());
    update(
        &mut state,
        parents("live", parent_request(&initial, "live").unwrap(), &[]),
    );

    listing[1].workspace.head.commit = CommitId::new("first-change");
    let slow = parent_request(&poll(&mut state, "live", &listing), "live").unwrap();
    for head in ["second-change", "third-change"] {
        listing[1].workspace.head.commit = CommitId::new(head);
        assert!(parent_request(&poll(&mut state, "live", &listing), "live").is_none());
    }
    assert!(update(&mut state, parents("other", slow, &[])).is_empty());
    let next = update(
        &mut state,
        parents("live", slow, &[("child", "parent", "first-tip")]),
    );
    assert_eq!(state.parents["child"].tip.as_str(), "first-tip");
    let follow_up = parent_request(&next, "live").unwrap();
    let done = update(
        &mut state,
        parents("live", follow_up, &[("child", "parent", "last-tip")]),
    );
    assert_eq!(state.parents["child"].tip.as_str(), "last-tip");
    assert!(parent_request(&done, "live").is_none());
    assert!(parent_request(&poll(&mut state, "live", &listing), "live").is_none());
}

#[test]
fn a_late_layout_cannot_make_a_loose_bookmark_a_stack_child_or_parent() {
    use reviu_core::domain::workspace::WorkspaceKind;

    for forgotten in ["child", "parent"] {
        let mut state = AppState::new();
        let mut listing = vec![
            entry("live", "parent"),
            entry("live", "child"),
            entry("live", "other-parent"),
            entry("live", "other-child"),
        ];
        let initial = live(&mut state, "live", listing.clone());
        let in_flight = parent_request(&initial, "live").unwrap();

        let replacement = listing
            .iter_mut()
            .find(|entry| entry.workspace.name == forgotten)
            .unwrap();
        replacement.workspace.kind = WorkspaceKind::Bookmark;
        replacement.workspace.path = path("live");
        poll(&mut state, "live", &listing);
        update(
            &mut state,
            parents(
                "live",
                in_flight,
                &[
                    ("child", "parent", "old-tip"),
                    ("other-child", "other-parent", "other-tip"),
                ],
            ),
        );
        assert!(
            !state.parents.contains_key("child"),
            "{forgotten} is now a bookmark"
        );
        assert_eq!(state.parents["other-child"].name, "other-parent");
        let effects = update(&mut state, open("live", "child"));
        assert!(effects.iter().any(|effect| matches!(effect, Effect::LoadDiff { workspace, .. } if workspace.name == "child")));
        assert_eq!(state.open.as_ref().unwrap().comparison, Comparison::Task);
    }
}

#[test]
fn heads_that_return_to_the_read_in_flight_drop_the_queued_follow_up() {
    let mut state = AppState::new();
    let mut listing = vec![entry("live", "parent"), entry("live", "child")];
    let initial = live(&mut state, "live", listing.clone());
    update(
        &mut state,
        parents("live", parent_request(&initial, "live").unwrap(), &[]),
    );

    listing[1].workspace.head.commit = CommitId::new("a");
    let slow = parent_request(&poll(&mut state, "live", &listing), "live").unwrap();
    for head in ["b", "a"] {
        listing[1].workspace.head.commit = CommitId::new(head);
        assert!(parent_request(&poll(&mut state, "live", &listing), "live").is_none());
    }
    let done = update(
        &mut state,
        parents("live", slow, &[("child", "parent", "a-tip")]),
    );
    assert_eq!(state.parents["child"].tip.as_str(), "a-tip");
    assert!(parent_request(&done, "live").is_none());
}

#[test]
fn refresh_rereads_stacked_row_stats_even_with_the_same_listed_head() {
    let mut state = AppState::new();
    let list = vec![entry("live", "parent"), entry("live", "child")];
    let full_task_reads = live(&mut state, "live", list.clone());
    let parents_read = parent_request(&full_task_reads, "live").unwrap();
    for effect in full_task_reads {
        if let Effect::LoadStats {
            request, workspace, ..
        } = effect
        {
            let mut diff = task_diff("trunk");
            diff.range.head = workspace.head.commit;
            update(
                &mut state,
                Msg::StatsLoaded {
                    workspace: workspace.name,
                    request,
                    result: Ok(diff),
                },
            );
        }
    }
    let effects = update(
        &mut state,
        parents("live", parents_read, &[("child", "parent", "parent-tip")]),
    );
    let [Effect::LoadParentStats { request, .. }] = effects.as_slice() else {
        panic!("expected a range stats read");
    };
    let request = *request;
    let reply = |count| Msg::ParentStatsLoaded {
        root: path("live"),
        workspace: "child".into(),
        request,
        result: Ok(files(count)),
    };
    update(&mut state, reply(0));
    assert_eq!(sidebar(&state)[0].empty[0].name, "child");
    let initial_home = reviu_core::app::view::home(&state);
    assert!(
        state
            .accept_background(Msg::RepoLoaded(Ok((repo("live"), list))))
            .is_none()
    );

    let reads = state.background_reads(1);
    assert!(reads.iter().any(|effect| matches!(effect, Effect::LoadParentStats { repo, workspace, base, request: id } if repo.root == path("live") && workspace.name == "child" && base.as_str() == "parent-tip" && *id == request)));
    assert!(state.accept_background(reply(2)).is_some());
    assert_eq!(sidebar(&state)[0].rows[1].stats, Some(files(2)));
    assert!(sidebar(&state)[0].empty.is_empty());
    let home = reviu_core::app::view::home(&state);
    assert_eq!(
        (home.additions, home.deletions),
        (initial_home.additions, initial_home.deletions)
    );
    assert_eq!(home.cards[1].stats, initial_home.cards[1].stats);
    assert!(state.accept_background(reply(2)).is_none());
    assert!(state.accept_background(reply(0)).is_some());
    assert_eq!(sidebar(&state)[0].empty[0].name, "child");
}

#[test]
fn opening_on_a_parent_never_reuses_a_full_task_as_the_range() {
    let mut state = AppState::new();
    let listing = live(
        &mut state,
        "live",
        vec![entry("live", "child"), entry("live", "parent")],
    );
    let parents_read = parent_request(&listing, "live").unwrap();
    let full = task_diff("trunk");
    let range = Comparison::Range {
        base: CommitId::new("parent-tip"),
        head: None,
    };
    let opened = update(&mut state, open("live", "child"));
    assert!(matches!(
        opened.as_slice(),
        [Effect::LoadDiff { .. }, Effect::Feedback(_)]
    ));
    let task_request = state.open.as_ref().unwrap().request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request: task_request,
            result: Ok(full.clone()),
        },
    );
    update(
        &mut state,
        parents("live", parents_read, &[("child", "parent", "parent-tip")]),
    );
    assert_eq!(state.open.as_ref().unwrap().comparison, Comparison::Task);
    assert_eq!(
        state.open.as_ref().unwrap().diff.ready().unwrap().as_ref(),
        &full
    );
    update(&mut state, Msg::GoHome);
    let effects = update(&mut state, open("live", "child"));
    assert!(
        matches!(effects.as_slice(), [Effect::LoadComparison { base, head: None, snapshot: Snapshot::Refresh, .. }] if base.as_str() == "parent-tip")
    );
    let opened = state.open.as_ref().unwrap();
    assert_eq!(opened.comparison, range);
    assert_eq!(opened.diff, Load::Loading);
    let request = opened.request;
    let range_diff = task_diff("parent-tip");
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(range_diff.clone()),
        },
    );
    update(&mut state, Msg::GoHome);
    update(&mut state, open("live", "child"));
    assert_eq!(
        state.open.as_ref().unwrap().diff.ready().unwrap().as_ref(),
        &range_diff
    );
    assert!(update(&mut state, Msg::Reload).iter().any(|effect| matches!(effect, Effect::LoadComparison { base, .. } if base.as_str() == "parent-tip")));
    assert!(matches!(
        update(&mut state, Msg::SelectComparison(range.clone())).as_slice(),
        [Effect::LoadComparison { .. }]
    ));
    update(&mut state, open("live", "parent"));
    assert!(update(&mut state, Msg::SelectComparison(range)).is_empty());
}

#[test]
fn declared_paths_win_and_discovered_paths_keep_their_order() {
    let config = Config {
        projects: vec![path("z/"), path("a"), path("z")],
        ..Config::default()
    };
    assert_eq!(
        project_paths(&config, &[path("a/"), path("c"), path("b/"), path("c/")]),
        vec![
            (path("z"), true),
            (path("a"), true),
            (path("c"), false),
            (path("b"), false),
        ]
    );
}

#[test]
fn config_requests_overviews_for_every_slot_except_the_live_one() {
    let mut state = AppState::new();
    live(&mut state, "live", vec![entry("live", "task")]);
    let effects = update(
        &mut state,
        loaded_projects(&["other", "live"], &["found", "other"]),
    );
    assert_eq!(
        effects,
        vec![
            Effect::LoadOverview {
                path: path("other")
            },
            Effect::LoadOverview {
                path: path("found")
            }
        ]
    );
    assert_eq!(
        project_slots(&state),
        vec![
            (Path::new("/src/other"), true),
            (Path::new("/src/live"), true),
            (Path::new("/src/found"), false)
        ]
    );
    assert_eq!(sidebar(&state)[1].rows[0].name, "task");
    assert_eq!(state.projects[1].overview, Load::Idle);
    assert!(overview(&mut state, "live", vec![entry("other", "task")]).is_empty());
    assert_eq!(state.workspaces[0].workspace.path, path("live/task"));
}

fn seeding_legacy_projects(state: &mut AppState, legacy: Vec<Repo>) {
    update(
        state,
        Msg::Started {
            cwd: path("not-a-repo"),
        },
    );
    let config = Msg::ConfigLoaded(Ok((Config::default(), vec![path("found")])));
    let effects = update(state, config);
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::SeedProjects(_)))
    );
    let settings = Msg::SettingsLoaded(Ok(Settings {
        projects: legacy,
        ..Settings::default()
    }));
    assert_eq!(
        update(state, settings.clone()),
        [Effect::SeedProjects(vec![path("legacy"), path("found")])]
    );
    assert!(update(state, settings).is_empty());
    assert!(adds(&live(state, "new", Vec::new())).is_empty());
}

#[test]
fn successful_seed_writes_all_legacy_roots_before_clearing_settings() {
    let mut state = AppState::new();
    let legacy = vec![repo("legacy"), repo("found"), repo("legacy")];
    seeding_legacy_projects(&mut state, legacy.clone());
    assert_eq!(state.settings.projects, legacy);
    let effects = update(&mut state, Msg::ProjectsSeeded(Ok(true)));
    assert!(
        matches!(effects.as_slice(), [Effect::SaveSettings(saved), Effect::LoadConfig] if saved.projects.is_empty())
    );
    assert!(state.settings.projects.is_empty());
}

#[test]
fn skipped_seed_keeps_legacy_settings_if_config_only_discovers_a_legacy_root() {
    let mut state = AppState::new();
    let legacy = vec![repo("legacy"), repo("found")];
    seeding_legacy_projects(&mut state, legacy.clone());
    assert_eq!(
        update(&mut state, Msg::ProjectsSeeded(Ok(false))),
        [Effect::LoadConfig]
    );
    update(&mut state, loaded_projects(&["legacy"], &["found"]));
    let effects = overview(&mut state, "legacy", Vec::new());
    assert_eq!(adds(&effects), [path("new").as_path()]);
    assert!(
        matches!(update(&mut state, Msg::SetWrapCode(false)).as_slice(),
        [Effect::SaveSettings(saved)] if saved.projects == legacy)
    );
}

#[test]
fn skipped_seed_clears_legacy_settings_once_config_alias_is_resolved() {
    let mut state = AppState::new();
    let legacy = vec![repo("legacy"), repo("found")];
    seeding_legacy_projects(&mut state, legacy.clone());
    assert_eq!(
        update(&mut state, Msg::ProjectsSeeded(Ok(false))),
        [Effect::LoadConfig]
    );
    update(&mut state, loaded_projects(&["legacy-alias", "found"], &[]));
    assert_eq!(state.settings.projects, legacy);
    let effects = update(
        &mut state,
        Msg::OverviewLoaded {
            path: path("legacy-alias"),
            result: Ok((repo("legacy"), Vec::new())),
        },
    );
    assert!(
        effects.iter().any(
            |effect| matches!(effect, Effect::SaveSettings(saved) if saved.projects.is_empty())
        )
    );
    assert!(state.settings.projects.is_empty());
}

#[test]
fn failed_seed_leaves_projects_in_subsequent_settings_saves() {
    let mut state = AppState::new();
    update(
        &mut state,
        Msg::ConfigLoaded(Ok((Config::default(), Vec::new()))),
    );
    update(
        &mut state,
        Msg::SettingsLoaded(Ok(Settings {
            projects: vec![repo("legacy")],
            ..Settings::default()
        })),
    );
    assert!(
        update(
            &mut state,
            Msg::ProjectsSeeded(Err("storage unavailable".into()))
        )
        .is_empty()
    );
    assert!(state.notice.is_some());
    assert!(adds(&live(&mut state, "new", Vec::new())).is_empty());
    assert!(
        matches!(update(&mut state, Msg::SetWrapCode(false)).as_slice(),
        [Effect::SaveSettings(saved)] if saved.projects == [repo("legacy")])
    );
}

#[test]
fn explicit_empty_projects_key_does_not_restore_forgotten_legacy_roots() {
    let mut state = AppState::new();
    update(
        &mut state,
        Msg::SettingsLoaded(Ok(Settings {
            projects: vec![repo("old")],
            ..Settings::default()
        })),
    );
    let effects = update(&mut state, loaded_projects(&[], &[]));
    assert!(effects.is_empty());
    assert!(state.projects.is_empty());
}

#[test]
fn new_live_repo_is_added_once_regardless_of_load_order() {
    for config_first in [true, false] {
        let mut state = AppState::new();
        let config = loaded_projects(&["first"], &["found"]);
        let repo = Msg::RepoLoaded(Ok((repo("new"), Vec::new())));
        let (first, last) = if config_first {
            (config, repo)
        } else {
            (repo, config)
        };
        assert!(adds(&update(&mut state, first)).is_empty());
        assert!(adds(&update(&mut state, last)).is_empty());
        assert!(sidebar(&state).iter().any(|project| project.live));
        assert_eq!(
            adds(&overview(&mut state, "first", Vec::new())),
            [Path::new("/src/new")]
        );
        assert_eq!(
            project_slots(&state),
            [
                (Path::new("/src/first"), true),
                (Path::new("/src/new"), true),
                (Path::new("/src/found"), false)
            ]
        );
        assert!(adds(&live(&mut state, "new", Vec::new())).is_empty());
        assert!(state.settings.projects.is_empty());
    }
}

#[test]
fn failed_config_keeps_only_the_live_repo_and_never_writes() {
    let mut state = AppState::new();
    update(
        &mut state,
        Msg::SettingsLoaded(Ok(Settings {
            projects: vec![repo("legacy")],
            ..Settings::default()
        })),
    );
    live(&mut state, "live", Vec::new());
    assert!(update(&mut state, Msg::ConfigLoaded(Err("bad TOML".into()))).is_empty());
    assert!(state.notice.is_some());
    assert_eq!(project_slots(&state), [(Path::new("/src/live"), false)]);
    assert!(adds(&live(&mut state, "next", Vec::new())).is_empty());
    assert_eq!(project_slots(&state), [(Path::new("/src/next"), false)]);
}

#[test]
fn aliases_collapse_into_the_first_slot_without_overwriting_its_review() {
    let mut state = AppState::new();
    update(
        &mut state,
        loaded_projects(&["first", "unrelated", "second"], &[]),
    );
    let listing = |alias: &str, root: &str| Msg::OverviewLoaded {
        path: path(alias),
        result: Ok((repo(root), vec![entry(root, "task")])),
    };
    let effects = update(&mut state, listing("second", "root"));
    assert!(
        matches!(effects.as_slice(), [Effect::LoadOverviewStats { path: key, .. }, Effect::LoadParents { path: parents, .. }] if key == &path("root") && parents == key)
    );
    let mark = Msg::ToggleProjectReviewed {
        project: path("root"),
        workspace: "task".into(),
    };
    assert!(
        matches!(update(&mut state, mark).as_slice(), [Effect::SaveReview { repo: target, .. }] if target == &repo("root"))
    );

    assert!(update(&mut state, listing("first", "root")).is_empty());
    assert_eq!(state.projects.len(), 2);
    assert_eq!(state.projects[0].path, path("first"));
    assert_eq!(sidebar(&state)[0].path, path("root"));
    for alias in ["first", "second"] {
        assert!(
            update(
                &mut state,
                Msg::ToggleProjectHidden {
                    project: path(alias),
                    workspace: "task".into(),
                }
            )
            .is_empty()
        );
        update(
            &mut state,
            Msg::OverviewStatsLoaded {
                path: path(alias),
                request: overview_stats_request(&effects, "task"),
                workspace: "task".into(),
                result: Err("stale".into()),
            },
        );
    }
    let entry = &state.projects[0].overview.ready().unwrap().workspaces[0];
    assert!(entry.stats.is_loading());
    assert!(entry.review.reviewed_at.is_some());
    assert!(!entry.review.hidden);

    let effects = update(&mut state, Msg::Reload);
    assert!(effects.contains(&Effect::LoadOverview { path: path("root") }));
    assert!(!effects.contains(&Effect::LoadOverview {
        path: path("first")
    }));
    assert!(update(&mut state, listing("root", "wrong-root")).is_empty());
    assert!(state.projects[0].overview.is_loading());
    assert!(!update(&mut state, listing("root", "root")).is_empty());
    assert_eq!(
        update(&mut state, Msg::ForgetProject(path("root"))),
        [
            Effect::RemoveProject(path("first")),
            Effect::RemoveProject(path("second")),
        ]
    );
}

#[test]
fn a_delayed_alias_listing_cannot_fill_in_for_an_established_roots_reload() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["alias", "root"], &[]));
    overview(&mut state, "root", vec![entry("root", "old")]);
    update(&mut state, Msg::Reload);
    assert!(
        update(
            &mut state,
            Msg::OverviewLoaded {
                path: path("alias"),
                result: Ok((repo("root"), vec![entry("root", "stale")])),
            }
        )
        .is_empty()
    );

    assert_eq!(project_slots(&state), [(Path::new("/src/alias"), true)]);
    assert_eq!(sidebar(&state)[0].path, path("root"));
    assert!(state.projects[0].overview.is_loading());
    overview(&mut state, "root", vec![entry("root", "current")]);
    assert_eq!(sidebar(&state)[0].rows[0].name, "current");
}

#[test]
fn the_live_read_resolves_its_launch_alias_without_appending_the_root() {
    for config_first in [true, false] {
        let mut state = AppState::new();
        update(
            &mut state,
            Msg::Started {
                cwd: path("launch-alias"),
            },
        );
        let config = loaded_projects(&["launch-alias"], &[]);
        let live_read = Msg::RepoLoaded(Ok((repo("root"), vec![entry("root", "task")])));
        let (first, last) = if config_first {
            (config, live_read)
        } else {
            (live_read, config)
        };
        assert!(adds(&update(&mut state, first)).is_empty());
        assert!(adds(&update(&mut state, last)).is_empty());
        assert_eq!(
            project_slots(&state),
            [(Path::new("/src/launch-alias"), true)]
        );
        let groups = sidebar(&state);
        assert!(groups[0].live);
        assert_eq!(groups[0].path, path("root"));
    }
}

#[test]
fn a_different_launch_alias_is_not_added_before_the_configured_alias_resolves() {
    let mut state = AppState::new();
    update(
        &mut state,
        Msg::Started {
            cwd: path("launch-alias"),
        },
    );
    update(&mut state, loaded_projects(&["configured-alias"], &[]));
    assert!(adds(&live(&mut state, "root", vec![entry("root", "task")])).is_empty());
    let effects = update(
        &mut state,
        Msg::OverviewLoaded {
            path: path("configured-alias"),
            result: Ok((repo("root"), vec![entry("root", "stale")])),
        },
    );
    assert!(adds(&effects).is_empty());
    assert_eq!(
        project_slots(&state),
        [(path("configured-alias").as_path(), true)]
    );
    assert_eq!(sidebar(&state)[0].rows[0].name, "task");
}

#[test]
fn an_alias_of_the_live_repository_uses_only_the_live_review() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["alias", "root"], &[]));
    live(&mut state, "root", vec![entry("root", "real")]);
    let result = Ok((repo("root"), vec![entry("root", "stale")]));
    assert!(
        update(
            &mut state,
            Msg::OverviewLoaded {
                path: path("alias"),
                result
            }
        )
        .is_empty()
    );
    assert_eq!(state.projects.len(), 1);
    let groups = sidebar(&state);
    assert_eq!(groups[0].path, path("root"));
    assert!(groups[0].live);
    assert_eq!(groups[0].rows[0].name, "real");
    assert!(update(&mut state, Msg::ForgetProject(path("root"))).is_empty());
}

#[test]
fn demotion_finishes_pending_stats_as_an_overview_without_working_flags() {
    use reviu_core::ports::ThreadInfo;

    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["a", "b"], &[]));
    let mut working = entry("a", "shared");
    working.stats = Load::Loading;
    working.threads.push(ThreadInfo {
        id: "agent".into(),
        title: "Agent".into(),
        working: true,
        awaiting_user: false,
        url: String::new(),
        updated_at: String::new(),
        here: true,
    });
    let effects = live(
        &mut state,
        "a",
        vec![working, entry("a", "idle"), entry("a", "ready")],
    );
    answer_stats(&mut state, &effects, &[("ready", 1)]);
    let request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadStats {
                workspace, request, ..
            } if workspace.name == "shared" => Some(*request),
            _ => None,
        })
        .unwrap();

    let effects = live(&mut state, "b", vec![entry("b", "shared")]);
    let overview_stats: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::LoadOverviewStats {
                path: key,
                repo,
                workspace,
                ..
            } if key == &path("a") && repo.root == path("a") => Some(workspace.name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(overview_stats, ["shared", "idle"]);
    assert!(!sidebar(&state)[0].rows.iter().any(|row| row.working));

    let old_live_stats = Msg::StatsLoaded {
        workspace: "shared".into(),
        request,
        result: Err("old live reply".into()),
    };
    let before = state.workspaces[0].stats.clone();
    update(&mut state, old_live_stats.clone());
    assert_eq!(state.workspaces[0].stats, before);
    live(&mut state, "a", vec![entry("a", "shared")]);
    let before = state.workspaces[0].stats.clone();
    update(&mut state, old_live_stats);
    assert_eq!(state.workspaces[0].stats, before);
}

#[test]
fn a_switch_opens_only_the_latest_matching_target_and_keeps_old_live_entries() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["a", "b", "c"], &[]));
    live(&mut state, "a", vec![entry("a", "kept")]);
    assert_eq!(
        update(&mut state, open("b", "one")),
        vec![Effect::SwitchProject { path: path("b") }]
    );
    assert_eq!(state.pending_open, Some((path("b"), "one".into())));
    assert_eq!(
        update(&mut state, open("c", "two")),
        vec![Effect::SwitchProject { path: path("c") }]
    );
    update(&mut state, Msg::ProjectSwitchFailed(path("b")));
    assert_eq!(state.pending_open, Some((path("c"), "two".into())));
    let other = overview(&mut state, "b", vec![entry("b", "one")]);
    let effects = live(&mut state, "c", vec![entry("c", "two")]);
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadDiff { .. } | Effect::LoadComparison { .. }
    )));
    update(
        &mut state,
        parents("b", parent_request(&other, "b").unwrap(), &[]),
    );
    assert_eq!(state.pending_open, Some((path("c"), "two".into())));
    let finished = update(
        &mut state,
        parents_failed("c", parent_request(&effects, "c").unwrap()),
    );
    assert!(finished.iter().any(|effect| matches!(effect, Effect::LoadDiff { repo, workspace, .. } if repo.root == path("c") && workspace.path == path("c/two"))));
    assert_eq!(state.open.as_ref().unwrap().comparison, Comparison::Task);
    assert!(state.pending_open.is_none());
    assert!(matches!(state.route, Route::Workspace { ref name, .. } if name == "two"));
    assert_eq!(
        state.projects[0].overview.ready().unwrap().workspaces[0]
            .workspace
            .path,
        path("a/kept")
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadOverview { .. }))
    );
}

#[test]
fn a_child_rebased_while_inactive_opens_on_its_fresh_parent() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    let listing = vec![
        entry("other", "old"),
        entry("other", "new"),
        entry("other", "child"),
    ];
    live(&mut state, "live", vec![entry("live", "task")]);
    let overview = overview(&mut state, "other", listing.clone());
    update(
        &mut state,
        parents(
            "other",
            parent_request(&overview, "other").unwrap(),
            &[("child", "old", "old-tip")],
        ),
    );
    assert_eq!(
        state.projects[1].overview.ready().unwrap().parents["child"].name,
        "old"
    );
    update(&mut state, open("other", "child"));
    let effects = live(&mut state, "other", listing);
    assert_eq!(
        state.parents["child"].name, "old",
        "the overview's graph draws the rows until the fresh one"
    );
    assert_eq!(state.route, Route::Home);
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::LoadDiff { .. } | Effect::LoadComparison { .. } | Effect::LoadParentStats { .. }
    )));

    let opened = update(
        &mut state,
        parents(
            "other",
            parent_request(&effects, "other").unwrap(),
            &[("child", "new", "new-tip")],
        ),
    );
    assert!(opened.iter().any(|effect| matches!(effect, Effect::LoadComparison { repo, workspace, base, head: None, .. } if repo.root == path("other") && workspace.name == "child" && base.as_str() == "new-tip")));
    assert!(state.pending_open.is_none());
}

fn pending_child_open() -> (AppState, Vec<WorkspaceEntry>, u64) {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    live(&mut state, "live", vec![entry("live", "task")]);
    update(&mut state, open("other", "child"));
    let listing = vec![
        entry("other", "old"),
        entry("other", "new"),
        entry("other", "child"),
    ];
    let effects = live(&mut state, "other", listing.clone());
    assert_eq!(state.route, Route::Home);
    assert_eq!(state.pending_open, Some((path("other"), "child".into())));
    (state, listing, parent_request(&effects, "other").unwrap())
}

#[test]
fn polls_with_new_heads_never_settle_or_starve_the_pending_open() {
    let (mut state, mut listing, pending) = pending_child_open();
    for head in ["first", "second", "third"] {
        listing[2].workspace.head.commit = CommitId::new(head);
        let read = parent_request(&poll(&mut state, "other", &listing), "other").unwrap();
        let reply = update(
            &mut state,
            parents("other", read, &[("child", "old", "poll-tip")]),
        );
        assert!(parent_request(&reply, "other").is_none());
        assert_eq!(state.route, Route::Home);
        assert_eq!(state.parents["child"].tip.as_str(), "poll-tip");
    }
    listing[2].workspace.head.commit = CommitId::new("fourth");
    let last_poll = parent_request(&poll(&mut state, "other", &listing), "other").unwrap();

    let opened = update(
        &mut state,
        parents("other", pending, &[("child", "new", "open-tip")]),
    );
    assert!(opened.iter().any(|effect| matches!(effect, Effect::LoadComparison { workspace, base, head: None, .. } if workspace.name == "child" && base.as_str() == "open-tip")));
    assert!(state.pending_open.is_none());
    assert_eq!(state.parents["child"].tip.as_str(), "poll-tip");
    let comparison = state.open.as_ref().unwrap().comparison.clone();
    update(
        &mut state,
        parents("other", last_poll, &[("child", "new", "later-tip")]),
    );
    assert_eq!(state.open.as_ref().unwrap().comparison, comparison);
}

#[test]
fn reload_during_pending_open_uses_the_replacement_listing_without_waiting_for_the_old_read() {
    let (mut state, mut listing, pending) = pending_child_open();
    assert!(update(&mut state, Msg::Reload).contains(&Effect::LoadRepo { cwd: path("other") }));
    listing[2].workspace.head.commit = CommitId::new("rebased");
    let reloaded = live(&mut state, "other", listing);
    let replacement = parent_request(&reloaded, "other").unwrap();
    assert_ne!(replacement, pending);

    let old = update(
        &mut state,
        parents("other", pending, &[("child", "old", "old-tip")]),
    );
    assert!(old.is_empty());
    assert_eq!(state.route, Route::Home);
    assert!(state.parents.is_empty());
    let opened = update(
        &mut state,
        parents("other", replacement, &[("child", "new", "new-tip")]),
    );
    assert!(opened.iter().any(|effect| matches!(effect, Effect::LoadComparison { workspace, base, head: None, .. } if workspace.name == "child" && base.as_str() == "new-tip")));
    assert!(state.pending_open.is_none());
}

#[test]
fn feedback_failure_cancels_the_reload_and_pending_open_with_a_notice() {
    let (mut state, listing, pending) = pending_child_open();
    update(&mut state, Msg::Reload);
    state.cancel_reload_for_pending_feedback();
    assert!(state.pending_open.is_none());
    assert!(!state.repo_reload_pending());
    assert!(
        state
            .notice
            .as_ref()
            .unwrap()
            .text
            .contains("Se canceló la apertura del workspace")
    );
    assert!(
        update(
            &mut state,
            parents("other", pending, &[("child", "old", "old-tip")])
        )
        .is_empty()
    );
    assert_eq!(state.route, Route::Home);
    assert!(parent_request(&poll(&mut state, "other", &listing), "other").is_some());
}

#[test]
fn failed_reload_clears_the_pending_open_even_before_its_target_is_live() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    live(&mut state, "live", vec![entry("live", "task")]);
    update(&mut state, open("other", "child"));
    update(&mut state, Msg::Reload);
    update(&mut state, Msg::RepoLoaded(Err("repo unavailable".into())));
    assert!(state.pending_open.is_none());
    assert!(state.notice.is_some());
}

#[test]
fn reload_during_pending_open_reports_a_removed_workspace() {
    let (mut state, mut listing, pending) = pending_child_open();
    update(&mut state, Msg::Reload);
    assert!(
        update(
            &mut state,
            parents("other", pending, &[("child", "old", "old-tip")])
        )
        .is_empty()
    );
    listing.pop();
    let reloaded = live(&mut state, "other", listing);
    let replacement = parent_request(&reloaded, "other").unwrap();
    assert!(state.pending_open.is_some());
    assert!(update(&mut state, parents("other", replacement, &[])).is_empty());
    assert!(state.pending_open.is_none());
    assert_eq!(state.route, Route::Home);
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("El workspace ya no está disponible")
    );
}

#[test]
fn opening_a_live_workspace_replaces_a_pending_open_but_keeps_its_parent_graph() {
    let (mut state, listing, pending) = pending_child_open();
    update(&mut state, open("other", "new"));
    assert!(state.pending_open.is_none());
    update(
        &mut state,
        parents("other", pending, &[("child", "old", "old-tip")]),
    );
    assert!(matches!(state.route, Route::Workspace { ref name, .. } if name == "new"));
    assert_eq!(state.parents["child"].tip.as_str(), "old-tip");
    assert!(parent_request(&poll(&mut state, "other", &listing), "other").is_none());
}

#[test]
fn a_failed_pending_read_opens_on_task_even_if_a_poll_found_a_parent() {
    let (mut state, mut listing, pending) = pending_child_open();
    listing[2].workspace.head.commit = CommitId::new("changed");
    let read = parent_request(&poll(&mut state, "other", &listing), "other").unwrap();
    update(
        &mut state,
        parents("other", read, &[("child", "old", "poll-tip")]),
    );
    assert_eq!(state.route, Route::Home);
    let opened = update(&mut state, parents_failed("other", pending));
    assert!(opened.iter().any(
        |effect| matches!(effect, Effect::LoadDiff { workspace, .. } if workspace.name == "child")
    ));
    assert_eq!(state.open.as_ref().unwrap().comparison, Comparison::Task);
    assert_eq!(state.parents["child"].tip.as_str(), "poll-tip");
    assert!(state.pending_open.is_none());
}

#[test]
fn forgetting_the_target_clears_the_intent_and_drops_its_pending_parent_read() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    live(&mut state, "live", vec![entry("live", "task")]);
    let effects = overview(&mut state, "other", vec![entry("other", "child")]);
    update(&mut state, open("other", "child"));
    update(&mut state, Msg::ForgetProject(path("other")));
    assert!(state.pending_open.is_none());
    assert!(
        update(
            &mut state,
            parents("other", parent_request(&effects, "other").unwrap(), &[])
        )
        .is_empty()
    );
    assert_eq!(state.repo.ready(), Some(&repo("live")));
}

#[test]
fn switch_failure_keeps_the_live_view_and_another_open_cancels_the_intent() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    live(&mut state, "live", vec![entry("live", "task")]);
    update(&mut state, open("live", "task"));
    let current = state.route.clone();
    update(&mut state, open("other", "task"));
    update(&mut state, Msg::ProjectSwitchFailed(path("other")));
    assert_eq!(state.route, current);
    assert_eq!(state.repo.ready(), Some(&repo("live")));
    assert!(state.pending_open.is_none());
    assert!(state.notice.is_some());

    update(&mut state, open("other", "task"));
    update(&mut state, Msg::OpenWorkspace("task".into()));
    assert!(state.pending_open.is_none());
}

#[test]
fn a_workspace_that_disappeared_before_the_switch_finishes_leaves_home() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["next"], &[]));
    update(&mut state, open("next", "gone"));
    let loaded = live(&mut state, "next", Vec::new());
    let effects = update(
        &mut state,
        parents("next", parent_request(&loaded, "next").unwrap(), &[]),
    );
    assert!(state.pending_open.is_none());
    assert_eq!(state.route, Route::Home);
    assert!(state.notice.is_some());
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadDiff { .. }))
    );
}

#[test]
fn overviews_get_stats_and_only_manual_reload_reissues_their_listing() {
    let mut state = AppState::new();
    live(&mut state, "live", vec![entry("live", "task")]);
    update(
        &mut state,
        loaded_projects(&["other", "live", "third"], &[]),
    );
    let effects = overview(&mut state, "other", vec![entry("other", "task")]);
    assert_eq!(
        effects,
        vec![
            Effect::LoadOverviewStats {
                path: path("other"),
                request: overview_stats_request(&effects, "task"),
                repo: repo("other"),
                workspace: entry("other", "task").workspace
            },
            Effect::LoadParents {
                path: path("other"),
                repo: repo("other"),
                request: parent_request(&effects, "other").unwrap(),
            }
        ]
    );
    overview(&mut state, "third", vec![entry("third", "task")]);
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("new-head"),
        },
        files: parse_git_patch("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\n+y\n")
            .unwrap(),
    };
    update(
        &mut state,
        Msg::OverviewStatsLoaded {
            path: path("other"),
            request: overview_stats_request(&effects, "task"),
            workspace: "task".into(),
            result: Ok(diff),
        },
    );
    let sidebar = sidebar(&state);
    assert_eq!(sidebar[0].rows[0].stats.unwrap().files, 1);
    assert_eq!(sidebar[1].rows[0].stats, None);
    assert_eq!(sidebar[2].rows[0].stats, None);
    assert!(state.workspaces[0].stats.ready().is_none());
    assert_eq!(
        state.workspaces[0].workspace.head.commit,
        CommitId::new("live-head")
    );
    let effects = update(&mut state, Msg::Reload);
    assert!(effects.contains(&Effect::LoadOverview {
        path: path("other")
    }));
    assert!(effects.contains(&Effect::LoadOverview {
        path: path("third")
    }));
    assert!(!effects.contains(&Effect::LoadOverview { path: path("live") }));
}

#[test]
fn overview_review_writes_target_their_repo_and_unreadable_reviews_are_not_overwritten() {
    let mut state = AppState::new();
    live(&mut state, "live", vec![entry("live", "task")]);
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    let mut unreadable = entry("other", "unreadable");
    unreadable.review_error = Some("broken".into());
    overview(
        &mut state,
        "other",
        vec![entry("other", "task"), unreadable.clone()],
    );
    let review = |workspace: &str| Msg::ToggleProjectReviewed {
        project: path("other"),
        workspace: workspace.into(),
    };
    let hide = |workspace: &str| Msg::ToggleProjectHidden {
        project: path("other"),
        workspace: workspace.into(),
    };
    let reviewed = WorkspaceReview {
        reviewed_at: Some(CommitId::new("other-head")),
        ..WorkspaceReview::default()
    };
    assert_eq!(
        update(&mut state, review("task")),
        vec![Effect::SaveReview {
            repo: repo("other"),
            workspace: "task".into(),
            review: reviewed.clone()
        }]
    );
    assert_eq!(
        update(&mut state, hide("task")),
        vec![Effect::SaveReview {
            repo: repo("other"),
            workspace: "task".into(),
            review: WorkspaceReview {
                hidden: true,
                ..reviewed
            }
        }]
    );
    update(&mut state, review("task"));
    assert_eq!(
        update(&mut state, hide("task")),
        vec![Effect::SaveReview {
            repo: repo("other"),
            workspace: "task".into(),
            review: WorkspaceReview::default()
        }]
    );
    assert!(update(&mut state, review("unreadable")).is_empty());
    assert!(update(&mut state, hide("unreadable")).is_empty());
    assert_eq!(state.workspaces[0].review, WorkspaceReview::default());
    assert_eq!(
        state.projects[1].overview.ready().unwrap().workspaces[1].review,
        unreadable.review
    );
}

#[test]
fn only_declared_non_live_projects_can_be_removed() {
    let mut state = AppState::new();
    live(&mut state, "live", Vec::new());
    update(&mut state, loaded_projects(&["live", "other"], &["found"]));
    assert!(update(&mut state, Msg::ForgetProject(path("live"))).is_empty());
    assert!(update(&mut state, Msg::ForgetProject(path("found"))).is_empty());
    update(&mut state, open("other", "task"));
    assert_eq!(
        update(&mut state, Msg::ForgetProject(path("other"))),
        vec![Effect::RemoveProject(path("other"))]
    );
    assert!(overview(&mut state, "other", vec![entry("other", "task")]).is_empty());
    assert_eq!(state.projects.len(), 2);
    assert!(state.pending_open.is_none());
}

#[test]
fn launcher_uses_the_named_app_and_the_chosen_overview_checkout() {
    let mut state = AppState::new();
    live(&mut state, "live", vec![entry("live", "task")]);
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    overview(&mut state, "other", vec![entry("other", "task")]);
    let msg = |app| Msg::OpenIn {
        project: path("other"),
        workspace: "task".into(),
        app,
    };
    assert_eq!(
        update(&mut state, msg(LaunchApp::Editor)),
        vec![Effect::OpenWith {
            app: "Zed".into(),
            path: path("other/task")
        }]
    );
    assert!(update(&mut state, msg(LaunchApp::Terminal)).is_empty());
}

#[test]
fn a_launch_failure_explains_which_app_failed() {
    let mut state = AppState::new();
    update(&mut state, Msg::OpenWithFinished(Ok(())));
    assert!(state.notice.is_none());
    let failure = "No se pudo abrir en Zed";
    let effects = update(&mut state, Msg::OpenWithFinished(Err(failure.into())));
    assert!(effects.is_empty());
    assert_eq!(state.notice.unwrap().text, failure);
}

#[test]
fn sidebar_reports_project_state_and_empty_rows() {
    let mut state = AppState::new();
    let mut marked = entry("live", "marked");
    marked.review.mark_reviewed(&marked.workspace.head.commit);
    let mut hidden = entry("live", "hidden");
    hidden.review.hidden = true;
    let mut default = entry("live", "default");
    for entry in [&mut marked, &mut hidden, &mut default] {
        entry.stats = Load::Ready(DiffStats {
            files: 2,
            additions: 3,
            deletions: 1,
        });
    }
    let mut empty = entry("live", "empty");
    empty.stats = Load::Ready(DiffStats::default());
    live(
        &mut state,
        "live",
        vec![marked, empty, hidden, default, entry("live", "unknown")],
    );
    update(
        &mut state,
        loaded_projects(&["live", "loading", "failed"], &[]),
    );
    update(
        &mut state,
        Msg::OverviewLoaded {
            path: path("failed"),
            result: Err("missing".into()),
        },
    );
    update(&mut state, Msg::ToggleProject(path("loading")));
    update(&mut state, Msg::ToggleEmpty(path("live")));
    let groups = sidebar(&state);
    assert_eq!(groups[1].state, ProjectState::Loading);
    assert!(groups[1].folded);
    assert_eq!(groups[2].state, ProjectState::Failed("missing".into()));
    let live_group = &groups[0];
    assert_eq!(live_group.state, ProjectState::Ready);
    assert!(live_group.live && live_group.empty_open);
    assert_eq!(live_group.empty[0].name, "empty");
    assert_eq!(live_group.rows[0].status, ReviewStatus::Reviewed);
    assert_eq!(
        live_group
            .rows
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["marked", "unknown", "default"]
    );
    assert!(
        live_group
            .rows
            .iter()
            .chain(&live_group.empty)
            .all(|item| !item.stacked && item.more == 0 && !item.open)
    );

    update(&mut state, Msg::SetHideEmpty(true));
    update(&mut state, Msg::ShowHidden(true));
    let groups = sidebar(&state);
    assert!(groups[0].empty.is_empty());
    assert!(
        groups[0]
            .rows
            .iter()
            .any(|row| row.name == "hidden" && row.hidden)
    );
}

#[test]
fn home_and_the_palette_reach_every_loaded_project_with_the_open_one_first() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["other", "live", "cold"], &[]));
    live(&mut state, "live", vec![entry("live", "mine")]);
    overview(&mut state, "other", vec![entry("other", "theirs")]);

    let home = reviu_core::app::view::home(&state);
    let cards: Vec<_> = home
        .cards
        .iter()
        .map(|card| (card.project.clone(), card.repo.as_str(), card.name.as_str()))
        .collect();
    assert_eq!(
        cards,
        [
            (path("live"), "live", "mine"),
            (path("other"), "other", "theirs"),
        ],
        "a project still loading has nothing to list yet"
    );
    assert_eq!(
        (home.total, home.next.as_deref()),
        (1, Some("mine")),
        "the totals stay the open project's"
    );

    let workspaces: Vec<_> = reviu_core::app::palette::items(&state, "")
        .into_iter()
        .filter(|item| item.group == PaletteGroup::Workspaces)
        .map(|item| (item.title, item.detail, item.command))
        .collect();
    assert_eq!(
        workspaces,
        [
            (
                "mine".to_string(),
                "Sin revisar".to_string(),
                Command::OpenWorkspace("mine".into()),
            ),
            (
                "theirs".to_string(),
                "Sin revisar · other".to_string(),
                Command::OpenProjectWorkspace {
                    project: path("other"),
                    workspace: "theirs".into(),
                },
            ),
        ]
    );
}

#[test]
fn confirming_another_projects_workspace_in_the_palette_switches_to_it() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    live(&mut state, "live", vec![entry("live", "mine")]);
    overview(&mut state, "other", vec![entry("other", "theirs")]);

    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(&mut state, Msg::Palette(PaletteMsg::Query("theirs".into())));
    let effects = update(&mut state, Msg::Palette(PaletteMsg::Confirm));

    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::SwitchProject { path: root } if *root == path("other"))),
        "{effects:?}"
    );
    assert!(state.palette.is_none());
}

#[test]
fn home_shows_the_five_latest_active_workspaces_and_orders_projects_by_activity() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["live", "other", "idle"], &[]));
    let active = |project: &str, name: &str, at: Option<i64>| {
        let mut entry = entry(project, name);
        entry.workspace.active_at = at;
        entry
    };
    live(
        &mut state,
        "live",
        vec![active("live", "a", Some(10)), active("live", "b", None)],
    );
    // The first and oldest of "other" is older than anything in "live": only its latest counts.
    overview(
        &mut state,
        "other",
        vec![
            active("other", "y", Some(5)),
            active("other", "z", Some(40)),
        ],
    );
    overview(&mut state, "idle", vec![active("idle", "q", None)]);

    let cards: Vec<String> = reviu_core::app::view::home(&state)
        .cards
        .into_iter()
        .map(|card| card.name)
        .collect();
    assert_eq!(
        cards,
        ["z", "a", "y", "b", "q"],
        "the latest active lead, across projects; unknown times keep the sidebar's order after them"
    );

    let projects: Vec<String> = reviu_core::app::view::projects(&state)
        .into_iter()
        .map(|project| project.name)
        .collect();
    assert_eq!(
        projects,
        ["other", "live", "idle"],
        "a project is as active as its latest workspace"
    );
}

fn groups(project: SidebarProject) -> (Vec<String>, Vec<String>) {
    let names = |items: Vec<reviu_core::app::view::SidebarItem>| {
        items.into_iter().map(|item| item.name).collect()
    };
    (names(project.rows), names(project.empty))
}

fn live_groups(state: &AppState) -> (Vec<String>, Vec<String>) {
    groups(
        sidebar(state)
            .into_iter()
            .find(|project| project.live)
            .expect("a live project"),
    )
}

fn project_groups(state: &AppState, project: &str) -> (Vec<String>, Vec<String>) {
    groups(
        sidebar(state)
            .into_iter()
            .find(|slot| slot.path == path(project))
            .expect("a listed project"),
    )
}

fn overview_stats_reads<'a>(effects: &'a [Effect], project: &str) -> Vec<&'a str> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::LoadOverviewStats {
                path: key,
                workspace,
                ..
            } if *key == path(project) => Some(workspace.name.as_str()),
            _ => None,
        })
        .collect()
}

fn switched_to_known_project() -> AppState {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["a", "b"], &[]));
    live(&mut state, "a", vec![entry("a", "kept")]);
    overview_with_stats(&mut state, "b", &[("feature", 1), ("default", 0)]);
    state
}

fn known_split() -> (Vec<String>, Vec<String>) {
    (vec!["feature".into()], vec!["default".into()])
}

fn stats_reads(effects: &[Effect]) -> Vec<&str> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::LoadStats { workspace, .. } => Some(workspace.name.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_project_that_becomes_live_keeps_its_known_empty_workspaces_out_of_the_rows() {
    let mut state = switched_to_known_project();

    let effects = live(
        &mut state,
        "b",
        vec![entry("b", "feature"), entry("b", "default")],
    );

    assert_eq!(live_groups(&state), known_split());
    assert_eq!(stats_reads(&effects), ["feature", "default"]);
}

#[test]
fn a_project_left_before_its_stats_arrive_rereads_them_and_keeps_the_known_ones() {
    let mut state = switched_to_known_project();
    live(
        &mut state,
        "b",
        vec![entry("b", "feature"), entry("b", "default")],
    );

    let effects = live(&mut state, "a", vec![entry("a", "kept")]);

    assert_eq!(overview_stats_reads(&effects, "b"), ["feature", "default"]);
    assert_eq!(project_groups(&state, "b"), known_split());
}

#[test]
fn a_switch_during_an_overview_reload_keeps_known_empty_workspaces_out_of_the_rows() {
    let mut state = switched_to_known_project();
    update(&mut state, Msg::Reload);

    live(
        &mut state,
        "b",
        vec![entry("b", "feature"), entry("b", "default")],
    );

    assert_eq!(live_groups(&state), known_split());
}

fn stats_diff(head: &CommitId, count: u32) -> Diff {
    let patch: String = (0..count)
        .map(|file| {
            format!(
                "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1 +1 @@\n-x\n+y\n"
            )
        })
        .collect();
    Diff {
        range: DiffRange {
            base: CommitId::new("trunk"),
            head: head.clone(),
        },
        files: parse_git_patch(&patch).unwrap(),
    }
}

fn answer_stats(state: &mut AppState, effects: &[Effect], files: &[(&str, u32)]) {
    for effect in effects {
        let Effect::LoadStats {
            workspace, request, ..
        } = effect
        else {
            continue;
        };
        let Some((_, count)) = files.iter().find(|(name, _)| *name == workspace.name) else {
            continue;
        };
        update(
            state,
            Msg::StatsLoaded {
                workspace: workspace.name.clone(),
                request: *request,
                result: Ok(stats_diff(&workspace.head.commit, *count)),
            },
        );
    }
}

fn answer_overview_stats(state: &mut AppState, effects: &[Effect], files: &[(&str, u32)]) {
    for effect in effects {
        let Effect::LoadOverviewStats {
            path,
            workspace,
            request,
            ..
        } = effect
        else {
            continue;
        };
        let Some((_, count)) = files.iter().find(|(name, _)| *name == workspace.name) else {
            continue;
        };
        update(
            state,
            Msg::OverviewStatsLoaded {
                path: path.clone(),
                request: *request,
                workspace: workspace.name.clone(),
                result: Ok(stats_diff(&workspace.head.commit, *count)),
            },
        );
    }
}

#[test]
fn a_late_overview_stats_reply_cannot_replace_the_newer_listing_head() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    live(&mut state, "live", vec![entry("live", "task")]);
    let first = entry("other", "task");
    let old = overview(&mut state, "other", vec![first.clone()]);
    update(&mut state, Msg::Reload);
    let mut newer = first;
    newer.workspace.head.commit = CommitId::new("newer-head");
    let new = overview(&mut state, "other", vec![newer]);
    answer_overview_stats(&mut state, &old, &[("task", 3)]);
    let task = |state: &AppState| {
        state
            .projects
            .iter()
            .find_map(|slot| {
                let overview = slot.overview.ready()?;
                (overview.repo.root == path("other")).then(|| overview.workspaces[0].clone())
            })
            .unwrap()
    };
    assert!(task(&state).stats.is_loading());
    assert_eq!(
        task(&state).workspace.head.commit,
        CommitId::new("newer-head")
    );
    answer_overview_stats(&mut state, &new, &[("task", 1)]);
    assert_eq!(task(&state).stats.ready().unwrap().files, 1);
}

fn overview_with_stats(state: &mut AppState, project: &str, files: &[(&str, u32)]) {
    let listing = files.iter().map(|(name, _)| entry(project, name)).collect();
    let effects = overview(state, project, listing);
    answer_overview_stats(state, &effects, files);
}

fn live_with_stats(state: &mut AppState, project: &str, files: &[(&str, u32)]) {
    let listing = files.iter().map(|(name, _)| entry(project, name)).collect();
    let effects = live(state, project, listing);
    answer_stats(state, &effects, files);
}

#[test]
fn a_reload_keeps_a_known_empty_workspace_out_of_the_rows() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["a"], &[]));
    live_with_stats(&mut state, "a", &[("feature", 1), ("default", 0)]);

    live(
        &mut state,
        "a",
        vec![entry("a", "feature"), entry("a", "default")],
    );

    assert_eq!(
        live_groups(&state),
        (vec!["feature".into()], vec!["default".into()])
    );
}

#[test]
fn a_workspace_whose_head_moved_stays_a_row_until_its_stats_arrive() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["a", "b"], &[]));
    live(&mut state, "a", vec![entry("a", "kept")]);
    overview_with_stats(&mut state, "b", &[("default", 0)]);
    let mut moved = entry("b", "default");
    moved.workspace.head.commit = CommitId::new("b-moved");

    live(&mut state, "b", vec![moved]);

    assert_eq!(live_groups(&state), (vec!["default".into()], Vec::new()));
}

#[test]
fn a_failed_read_keeps_the_workspace_a_row_after_the_next_reload() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["a"], &[]));
    live_with_stats(&mut state, "a", &[("feature", 1), ("default", 0)]);
    let effects = live(
        &mut state,
        "a",
        vec![entry("a", "feature"), entry("a", "default")],
    );
    let request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadStats {
                workspace, request, ..
            } if workspace.name == "default" => Some(*request),
            _ => None,
        })
        .expect("a stats read for default");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "default".into(),
            request,
            result: Err("jj failed".into()),
        },
    );

    live(
        &mut state,
        "a",
        vec![entry("a", "feature"), entry("a", "default")],
    );

    assert_eq!(
        live_groups(&state),
        (vec!["feature".into(), "default".into()], Vec::new())
    );
}

#[test]
fn a_head_moved_by_a_poll_is_reread_after_switching_away_and_back() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["a", "b"], &[]));
    live_with_stats(&mut state, "a", &[("feature", 1), ("default", 0)]);
    let mut moved = entry("a", "default");
    moved.workspace.head.commit = CommitId::new("a-moved");
    let listing = || vec![entry("a", "feature"), moved.clone()];
    refresh_workspaces(&mut state, &repo("a"), listing());

    let effects = live(&mut state, "b", vec![entry("b", "kept")]);

    assert_eq!(overview_stats_reads(&effects, "a"), ["default"]);
    let moved_row = (vec!["feature".into(), "default".into()], Vec::new());
    assert_eq!(project_groups(&state, "a"), moved_row);
    live(&mut state, "a", listing());
    assert_eq!(live_groups(&state), moved_row);
}

#[test]
fn a_discarded_alias_listing_keeps_the_live_fallback() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["alias", "root"], &[]));
    live_with_stats(&mut state, "root", &[("feature", 1), ("default", 0)]);
    live(
        &mut state,
        "root",
        vec![entry("root", "feature"), entry("root", "default")],
    );
    let mut moved = entry("root", "default");
    moved.workspace.head.commit = CommitId::new("root-moved");

    update(
        &mut state,
        Msg::OverviewLoaded {
            path: path("alias"),
            result: Ok((repo("root"), vec![entry("root", "feature"), moved])),
        },
    );

    assert_eq!(
        live_groups(&state),
        (vec!["feature".into()], vec!["default".into()])
    );
}

fn overview_stats_request(effects: &[Effect], name: &str) -> u64 {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadOverviewStats {
                workspace, request, ..
            } if workspace.name == name => Some(*request),
            _ => None,
        })
        .expect("overview stats request")
}

fn hiding_empty() -> Msg {
    Msg::SettingsLoaded(Ok(Settings {
        hide_empty: true,
        ..Settings::default()
    }))
}

#[test]
fn a_project_with_nothing_to_list_is_inert_and_sorts_after_projects_with_rows() {
    let mut state = AppState::new();
    update(&mut state, hiding_empty());
    update(
        &mut state,
        loaded_projects(&["quiet", "cleaned", "live", "loading", "failed"], &[]),
    );
    let mut task = entry("live", "task");
    task.stats = Load::Ready(files(1));
    live(&mut state, "live", vec![task]);
    overview(&mut state, "quiet", Vec::new());
    let reads = overview(&mut state, "cleaned", vec![entry("cleaned", "done")]);
    update(
        &mut state,
        Msg::OverviewLoaded {
            path: path("failed"),
            result: Err("missing".into()),
        },
    );
    let order = |state: &AppState| -> Vec<(String, bool)> {
        sidebar(state)
            .into_iter()
            .map(|project| (project.name, project.inert))
            .collect()
    };
    let named = |rows: &[(&str, bool)]| -> Vec<(String, bool)> {
        rows.iter()
            .map(|(name, inert)| (name.to_string(), *inert))
            .collect()
    };
    assert_eq!(
        order(&state),
        named(&[
            ("cleaned", false),
            ("live", false),
            ("loading", false),
            ("failed", false),
            ("quiet", true),
        ]),
        "a project whose only workspace is unread keeps its place"
    );

    answer_overview_stats(&mut state, &reads, &[("done", 0)]);
    assert_eq!(
        order(&state),
        named(&[
            ("live", false),
            ("loading", false),
            ("failed", false),
            ("quiet", true),
            ("cleaned", true),
        ]),
        "once its read says it has nothing to list, it moves once, keeping config order"
    );

    update(&mut state, Msg::SetHideEmpty(false));
    let cleaned = sidebar(&state)
        .into_iter()
        .find(|project| project.name == "cleaned")
        .expect("cleaned project");
    assert!(
        !cleaned.inert && cleaned.empty[0].name == "done",
        "with hide_empty off its Sin cambios group gives it something to list"
    );
}

#[test]
fn home_settles_once_every_listing_and_every_first_read_has_answered() {
    let settled = |state: &AppState| reviu_core::app::view::home(state).settled;
    let mut state = AppState::new();
    update(&mut state, hiding_empty());
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    live(&mut state, "live", Vec::new());
    assert!(!settled(&state), "another project's overview is still due");

    let reads = overview(&mut state, "other", vec![entry("other", "task")]);
    assert!(
        !settled(&state),
        "a workspace still waits for its first read"
    );

    answer_overview_stats(&mut state, &reads, &[("task", 0)]);
    assert!(settled(&state));
    assert!(reviu_core::app::view::home(&state).cards.is_empty());
}

/// Project "b" known from its overview: `feature`, and `child` stacked on it
/// with changes of its own but none against `feature`'s tip.
fn known_stack(feature_files: u32) -> AppState {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["a", "b"], &[]));
    live_with_stats(&mut state, "a", &[("kept", 1)]);
    let listing = vec![entry("b", "feature"), entry("b", "child")];
    let effects = overview(&mut state, "b", listing);
    answer_overview_stats(
        &mut state,
        &effects,
        &[("feature", feature_files), ("child", 1)],
    );
    let reads = update(
        &mut state,
        parents(
            "b",
            parent_request(&effects, "b").unwrap(),
            &[("child", "feature", "feature-tip")],
        ),
    );
    answer_parent_stats(&mut state, &reads, &[("child", 0)]);
    state
}

#[test]
fn a_stacked_row_known_empty_against_its_parent_stays_out_of_the_rows_when_its_project_goes_live() {
    let mut state = known_stack(1);
    let split = (vec!["feature".into()], vec!["child".into()]);
    assert_eq!(project_groups(&state, "b"), split);

    let effects = live(
        &mut state,
        "b",
        vec![entry("b", "feature"), entry("b", "child")],
    );

    assert!(
        effects.iter().any(|effect| matches!(effect, Effect::LoadParentStats { workspace, .. } if workspace.name == "child")),
        "the promoted project still rereads the stacked row"
    );
    assert_eq!(live_groups(&state), split);
}

#[test]
fn a_project_whose_only_row_is_stacked_and_empty_stays_inert_through_a_switch() {
    let mut state = known_stack(0);
    update(&mut state, hiding_empty());
    let inert = |state: &AppState| {
        sidebar(state)
            .into_iter()
            .find(|project| project.path == path("b"))
            .expect("project b")
            .inert
    };
    assert!(inert(&state));

    live(
        &mut state,
        "b",
        vec![entry("b", "feature"), entry("b", "child")],
    );

    assert!(inert(&state), "the header never leaves the inert group");
}

#[test]
fn a_stacked_row_waits_for_its_first_parent_relative_read_under_hide_empty() {
    let mut state = AppState::new();
    update(&mut state, hiding_empty());
    update(&mut state, loaded_projects(&["a"], &[]));
    let effects = live(
        &mut state,
        "a",
        vec![entry("a", "feature"), entry("a", "child")],
    );
    answer_stats(&mut state, &effects, &[("feature", 1), ("child", 1)]);
    let reads = update(
        &mut state,
        parents(
            "a",
            parent_request(&effects, "a").unwrap(),
            &[("child", "feature", "feature-tip")],
        ),
    );
    assert_eq!(live_groups(&state), (vec!["feature".into()], Vec::new()));

    answer_parent_stats(&mut state, &reads, &[("child", 0)]);

    assert_eq!(live_groups(&state), (vec!["feature".into()], Vec::new()));
}

#[test]
fn an_open_palette_lists_another_projects_workspace_once_its_stats_arrive() {
    let mut state = AppState::new();
    update(&mut state, hiding_empty());
    update(&mut state, loaded_projects(&["live", "other"], &[]));
    live_with_stats(&mut state, "live", &[("mine", 1), ("also", 1)]);
    let effects = overview(&mut state, "other", vec![entry("other", "theirs")]);
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(&mut state, Msg::Palette(PaletteMsg::Move(1)));
    let selected = |state: &AppState| {
        let palette = state.palette.as_ref().expect("an open palette");
        palette.items[palette.selected].command.clone()
    };
    assert_eq!(selected(&state), Command::OpenWorkspace("also".into()));

    answer_overview_stats(&mut state, &effects, &[("theirs", 1)]);

    let palette = state.palette.as_ref().expect("an open palette");
    assert!(palette.items.iter().any(|item| item.command
        == Command::OpenProjectWorkspace {
            project: path("other"),
            workspace: "theirs".into(),
        }));
    assert_eq!(selected(&state), Command::OpenWorkspace("also".into()));
}

#[test]
fn home_waits_for_legacy_projects_to_be_seeded_before_it_settles() {
    let settled = |state: &AppState| reviu_core::app::view::home(state).settled;
    let mut state = AppState::new();
    update(
        &mut state,
        Msg::Started {
            cwd: path("not-a-repo"),
        },
    );
    update(&mut state, Msg::RepoLoaded(Err("not a repository".into())));
    update(
        &mut state,
        Msg::ConfigLoaded(Ok((Config::default(), Vec::new()))),
    );
    let effects = update(
        &mut state,
        Msg::SettingsLoaded(Ok(Settings {
            projects: vec![repo("legacy")],
            ..Settings::default()
        })),
    );
    assert_eq!(effects, [Effect::SeedProjects(vec![path("legacy")])]);
    assert!(!settled(&state), "the config holds no project yet");

    update(&mut state, Msg::ProjectsSeeded(Ok(true)));
    update(&mut state, loaded_projects(&["legacy"], &[]));
    assert!(!settled(&state), "the seeded project is still loading");
    overview(&mut state, "legacy", Vec::new());
    assert!(settled(&state));
}

fn task_read(effects: &[Effect], project: &str, workspace: &str) -> Option<u64> {
    effects.iter().find_map(|effect| match effect {
        Effect::LoadDiff {
            request,
            repo,
            workspace: read,
            ..
        } if repo.root == path(project) && read.path == path(project).join(workspace) => {
            Some(*request)
        }
        _ => None,
    })
}

fn at_head(project: &str, name: &str, head: &str) -> WorkspaceEntry {
    let mut entry = entry(project, name);
    entry.workspace.head.commit = CommitId::new(head);
    entry
}

/// Lists `project` live and answers the parents read a pending open waits for.
fn arrive(state: &mut AppState, project: &str, listing: Vec<WorkspaceEntry>) -> Vec<Effect> {
    let mut effects = live(state, project, listing);
    if let Some(request) = parent_request(&effects, project) {
        effects.extend(update(state, parents(project, request, &[])));
    }
    effects
}

fn shown(state: &AppState) -> Option<(&str, &Diff)> {
    let open = state.open.as_ref()?;
    Some((open.name.as_str(), open.diff.ready()?.as_ref()))
}

fn answer_task(state: &mut AppState, effects: &[Effect], project: &str, workspace: &str) -> Diff {
    let request = task_read(effects, project, workspace).expect("a task read");
    let diff = stats_diff(&CommitId::new(format!("{project}-head")), 1);
    update(
        state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff.clone()),
        },
    );
    diff
}

/// `a` is live with nothing open; `b` has an overview with `feature`, unstacked.
fn known_unstacked_project() -> AppState {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["a", "b"], &[]));
    arrive(&mut state, "a", vec![entry("a", "kept")]);
    let effects = overview(&mut state, "b", vec![entry("b", "feature")]);
    update(
        &mut state,
        parents("b", parent_request(&effects, "b").unwrap(), &[]),
    );
    answer_overview_stats(&mut state, &effects, &[("feature", 1)]);
    state
}

#[test]
fn a_switch_reads_the_clicked_task_with_the_listing_and_shows_it_once_listed() {
    let mut state = known_unstacked_project();

    let effects = update(&mut state, open("b", "feature"));
    assert!(effects.contains(&Effect::SwitchProject { path: path("b") }));
    let request =
        task_read(&effects, "b", "feature").expect("the task read starts with the switch");
    let early = stats_diff(&CommitId::new("b-head"), 1);
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(early.clone()),
        },
    );
    assert_eq!(state.route, Route::Home, "nothing opens before the listing");

    arrive(&mut state, "b", vec![entry("b", "feature")]);

    assert_eq!(shown(&state), Some(("feature", &early)));
}

#[test]
fn an_early_task_read_is_dropped_when_the_listing_shows_another_head() {
    let mut state = known_unstacked_project();
    let effects = update(&mut state, open("b", "feature"));
    let request = task_read(&effects, "b", "feature").unwrap();
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(stats_diff(&CommitId::new("b-head"), 1)),
        },
    );

    let effects = arrive(&mut state, "b", vec![at_head("b", "feature", "b-moved")]);

    let open = state.open.as_ref().expect("the switch opens the workspace");
    assert_eq!(open.name, "feature");
    assert!(open.diff.ready().is_none());
    assert!(
        task_read(&effects, "b", "feature").is_some(),
        "it reads the listed head"
    );
}

#[test]
fn a_task_read_that_lands_after_the_listing_fills_the_open_only_at_the_listed_head() {
    for (listed, fills) in [("b-head", true), ("b-moved", false)] {
        let mut state = known_unstacked_project();
        let effects = update(&mut state, open("b", "feature"));
        let request = task_read(&effects, "b", "feature").unwrap();
        arrive(&mut state, "b", vec![at_head("b", "feature", listed)]);
        assert!(shown(&state).is_none());

        let late = stats_diff(&CommitId::new("b-head"), 1);
        update(
            &mut state,
            Msg::DiffLoaded {
                request,
                result: Ok(late.clone()),
            },
        );

        assert_eq!(shown(&state).is_some(), fills, "listed at {listed}");
    }
}

#[test]
fn a_read_ahead_at_the_listed_head_cannot_replace_a_newer_preview() {
    let mut state = known_unstacked_project();
    let effects = update(&mut state, open("b", "feature"));
    let ahead = task_read(&effects, "b", "feature").unwrap();
    let effects = arrive(&mut state, "b", vec![entry("b", "feature")]);
    let request = task_read(&effects, "b", "feature").unwrap();
    let head = CommitId::new("working");
    let preview = stats_diff(&head, 1);
    update(
        &mut state,
        Msg::DiffPreview {
            request,
            diff: preview.clone(),
        },
    );
    update(
        &mut state,
        Msg::DiffLoaded {
            request: ahead,
            result: Ok(stats_diff(&CommitId::new("b-head"), 2)),
        },
    );
    let open = state.open.as_ref().unwrap();
    assert!(open.diff.is_loading());
    assert_eq!(open.displayed_diff().map(AsRef::as_ref), Some(&preview));

    let full = stats_diff(&head, 3);
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(full.clone()),
        },
    );
    assert_eq!(shown(&state), Some(("feature", &full)));
}

#[test]
fn a_task_read_ahead_never_replaces_a_newer_read_of_the_same_task() {
    let mut state = known_unstacked_project();
    let effects = update(&mut state, open("b", "feature"));
    let ahead = task_read(&effects, "b", "feature").unwrap();
    let listing = vec![entry("b", "feature"), entry("b", "other")];
    let effects = arrive(&mut state, "b", listing);
    let newer = stats_diff(&CommitId::new("b-head"), 2);
    update(
        &mut state,
        Msg::DiffLoaded {
            request: task_read(&effects, "b", "feature").unwrap(),
            result: Ok(newer.clone()),
        },
    );

    update(
        &mut state,
        Msg::DiffLoaded {
            request: ahead,
            result: Ok(stats_diff(&CommitId::new("b-head"), 1)),
        },
    );
    assert_eq!(shown(&state), Some(("feature", &newer)));
    update(&mut state, Msg::OpenWorkspace("other".into()));
    update(&mut state, Msg::OpenWorkspace("feature".into()));
    assert_eq!(shown(&state), Some(("feature", &newer)));
}

#[test]
fn a_stacked_workspace_is_not_read_ahead_of_its_switch() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["a", "b"], &[]));
    arrive(&mut state, "a", vec![entry("a", "kept")]);
    let effects = overview(
        &mut state,
        "b",
        vec![entry("b", "base"), entry("b", "child")],
    );
    update(
        &mut state,
        parents(
            "b",
            parent_request(&effects, "b").unwrap(),
            &[("child", "base", "base-tip")],
        ),
    );

    let effects = update(&mut state, open("b", "child"));

    assert_eq!(effects, vec![Effect::SwitchProject { path: path("b") }]);
}

#[test]
fn switching_back_to_another_project_restores_its_cached_task_and_view() {
    for (listed, restored) in [("a-head", true), ("a-moved", false)] {
        let mut state = known_unstacked_project();
        let effects = update(&mut state, Msg::OpenWorkspace("kept".into()));
        let read = answer_task(&mut state, &effects, "a", "kept");
        update(&mut state, Msg::SetFilter("a".into()));
        update(&mut state, open("b", "feature"));
        arrive(&mut state, "b", vec![entry("b", "feature")]);

        update(&mut state, open("a", "kept"));
        arrive(&mut state, "a", vec![at_head("a", "kept", listed)]);

        let open = state.open.as_ref().unwrap();
        assert_eq!(open.name, "kept");
        assert_eq!(
            open.diff.ready().map(|diff| diff.as_ref()),
            restored.then_some(&read),
            "listed at {listed}"
        );
        assert_eq!(open.filter == "a", restored);
    }
}

#[test]
fn tasks_cached_across_projects_share_one_budget() {
    let mut state = AppState::new();
    update(&mut state, loaded_projects(&["a", "b"], &[]));
    let names = |prefix: &'static str| (1..=5).map(move |index| format!("{prefix}{index}"));
    let listing = |project: &str, prefix: &'static str| -> Vec<WorkspaceEntry> {
        names(prefix).map(|name| entry(project, &name)).collect()
    };
    arrive(&mut state, "a", listing("a", "w"));
    for name in names("w") {
        let effects = update(&mut state, Msg::OpenWorkspace(name.clone()));
        answer_task(&mut state, &effects, "a", &name);
    }
    update(&mut state, open("b", "v1"));
    let effects = arrive(&mut state, "b", listing("b", "v"));
    answer_task(&mut state, &effects, "b", "v1");
    for name in names("v").skip(1).take(3) {
        let effects = update(&mut state, Msg::OpenWorkspace(name.clone()));
        answer_task(&mut state, &effects, "b", &name);
    }

    // Leaving v4 makes nine tasks for eight places: the oldest, w1, goes;
    // the one the switch opens stays.
    update(&mut state, open("a", "w3"));
    arrive(&mut state, "a", listing("a", "w"));
    assert_eq!(shown(&state).map(|(name, _)| name), Some("w3"));
    update(&mut state, Msg::OpenWorkspace("w1".into()));
    assert!(shown(&state).is_none());
    update(&mut state, Msg::OpenWorkspace("w2".into()));
    assert_eq!(shown(&state).map(|(name, _)| name), Some("w2"));
}

#[test]
fn opening_a_pending_stacked_row_keeps_its_overview_edge_and_stats_until_the_fresh_graph() {
    let mut state = known_stack(1);
    let split = (vec!["feature".into()], vec!["child".into()]);
    assert_eq!(project_groups(&state, "b"), split);

    update(&mut state, open("b", "feature"));
    let effects = live(
        &mut state,
        "b",
        vec![entry("b", "feature"), entry("b", "child")],
    );

    assert_eq!(state.route, Route::Home, "the open waits for its graph");
    assert_eq!(live_groups(&state), split, "child stays known empty");
    let reads = update(
        &mut state,
        parents(
            "b",
            parent_request(&effects, "b").unwrap(),
            &[("child", "feature", "moved-tip")],
        ),
    );
    assert!(
        reads.iter().any(|effect| matches!(effect, Effect::LoadParentStats { workspace, base, .. } if workspace.name == "child" && base.as_str() == "moved-tip")),
        "the fresh graph rereads the edge it changed"
    );
    assert!(matches!(&state.route, Route::Workspace { name, .. } if name == "feature"));
}

#[test]
fn a_read_ahead_never_paints_a_head_a_newer_listing_replaced_before_the_parents() {
    let mut state = known_unstacked_project();
    let effects = update(&mut state, open("b", "feature"));
    let request = task_read(&effects, "b", "feature").unwrap();
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(stats_diff(&CommitId::new("b-head"), 1)),
        },
    );
    let effects = live(&mut state, "b", vec![entry("b", "feature")]);
    poll(&mut state, "b", &[at_head("b", "feature", "b-moved")]);

    let opened = update(
        &mut state,
        parents("b", parent_request(&effects, "b").unwrap(), &[]),
    );

    assert_eq!(
        state.open.as_ref().map(|open| open.name.as_str()),
        Some("feature")
    );
    assert!(shown(&state).is_none(), "the read ahead is of the old head");
    assert!(task_read(&opened, "b", "feature").is_some());
}

/// `a` holds `kept` in the task cache while `b` is live: a switch back can
/// show it before `a` lists.
fn cached_in_another_project() -> (AppState, Diff) {
    let mut state = known_unstacked_project();
    let effects = update(&mut state, Msg::OpenWorkspace("kept".into()));
    let read = answer_task(&mut state, &effects, "a", "kept");
    update(&mut state, open("b", "feature"));
    let effects = arrive(&mut state, "b", vec![entry("b", "feature")]);
    answer_task(&mut state, &effects, "b", "feature");
    (state, read)
}

fn switch_from_cache(state: &mut AppState, project: &str, workspace: &str) -> Vec<Effect> {
    let effects = update(state, open(project, workspace));
    assert!(
        task_read(&effects, project, workspace).is_none(),
        "a cached task needs no read ahead"
    );
    assert!(state.can_switch_from_cache());
    update(
        state,
        Msg::SwitchFromCache {
            project: path(project),
        },
    )
}

#[test]
fn a_cached_task_of_another_project_shows_before_its_project_lists() {
    let (mut state, read) = cached_in_another_project();

    let effects = switch_from_cache(&mut state, "a", "kept");

    assert_eq!(shown(&state), Some(("kept", &read)));
    assert!(matches!(&state.route, Route::Workspace { name, .. } if name == "kept"));
    assert!(state.pending_open.is_none());
    assert!(state.listing_is_provisional(&path("a")));
    assert!(effects.contains(&Effect::LoadRepo { cwd: path("a") }));
    assert!(
        task_read(&effects, "a", "kept").is_none(),
        "the overview's path is not yet known to be a's checkout"
    );
    assert!(
        parent_request(&effects, "a").is_some(),
        "the graph reads at once"
    );

    let effects = live(&mut state, "a", vec![entry("a", "kept")]);
    assert!(!state.listing_is_provisional(&path("a")));
    assert_eq!(shown(&state), Some(("kept", &read)));
    assert!(
        task_read(&effects, "a", "kept").is_some(),
        "the confirmed checkout revalidates"
    );
}

#[test]
fn cached_outline_lifecycle() {
    use reviu_core::app::context::expand;
    use reviu_core::app::view::{RowView, row_view};
    let read = |effects: &[Effect]| {
        effects.iter().find_map(|effect| match effect {
            Effect::LoadContext {
                request,
                whole: true,
                ..
            } => Some(*request),
            _ => None,
        })
    };
    for (enabled, success, changed) in [
        (false, true, false),
        (true, false, false),
        (true, true, false),
        (true, true, true),
    ] {
        let mut state = known_unstacked_project();
        update(&mut state, Msg::SetSimplifiedTests(false));
        let effects = update(&mut state, Msg::OpenWorkspace("kept".into()));
        let mut diff = stats_diff(&CommitId::new("a-head"), 1);
        let patch = "diff --git a/a.test.ts b/a.test.ts\n--- a/a.test.ts\n+++ b/a.test.ts\n@@ -2 +2 @@\n-it('a', fn)\n+it('z', fn)\n";
        diff.files = parse_git_patch(patch).unwrap();
        update(
            &mut state,
            Msg::DiffLoaded {
                request: task_read(&effects, "a", "kept").unwrap(),
                result: Ok(diff.clone()),
            },
        );
        update(&mut state, open("b", "feature"));
        let effects = arrive(&mut state, "b", vec![entry("b", "feature")]);
        answer_task(&mut state, &effects, "b", "feature");
        update(&mut state, Msg::SetSimplifiedTests(enabled));
        let early = switch_from_cache(&mut state, "a", "kept");
        assert_eq!(read(&early), None, "unconfirmed checkout");
        let listed = live(&mut state, "a", vec![entry("a", "kept")]);
        assert_eq!(read(&listed).is_some(), enabled);
        let request = read(&listed)
            .unwrap_or_else(|| read(&update(&mut state, Msg::SetSimplifiedTests(true))).unwrap());
        let reply = |request| Msg::OutlineLoaded {
            request,
            file: 0,
            outline: if success {
                reviu_core::app::test_outline::Outline::from_context(
                    expand(&diff.files[0], 0, "// comment\nit('a', fn)\n").unwrap(),
                )
            } else {
                None
            },
        };
        update(&mut state, Msg::SetSimplifiedTests(false));
        let raw = state.open.as_ref().unwrap().rows.clone();
        update(&mut state, reply(request));
        let next = read(&update(&mut state, Msg::SetSimplifiedTests(true)))
            .expect("disabled result discarded");
        let pending = state.open.as_ref().unwrap().rows.clone();
        let mut anchor = None;
        let position = pending
            .restore_reading(&raw, &diff, &diff, 3, &mut anchor)
            .unwrap();
        update(&mut state, reply(request));
        assert_eq!(state.open.as_ref().unwrap().rows, pending);
        update(&mut state, reply(next));
        let loaded = state.open.as_ref().unwrap().rows.clone();
        let restored = loaded
            .restore_reading(&pending, &diff, &diff, position.row, &mut anchor)
            .unwrap();
        assert_eq!(restored.row, 3);
        if !success {
            continue;
        }
        assert!(matches!(row_view(&state, 3), Some(RowView::Test { .. })));
        update(&mut state, Msg::ToggleTest(3));
        let reading = state.open.as_ref().unwrap().rows.clone();
        let mut refreshed = diff.clone();
        refreshed.range.head = CommitId::new("fresh");
        if changed {
            let patch = patch.replace("+2 @@", "+2,2 @@") + "+it('b', fn)\n";
            refreshed.files = parse_git_patch(&patch).unwrap();
        }
        let request = state.open.as_ref().unwrap().request;
        let refresh = update(
            &mut state,
            Msg::DiffLoaded {
                request,
                result: Ok(refreshed.clone()),
            },
        );
        assert_eq!(read(&refresh).is_some(), changed);
        let rows = state.open.as_ref().unwrap().rows.clone();
        let mut position = rows
            .restore_reading(&reading, &diff, &refreshed, 4, &mut anchor)
            .unwrap();
        if let Some(request) = read(&refresh) {
            let context = expand(&refreshed.files[0], 0, "// comment\nit('a', fn)\n").unwrap();
            update(
                &mut state,
                Msg::OutlineLoaded {
                    request,
                    file: 0,
                    outline: reviu_core::app::test_outline::Outline::from_context(context),
                },
            );
            position = state
                .open
                .as_ref()
                .unwrap()
                .rows
                .restore_reading(&rows, &refreshed, &refreshed, position.row, &mut anchor)
                .unwrap();
        }
        assert!(matches!(
            row_view(&state, position.row),
            Some(RowView::Line {
                new_no: Some(2),
                ..
            })
        ));
    }
}

#[test]
fn nothing_reads_the_checkout_of_a_cached_switch_before_its_listing_confirms_it() {
    let (mut state, read) = cached_in_another_project();
    switch_from_cache(&mut state, "a", "kept");

    let reloaded = update(&mut state, Msg::Reload);
    update(&mut state, Msg::GoHome);
    let reopened = update(&mut state, Msg::OpenWorkspace("kept".into()));

    assert!(task_read(&reloaded, "a", "kept").is_none());
    assert!(task_read(&reopened, "a", "kept").is_none());
    assert!(state.listing_is_provisional(&path("a")));
    assert_eq!(shown(&state), Some(("kept", &read)));
    let listed = live(&mut state, "a", vec![entry("a", "kept")]);
    assert!(task_read(&listed, "a", "kept").is_some());
}

#[test]
fn a_cached_switch_fails_when_its_listing_names_another_root_or_none() {
    let results = [
        Ok((repo("c"), vec![entry("c", "kept")])),
        Err("unreadable".to_string()),
    ];
    for result in results {
        let (mut state, _) = cached_in_another_project();
        switch_from_cache(&mut state, "a", "kept");

        let effects = update(&mut state, Msg::RepoLoaded(result.clone()));

        assert!(state.repo.ready().is_none(), "{result:?} goes live");
        assert!(!state.listing_is_provisional(&path("a")));
        assert_eq!(state.route, Route::Home);
        assert!(state.notice.is_some());
        assert!(task_read(&effects, "a", "kept").is_none());
        assert!(task_read(&effects, "c", "kept").is_none());
        assert!(
            state
                .projects
                .iter()
                .any(|slot| slot.path == path("a") && slot.overview.ready().is_some()),
            "a stays an overview"
        );
    }
}

#[test]
fn a_cached_switch_keeps_its_destination_when_the_departing_task_fills_the_budget() {
    for cached_switch in [false, true] {
        let mut state = AppState::new();
        update(&mut state, loaded_projects(&["a", "b"], &[]));
        let names = |prefix: &'static str| (1..=5).map(move |index| format!("{prefix}{index}"));
        let listing = |project: &str, prefix: &'static str| -> Vec<WorkspaceEntry> {
            names(prefix).map(|name| entry(project, &name)).collect()
        };
        arrive(&mut state, "a", listing("a", "w"));
        for name in names("w") {
            let effects = update(&mut state, Msg::OpenWorkspace(name.clone()));
            answer_task(&mut state, &effects, "a", &name);
        }
        update(&mut state, open("b", "v1"));
        let effects = arrive(&mut state, "b", listing("b", "v"));
        answer_task(&mut state, &effects, "b", "v1");
        for name in names("v").skip(1).take(3) {
            let effects = update(&mut state, Msg::OpenWorkspace(name.clone()));
            answer_task(&mut state, &effects, "b", &name);
        }

        // Leaving v4 makes nine tasks for eight places; w1 is the oldest.
        if cached_switch {
            switch_from_cache(&mut state, "a", "w1");
        } else {
            update(&mut state, open("a", "w1"));
            arrive(&mut state, "a", listing("a", "w"));
        }

        assert_eq!(
            shown(&state).map(|(name, _)| name),
            Some("w1"),
            "cached switch: {cached_switch}"
        );
    }
}

#[test]
fn a_review_the_overview_could_not_read_is_adopted_once_the_listing_reads_it() {
    let (mut state, _) = cached_in_another_project();
    let mut unreadable = entry("a", "kept");
    unreadable.review_error = Some("busy".into());
    update(&mut state, Msg::Reload);
    let effects = overview(&mut state, "a", vec![unreadable]);
    update(
        &mut state,
        parents("a", parent_request(&effects, "a").unwrap(), &[]),
    );
    switch_from_cache(&mut state, "a", "kept");

    let mut saved = entry("a", "kept");
    saved.review.reviewed_at = Some(CommitId::new("a-head"));
    let file = &state.open.as_ref().expect("the cached task").diff;
    let Load::Ready(diff) = file else {
        panic!("the cached task is shown");
    };
    let first = &diff.files[0];
    saved
        .review
        .seen
        .insert(first.path.clone(), first.fingerprint);
    live(&mut state, "a", vec![saved.clone()]);

    let kept = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == "kept")
        .unwrap();
    assert_eq!(kept.review, saved.review);
    assert_eq!(kept.review_error, None);
    // The diff did not change, so only the adoption can mark the file seen.
    let tree = &state.open.as_ref().expect("still open").tree;
    assert!(tree.iter().any(|row| matches!(
        row.kind,
        reviu_core::app::file_tree::TreeKind::File { seen: true, .. }
    )));
}

#[test]
fn a_cached_switch_replaces_a_moved_head_as_a_warm_switch_does() {
    let (mut state, read) = cached_in_another_project();
    switch_from_cache(&mut state, "a", "kept");

    let listed = live(&mut state, "a", vec![at_head("a", "kept", "a-moved")]);
    let request =
        task_read(&listed, "a", "kept").expect("the moved checkout is read after its listing");
    assert_eq!(shown(&state), Some(("kept", &read)), "shown until read");
    let moved = stats_diff(&CommitId::new("a-moved"), 2);
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(moved.clone()),
        },
    );

    assert_eq!(shown(&state), Some(("kept", &moved)));
}

#[test]
fn the_listing_after_a_cached_switch_closes_a_workspace_that_is_gone() {
    let (mut state, _) = cached_in_another_project();
    switch_from_cache(&mut state, "a", "kept");

    live(&mut state, "a", vec![entry("a", "other")]);

    assert!(!matches!(&state.route, Route::Workspace { name, .. } if name == "kept"));
}

#[test]
fn a_quick_second_switch_drops_the_replies_of_the_first() {
    let (mut state, _) = cached_in_another_project();
    let mut first = switch_from_cache(&mut state, "a", "kept");
    first.extend(live(&mut state, "a", vec![entry("a", "kept")]));
    let shown_b = {
        let effects = switch_from_cache(&mut state, "b", "feature");
        assert!(task_read(&effects, "b", "feature").is_none());
        shown(&state).map(|(name, diff)| (name.to_string(), diff.clone()))
    };
    assert_eq!(
        shown_b.as_ref().map(|(name, _)| name.as_str()),
        Some("feature")
    );

    update(
        &mut state,
        Msg::DiffLoaded {
            request: task_read(&first, "a", "kept").unwrap(),
            result: Ok(stats_diff(&CommitId::new("a-head"), 3)),
        },
    );
    update(
        &mut state,
        parents(
            "a",
            parent_request(&first, "a").unwrap(),
            &[("kept", "x", "x")],
        ),
    );

    assert_eq!(
        shown(&state).map(|(name, diff)| (name.to_string(), diff.clone())),
        shown_b
    );
    assert!(state.parents.is_empty());
}

#[test]
fn a_cached_task_of_the_same_name_in_another_project_does_not_switch_from_the_cache() {
    let (mut state, _) = cached_in_another_project();
    overview(
        &mut state,
        "a",
        vec![entry("a", "kept"), entry("a", "feature")],
    );

    update(&mut state, open("a", "feature"));

    assert!(!state.can_switch_from_cache(), "only b's feature is cached");
}

#[test]
fn a_cached_task_now_stacked_waits_for_its_fresh_parent() {
    let mut state = known_unstacked_project();
    update(&mut state, open("a", "kept"));
    let mut listing = vec![entry("a", "base"), entry("a", "kept")];
    let effects = arrive(&mut state, "a", listing.clone());
    answer_task(&mut state, &effects, "a", "kept");
    listing[1].workspace.head.commit = CommitId::new("a-head");
    listing[0].workspace.head.commit = CommitId::new("base-moved");
    let read = parent_request(&poll(&mut state, "a", &listing), "a").unwrap();
    update(
        &mut state,
        parents("a", read, &[("kept", "base", "base-tip")]),
    );
    update(&mut state, open("b", "feature"));
    arrive(&mut state, "b", vec![entry("b", "feature")]);

    let effects = update(&mut state, open("a", "kept"));

    assert!(!state.can_switch_from_cache());
    assert_eq!(effects, vec![Effect::SwitchProject { path: path("a") }]);
}
