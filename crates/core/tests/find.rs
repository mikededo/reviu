use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;

use reviu_core::app::context::expand;
use reviu_core::app::diff_rows::Row;
use reviu_core::app::find::{
    FindMsg, FindOutcome, FindSource, line_matches, search, search_until_cancelled,
};
use reviu_core::app::palette::{Command, items as palette_items};
use reviu_core::app::shortcuts::{Key, Surface};
use reviu_core::app::state::{
    AppState, Comparison, Effect, Load, Msg, Settings, Tab, WorkspaceEntry, update,
};
use reviu_core::app::test_outline::Outline;
use reviu_core::app::view;
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::review::{Side, WorkspaceReview};
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, HistoryCommit, Repo, RepoPath, Revision, Workspace,
};

fn repo() -> Repo {
    Repo {
        root: PathBuf::from("/repo"),
        name: "reviu".to_string(),
    }
}

fn workspace(name: &str) -> Workspace {
    Workspace {
        name: name.to_string(),
        path: PathBuf::from(format!("/repo/{name}")),
        head: Revision {
            commit: CommitId::new("bbbbbbbbbbbb2222"),
            change: ChangeId::new("change-a"),
            description: "a".to_string(),
        },
        is_default: name == "default",
        kind: Default::default(),
        active_at: None,
    }
}

fn entry(review: WorkspaceReview) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: workspace("a"),
        review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }
}

fn diff_of(patch: &str) -> Diff {
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    }
}

fn state_with(diff: Diff) -> AppState {
    state_with_review(diff, WorkspaceReview::default())
}

fn state_with_review(diff: Diff, review: WorkspaceReview) -> AppState {
    load_with_review(diff, review).0
}

fn load_with_review(diff: Diff, review: WorkspaceReview) -> (AppState, Vec<Effect>) {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry(review)]))),
    );
    update(&mut state, Msg::OpenWorkspace("a".to_string()));
    let request = state.open.as_ref().expect("open workspace").request;
    let effects = update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
    (state, effects)
}

fn added(path: &str, lines: &[&str]) -> String {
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

fn issue(state: &mut AppState, query: &str) -> (u64, String, Arc<FindSource>) {
    find_effect(update(state, Msg::Find(FindMsg::Query(query.to_string()))))
}

fn find_effect(effects: Vec<Effect>) -> (u64, String, Arc<FindSource>) {
    effects
        .into_iter()
        .find_map(|effect| match effect {
            Effect::FindMatches {
                request,
                query,
                source,
            } => Some((request, query, source)),
            _ => None,
        })
        .expect("find effect")
}

fn deliver(state: &mut AppState, request: u64, source: &FindSource, query: &str) -> FindOutcome {
    let outcome = search(source, query);
    update(
        state,
        Msg::FindMatches {
            request,
            result: outcome.clone(),
        },
    );
    outcome
}

fn run_query(state: &mut AppState, query: &str) -> FindOutcome {
    let (request, query, source) = issue(state, query);
    deliver(state, request, &source, &query)
}

type MatchCase = (&'static str, &'static str, Vec<(usize, usize)>);

#[test]
fn matching_rules_table() {
    let cases: &[MatchCase] = &[
        ("ABC abc", "abc", vec![(0, 3), (4, 7)]),
        ("ABC abc", "Abc", vec![]),
        ("Abc abc", "Abc", vec![(0, 3)]),
        ("CAFÉ café", "café", vec![(0, 5), (6, 11)]),
        ("ñİx", "i", vec![(2, 4)]),
        ("İİİ", "\u{307}i", vec![(0, 4)]),
        ("a\tb\tc", "\t", vec![(1, 2), (3, 4)]),
        ("a\tb\tc", "b\tc", vec![(2, 5)]),
        ("aaa", "aa", vec![(0, 2)]),
        ("aaaa", "aa", vec![(0, 2), (2, 4)]),
        ("x1 x2 x3", "x", vec![(0, 1), (3, 4), (6, 7)]),
        ("abc", "", vec![]),
    ];
    for (text, query, expected) in cases {
        let found: Vec<(usize, usize)> = line_matches(text, query)
            .into_iter()
            .map(|range| (range.start, range.end))
            .collect();
        assert_eq!(&found, expected, "{text:?} in {query:?}");
    }
}

#[test]
fn search_caps_at_ten_thousand_and_reports_the_cap() {
    let mut patch = String::from(
        "diff --git a/a.txt b/a.txt\nnew file mode 100644\n--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1,10001 @@\n",
    );
    for _ in 0..10001 {
        patch.push_str("+hit\n");
    }
    let mut state = state_with(diff_of(&patch));
    update(&mut state, Msg::Find(FindMsg::Open));
    let outcome = run_query(&mut state, "hit");
    assert_eq!(outcome.matches.len(), 10_000);
    assert!(outcome.capped);
    assert_eq!(
        view::find(&state).and_then(|find| find.count),
        Some("1 de 10.000+".to_string())
    );
}

#[test]
fn split_uses_patch_order_and_marks_context_on_both_sides() {
    let patch = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n hit ctx\n-hit rem one\n-hit rem two\n+hit add one\n+hit add two\n";
    let mut state = state_with(diff_of(patch));
    update(&mut state, Msg::Find(FindMsg::Open));
    let outcome = run_query(&mut state, "hit");
    let lines: Vec<_> = outcome
        .matches
        .iter()
        .map(|hit| (hit.side, hit.number))
        .collect();
    assert_eq!(
        lines,
        [
            (Side::New, 1),
            (Side::Old, 2),
            (Side::Old, 3),
            (Side::New, 2),
            (Side::New, 3)
        ]
    );
    let effects = update(
        &mut state,
        Msg::SetLayout(reviu_core::domain::settings::DiffLayout::Split),
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::FindMatches { .. }))
    );
    let marks = view::find_row_marks(&state, 2).expect("split context has marks");
    assert_eq!(marks.left.len(), 1);
    assert!(marks.left[0].current);
    assert_eq!(marks.left, marks.right);
    update(&mut state, Msg::Find(FindMsg::Next));
    update(&mut state, Msg::Find(FindMsg::Next));
    let mark = view::find_row_marks(&state, 4).expect("split removed/added row has marks");
    assert!(mark.left[0].current);
    assert!(!mark.right[0].current);
}

fn jump_row(state: &AppState) -> Option<usize> {
    view::find_jump_row(state, view::find(state)?.jump?)
}

#[test]
fn current_starts_at_the_reading_row_then_typing_more_keeps_it() {
    let patch = added("a.txt", &["first xy", "second xy", "third x"]);
    let mut state = state_with(diff_of(&patch));
    update(&mut state, Msg::Find(FindMsg::Open));
    let row = state
        .open
        .as_ref()
        .expect("open")
        .rows
        .rows
        .iter()
        .enumerate()
        .find_map(|(index, row)| match row {
            reviu_core::app::diff_rows::Row::Line { line: 1, .. } => Some(index),
            _ => None,
        })
        .expect("second line row");
    state.palette_diff_row = row;
    let outcome = run_query(&mut state, "x");
    assert_eq!(outcome.matches.len(), 3);
    let current = state.open.as_ref().unwrap().find.as_ref().unwrap().current;
    assert_eq!(current, Some(1));
    state.palette_diff_row = 0;
    let outcome = run_query(&mut state, "xy");
    assert_eq!(outcome.matches.len(), 2);
    let current = state.open.as_ref().unwrap().find.as_ref().unwrap().current;
    assert_eq!(current, Some(1));
    assert_eq!(
        state.open.as_ref().unwrap().find.as_ref().unwrap().query,
        "xy"
    );
}

#[test]
fn next_and_previous_wrap_around() {
    let patch = added("a.txt", &["x one", "x two", "x three"]);
    let mut state = state_with(diff_of(&patch));
    update(&mut state, Msg::Find(FindMsg::Open));
    run_query(&mut state, "x");
    let current = |state: &AppState| state.open.as_ref().unwrap().find.as_ref().unwrap().current;
    assert_eq!(current(&state), Some(0));
    update(&mut state, Msg::Find(FindMsg::Prev));
    assert_eq!(current(&state), Some(2));
    update(&mut state, Msg::Find(FindMsg::Next));
    assert_eq!(current(&state), Some(0));
    update(&mut state, Msg::Find(FindMsg::Next));
    assert_eq!(current(&state), Some(1));
}

#[test]
fn only_files_set_apart_are_out() {
    let patch = format!(
        "{}{}{}",
        added("src/a.txt", &["needle"]),
        added("vendor/b.txt", &["needle"]),
        added("lib/c.txt", &["needle"])
    );
    let mut state = state_with(diff_of(&patch));
    update(&mut state, Msg::SetFilter("src".into()));
    update(&mut state, Msg::Find(FindMsg::Open));
    let outcome = run_query(&mut state, "needle");
    assert_eq!(outcome.matches.len(), 2, "only the vendored file is hidden");
    let effects = update(&mut state, Msg::SetFilter("lib".into()));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::FindMatches { .. }))
    );
    assert_eq!(view::find(&state).unwrap().total, 2);
    let mut settings = state.settings.clone();
    settings.files.vendored = false;
    let (request, query, source) =
        find_effect(update(&mut state, Msg::SettingsLoaded(Ok(settings))));
    assert_eq!(
        deliver(&mut state, request, &source, &query).matches.len(),
        3
    );
}

#[test]
fn a_running_scan_checks_for_cancellation_inside_a_large_file() {
    let mut state = state_with(diff_of(&added("a.txt", &["line"; 8_192])));
    update(&mut state, Msg::Find(FindMsg::Open));
    let (_, query, source) = issue(&mut state, "absent");
    let checks = Cell::new(0);
    search_until_cancelled(&source, &query, || {
        checks.set(checks.get() + 1);
        false
    })
    .unwrap();
    let all_checks = checks.replace(0);
    let found = search_until_cancelled(&source, &query, || {
        checks.set(checks.get() + 1);
        checks.get() >= 3
    });
    assert!(found.is_none());
    assert!(
        checks.get() + 2 < all_checks,
        "scan reached the last checkpoints"
    );
}

#[test]
fn expanded_context_searches_again_and_marks_the_source_line() {
    let diff =
        diff_of("diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -2 +2 @@\n-old\n+new\n");
    let projection = expand(&diff.files[0], 0, "expanded needle\nold\n").unwrap();
    let mut state = state_with(diff);
    update(&mut state, Msg::Find(FindMsg::Open));
    assert!(run_query(&mut state, "needle").matches.is_empty());
    let hunk = state
        .open
        .as_ref()
        .unwrap()
        .rows
        .rows
        .iter()
        .position(|row| matches!(row, Row::HunkHeader { .. }))
        .unwrap();
    let click = state.fold_at(hunk).expect("closed context");
    let effects = update(&mut state, Msg::ExpandContext(click));
    let [Effect::LoadContext { request, file, .. }] = effects.as_slice() else {
        panic!("expected a context load")
    };
    let (request, query, source) = find_effect(update(
        &mut state,
        Msg::ContextLoaded {
            request: *request,
            file: *file,
            result: Ok(projection),
        },
    ));
    let outcome = deliver(&mut state, request, &source, &query);
    assert_eq!(outcome.matches.len(), 1);
    assert_eq!(outcome.matches[0].number, 1);
    update(&mut state, Msg::Find(FindMsg::Next));
    let row = jump_row(&state).expect("jump to match");
    assert!(view::find_row_marks(&state, row).unwrap().unified[0].current);
}

#[test]
fn a_pending_outline_does_not_change_patch_order_or_search_context_it_loaded_privately() {
    let diff = diff_of(
        "diff --git a/a.test.ts b/a.test.ts\n--- a/a.test.ts\n+++ b/a.test.ts\n@@ -2,4 +2,4 @@\n it('z', () => {\n-  prior();\n+  needleZ();\n });\n it('a', needleA);\n",
    );
    let expanded = expand(
        &diff.files[0],
        0,
        "// needle outside the patch\nit('z', () => {\n  prior();\n});\nit('a', needleA);\n",
    )
    .unwrap();
    let outline = Outline::from_context(expanded).expect("outline from source");
    let (mut state, pending) = load_with_review(diff, WorkspaceReview::default());
    let request = pending
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadContext {
                request,
                whole: true,
                ..
            } => Some(*request),
            _ => None,
        })
        .expect("outstanding outline read");
    update(
        &mut state,
        Msg::SetLayout(reviu_core::domain::settings::DiffLayout::Split),
    );
    update(&mut state, Msg::Find(FindMsg::Open));
    let outcome = run_query(&mut state, "needle");
    assert_eq!(
        outcome
            .matches
            .iter()
            .map(|hit| hit.number)
            .collect::<Vec<_>>(),
        [3, 5]
    );
    assert!(view::find(&state).unwrap().jump.is_none());
    update(&mut state, Msg::Find(FindMsg::Next));
    let effects = update(
        &mut state,
        Msg::OutlineLoaded {
            request,
            file: 0,
            outline: Some(outline),
        },
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::FindMatches { .. }))
    );
    let row = jump_row(&state).expect("revealed on outline delivery");
    assert!(view::find_row_marks(&state, row).unwrap().right[0].current);
    update(&mut state, Msg::Find(FindMsg::Next));
    let row = jump_row(&state).expect("revealed outside the changed test");
    let marks = view::find_row_marks(&state, row).unwrap();
    assert!(marks.left[0].current && marks.right[0].current);
}

#[test]
fn a_pending_jump_resolves_again_after_an_outline_above_it_arrives() {
    let diff = diff_of(&format!(
        "{}{}",
        added("a.test.ts", &["it('works', () => {});"]),
        added("z.txt", &["needle first", "needle second"]),
    ));
    let outline = Outline::from_patch(&diff.files[0]).expect("fixture outline");
    let (mut state, effects) = load_with_review(diff, WorkspaceReview::default());
    let request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadContext {
                request,
                file: 0,
                whole: true,
                ..
            } => Some(*request),
            _ => None,
        })
        .expect("outline pending");
    update(&mut state, Msg::Find(FindMsg::Open));
    run_query(&mut state, "needle");
    update(&mut state, Msg::Find(FindMsg::Next));
    let id = view::find(&state).unwrap().jump.unwrap();
    let before = view::find_jump_row(&state, id).unwrap();
    let effects = update(
        &mut state,
        Msg::OutlineLoaded {
            request,
            file: 0,
            outline: Some(outline),
        },
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::FindMatches { .. }))
    );
    assert_eq!(view::find(&state).unwrap().jump, Some(id));
    let after = view::find_jump_row(&state, id).unwrap();
    assert!(
        after > before,
        "outline did not move the match's screen row"
    );
    assert!(view::find_row_marks(&state, after).unwrap().unified[0].current);
    let open = state.open.as_ref().unwrap();
    assert_eq!(
        open.find
            .as_ref()
            .unwrap()
            .current_match()
            .unwrap()
            .1
            .number,
        2
    );
    update(&mut state, Msg::ScrollApplied(id));
    assert!(view::find_jump_row(&state, id).is_none());
}

#[test]
fn equal_patches_are_researched_when_switching_comparisons_in_both_directions() {
    let diff = diff_of(&added("a.txt", &["needle"]));
    let mut state = state_with(diff.clone());
    update(&mut state, Msg::Find(FindMsg::Open));
    run_query(&mut state, "needle");
    let [Effect::LoadRevisions { request, .. }] = update(&mut state, Msg::ListRevisions)[..] else {
        panic!("expected a history request")
    };
    update(
        &mut state,
        Msg::RevisionsLoaded {
            request,
            result: Ok(vec![HistoryCommit {
                commit: diff.range.base.clone(),
                description: String::new(),
                parents: Vec::new(),
            }]),
        },
    );
    for comparison in [
        Comparison::Range {
            base: diff.range.base.clone(),
            head: None,
        },
        Comparison::Task,
    ] {
        let effects = update(&mut state, Msg::SelectComparison(comparison.clone()));
        assert!(!effects.is_empty());
        let request = state.open.as_ref().unwrap().request;
        let (search, query, source) = find_effect(update(
            &mut state,
            Msg::DiffLoaded {
                request,
                result: Ok(diff.clone()),
            },
        ));
        let outcome = deliver(&mut state, search, &source, &query);
        assert_eq!(outcome.matches.len(), 1);
        assert_eq!(state.open.as_ref().unwrap().comparison, comparison);
    }
}

#[test]
fn going_to_a_match_opens_a_held_large_file_without_researching() {
    let mut state = state_with(diff_of(&added("a.txt", &["line"; 5_001])));
    update(&mut state, Msg::Find(FindMsg::Open));
    assert!(run_query(&mut state, "line").matches.len() > 5_000);
    assert!(view::find(&state).unwrap().jump.is_none());
    assert!(
        !update(&mut state, Msg::Find(FindMsg::Next))
            .iter()
            .any(|effect| matches!(effect, Effect::FindMatches { .. }))
    );
    let row = jump_row(&state).expect("jump to match");
    assert!(view::find_row_marks(&state, row).unwrap().unified[0].current);
}

#[test]
fn going_to_a_match_opens_a_collapsed_file() {
    let patch = format!(
        "{}{}",
        added("src/a.txt", &["alpha"]),
        added("src/b.txt", &["needle first", "needle second"])
    );
    let mut state = state_with(diff_of(&patch));
    update(&mut state, Msg::ToggleCollapsed(1));
    assert!(
        state
            .open
            .as_ref()
            .unwrap()
            .collapsed
            .contains(&RepoPath::new("src/b.txt"))
    );
    update(&mut state, Msg::Find(FindMsg::Open));
    let outcome = run_query(&mut state, "needle");
    assert_eq!(outcome.matches.len(), 2);
    let open = state.open.as_ref().unwrap();
    assert!(open.collapsed.contains(&RepoPath::new("src/b.txt")));
    assert!(view::find(&state).unwrap().jump.is_none());
    update(&mut state, Msg::Find(FindMsg::Next));
    let open = state.open.as_ref().unwrap();
    assert!(!open.collapsed.contains(&RepoPath::new("src/b.txt")));
    let row = jump_row(&state).expect("scroll to the first hidden match");
    assert!(open.rows.rows.iter().enumerate().any(|(index, entry)| {
        index == row
            && matches!(
                entry,
                reviu_core::app::diff_rows::Row::Line {
                    file: 1,
                    line: 0,
                    ..
                }
            )
    }));
    assert!(view::find_row_marks(&state, row).unwrap().unified[0].current);
}

#[test]
fn going_to_a_match_opens_a_seen_fold() {
    let before = diff_of(&added(
        "a.txt",
        &["l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9"],
    ));
    let after = diff_of(&added(
        "a.txt",
        &[
            "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10",
        ],
    ));
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before.files[0]);
    let mut state = state_with_review(after, review);
    let folded = !state
        .open
        .as_ref()
        .unwrap()
        .rows
        .rows
        .iter()
        .any(|row| matches!(row, reviu_core::app::diff_rows::Row::Line { line: 0, .. }));
    assert!(folded, "the seen fold hides l0");
    update(&mut state, Msg::Find(FindMsg::Open));
    let outcome = run_query(&mut state, "l0");
    assert_eq!(outcome.matches.len(), 1);
    assert!(view::find(&state).unwrap().jump.is_none());
    update(&mut state, Msg::Find(FindMsg::Next));
    assert!(
        state
            .open
            .as_ref()
            .unwrap()
            .rows
            .rows
            .iter()
            .any(|row| matches!(row, reviu_core::app::diff_rows::Row::Line { line: 0, .. }))
    );
}

/// Six hunks already seen, then a line added to the third and to the last.
fn merged_folds() -> (Diff, Diff) {
    let patch = |added: &[usize]| {
        let mut patch = "diff --git a/f.txt b/f.txt\n--- a/f.txt\n+++ b/f.txt\n".to_owned();
        let mut shift = 0;
        for hunk in 0..6 {
            let old = 20 * hunk + 5;
            let extra = usize::from(added.contains(&hunk));
            let new = old + shift;
            patch.push_str(&format!("@@ -{old},11 +{new},{} @@\n", 11 + extra));
            patch.push_str(&format!("-old{hunk}\n+new{hunk}\n"));
            if extra == 1 {
                patch.push_str(&format!("+added{hunk}\n"));
            }
            for keep in 0..10 {
                patch.push_str(&format!(" keep{hunk}-{keep}\n"));
            }
            shift += extra;
        }
        diff_of(&patch)
    };
    (patch(&[]), patch(&[2, 5]))
}

#[test]
fn matches_are_found_between_and_inside_merged_folds() {
    let (before, after) = merged_folds();
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before.files[0]);
    let mut state = state_with_review(after, review);
    let folds = |state: &AppState| {
        let rows = &state.open.as_ref().unwrap().rows.rows;
        rows.iter()
            .enumerate()
            .filter_map(|(at, row)| matches!(row, Row::Fold { .. }).then_some(at))
            .collect::<Vec<_>>()
    };
    let merged = folds(&state);
    assert_eq!(merged.len(), 3, "around each added line");
    update(&mut state, Msg::Find(FindMsg::Open));

    // From the second fold, the next match is the one past it.
    state.palette_diff_row = merged[1];
    run_query(&mut state, "added");
    let count = view::find(&state).unwrap().count;
    assert_eq!(count.as_deref(), Some("2 de 2"));
    let row = jump_row(&state).expect("a match past a merged fold is on screen");
    assert!(row > merged[1]);
    assert!(view::find_row_marks(&state, row).unwrap().unified[0].current);
    assert_eq!(folds(&state), merged, "nothing was opened");

    run_query(&mut state, "new3");
    assert!(jump_row(&state).is_none());
    update(&mut state, Msg::Find(FindMsg::Next));
    let row = jump_row(&state).expect("the match inside the fold is revealed");
    assert!(view::find_row_marks(&state, row).unwrap().unified[0].current);
}

#[test]
fn a_late_answer_is_dropped() {
    let mut state = state_with(diff_of(&added("a.txt", &["first", "second"])));
    update(&mut state, Msg::Find(FindMsg::Open));
    let (first_request, first_query, first_source) = issue(&mut state, "first");
    let (second_request, second_query, second_source) = issue(&mut state, "second");
    assert_ne!(first_request, second_request);
    let stale = search(&first_source, &first_query);
    update(
        &mut state,
        Msg::FindMatches {
            request: first_request,
            result: stale,
        },
    );
    let find = state.open.as_ref().unwrap().find.as_ref().unwrap();
    assert_eq!(find.query, "second");
    assert!(find.result.is_none());
    assert!(find.current.is_none());
    deliver(&mut state, second_request, &second_source, &second_query);
    let find = state.open.as_ref().unwrap().find.as_ref().unwrap();
    assert!(find.result.is_some());
    assert_eq!(find.current, Some(0));
}

#[test]
fn refresh_searches_again_and_keeps_the_match_on_the_same_line() {
    let first = diff_of(&added("a.txt", &["x on one", "x on two", "x on three"]));
    let mut state = state_with(first);
    update(&mut state, Msg::Find(FindMsg::Open));
    let outcome = run_query(&mut state, "x");
    assert_eq!(outcome.matches.len(), 3);
    update(&mut state, Msg::Find(FindMsg::Next));
    update(&mut state, Msg::Find(FindMsg::Next));
    assert_eq!(
        state.open.as_ref().unwrap().find.as_ref().unwrap().current,
        Some(2)
    );
    let request = state.open.as_ref().unwrap().request;
    let refreshed = diff_of(&added(
        "a.txt",
        &[
            "new line",
            "x on one changed",
            "x on two",
            "x different",
            "x on three",
        ],
    ));
    let effects = update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(refreshed),
        },
    );
    let (find_request, query, source) = effects
        .into_iter()
        .find_map(|effect| match effect {
            Effect::FindMatches {
                request,
                query,
                source,
            } => Some((request, query, source)),
            _ => None,
        })
        .expect("refresh searches again");
    assert_eq!(query, "x");
    deliver(&mut state, find_request, &source, &query);
    let find = state.open.as_ref().unwrap().find.as_ref().unwrap();
    let hit = find.current_match().expect("current match after refresh").1;
    assert_eq!(hit.number, 5);
    assert_eq!(find.query, "x");
}

#[test]
fn changing_workspace_drops_the_bar_and_ignores_its_late_answer() {
    let mut state = state_with(diff_of(&added("a.txt", &["needle"])));
    let mut entries = state.workspaces.clone();
    entries.push(WorkspaceEntry {
        workspace: Workspace {
            name: "b".into(),
            path: PathBuf::from("/repo/b"),
            ..workspace("b")
        },
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    });
    state.workspaces = entries;
    update(&mut state, Msg::Find(FindMsg::Open));
    let (request, query, source) = issue(&mut state, "needle");
    let result = search(&source, &query);
    update(&mut state, Msg::OpenWorkspace("b".into()));
    assert!(state.open.as_ref().unwrap().find.is_none());
    update(&mut state, Msg::FindMatches { request, result });
    assert!(state.open.as_ref().unwrap().find.is_none());
}

#[test]
fn no_matches_are_reported_and_leaving_the_diff_closes_find() {
    let mut state = state_with(diff_of(&added("a.txt", &["alpha"])));
    update(&mut state, Msg::Find(FindMsg::Open));
    run_query(&mut state, "missing");
    assert_eq!(
        view::find(&state).and_then(|find| find.count),
        Some("Sin resultados".to_string())
    );
    let (request, query, source) = issue(&mut state, "alpha");
    update(&mut state, Msg::SetTab(Tab::Guide));
    deliver(&mut state, request, &source, &query);
    update(&mut state, Msg::SetTab(Tab::Code));
    assert!(view::find(&state).is_none());
}

#[test]
fn the_palette_lists_the_find_shortcut_without_making_bare_f_a_shortcut() {
    let state = state_with(diff_of(&added("a.txt", &["alpha"])));
    let item = palette_items(&state, ">")
        .into_iter()
        .find(|item| {
            item.command
                == Command::Shortcut {
                    surface: Surface::Code,
                    action: "find",
                }
        })
        .expect("find shortcut in palette");
    assert_eq!(item.title, "Buscar en los cambios");
    assert_eq!(item.key, Some("⌘F"));
    assert_eq!(
        reviu_core::app::shortcuts::resolve(
            Surface::Code,
            Key {
                key: "f",
                ..Key::default()
            }
        ),
        None
    );
}
