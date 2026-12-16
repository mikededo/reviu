use super::*;
use reviu_core::app::state::Comparison;

#[test]
fn foreground_requests_win_over_passive_refresh_and_failed_reads_do_not_clear_the_diff() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["keep.rs"], "first"));
    let request = open(&state).request;
    let original = state.clone();
    for result in [Ok(diff_of(&["keep.rs"], "first")), Err("busy".to_string())] {
        assert!(
            state
                .accept_background(Msg::DiffLoaded { request, result })
                .is_none()
        );
        assert_eq!(state, original);
    }
    let newer = Msg::DiffLoaded {
        request,
        result: Ok(diff_of(&["new.rs"], "later")),
    };
    update(&mut state, Msg::Reload);
    assert!(state.accept_background(newer).is_none());
    assert_eq!(open(&state).diff, open(&original).diff);
}

#[test]
fn a_live_base_stays_selected_and_two_fixed_endpoints_never_follow_edits() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "one"));
    let request = open(&state).request;
    let base = CommitId::new("base");
    let new_diff = diff_of(&["b.rs"], "two");
    let fixed = Comparison::Range {
        base: base.clone(),
        head: Some(CommitId::new("one")),
    };
    state.open.as_mut().expect("workspace").comparison = fixed;
    assert!(matches!(
        state.background_reads(0).as_slice(),
        [Effect::LoadStats { .. }]
    ));
    let change = Msg::DiffLoaded {
        request,
        result: Ok(new_diff.clone()),
    };
    assert!(state.accept_background(change.clone()).is_none());
    let live = Comparison::SinceReview { base: base.clone() };
    state.open.as_mut().expect("workspace").comparison = live.clone();
    assert!(
        matches!(&state.background_reads(0)[0], Effect::LoadComparison { base:read_base,head:None,snapshot:Snapshot::Refresh,.. } if read_base == &base)
    );
    state
        .accept_background(change)
        .expect("working copy changed");
    assert_eq!(open(&state).comparison, live);
    assert_eq!(open(&state).diff.ready().expect("diff").as_ref(), &new_diff);
}

#[test]
fn home_rotates_through_tasks_and_only_publishes_changes() {
    let mut state = state_with_workspaces(&["a", "b"]);
    for effect in update(&mut state, Msg::Reload) {
        assert!(matches!(effect, Effect::LoadRepo { .. }));
    }
    assert!(state.background_listing().is_none());
    let reads = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a"), entry("b")]))),
    );
    for effect in reads {
        let Effect::LoadStats {
            workspace, request, ..
        } = effect
        else {
            panic!("expected stats")
        };
        update(
            &mut state,
            Msg::StatsLoaded {
                workspace: workspace.name,
                request,
                result: Ok(diff_of(&[], "clean")),
            },
        );
    }
    for (turn, name) in ["a", "b", "a"].into_iter().enumerate() {
        let reads = state.background_reads(turn);
        let [
            Effect::LoadStats {
                workspace, request, ..
            },
        ] = reads.as_slice()
        else {
            panic!("one task per tick")
        };
        assert_eq!(workspace.name, name);
        let msg = Msg::StatsLoaded {
            workspace: name.into(),
            request: *request,
            result: Ok(diff_of(&["new.rs"], "dirty")),
        };
        assert_eq!(state.accept_background(msg).is_some(), turn < 2);
    }
}

#[test]
fn refresh_maps_cached_positions_before_replacing_an_inactive_diff() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["b.generated.rs", "c.rs"], "first"),
    );
    let anchor = open(&state)
        .rows
        .reading_anchor(open(&state).diff.ready().expect("patch"), 5)
        .expect("position");
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::SetHideGenerated(true));
    let next = diff_of(&["a.rs", "b.generated.rs", "c.rs"], "second");
    let [Effect::LoadStats { request, .. }] = state.background_reads(0)[..] else {
        panic!("task read")
    };
    state
        .accept_background(Msg::StatsLoaded {
            workspace: "a".into(),
            request,
            result: Ok(next.clone()),
        })
        .expect("new stats");
    update(&mut state, Msg::SetHideGenerated(false));
    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert_eq!(
        open(&state).rows.row_for_anchor(&next, &anchor.0, anchor.1),
        Some(8)
    );
}

#[test]
fn refresh_keeps_the_accepted_stack_visible_during_discovery() {
    use reviu_core::app::stack::{Stack, StackLevel};
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    let stack = Stack {
        checkout: CommitId::new("a-head"),
        current: 2,
        levels: ["base", "auth", "a-head"]
            .into_iter()
            .map(|name| StackLevel {
                commit: CommitId::new(name),
                label: name.into(),
                description: String::new(),
            })
            .collect(),
    };
    state.open.as_mut().expect("workspace").stack = Some(stack.clone());
    state
        .accept_background(Msg::RepoLoaded(Ok((repo(), vec![entry("a"), entry("b")]))))
        .expect("added workspace");
    assert!(matches!(
        state.background_stack(),
        Some(Effect::LoadStack { .. })
    ));
    let request = open(&state).request;
    let effects = state
        .accept_background(Msg::DiffLoaded {
            request,
            result: Ok(diff_of(&["b.rs"], "worktree:a-head:dirty")),
        })
        .expect("local edit");
    assert!(effects.is_empty());
    assert_eq!(open(&state).stack.as_ref(), Some(&stack));
    assert!(matches!(
        state.background_stack(),
        Some(Effect::LoadStack { .. })
    ));
    assert!(state.background_stack().is_some(), "retry until successful");
    let request = open(&state).request;
    state
        .accept_background(Msg::StackLoaded {
            request,
            stack: None,
        })
        .expect("successful empty discovery");
    assert!(open(&state).stack.is_none());
}

#[test]
fn refresh_recovery_workspace_never_reads_a_renamed_checkout() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    let mut renamed = entry("renamed");
    renamed.workspace.path = entry("a").workspace.path;
    let mut entries = vec![renamed];
    state.retain_compositions(&mut entries, |name| name == "a");
    state.accept_background(Msg::RepoLoaded(Ok((repo(), entries))));
    update(&mut state, Msg::GoHome);
    assert!(update(&mut state, Msg::OpenWorkspace("a".into())).is_empty());
    assert!(open(&state).diff.ready().is_some());
    assert!(update(&mut state, Msg::Reload).is_empty());
    assert!(update(&mut state, Msg::ListRevisions).is_empty());
    assert!(state.background_reads(0).is_empty());
    let old = state
        .workspaces
        .iter_mut()
        .find(|e| e.workspace.name == "a")
        .expect("old");
    old.review.drafts.push(Comment {
        id: "saved".into(),
        target: Target::File(RepoPath::new("a.rs")),
        body: "available after save".into(),
        made_at: CommitId::new("a-head"),
    });
    let mut next = vec![entry("renamed")];
    state.retain_compositions(&mut next, |_| false);
    assert!(
        next.iter()
            .any(|e| e.workspace.name == "a" && !e.review.drafts.is_empty())
    );
}

#[test]
fn reused_workspace_name_recovers_the_review_but_reads_the_new_checkout() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["original.rs"], "first"));
    let mut renamed = entry("b");
    renamed.workspace.path = entry("a").workspace.path;
    let mut first = vec![renamed.clone()];
    state.retain_compositions(&mut first, |_| true);
    state.accept_background(Msg::RepoLoaded(Ok((repo(), first))));
    let original = state
        .workspaces
        .iter_mut()
        .find(|e| e.workspace.name == "a")
        .expect("retained");
    original.review.drafts.push(Comment {
        id: "saved".into(),
        target: Target::File(RepoPath::new("original.rs")),
        body: "keep me".into(),
        made_at: CommitId::new("first"),
    });
    let mut replacement = entry("a");
    replacement.workspace.path = PathBuf::from("/repo/replacement");
    let mut pending = vec![renamed.clone(), replacement.clone()];
    state.retain_compositions(&mut pending, |name| name == "a");
    state.accept_background(Msg::RepoLoaded(Ok((repo(), pending))));
    assert_eq!(open(&state).name, "a");

    // The listing may have read the review before the write finished.
    let mut saved = vec![renamed.clone(), replacement.clone()];
    saved[1].review_error = Some("temporary read failure".into());
    state.retain_compositions(&mut saved, |_| false);
    state.accept_background(Msg::RepoLoaded(Ok((repo(), saved))));
    assert_eq!(state.route, Route::Home);
    assert_eq!(state.workspaces.len(), 2);
    let current = state
        .workspaces
        .iter()
        .find(|e| e.workspace.name == "a")
        .expect("replacement");
    assert_eq!(current.workspace.path, replacement.workspace.path);
    assert_eq!(current.review.drafts[0].body, "keep me");
    assert!(current.review_error.is_some());
    replacement.review.clone_from(&current.review);
    state.accept_background(Msg::RepoLoaded(Ok((
        repo(),
        vec![renamed, replacement.clone()],
    ))));
    let recovered = state
        .workspaces
        .iter()
        .find(|e| e.workspace.name == "a")
        .expect("readable");
    assert!(recovered.review_error.is_none());
    assert_eq!(recovered.review.drafts[0].body, "keep me");
    let reads = update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(
        matches!(reads.as_slice(), [Effect::LoadDiff { workspace, .. }] if workspace.path == replacement.workspace.path)
    );
    assert!(open(&state).diff.is_loading());
}
