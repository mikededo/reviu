//! Bookmark levels over request order and state: real layout and level-stat
//! replies, through layout replacement, listing changes, the overview to live
//! switch and forgetting a project, with level replies before and after.

use std::path::PathBuf;
use std::sync::Arc;

use reviu_core::app::state::{
    AppState, Comparison, DiffStats, Effect, Load, Msg, Route, WorkspaceEntry, update,
};
use reviu_core::app::view::{SidebarItem, sidebar};
use reviu_core::domain::config::Config;
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, RefsVersion, Repo, Revision, StackNode, Workspace,
    WorkspaceLayout, workspace_layout,
};

const WORKSPACE: &str = "feature";

fn path(project: &str) -> PathBuf {
    PathBuf::from("/src").join(project)
}

fn repo(project: &str) -> Repo {
    Repo {
        root: path(project),
        name: project.into(),
    }
}

fn id(commit: &str) -> CommitId {
    CommitId::new(commit)
}

fn workspace(project: &str, head: &str) -> Workspace {
    Workspace {
        name: WORKSPACE.into(),
        path: path(project).join(WORKSPACE),
        head: Revision {
            commit: id(head),
            change: ChangeId::new("change"),
            description: String::new(),
        },
        is_default: false,
        kind: Default::default(),
        active_at: None,
    }
}

fn entry(project: &str, head: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: workspace(project, head),
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Ready(DiffStats {
            files: 1,
            additions: 1,
            deletions: 0,
        }),
    }
}

/// `feature`'s empty working copy `fe` above a chain of bookmarked commits
/// on trunk `T`, base first, read at the refs version `refs`.
fn layout(project: &str, chain: &[(&str, &str)], refs: &str) -> WorkspaceLayout {
    let mut nodes = Vec::new();
    let mut parent = "T";
    for (commit, bookmark) in chain {
        nodes.push(node(commit, parent, &[bookmark], false));
        parent = commit;
    }
    nodes.push(node("fe", parent, &[], true));
    let workspaces = [workspace(project, "fe")];
    WorkspaceLayout {
        refs: Some(RefsVersion::new(refs)),
        ..workspace_layout(&id("T"), &workspaces, &workspaces, &nodes)
    }
}

fn node(commit: &str, parent: &str, refs: &[&str], empty: bool) -> StackNode {
    StackNode {
        commit: id(commit),
        parents: vec![id(parent)],
        description: String::new(),
        refs: refs.iter().map(|name| name.to_string()).collect(),
        workspaces: Vec::new(),
        empty,
    }
}

const TWO_LEVELS: &[(&str, &str)] = &[("b0", "base"), ("m", "detail")];
/// `base` deleted: one level is left, which no sub-row shows.
const BASE_DELETED: &[(&str, &str)] = &[("m", "detail")];
/// `under` created below `detail`, which now starts at `u`.
/// `detail` deleted and the head on `base`: the one level left keeps the
/// pair `T..b0` that was read while there were two.
const DETAIL_DELETED: &[(&str, &str)] = &[("b0", "base")];
const INSERTED_BELOW: &[(&str, &str)] = &[("b0", "base"), ("u", "under"), ("m", "detail")];

fn parents_request(effects: &[Effect], project: &str) -> Option<u64> {
    effects.iter().find_map(|effect| match effect {
        Effect::LoadParents {
            path: key, request, ..
        } if *key == path(project) => Some(*request),
        _ => None,
    })
}

/// Answers the layout read among `effects` with `layout`.
fn answer_layout(
    state: &mut AppState,
    effects: &[Effect],
    project: &str,
    layout: WorkspaceLayout,
) -> Vec<Effect> {
    let request = parents_request(effects, project).expect("a layout read");
    update(
        state,
        Msg::ParentsLoaded {
            root: path(project),
            request,
            result: Ok(layout),
        },
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LevelRead {
    root: PathBuf,
    base: CommitId,
    head: CommitId,
    request: u64,
}

fn level_reads(effects: &[Effect]) -> Vec<LevelRead> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::LoadLevelStats {
                repo,
                base,
                head,
                request,
                ..
            } => Some(LevelRead {
                root: repo.root.clone(),
                base: base.clone(),
                head: head.clone(),
                request: *request,
            }),
            _ => None,
        })
        .collect()
}

fn pairs(reads: &[LevelRead]) -> Vec<(&str, &str)> {
    reads
        .iter()
        .map(|read| (read.base.as_str(), read.head.as_str()))
        .collect()
}

fn answer_level(state: &mut AppState, read: &LevelRead, result: Result<DiffStats, String>) {
    update(
        state,
        Msg::LevelStatsLoaded {
            root: read.root.clone(),
            base: read.base.clone(),
            head: read.head.clone(),
            request: read.request,
            result,
        },
    );
}

fn stats(files: u32) -> DiffStats {
    DiffStats {
        files,
        additions: files,
        deletions: 0,
    }
}

fn answer_all(state: &mut AppState, reads: &[LevelRead]) {
    for read in reads {
        answer_level(state, read, Ok(stats(2)));
    }
}

fn level_stats(state: &AppState, project: &str, base: &str, head: &str) -> Option<DiffStats> {
    state.level_stats(&path(project), &id(base), &id(head))
}

fn toggle(state: &mut AppState, project: &str) -> Vec<Effect> {
    update(
        state,
        Msg::ToggleLevels {
            project: path(project),
            workspace: WORKSPACE.into(),
        },
    )
}

fn open_level(project: &str, commit: &str) -> Msg {
    Msg::OpenBookmarkLevel {
        project: path(project),
        workspace: WORKSPACE.into(),
        commit: id(commit),
    }
}

fn config(projects: &[&str]) -> Msg {
    Msg::ConfigLoaded(Ok((
        Config {
            projects: projects.iter().map(|name| path(name)).collect(),
            has_projects_key: true,
            ..Config::default()
        },
        Vec::new(),
    )))
}

/// `a` live with `feature` on `chain`, its layout answered.
fn live(chain: &[(&str, &str)]) -> AppState {
    let mut state = AppState::new();
    update(&mut state, config(&["a", "b"]));
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo("a"), vec![entry("a", "fe")]))),
    );
    answer_layout(&mut state, &effects, "a", layout("a", chain, "op1"));
    state
}

/// `a` live with nothing to show, `b` an overview with `feature` on `chain`.
fn with_overview(chain: &[(&str, &str)]) -> AppState {
    let mut state = AppState::new();
    update(&mut state, config(&["a", "b"]));
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo("a"), Vec::new()))));
    if parents_request(&effects, "a").is_some() {
        answer_layout(&mut state, &effects, "a", WorkspaceLayout::default());
    }
    let effects = update(
        &mut state,
        Msg::OverviewLoaded {
            path: path("b"),
            result: Ok((repo("b"), vec![entry("b", "fe")])),
        },
    );
    answer_layout(&mut state, &effects, "b", layout("b", chain, "op1"));
    state
}

/// A pass whose refs version moved: the layout is read again and answered.
fn refs_moved(state: &mut AppState, chain: &[(&str, &str)], refs: &str) -> Vec<Effect> {
    let effects = state
        .accept_background(Msg::RefsVersionLoaded {
            root: path("a"),
            version: Some(RefsVersion::new(refs)),
        })
        .expect("a moved refs version reads the layout again");
    answer_layout(state, &effects, "a", layout("a", chain, refs))
}

fn level_rows(state: &AppState, project: &str) -> Vec<SidebarItem> {
    sidebar(state)
        .into_iter()
        .find(|item| item.path == path(project))
        .map(|project| project.rows)
        .unwrap_or_default()
        .into_iter()
        .filter(|row| row.level.is_some())
        .collect()
}

#[derive(Clone, Copy, Debug)]
enum Order {
    ReplyFirst,
    ReplyLast,
}

const ORDERS: [Order; 2] = [Order::ReplyFirst, Order::ReplyLast];

/// What happens to the read pairs between the read and its reply.
#[derive(Clone, Copy, Debug)]
enum Change {
    /// A bookmark is deleted without any head moving.
    LayoutReplaced,
    /// A live pass no longer lists the workspace.
    ListingDropsWorkspace,
    /// The overview project is forgotten.
    ProjectForgotten,
}

#[test]
fn a_level_reply_never_outlives_the_layout_or_project_that_asked_for_it() {
    for change in [
        Change::LayoutReplaced,
        Change::ListingDropsWorkspace,
        Change::ProjectForgotten,
    ] {
        for order in ORDERS {
            let project = if matches!(change, Change::ProjectForgotten) {
                "b"
            } else {
                "a"
            };
            let mut state = if project == "b" {
                with_overview(TWO_LEVELS)
            } else {
                live(TWO_LEVELS)
            };
            let reads = level_reads(&toggle(&mut state, project));
            assert_eq!(pairs(&reads), [("T", "b0"), ("b0", "m")], "{change:?}");
            if matches!(order, Order::ReplyFirst) {
                answer_all(&mut state, &reads);
            }
            match change {
                Change::LayoutReplaced => {
                    refs_moved(&mut state, BASE_DELETED, "op2");
                }
                Change::ListingDropsWorkspace => {
                    state.accept_background(Msg::RepoLoaded(Ok((repo("a"), Vec::new()))));
                }
                Change::ProjectForgotten => {
                    update(&mut state, Msg::ForgetProject(path("b")));
                }
            }
            if matches!(order, Order::ReplyLast) {
                answer_all(&mut state, &reads);
            }
            for (base, head) in [("T", "b0"), ("b0", "m")] {
                assert_eq!(
                    level_stats(&state, project, base, head),
                    None,
                    "{change:?}, {order:?}: {base}..{head} outlived its rows"
                );
            }
            assert!(
                level_rows(&state, project).is_empty(),
                "{change:?}, {order:?}"
            );
            if matches!(change, Change::ProjectForgotten) {
                assert!(
                    !state.open_levels.iter().any(|(root, _)| *root == path("b")),
                    "{order:?}: a forgotten project keeps no unfolded workspace"
                );
            }
        }
    }
}

#[test]
fn a_layout_that_brings_a_dropped_level_back_reads_it_again() {
    for order in ORDERS {
        let mut state = live(TWO_LEVELS);
        let reads = level_reads(&toggle(&mut state, "a"));
        if matches!(order, Order::ReplyFirst) {
            answer_all(&mut state, &reads);
        }
        refs_moved(&mut state, BASE_DELETED, "op2");
        if matches!(order, Order::ReplyLast) {
            answer_all(&mut state, &reads);
        }
        let again = level_reads(&refs_moved(&mut state, TWO_LEVELS, "op3"));
        assert_eq!(pairs(&again), [("T", "b0"), ("b0", "m")], "{order:?}");
        answer_all(&mut state, &reads);
        assert_eq!(
            level_stats(&state, "a", "T", "b0"),
            None,
            "{order:?}: the first read's reply is not the new read's"
        );
        answer_all(&mut state, &again);
        assert_eq!(level_stats(&state, "a", "T", "b0"), Some(stats(2)));
    }
}

#[test]
fn a_failed_level_read_is_tried_again_on_the_next_unfold_or_reload_only() {
    for retry in ["unfold", "reload"] {
        let mut state = live(TWO_LEVELS);
        let reads = level_reads(&toggle(&mut state, "a"));
        answer_level(&mut state, &reads[0], Err("busy".into()));
        answer_level(&mut state, &reads[1], Ok(stats(3)));
        assert_eq!(level_stats(&state, "a", "T", "b0"), None);

        let again = match retry {
            "unfold" => {
                toggle(&mut state, "a");
                level_reads(&toggle(&mut state, "a"))
            }
            _ => {
                update(&mut state, Msg::Reload);
                let effects = update(
                    &mut state,
                    Msg::RepoLoaded(Ok((repo("a"), vec![entry("a", "fe")]))),
                );
                level_reads(&answer_layout(
                    &mut state,
                    &effects,
                    "a",
                    layout("a", TWO_LEVELS, "op1"),
                ))
            }
        };
        assert_eq!(
            pairs(&again),
            [("T", "b0")],
            "{retry}: only the failed pair"
        );
        answer_level(&mut state, &again[0], Ok(stats(1)));
        assert_eq!(level_stats(&state, "a", "T", "b0"), Some(stats(1)));
        assert_eq!(level_stats(&state, "a", "b0", "m"), Some(stats(3)));
    }
}

#[test]
fn an_overview_switch_keeps_the_level_stats_of_its_fixed_pairs() {
    for order in ORDERS {
        let mut state = with_overview(TWO_LEVELS);
        let reads = level_reads(&toggle(&mut state, "b"));
        if matches!(order, Order::ReplyFirst) {
            answer_all(&mut state, &reads);
        }
        let effects = update(&mut state, open_level("b", "b0"));
        assert!(effects.contains(&Effect::SwitchProject { path: path("b") }));
        let effects = update(
            &mut state,
            Msg::RepoLoaded(Ok((repo("b"), vec![entry("b", "fe")]))),
        );
        let effects = answer_layout(&mut state, &effects, "b", layout("b", TWO_LEVELS, "op1"));
        assert!(
            level_reads(&effects).is_empty(),
            "{order:?}: the same pairs are not read again"
        );
        if matches!(order, Order::ReplyLast) {
            answer_all(&mut state, &reads);
        }
        assert_eq!(
            level_stats(&state, "b", "T", "b0"),
            Some(stats(2)),
            "{order:?}"
        );
        assert_eq!(
            state.open.as_ref().map(|open| &open.comparison),
            Some(&Comparison::Range {
                base: id("T"),
                head: Some(id("b0")),
            }),
            "{order:?}"
        );
        let rows = level_rows(&state, "b");
        assert!(rows[0].active && !rows[1].active, "{order:?}");
    }
}

/// How the accepted layout changed between drawing a row and clicking it.
#[derive(Clone, Copy, Debug)]
enum Since {
    Nothing,
    LevelDeleted,
    LevelInsertedBelow,
}

#[test]
fn a_level_click_resolves_against_the_accepted_layout() {
    for since in [
        Since::Nothing,
        Since::LevelDeleted,
        Since::LevelInsertedBelow,
    ] {
        // Live: a click on a level the layout no longer has does nothing.
        let mut state = live(TWO_LEVELS);
        toggle(&mut state, "a");
        match since {
            Since::Nothing => {}
            Since::LevelDeleted => {
                refs_moved(&mut state, BASE_DELETED, "op2");
            }
            Since::LevelInsertedBelow => {
                refs_moved(&mut state, INSERTED_BELOW, "op2");
            }
        }
        let gone = update(&mut state, open_level("a", "b0"));
        let tip = update(&mut state, open_level("a", "m"));
        match since {
            Since::LevelDeleted => {
                assert!(gone.is_empty(), "a deleted level opens nothing: {gone:?}");
            }
            _ => assert!(!gone.is_empty(), "{since:?}"),
        }
        let below = match since {
            Since::Nothing | Since::LevelDeleted => "b0",
            Since::LevelInsertedBelow => "u",
        };
        let base = if matches!(since, Since::LevelDeleted) {
            "T"
        } else {
            below
        };
        assert!(!tip.is_empty());
        assert_eq!(
            state.open.as_ref().and_then(|open| open
                .pending_comparison
                .clone()
                .or(Some(open.comparison.clone()))),
            Some(Comparison::Range {
                base: id(base),
                head: None,
            }),
            "{since:?}: the tip compares from the level below it now"
        );

        // Switch: the level is resolved against the layout the switch reads.
        // The base `b0` is gone after a deletion; the tip `m` moves its base
        // after an insertion.
        let (clicked, expected) = match since {
            Since::Nothing => ("m", Some(range("b0", None))),
            Since::LevelDeleted => ("b0", None),
            Since::LevelInsertedBelow => ("m", Some(range("u", None))),
        };
        let mut state = with_overview(TWO_LEVELS);
        toggle(&mut state, "b");
        update(&mut state, open_level("b", clicked));
        let effects = update(
            &mut state,
            Msg::RepoLoaded(Ok((repo("b"), vec![entry("b", "fe")]))),
        );
        let chain = match since {
            Since::Nothing => TWO_LEVELS,
            Since::LevelDeleted => BASE_DELETED,
            Since::LevelInsertedBelow => INSERTED_BELOW,
        };
        answer_layout(&mut state, &effects, "b", layout("b", chain, "op2"));
        let comparison = state.open.as_ref().map(|open| open.comparison.clone());
        match expected {
            None => {
                assert_eq!(
                    comparison,
                    Some(Comparison::Task),
                    "the workspace opens as a click would"
                );
                assert!(state.notice.is_some(), "and says the level is gone");
            }
            Some(expected) => {
                assert_eq!(comparison, Some(expected), "{since:?}");
                assert!(state.notice.is_none(), "{since:?}");
            }
        }
    }
}

fn range(base: &str, head: Option<&str>) -> Comparison {
    Comparison::Range {
        base: id(base),
        head: head.map(id),
    }
}

#[test]
fn a_switch_whose_layout_read_fails_opens_the_task_and_not_the_cached_level() {
    let mut state = with_overview(TWO_LEVELS);
    toggle(&mut state, "b");
    update(&mut state, open_level("b", "m"));
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo("b"), vec![entry("b", "fe")]))),
    );
    update(
        &mut state,
        Msg::ParentsLoaded {
            root: path("b"),
            request: parents_request(&effects, "b").expect("the switch reads the layout"),
            result: Err("locked".into()),
        },
    );

    let open = state
        .open
        .as_ref()
        .expect("the switch still opens the workspace");
    assert_eq!(open.name, WORKSPACE);
    assert_eq!(
        open.comparison,
        Comparison::Task,
        "the overview's bookmarks are no layout read for this switch"
    );
    assert!(
        state.notice.is_some(),
        "and the level says it is unavailable"
    );
}

#[test]
fn a_switch_reply_older_than_an_applied_poll_resolves_against_the_newer_layout() {
    let mut state = with_overview(TWO_LEVELS);
    toggle(&mut state, "b");
    update(&mut state, open_level("b", "b0"));
    let switch = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo("b"), vec![entry("b", "fe")]))),
    );
    let switch_request = parents_request(&switch, "b").expect("the switch reads the layout");
    let poll = state
        .accept_background(Msg::RepoPolled {
            listing: Ok((repo("b"), vec![entry("b", "fe2")])),
            refs: Some(RefsVersion::new("op2")),
        })
        .expect("a pass that sees a moved head also reads the layout");
    answer_layout(&mut state, &poll, "b", layout("b", BASE_DELETED, "op2"));
    update(
        &mut state,
        Msg::ParentsLoaded {
            root: path("b"),
            request: switch_request,
            result: Ok(layout("b", TWO_LEVELS, "op1")),
        },
    );

    let open = state
        .open
        .as_ref()
        .expect("the switch still opens the workspace");
    assert_eq!(
        open.comparison,
        Comparison::Task,
        "b0 is gone from the layout on screen; the older reply must not open it"
    );
    assert!(
        state.notice.is_some(),
        "and the level says it is unavailable"
    );
}

#[test]
fn a_workspace_reduced_to_one_level_reads_nothing_and_drops_its_pairs() {
    let mut state = live(TWO_LEVELS);
    let reads = level_reads(&toggle(&mut state, "a"));
    answer_all(&mut state, &reads);

    for (chain, refs) in [(BASE_DELETED, "op2"), (DETAIL_DELETED, "op3")] {
        let effects = refs_moved(&mut state, chain, refs);
        assert!(
            level_reads(&effects).is_empty(),
            "one level is the task: no sub-row to read for"
        );
        for (base, head) in [("T", "b0"), ("b0", "m"), ("T", "m")] {
            assert_eq!(
                level_stats(&state, "a", base, head),
                None,
                "{refs}: {base}..{head} has no sub-row"
            );
        }
        let back = level_reads(&refs_moved(&mut state, TWO_LEVELS, &format!("{refs}-back")));
        answer_all(&mut state, &back);
        assert_eq!(level_stats(&state, "a", "T", "b0"), Some(stats(2)));
    }

    // The unfold is kept for the session: a second level shows again at once.
    refs_moved(&mut state, DETAIL_DELETED, "op4");
    let again = level_reads(&refs_moved(&mut state, TWO_LEVELS, "op5"));
    assert_eq!(pairs(&again), [("T", "b0"), ("b0", "m")]);
}

#[test]
fn a_failed_first_layout_read_is_read_again_on_the_next_pass() {
    let mut state = AppState::new();
    update(&mut state, config(&["a"]));
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo("a"), vec![entry("a", "fe")]))),
    );
    update(
        &mut state,
        Msg::ParentsLoaded {
            root: path("a"),
            request: parents_request(&effects, "a").expect("a layout read"),
            result: Err("locked".into()),
        },
    );

    // Heads are unchanged: only the refs version, with none applied, can ask.
    let effects = state
        .accept_background(Msg::RepoPolled {
            listing: Ok((repo("a"), vec![entry("a", "fe")])),
            refs: Some(RefsVersion::new("op1")),
        })
        .unwrap_or_default();
    // `answer_layout` fails unless the pass asked for the layout.
    answer_layout(&mut state, &effects, "a", layout("a", TWO_LEVELS, "op1"));
    toggle(&mut state, "a");
    assert_eq!(level_rows(&state, "a").len(), 2, "the layout arrived");
    let effects = state
        .accept_background(Msg::RepoPolled {
            listing: Ok((repo("a"), vec![entry("a", "fe")])),
            refs: Some(RefsVersion::new("op1")),
        })
        .unwrap_or_default();
    assert!(
        parents_request(&effects, "a").is_none(),
        "once applied, the same version reads nothing"
    );
}

fn answer_open_read(state: &mut AppState, effects: &[Effect]) -> Arc<Diff> {
    let (request, base, head) = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadDiff { request, .. } => Some((*request, id("T"), id("fe"))),
            Effect::LoadComparison {
                request,
                base,
                head,
                ..
            } => Some((
                *request,
                base.clone(),
                head.clone().unwrap_or_else(|| id("fe")),
            )),
            _ => None,
        })
        .expect("a read of the open workspace");
    let diff = Diff {
        range: DiffRange { base, head },
        // A diff with no files would hide the workspace's row as empty.
        files: parse_git_patch("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\n+y\n")
            .expect("a valid patch"),
    };
    update(
        state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
    Arc::clone(state.open.as_ref().unwrap().diff.ready().expect("accepted"))
}

#[test]
fn a_level_of_the_workspace_on_screen_keeps_its_diff_until_the_level_arrives() {
    let mut state = live(TWO_LEVELS);
    toggle(&mut state, "a");
    let effects = update(
        &mut state,
        Msg::OpenProjectWorkspace {
            project: path("a"),
            workspace: WORKSPACE.into(),
        },
    );
    let task = answer_open_read(&mut state, &effects);
    assert!(matches!(state.route, Route::Workspace { .. }));

    for (commit, expected) in [
        (
            "b0",
            Comparison::Range {
                base: id("T"),
                head: Some(id("b0")),
            },
        ),
        (
            "m",
            Comparison::Range {
                base: id("b0"),
                head: None,
            },
        ),
    ] {
        let shown = Arc::clone(state.open.as_ref().unwrap().diff.ready().unwrap());
        let effects = update(&mut state, open_level("a", commit));
        let open = state.open.as_ref().unwrap();
        assert!(
            open.diff
                .ready()
                .is_some_and(|diff| Arc::ptr_eq(diff, &shown)),
            "{commit}: the last good diff stays until the level's arrives"
        );
        assert_eq!(open.pending_comparison.as_ref(), Some(&expected));
        answer_open_read(&mut state, &effects);
        let open = state.open.as_ref().unwrap();
        assert_eq!(open.comparison, expected, "{commit}");
        assert!(open.pending_comparison.is_none());
        let rows = level_rows(&state, "a");
        let active: Vec<_> = rows
            .iter()
            .filter(|row| row.active)
            .map(|row| row.level.as_ref().unwrap().commit.as_str())
            .collect();
        assert_eq!(active, [commit], "the fill follows the open level");
    }
    assert!(!Arc::ptr_eq(
        &task,
        state.open.as_ref().unwrap().diff.ready().unwrap()
    ));
}

#[test]
fn a_moved_refs_version_reads_the_layout_once_and_an_equal_one_reads_nothing() {
    let mut state = live(TWO_LEVELS);
    let same = state.accept_background(Msg::RefsVersionLoaded {
        root: path("a"),
        version: Some(RefsVersion::new("op1")),
    });
    assert!(same.is_none(), "{same:?}");
    let effects = state
        .accept_background(Msg::RefsVersionLoaded {
            root: path("a"),
            version: Some(RefsVersion::new("op2")),
        })
        .expect("a layout read");
    assert!(parents_request(&effects, "a").is_some());
    let in_flight = state.accept_background(Msg::RefsVersionLoaded {
        root: path("a"),
        version: Some(RefsVersion::new("op3")),
    });
    assert!(in_flight.is_none(), "the read in flight answers for it");
    answer_layout(
        &mut state,
        &effects,
        "a",
        layout("a", INSERTED_BELOW, "op2"),
    );
    toggle(&mut state, "a");
    let labels: Vec<_> = level_rows(&state, "a")
        .iter()
        .map(|row| row.level.as_ref().unwrap().label.clone())
        .collect();
    assert_eq!(labels, ["base", "under", "detail"]);
    assert!(
        state
            .accept_background(Msg::RefsVersionLoaded {
                root: path("a"),
                version: Some(RefsVersion::new("op2")),
            })
            .is_none()
    );
}
