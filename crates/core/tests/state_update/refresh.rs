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
    let base = CommitId::new("a".repeat(40));
    let new_diff = Diff {
        range: DiffRange {
            base: base.clone(),
            head: CommitId::new("two"),
        },
        ..diff_of(&["b.rs"], "two")
    };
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
    let live = Comparison::SinceReview {
        base: base.clone(),
        mark: ReviewMark::Reviewed,
    };
    state.open.as_mut().expect("workspace").comparison = live.clone();
    state.workspaces[0]
        .review
        .mark_reviewed(&CommitId::new("b".repeat(40)));
    assert!(
        matches!(&state.background_reads(0)[0], Effect::LoadComparison { base:read_base,head:None,snapshot:Snapshot::Refresh,.. } if read_base == &base)
    );
    state
        .accept_background(change)
        .expect("working copy changed");
    assert_eq!(open(&state).comparison, live);
    assert_eq!(open(&state).diff.ready().expect("diff").as_ref(), &new_diff);
    assert!(state.notice.is_none());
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
            continue;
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
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Generated,
            hidden: false,
        },
    );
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
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Generated,
            hidden: true,
        },
    );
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
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Generated,
            hidden: false,
        },
    );
    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert_eq!(
        open(&state).rows.row_for_anchor(&next, &anchor.0, anchor.1),
        Some(8)
    );
}

#[test]
fn background_previous_only_reuses_active_task_and_matching_cached_task_diff() {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-task"));
    let a_arc = open(&state).diff.ready().expect("a ready").clone();
    let a_request = open(&state).request;
    let active_load = Effect::LoadDiff {
        request: a_request,
        repo: repo(),
        workspace: ws("a", "a-task"),
        snapshot: Snapshot::Refresh,
    };
    assert!(Arc::ptr_eq(
        &state
            .background_previous(&active_load)
            .expect("active task"),
        &a_arc
    ));
    assert!(
        state
            .background_previous(&Effect::LoadDiff {
                request: a_request + 1,
                repo: repo(),
                workspace: ws("a", "a-task"),
                snapshot: Snapshot::Refresh,
            })
            .is_none()
    );
    assert!(
        state
            .background_previous(&Effect::LoadStats {
                repo: repo(),
                workspace: ws("a", "a-task"),
                request: 99,
            })
            .is_none(),
        "active task stats never reuse the displayed diff"
    );
    assert!(
        state
            .background_previous(&Effect::LoadStats {
                repo: repo(),
                workspace: ws("b", "b-head"),
                request: 99,
            })
            .is_none(),
        "no cached diff for b"
    );

    open_diff(&mut state, "b", diff_of(&["b.rs"], "b-task"));
    let b_arc = open(&state).diff.ready().expect("b ready").clone();
    update(&mut state, Msg::GoHome);
    let cached_stats = Effect::LoadStats {
        repo: repo(),
        workspace: ws("b", "b-task"),
        request: 100,
    };
    assert!(Arc::ptr_eq(
        &state
            .background_previous(&cached_stats)
            .expect("cached task stats"),
        &b_arc
    ));

    let historical = diff_of(&["historical.rs"], "historical-head");
    let b_request = open(&state).request;
    let open_b = state.open.as_mut().expect("open b");
    open_b.comparison = Comparison::SinceReview {
        base: CommitId::new("base"),
        mark: ReviewMark::Reviewed,
    };
    open_b.diff = Load::Ready(Arc::new(historical));
    state.route = Route::Workspace {
        name: "b".into(),
        tab: Tab::Code,
    };
    assert!(
        state
            .background_previous(&Effect::LoadDiff {
                request: b_request,
                repo: repo(),
                workspace: ws("b", "b-task"),
                snapshot: Snapshot::Refresh,
            })
            .is_none(),
        "a historical view is never previous for a task load"
    );
    let previous = state
        .background_previous(&cached_stats)
        .expect("cached task diff stays task scoped");
    assert!(Arc::ptr_eq(&previous, &b_arc));

    state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == "b")
        .expect("b entry")
        .stats = Load::Idle;
    assert!(
        state.background_previous(&cached_stats).is_none(),
        "only a matching cached stats snapshot may be reused"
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
    state.retain_compositions(&mut entries, |workspace| workspace.name == "a");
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
        reply_to: None,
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
        reply_to: None,
        made_at: CommitId::new("first"),
    });
    let mut replacement = entry("a");
    replacement.workspace.path = PathBuf::from("/repo/replacement");
    let mut pending = vec![renamed.clone(), replacement.clone()];
    state.retain_compositions(&mut pending, |workspace| workspace.name == "a");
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
        matches!(reads.as_slice(), [Effect::LoadDiff { workspace, .. }, Effect::Feedback(_)] if workspace.path == replacement.workspace.path)
    );
    assert!(open(&state).diff.is_loading());
}

fn sized_diff(key: &str, bytes: usize) -> Diff {
    use reviu_core::domain::diff::{FileDiff, FileStatus, Hunk, Line, LineKind};

    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new(key),
        },
        files: vec![FileDiff {
            path: RepoPath::new(format!("{key}.rs")),
            old_path: None,
            status: FileStatus::Modified,
            binary: false,
            hunks: vec![Hunk {
                old_start: 1,
                old_len: 1,
                new_start: 1,
                new_len: 1,
                heading: String::new(),
                lines: vec![Line {
                    kind: LineKind::Context,
                    old_no: Some(1),
                    new_no: Some(1),
                    // Charge reserved storage without touching hundreds of MiB in parallel tests.
                    text: String::with_capacity(bytes).into(),
                    no_newline: false,
                }],
            }],
            additions: 0,
            deletions: 0,
            fingerprint: 0,
            content_fingerprint: 0,
            old_mode: None,
            new_mode: None,
        }],
    }
}

fn load_sized_stats(state: &mut AppState, names: &[&str], bytes: usize) {
    let entries: Vec<WorkspaceEntry> = names.iter().map(|name| entry(name)).collect();
    update(state, Msg::SettingsLoaded(Ok(Settings::default())));
    let effects = update(state, Msg::RepoLoaded(Ok((repo(), entries))));
    for (name, request) in stats_requests(&effects) {
        update(
            state,
            Msg::StatsLoaded {
                workspace: name.clone(),
                request,
                result: Ok(sized_diff(&name, bytes)),
            },
        );
    }
}

#[test]
fn warm_cache_evicts_cold_entries_over_memory_budget_and_keeps_warm_first_paint() {
    let bytes = 23 * 1024 * 1024;
    let mut state = AppState::new();
    load_sized_stats(&mut state, &["big-a", "big-b", "big-c"], bytes);

    update(&mut state, Msg::OpenWorkspace("big-a".into()));
    assert!(open(&state).diff.is_loading());
    update(&mut state, Msg::OpenWorkspace("big-c".into()));
    assert!(open(&state).diff.ready().is_some());
    update(&mut state, Msg::SetFilter("big-c.rs".into()));
    update(&mut state, Msg::GoHome);

    update(&mut state, Msg::OpenWorkspace("big-b".into()));
    assert!(open(&state).diff.ready().is_some());

    update(&mut state, Msg::OpenWorkspace("big-c".into()));
    assert!(open(&state).diff.ready().is_some());
    assert_eq!(open(&state).filter, "big-c.rs");
}

#[test]
fn warm_cache_protects_drafts_and_recovery_from_memory_eviction() {
    use reviu_core::domain::review::{Comment, Target};

    let bytes = 23 * 1024 * 1024;
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let entries: Vec<WorkspaceEntry> = ["a", "b", "c"].into_iter().map(entry).collect();
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    state.workspaces[0].review.drafts.push(Comment {
        id: "draft".into(),
        body: "keep".into(),
        target: Target::File(RepoPath::new("a.rs")),
        reply_to: None,
        made_at: CommitId::new("a-head"),
    });
    let requests = stats_requests(&effects);
    for (name, request) in requests.iter().take(2) {
        update(
            &mut state,
            Msg::StatsLoaded {
                workspace: name.clone(),
                request: *request,
                result: Ok(sized_diff(name, bytes)),
            },
        );
    }
    let mut recovered = vec![entry("a"), entry("c")];
    state.retain_compositions(&mut recovered, |workspace| workspace.name == "b");
    assert!(recovered.iter().any(|entry| entry.workspace.name == "b"));
    let (name, request) = requests
        .iter()
        .find(|(name, _)| name == "c")
        .expect("stats for c");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: name.clone(),
            request: *request,
            result: Ok(sized_diff(name, bytes)),
        },
    );

    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(open(&state).diff.ready().is_some());
    update(&mut state, Msg::OpenWorkspace("b".into()));
    assert!(open(&state).diff.ready().is_some());
    update(&mut state, Msg::OpenWorkspace("c".into()));
    assert!(open(&state).diff.is_loading());
}

#[test]
fn switching_large_tasks_keeps_the_destination_ready_before_trimming() {
    let mut state = AppState::new();
    load_sized_stats(&mut state, &["a", "b"], 30 * 1024 * 1024);
    open_diff(&mut state, "a", sized_diff("a-new", 40 * 1024 * 1024));
    let effects = update(&mut state, Msg::OpenWorkspace("b".into()));
    assert!(open(&state).diff.ready().is_some());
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
    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(open(&state).diff.ready().is_some());
}

#[test]
fn reloading_home_reuses_the_retained_task_when_stats_are_equal() {
    let mut state = state_with_workspaces(&["a"]);
    let diff = diff_of(&["a.rs"], "a-head");
    open_diff(&mut state, "a", diff.clone());
    let accepted = open(&state).diff.ready().expect("ready").clone();
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::Reload);
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry("a")]))));
    let (workspace, request) = stats_requests(&effects).pop().expect("stats");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace,
            request,
            result: Ok(diff),
        },
    );
    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(Arc::ptr_eq(
        open(&state).diff.ready().expect("ready"),
        &accepted
    ));
}

#[test]
fn saved_review_marks_do_not_pin_old_diffs() {
    let mut state = state_with_workspaces(&["a", "b", "c"]);
    for name in ["a", "b", "c"] {
        open_diff(&mut state, name, sized_diff(name, 23 * 1024 * 1024));
        let save = update(
            &mut state,
            Msg::SetReviewed {
                workspace: name.into(),
                reviewed: true,
            },
        );
        assert!(matches!(save.first(), Some(Effect::SaveReview { .. })));
        update(&mut state, Msg::Saved(Ok(())));
    }
    update(&mut state, Msg::GoHome);
    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(open(&state).diff.is_loading());
    update(&mut state, Msg::OpenWorkspace("c".into()));
    assert!(open(&state).diff.ready().is_some());
}

#[test]
fn warm_cache_keeps_most_recently_visited_oversized_workspace() {
    let mut state = AppState::new();
    let diff = sized_diff("huge", 70 * 1024 * 1024);
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("huge")]))),
    );
    open_diff(&mut state, "huge", diff);
    let accepted = open(&state).diff.ready().expect("accepted").clone();
    update(&mut state, Msg::GoHome);

    update(&mut state, Msg::OpenWorkspace("huge".into()));
    assert!(Arc::ptr_eq(
        open(&state).diff.ready().expect("restored"),
        &accepted
    ));
}

#[test]
fn equal_stats_reuse_the_accepted_diff_arc_and_cached_view() {
    let diff = diff_of(&["a.rs", "b.rs"], "a-head");
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(&mut state, "a", diff.clone());
    update(&mut state, Msg::SetFilter("a.rs".into()));
    let accepted = open(&state).diff.ready().expect("accepted").clone();
    update(&mut state, Msg::OpenWorkspace("b".into()));
    assert!(open(&state).diff.is_loading());

    let mut changed = entry("a");
    changed.workspace.head.description = "updated description".into();
    let effects = refresh_workspaces(&mut state, &repo(), vec![changed, entry("b")])
        .expect("metadata change");
    let (_, request) = stats_requests(&effects)
        .into_iter()
        .find(|(name, _)| name == "a")
        .expect("refresh stats for a");
    update(
        &mut state,
        Msg::StatsLoaded {
            workspace: "a".into(),
            request,
            result: Ok(diff),
        },
    );

    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(Arc::ptr_eq(
        open(&state).diff.ready().expect("restored"),
        &accepted
    ));
    assert_eq!(open(&state).filter, "a.rs");
}

#[test]
fn warm_cache_counts_expanded_files_towards_the_memory_budget() {
    use reviu_core::app::context::ExpandedFile;

    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let entries: Vec<WorkspaceEntry> = ["a", "b", "c"].into_iter().map(entry).collect();
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    let requests = stats_requests(&effects);
    let patch =
        "diff --git a/gap.rs b/gap.rs\n--- a/gap.rs\n+++ b/gap.rs\n@@ -5,1 +5,1 @@\n-old\n+new\n";
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("a-head"),
        },
        files: parse_git_patch(patch).expect("gap patch parses"),
    };
    open_diff(&mut state, "a", diff);
    let request = match update(&mut state, Msg::ExpandContext { row: 1 }).as_slice() {
        [
            Effect::LoadContext {
                request, file: 0, ..
            },
        ] => *request,
        other => panic!("missing context request {other:?}"),
    };
    let expanded_file = sized_diff("expanded", 30 * 1024 * 1024)
        .files
        .into_iter()
        .next()
        .expect("file");
    update(
        &mut state,
        Msg::ContextLoaded {
            request,
            file: 0,
            result: Ok(ExpandedFile {
                file: Arc::new(expanded_file),
                total: 100_000,
                syntax_key: 1,
            }),
        },
    );
    update(&mut state, Msg::GoHome);
    for (name, request) in requests.iter().filter(|(name, _)| name != "a").take(2) {
        update(
            &mut state,
            Msg::StatsLoaded {
                workspace: name.clone(),
                request: *request,
                result: Ok(sized_diff(name, 23 * 1024 * 1024)),
            },
        );
    }

    update(&mut state, Msg::OpenWorkspace("b".into()));
    assert!(open(&state).diff.is_loading());
    update(&mut state, Msg::OpenWorkspace("c".into()));
    assert!(open(&state).diff.ready().is_some());
}

#[test]
fn a_checkout_back_from_recovery_in_its_place_gets_its_tracked_stats_read() {
    let mut state = state_with_workspaces(&["a", "b"]);
    let mut gone = vec![entry("a")];
    state.retain_compositions(&mut gone, |workspace| workspace.name == "b");
    state.accept_background(Msg::RepoLoaded(Ok((repo(), gone))));
    assert_eq!(state.workspaces.len(), 2, "recovery keeps b in its place");

    // Listed again where recovery kept it: the entries compare equal.
    let mut back = vec![entry("a"), entry("b")];
    state.retain_compositions(&mut back, |_| false);
    let effects = state
        .accept_background(Msg::RepoLoaded(Ok((repo(), back))))
        .unwrap_or_default();

    assert!(
        effects.iter().any(
            |effect| matches!(effect, Effect::LoadStats { workspace, .. } if workspace.name == "b")
        ),
        "{effects:?}"
    );
}
