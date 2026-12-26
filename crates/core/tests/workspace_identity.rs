use std::sync::Arc;

use reviu_core::app::palette::PaletteMsg;
use reviu_core::app::state::feedback::{Choice, FeedbackEffect, FeedbackMsg, panel};
use reviu_core::app::state::{
    AppState, DiffBufferPlace, Effect, GuideLoadResult, Load, Msg, ResolvedGuide, Tab,
    WorkspaceEntry, known_guide, park_diff_buffer, refresh_workspaces, update,
};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::guide::{GUIDE_SCHEMA, Guide, GuideSource};
use reviu_core::domain::review::{Comment, GuideRequest, Side, Target, WorkspaceReview};
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, Repo, RepoPath, Revision, Workspace, WorkspaceKind,
};
use reviu_core::ports::ThreadInfo;

const NAME: &str = "topic";
const TEXT: &str = "Unsaved comment";

#[derive(Clone, Copy)]
struct Listing {
    source: WorkspaceKind,
    next: WorkspaceKind,
}

impl Listing {
    fn same(self) -> bool {
        self.source == self.next
    }

    fn start(self, review: WorkspaceReview) -> AppState {
        let mut state = AppState::new();
        let mut source = entry(self.source, "before");
        source.review = review;
        load(&mut state, source);
        state
    }

    fn next(self) -> WorkspaceEntry {
        entry(self.next, "after")
    }
}

fn repo() -> Repo {
    Repo {
        root: "/repo".into(),
        name: "repo".into(),
    }
}

fn entry(kind: WorkspaceKind, head: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: Workspace {
            name: NAME.into(),
            path: repo().root,
            head: Revision {
                commit: CommitId::new(head),
                change: ChangeId::new("change"),
                description: String::new(),
            },
            kind,
            is_default: false,
            active_at: Some(if head == "before" { 1 } else { 2 }),
        },
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }
}

fn load(state: &mut AppState, entry: WorkspaceEntry) -> Vec<Effect> {
    update(state, Msg::RepoLoaded(Ok((repo(), vec![entry]))))
}

fn open(state: &mut AppState) {
    update(state, Msg::OpenWorkspace(NAME.into()));
}

fn diff_place(head: &str) -> DiffBufferPlace {
    DiffBufferPlace {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new(head),
        },
        path: RepoPath::new("a.rs"),
        lines: Some((Side::New, 1, 1)),
    }
}

fn show_diff(state: &mut AppState, head: &str, matching_line: bool) {
    open(state);
    let patch = if matching_line {
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old\n+new\n"
    } else {
        "diff --git a/b.rs b/b.rs\n--- a/b.rs\n+++ b/b.rs\n@@ -1 +1 @@\n-old\n+other\n"
    };
    let request = state.open.as_ref().unwrap().request;
    update(
        state,
        Msg::DiffLoaded {
            request,
            result: Ok(Diff {
                range: diff_place(head).range,
                files: parse_git_patch(patch).unwrap(),
            }),
        },
    );
    assert!(state.open.as_ref().unwrap().diff.ready().is_some());
}

fn thread(url: &str) -> ThreadInfo {
    ThreadInfo {
        id: "thread".into(),
        title: "Agent".into(),
        url: url.into(),
        working: false,
        awaiting_user: false,
        updated_at: String::new(),
        here: true,
    }
}

fn send_feedback(state: &mut AppState) -> Msg {
    show_diff(state, "before", true);
    update(state, Msg::Feedback(FeedbackMsg::Open));
    let ticket = panel(state).unwrap().ticket;
    update(
        state,
        Msg::Feedback(FeedbackMsg::CandidatesLoaded {
            request: ticket,
            handoff: None,
            result: Ok(Default::default()),
        }),
    );
    update(
        state,
        Msg::Feedback(FeedbackMsg::Choose {
            ticket,
            choice: Choice::New,
        }),
    );
    let effects = update(state, Msg::Feedback(FeedbackMsg::Send(ticket)));
    let [Effect::Feedback(FeedbackEffect::Send { request, .. })] = effects.as_slice() else {
        panic!("expected a send: {effects:?}");
    };
    Msg::Feedback(FeedbackMsg::Delivered {
        request: *request,
        result: Ok(thread("agent://thread")),
    })
}

fn feedback_receipt(listing: Listing) -> bool {
    let review = WorkspaceReview {
        note: "Send this".into(),
        ..WorkspaceReview::default()
    };
    let mut state = listing.start(review.clone());
    let receipt = send_feedback(&mut state);
    let mut unreadable = entry(listing.source, "before");
    unreadable.review_error = Some("unreadable".into());
    refresh_workspaces(&mut state, &repo(), vec![unreadable]).unwrap();
    update(&mut state, receipt);
    assert!(state.has_deferred_deliveries());

    let mut next = listing.next();
    next.review = review.clone();
    let effects = refresh_workspaces(&mut state, &repo(), vec![next]).unwrap();
    let current = &state.workspaces[0].review;
    if listing.same() {
        current.note.is_empty()
            && current.feedback_thread.is_some()
            && !state.has_deferred_deliveries()
            && saves_review(&effects)
    } else {
        let untouched =
            current == &review && state.has_deferred_deliveries() && !saves_review(&effects);
        let mut source = entry(listing.source, "before");
        source.review = review;
        load(&mut state, source);
        untouched
            && !state.has_deferred_deliveries()
            && state.workspaces[0].review.feedback_thread.is_some()
    }
}

fn guide_request(listing: Listing) -> bool {
    if listing.source == WorkspaceKind::Bookmark {
        return bookmark_does_not_accept_authoring(listing);
    }
    let normal = checkout_guide_request(listing, false, false);
    if listing.same() {
        return normal;
    }
    let locked_replacement = checkout_guide_request(listing, true, true);
    let readable_replacement = checkout_guide_request(listing, true, false);
    normal && locked_replacement && readable_replacement
}

fn show_guide(state: &mut AppState, result: GuideLoadResult) {
    let effects = update(state, Msg::SetTab(Tab::Guide));
    let request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::LoadGuide { request, .. } => Some(*request),
            _ => None,
        })
        .expect("opening the guide loads it");
    let known = known_guide(state);
    update(
        state,
        Msg::GuideLoaded {
            request,
            workspace: NAME.into(),
            known,
            result: Ok(result),
        },
    );
}

fn checkout_guide_request(listing: Listing, changed_before_reply: bool, locked: bool) -> bool {
    let mut state = listing.start(WorkspaceReview::default());
    show_diff(&mut state, "before", true);
    show_guide(&mut state, GuideLoadResult::Missing);
    let effects = update(&mut state, Msg::RequestGuide);
    let [Effect::RequestGuide { request, .. }] = effects.as_slice() else {
        panic!("expected a request: {effects:?}");
    };
    let mut awaiting = if changed_before_reply {
        listing.next()
    } else {
        entry(listing.source, "before")
    };
    if !changed_before_reply || locked {
        awaiting.review_error = Some("unreadable".into());
    }
    load(&mut state, awaiting);
    let acknowledgement = update(
        &mut state,
        Msg::GuideRequested {
            request: *request,
            result: Ok(thread("agent://thread")),
        },
    );
    let deferred = state.has_deferred_deliveries() && acknowledgement.is_empty();
    if changed_before_reply && locked {
        show_diff(&mut state, "after", true);
        let same_name_guide = ResolvedGuide {
            guide: Guide {
                schema: GUIDE_SCHEMA,
                source: GuideSource {
                    workspace: NAME.into(),
                    base: CommitId::new("base"),
                    head: CommitId::new("after"),
                    generated_at: "2026-01-01T00:00:00Z".into(),
                    thread_id: None,
                },
                guide: Default::default(),
            },
            code: Default::default(),
            fingerprints: Default::default(),
            files: Vec::new(),
            explained: 0,
        };
        show_guide(
            &mut state,
            GuideLoadResult::Loaded(Arc::new(same_name_guide)),
        );
    }
    if !changed_before_reply || locked {
        load(&mut state, listing.next());
    }
    if listing.same() {
        deferred
            && state.workspaces[0].review.guide_request.is_some()
            && !state.has_deferred_deliveries()
    } else {
        let untouched =
            state.workspaces[0].review.guide_request.is_none() && state.has_deferred_deliveries();
        load(&mut state, entry(listing.source, "before"));
        deferred
            && untouched
            && state.workspaces[0].review.guide_request.is_some()
            && !state.has_deferred_deliveries()
    }
}

fn bookmark_does_not_accept_authoring(listing: Listing) -> bool {
    let review = WorkspaceReview {
        guide_request: Some(GuideRequest {
            thread_id: "thread".into(),
            thread_title: "Agent".into(),
            thread_url: String::new(),
            previous: None,
        }),
        ..WorkspaceReview::default()
    };
    let mut state = listing.start(review.clone());
    show_diff(&mut state, "before", true);
    show_guide(&mut state, GuideLoadResult::Missing);
    let effects = update(
        &mut state,
        Msg::GuideCandidatesLoaded {
            workspace: NAME.into(),
            attempt: 0,
            result: Ok(vec![thread("agent://thread")]),
        },
    );
    let untouched = effects.is_empty() && state.workspaces[0].review == review;
    let unavailable = update(&mut state, Msg::RequestGuide).is_empty();
    load(&mut state, listing.next());
    untouched && unavailable && state.workspaces[0].review.guide_request.is_none()
}

fn saves_review(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::SaveReview { workspace, .. } if workspace == NAME))
}

fn draft_review() -> WorkspaceReview {
    WorkspaceReview {
        drafts: vec![Comment {
            id: "draft".into(),
            target: Target::File(RepoPath::new("a.rs")),
            body: "Saved comment".into(),
            reply_to: None,
            made_at: CommitId::new("before"),
        }],
        ..WorkspaceReview::default()
    }
}

fn delete(state: &mut AppState) -> u64 {
    let effects = update(
        state,
        Msg::DeleteDraft {
            workspace: NAME.into(),
            id: "draft".into(),
        },
    );
    assert!(saves_review(&effects));
    state.draft_undo_token().unwrap()
}

fn draft_undo(listing: Listing) -> bool {
    let mut state = listing.start(draft_review());
    let token = delete(&mut state);
    refresh_workspaces(&mut state, &repo(), vec![listing.next()]).unwrap();
    let available = state.draft_undo_token();
    let effects = update(&mut state, Msg::UndoDraftDelete(token));
    let expected = if listing.same() {
        draft_review()
    } else {
        WorkspaceReview::default()
    };
    let can_restore = available == listing.same().then_some(token)
        && state.workspaces[0].review == expected
        && saves_review(&effects) == listing.same();
    can_restore && (listing.same() || replacement_undo_survives_old_feedback(listing))
}

fn replacement_undo_survives_old_feedback(listing: Listing) -> bool {
    let mut state = listing.start(draft_review());
    let receipt = send_feedback(&mut state);
    let mut next = listing.next();
    next.review = draft_review();
    load(&mut state, next);
    let replacement_token = delete(&mut state);
    update(&mut state, receipt);
    state.draft_undo_token() == Some(replacement_token)
        && saves_review(&update(&mut state, Msg::UndoDraftDelete(replacement_token)))
}

fn restored_draft_replay(listing: Listing) -> bool {
    let mut state = listing.start(draft_review());
    let token = delete(&mut state);
    assert!(matches!(
        update(&mut state, Msg::Reload).as_slice(),
        [Effect::LoadRepo { .. }]
    ));
    assert!(saves_review(&update(
        &mut state,
        Msg::UndoDraftDelete(token)
    )));
    load(&mut state, listing.next());
    let expected = if listing.same() {
        draft_review()
    } else {
        WorkspaceReview::default()
    };
    state.workspaces[0].review == expected
}

fn comment_scope(state: &AppState) -> String {
    state.workspace_scope(NAME).unwrap()
}

fn parked_new_comment(listing: Listing) -> bool {
    let cases = [true, false].map(|matching_line| {
        let mut state = listing.start(WorkspaceReview::default());
        show_diff(&mut state, "before", true);
        let source = comment_scope(&state);
        let before = diff_place("before");
        let after = diff_place("after");
        park_diff_buffer(&mut state, &source, before.clone(), TEXT);
        assert_eq!(
            state.comment_buffers.read_diff(&source, &before),
            Some(TEXT)
        );

        load(&mut state, listing.next());
        show_diff(&mut state, "after", matching_line);
        let current = comment_scope(&state);
        let moved = state.comment_buffers.read_diff(&current, &after);
        if listing.same() {
            moved == matching_line.then_some(TEXT)
                && state.comment_buffers.read_diff(&source, &before).is_none()
        } else {
            let hidden_from_replacement =
                moved.is_none() && state.comment_buffers.read_diff(&current, &before).is_none();
            load(&mut state, entry(listing.source, "before"));
            show_diff(&mut state, "before", true);
            let recovered = state
                .comment_buffers
                .take_diff(&comment_scope(&state), &before);
            hidden_from_replacement && recovered.as_deref() == Some(TEXT)
        }
    });
    cases.into_iter().all(|passed| passed)
}

fn parked_saved_draft(listing: Listing) -> bool {
    let review = draft_review();
    let mut state = listing.start(review.clone());
    show_diff(&mut state, "before", true);
    let place = "diff:edit:draft";
    let scope = comment_scope(&state);
    state
        .comment_buffers
        .keep(&scope, place, TEXT, "Saved comment");
    let mut next = listing.next();
    next.review = review.clone();
    let mut isolated = true;
    if listing.same() {
        let other = Repo {
            root: "/other".into(),
            ..repo()
        };
        update(&mut state, Msg::RepoLoaded(Ok((other, vec![next.clone()]))));
        show_diff(&mut state, "after", true);
        isolated = state
            .comment_buffers
            .read(&comment_scope(&state), place)
            .is_none();
    }
    load(&mut state, next);
    show_diff(&mut state, "after", true);
    let current = comment_scope(&state);
    let read = state.comment_buffers.read(&current, place);
    if listing.same() {
        isolated && read == Some(TEXT)
    } else {
        let hidden_from_replacement = read.is_none();
        let mut source = entry(listing.source, "before");
        source.review = review;
        load(&mut state, source);
        show_diff(&mut state, "before", true);
        let recovered = state.comment_buffers.take(&comment_scope(&state), place);
        hidden_from_replacement && recovered.as_deref() == Some(TEXT)
    }
}

fn queued_shortcut(listing: Listing) -> bool {
    let mut state = listing.start(WorkspaceReview::default());
    show_diff(&mut state, "before", true);
    let row = state.open.as_ref().unwrap().rows.row_of_file(0).unwrap();
    state.palette_diff_row = row;
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(
        &mut state,
        Msg::Palette(PaletteMsg::Query(">Comentar la línea actual".into())),
    );
    update(&mut state, Msg::Palette(PaletteMsg::Confirm));
    let request = state.palette_shortcut.clone().unwrap();
    assert!(request.applies(&state, row));
    let mut next = listing.next();
    next.workspace.head.commit = CommitId::new("before");
    load(&mut state, next);
    show_diff(&mut state, "before", true);
    request.applies(&state, row) == listing.same()
}

#[test]
fn pending_work_stays_with_its_workspace_across_listings() {
    use WorkspaceKind::{Bookmark, Checkout};

    let flows = [
        (
            "deferred feedback receipt",
            feedback_receipt as fn(Listing) -> bool,
        ),
        ("deferred guide request", guide_request),
        ("draft undo", draft_undo),
        ("DraftRestored replay", restored_draft_replay),
        ("parked new-comment text", parked_new_comment),
        ("parked saved-draft edit", parked_saved_draft),
        ("queued shortcut", queued_shortcut),
    ];
    let mut failed = Vec::new();
    for (name, check) in flows {
        for (source, next) in [
            (Checkout, Bookmark),
            (Bookmark, Checkout),
            (Checkout, Checkout),
            (Bookmark, Bookmark),
        ] {
            if !check(Listing { source, next }) {
                failed.push(format!("{name}: {source:?} -> {next:?}"));
            }
        }
    }
    let total = flows.len() * 4;
    assert!(
        failed.is_empty(),
        "{}/{} cells passed:\n{}",
        total - failed.len(),
        total,
        failed.join("\n")
    );
}
