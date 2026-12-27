use std::collections::{BTreeSet, VecDeque};

use reviu_core::app::state::feedback::{Choice, FeedbackEffect, FeedbackMsg, FeedbackPanel, panel};
use reviu_core::app::state::{AppState, Msg, Route, refresh_workspaces, update};
use reviu_core::app::view::{SentCodeState, review_preview, thread_message};
use reviu_core::domain::review::{
    Anchor, Comment, FeedbackThread, ReviewMark, SentComment, Side, Target,
};
use reviu_core::domain::workspace::{RepoPath, WorkspaceKind};
use reviu_core::ports::ThreadCandidates;

use super::*;

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Candidates(PathBuf, PathBuf),
    Send(String, String),
    Start(PathBuf, String, String),
}

struct FeedbackPort {
    candidates: Mutex<Result<Vec<ThreadInfo>, String>>,
    results: Mutex<VecDeque<Result<(), PortError>>>,
    calls: Mutex<Vec<Call>>,
}

impl Threads for FeedbackPort {
    fn for_workspace(&self, _: &Path) -> Result<Vec<ThreadInfo>, PortError> {
        unreachable!("feedback does not read sidebar thread state")
    }

    fn candidates(&self, repo: &Repo, path: &Path) -> Result<Vec<ThreadInfo>, PortError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Candidates(repo.root.clone(), path.to_path_buf()));
        self.candidates.lock().unwrap().clone().map_err(port_err)
    }

    fn send(&self, id: &str, message: &str) -> Result<(), PortError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Send(id.into(), message.into()));
        self.results.lock().unwrap().pop_front().unwrap_or(Ok(()))
    }

    fn start(&self, repo: &Repo, title: &str, message: &str) -> Result<ThreadInfo, PortError> {
        self.calls.lock().unwrap().push(Call::Start(
            repo.root.clone(),
            title.into(),
            message.into(),
        ));
        self.results.lock().unwrap().pop_front().unwrap_or(Ok(()))?;
        let mut started = thread("started");
        started.title = title.into();
        Ok(started)
    }
}

fn fixture_harness(
    candidates: Vec<ThreadInfo>,
    review: WorkspaceReview,
) -> (
    AppState,
    Ports,
    Arc<FeedbackPort>,
    Arc<super::FakeReviewStore>,
) {
    let harness = new_harness();
    let reviews = harness.reviews.clone();
    let mut ports = harness.ports();
    let threads = Arc::new(FeedbackPort {
        candidates: Mutex::new(Ok(candidates)),
        results: Mutex::default(),
        calls: Mutex::default(),
    });
    ports.threads = threads.clone();
    let mut state = AppState::new();
    update(
        &mut state,
        Msg::RepoLoaded(Ok((
            repo(),
            vec![entry("a", review), entry("b", WorkspaceReview::default())],
        ))),
    );
    for effect in update(&mut state, Msg::OpenWorkspace("a".into())) {
        update(&mut state, run_effect(&ports, effect));
    }
    (state, ports, threads, reviews)
}

fn fixture(
    candidates: Vec<ThreadInfo>,
    review: WorkspaceReview,
) -> (AppState, Ports, Arc<FeedbackPort>) {
    let (state, ports, threads, _) = fixture_harness(candidates, review);
    (state, ports, threads)
}

fn with_handoff(ports: &mut Ports, path: &str, id: &str) {
    let mut harness = new_harness();
    Arc::get_mut(&mut harness.reviews)
        .unwrap()
        .handoffs
        .insert(path.into(), id.into());
    ports.reviews = harness.reviews;
}

fn entry(name: &str, review: WorkspaceReview) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: workspace(name),
        review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }
}

fn here(id: &str) -> ThreadInfo {
    ThreadInfo {
        here: true,
        ..thread(id)
    }
}

fn only(mut effects: Vec<Effect>) -> Effect {
    assert_eq!(effects.len(), 1, "{effects:?}");
    effects.remove(0)
}

fn send(state: &mut AppState) -> Vec<Effect> {
    let ticket = panel(state).unwrap().ticket;
    update(state, Msg::Feedback(FeedbackMsg::Send(ticket)))
}

fn sent_message(state: &AppState) -> String {
    let head = state
        .open
        .as_ref()
        .and_then(|open| open.diff.ready())
        .map(|diff| diff.range.head.clone())
        .unwrap_or_else(|| CommitId::new("head"));
    thread_message(state, &head)
}

fn open(state: &mut AppState, ports: &Ports) -> FeedbackPanel {
    let load = only(update(state, Msg::Feedback(FeedbackMsg::Open)));
    update(state, run_effect(ports, load));
    panel(state).unwrap()
}

fn choose(state: &mut AppState, choice: Choice) {
    let ticket = panel(state).unwrap().ticket;
    update(state, Msg::Feedback(FeedbackMsg::Choose { ticket, choice }));
}

fn draft(id: &str, body: &str) -> Comment {
    Comment {
        id: id.into(),
        target: Target::File(RepoPath::new("a.rs")),
        body: body.into(),
        reply_to: None,
        made_at: CommitId::new("head"),
    }
}

fn receipt(id: &str, path: &str) -> FeedbackThread {
    let info = thread(id);
    FeedbackThread {
        id: info.id,
        title: info.title,
        url: info.url,
        workspace_path: path.into(),
    }
}

#[test]
fn bookmark_feedback_does_not_inherit_the_checkout_handoff_or_block_behind_its_send() {
    let (mut state, mut ports, _) = fixture(
        vec![here("handoff")],
        WorkspaceReview {
            note: "Checkout feedback".into(),
            ..WorkspaceReview::default()
        },
    );
    let mut bookmark = entry(
        "branch",
        WorkspaceReview {
            note: "Bookmark feedback".into(),
            ..WorkspaceReview::default()
        },
    );
    bookmark.workspace.kind = WorkspaceKind::Bookmark;
    bookmark.workspace.path = "/repo".into();
    state.workspaces[0].workspace.path = "/repo".into();
    state.workspaces.push(bookmark);
    with_handoff(&mut ports, "/repo", "handoff");
    assert_eq!(
        open(&mut state, &ports).target.id.as_deref(),
        Some("handoff")
    );
    let _pending_checkout_send = only(send(&mut state));

    let effects = update(&mut state, Msg::OpenWorkspace("branch".into()));
    for effect in effects {
        if matches!(
            effect,
            Effect::LoadDiff { .. } | Effect::Feedback(FeedbackEffect::Candidates { .. })
        ) {
            update(&mut state, run_effect(&ports, effect));
        }
    }
    let bookmark_panel = panel(&state).unwrap();
    assert!(bookmark_panel.target.id.is_none());
    assert!(
        bookmark_panel
            .choices
            .iter()
            .any(|choice| choice.id.as_deref() == Some("handoff"))
    );
    choose(&mut state, Choice::New);
    let effect = only(send(&mut state));
    assert!(
        matches!(effect, Effect::Feedback(FeedbackEffect::Send { message, .. })
        if message.contains("\nBookmark: branch (sin workspace propio; repo: /repo)\n\n")
        && !message.contains("Ruta del workspace:"))
    );
}

#[test]
fn defaults_only_to_the_checkouts_last_candidate_or_its_unique_here_thread() {
    for (saved, candidates, expected) in [
        (None, vec![], None),
        (None, vec![thread("recent")], None),
        (None, vec![thread("recent"), here("own")], Some("own")),
        (None, vec![here("own"), here("also-own")], None),
        (
            Some(receipt("saved", "/repo/a")),
            vec![here("own"), thread("saved")],
            Some("saved"),
        ),
        (
            Some(receipt("missing", "/repo/a")),
            vec![here("own")],
            Some("own"),
        ),
        (
            Some(receipt("old", "/repo/old-a")),
            vec![thread("old")],
            None,
        ),
        (
            Some(receipt("old", "/repo/old-a")),
            vec![thread("old"), here("own")],
            Some("own"),
        ),
    ] {
        let (mut state, ports, _) = fixture(
            candidates,
            WorkspaceReview {
                feedback_thread: saved,
                ..WorkspaceReview::default()
            },
        );
        let panel = open(&mut state, &ports);
        assert_eq!(panel.target.id.as_deref(), expected);
        assert_eq!(panel.choices.last().unwrap().label, "Nuevo hilo");
        assert!(!panel.can_send, "the review is empty");
    }
}

#[test]
fn the_send_button_explains_a_missing_thread_or_empty_review() {
    let (mut state, ports, _) = fixture(
        vec![],
        WorkspaceReview {
            note: "Revisa este cambio.".into(),
            ..WorkspaceReview::default()
        },
    );
    let unlisted = open(&mut state, &ports);
    assert_eq!(unlisted.target.label, "Elige un hilo");
    assert!(!unlisted.target.selected);
    assert_eq!(unlisted.send_label, "Enviar");
    assert_eq!(unlisted.send_description, "Elige un hilo");
    assert!(!unlisted.can_send);

    let (mut state, ports, _) = fixture(vec![here("own")], WorkspaceReview::default());
    choose(&mut state, Choice::New);
    let empty = open(&mut state, &ports);
    assert_eq!(empty.send_label, "Enviar");
    assert_eq!(empty.send_description, "Escribe un comentario o una nota");
    assert!(!empty.can_send);
}

#[test]
fn the_handoff_wins_only_while_listed_for_this_checkout() {
    for (path, candidates, expected) in [
        (
            "/repo/a",
            vec![thread("agent"), thread("saved"), here("own")],
            Some("agent"),
        ),
        ("/repo/a", vec![thread("saved"), here("own")], Some("saved")),
        ("/repo/a", vec![thread("recent"), here("own")], Some("own")),
        ("/repo/a", vec![thread("recent")], None),
        (
            "/repo/replaced-a",
            vec![thread("agent"), thread("saved")],
            Some("saved"),
        ),
    ] {
        let (mut state, mut ports, _) = fixture(
            candidates,
            WorkspaceReview {
                feedback_thread: Some(receipt("saved", "/repo/a")),
                ..WorkspaceReview::default()
            },
        );
        with_handoff(&mut ports, path, "agent");
        assert_eq!(open(&mut state, &ports).target.id.as_deref(), expected);
    }
}

#[test]
fn a_handoff_follows_the_path_when_the_workspace_name_is_reused() {
    let (mut state, mut ports, _) = fixture(vec![thread("agent")], WorkspaceReview::default());
    with_handoff(&mut ports, "/repo/a", "agent");
    assert_eq!(open(&mut state, &ports).target.id.as_deref(), Some("agent"));

    let mut renamed = entry("renamed", WorkspaceReview::default());
    renamed.workspace.path = "/repo/a".into();
    let mut replacement = entry("a", WorkspaceReview::default());
    replacement.workspace.path = "/repo/new-a".into();
    update(&mut state, Msg::Feedback(FeedbackMsg::Close));
    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![renamed, replacement]))),
    );
    for effect in update(&mut state, Msg::OpenWorkspace("a".into())) {
        update(&mut state, run_effect(&ports, effect));
    }
    assert_eq!(open(&mut state, &ports).target.id, None);
    for effect in update(&mut state, Msg::OpenWorkspace("renamed".into())) {
        update(&mut state, run_effect(&ports, effect));
    }
    assert_eq!(panel(&state).unwrap().target.id.as_deref(), Some("agent"));
}

#[test]
fn a_manual_choice_overrides_the_handoff_on_reopen_and_send() {
    let (mut state, mut ports, threads) = fixture(
        vec![thread("agent"), thread("manual")],
        WorkspaceReview {
            note: "Review note".into(),
            ..WorkspaceReview::default()
        },
    );
    with_handoff(&mut ports, "/repo/a", "agent");
    assert_eq!(open(&mut state, &ports).target.id.as_deref(), Some("agent"));
    choose(&mut state, Choice::Existing("manual".into()));
    assert_eq!(
        open(&mut state, &ports).target.id.as_deref(),
        Some("manual")
    );
    let message = sent_message(&state);
    run_effect(&ports, only(send(&mut state)));
    assert_eq!(
        threads.calls.lock().unwrap().last(),
        Some(&Call::Send("manual".into(), message))
    );
}

#[test]
fn listing_is_scoped_to_the_current_opening_and_manual_choices_survive_only_while_listed() {
    let (mut state, ports, threads) = fixture(
        vec![here("own"), thread("manual")],
        WorkspaceReview::default(),
    );
    open(&mut state, &ports);
    choose(&mut state, Choice::Existing("manual".into()));
    let snapshot = only(update(&mut state, Msg::Feedback(FeedbackMsg::Open)));
    let old = run_effect(&ports, snapshot);
    assert_eq!(
        open(&mut state, &ports).target.id.as_deref(),
        Some("manual")
    );
    *threads.candidates.lock().unwrap() = Ok(vec![here("other")]);
    update(&mut state, Msg::Feedback(FeedbackMsg::Close));
    assert_eq!(open(&mut state, &ports).target.id.as_deref(), Some("other"));
    update(&mut state, old);
    assert_eq!(panel(&state).unwrap().target.id.as_deref(), Some("other"));
    let late = run_effect(
        &ports,
        only(update(&mut state, Msg::Feedback(FeedbackMsg::Open))),
    );
    let effects = update(&mut state, Msg::OpenWorkspace("b".into()));
    let (listing, _) = effects.into_iter().partition::<Vec<_>, _>(|effect| {
        matches!(effect, Effect::Feedback(FeedbackEffect::Candidates { .. }))
    });
    assert_eq!(listing.len(), 1);
    update(&mut state, late);
    assert_eq!(panel(&state).unwrap().target.label, "Buscando hilos…");
    update(&mut state, run_effect(&ports, only(listing)));
    assert_eq!(
        threads.calls.lock().unwrap().last(),
        Some(&Call::Candidates("/repo".into(), "/repo/b".into()))
    );
}

#[test]
fn existing_send_matches_the_preview_and_clears_only_the_snapshot_across_a_reload() {
    let initial = WorkspaceReview {
        drafts: vec![
            draft("unchanged", "Keep this"),
            draft("changed", "Old text"),
        ],
        note: "Original note".into(),
        ..WorkspaceReview::default()
    };
    let (mut state, ports, threads) = fixture(vec![here("own")], initial.clone());
    open(&mut state, &ports);
    let preview = review_preview(&state).message;
    let message = sent_message(&state);
    assert_ne!(
        preview, message,
        "only the thread message carries the reply format"
    );
    let remote = only(send(&mut state));
    assert!(send(&mut state).is_empty());
    let sending = panel(&state).unwrap();
    assert!(sending.sending && sending.can_copy && !sending.can_send);
    assert!(!sending.show_empty);
    let result = run_effect(&ports, remote);
    assert_eq!(
        threads.calls.lock().unwrap().last(),
        Some(&Call::Send("own".into(), message))
    );

    let pending_request = state.open.as_ref().unwrap().request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request: pending_request,
            result: Ok(diff_of(&["a.rs"], "new-head")),
        },
    );
    update(&mut state, Msg::GoHome);
    let listing = only(update(&mut state, Msg::Reload));
    assert!(matches!(listing, Effect::LoadRepo { .. }));
    update(
        &mut state,
        Msg::EditDraft {
            workspace: "a".into(),
            id: "changed".into(),
            body: "New text".into(),
        },
    );
    update(
        &mut state,
        Msg::SetReviewNote {
            workspace: "a".into(),
            note: "New note".into(),
        },
    );
    state.workspaces[0]
        .review
        .drafts
        .push(draft("new", "Added during the send"));
    let mut stale = initial;
    // The store was read after this new draft was saved, but before send completion.
    stale.drafts.push(draft("new", "Added during the send"));
    let sent = only(update(&mut state, result));
    let Effect::SaveReview {
        repo: destination,
        workspace,
        review,
    } = sent
    else {
        panic!("expected a review save")
    };
    assert_eq!(destination, repo());
    assert_eq!(workspace, "a");
    assert_eq!(review.feedback_sent_at, Some(CommitId::new("head")));
    assert_eq!(review.feedback_thread, Some(receipt("own", "/repo/a")));
    assert_eq!(
        review.drafts,
        [
            draft("changed", "New text"),
            draft("new", "Added during the send")
        ]
    );
    assert_eq!(review.note, "New note");

    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a", stale)]))),
    );
    assert_eq!(
        state.workspaces[0].review, review,
        "the old listing must not resurrect sent items"
    );
}

#[test]
fn undo_only_restores_a_draft_still_eligible_in_its_original_checkout() {
    use reviu_core::app::state::refresh_workspaces;
    use reviu_core::app::view::notice_text;

    let mut failures = Vec::new();
    for (event, undo, expected) in [
        ("none", true, &["one", "two"][..]),
        ("checkout replaced", false, &[][..]),
        ("checkout replaced during reload", false, &[][..]),
        ("replacement after undo before replay", true, &[][..]),
        ("delivered", false, &[][..]),
        ("edited then delivered", true, &["one"][..]),
        ("failed", true, &["one", "two"][..]),
        ("unknown", true, &["one", "two"][..]),
        ("notice", true, &["one", "two"][..]),
        ("dismiss ordinary notice", true, &["one", "two"][..]),
        ("another delete", true, &["two"][..]),
        ("switch project", false, &[][..]),
        ("expiry", false, &["two"][..]),
    ] {
        let initial = WorkspaceReview {
            drafts: vec![draft("one", "First"), draft("two", "Second")],
            ..Default::default()
        };
        let (mut state, ports, threads) = fixture(vec![here("own")], initial);
        let delivery = if matches!(
            event,
            "delivered" | "edited then delivered" | "failed" | "unknown"
        ) {
            open(&mut state, &ports);
            let effect = only(send(&mut state));
            match event {
                "failed" => threads
                    .results
                    .lock()
                    .unwrap()
                    .push_back(Err(port_err("offline".into()))),
                "unknown" => threads
                    .results
                    .lock()
                    .unwrap()
                    .push_back(Err(PortError::ThreadDeliveryUnknown)),
                _ => {}
            }
            Some(run_effect(&ports, effect))
        } else {
            None
        };
        if matches!(
            event,
            "checkout replaced during reload" | "replacement after undo before replay"
        ) {
            update(&mut state, Msg::GoHome);
            assert!(matches!(
                update(&mut state, Msg::Reload).as_slice(),
                [Effect::LoadRepo { .. }]
            ));
        }
        let delete = |state: &mut AppState, id: &str| {
            update(
                state,
                Msg::DeleteDraft {
                    workspace: "a".into(),
                    id: id.into(),
                },
            );
            state.draft_undo_token().unwrap()
        };
        if event == "edited then delivered" {
            update(
                &mut state,
                Msg::EditDraft {
                    workspace: "a".into(),
                    id: "one".into(),
                    body: "Edited during delivery".into(),
                },
            );
        }
        let token = delete(&mut state, "one");
        let mut current = token;
        let mut replacement = entry("a", WorkspaceReview::default());
        replacement.workspace.path = "/somewhere/else".into();
        match event {
            "checkout replaced" => {
                refresh_workspaces(&mut state, &repo(), vec![replacement.clone()]).unwrap();
            }
            "checkout replaced during reload" => {
                update(
                    &mut state,
                    Msg::RepoLoaded(Ok((repo(), vec![replacement.clone()]))),
                );
            }
            "delivered" | "edited then delivered" | "failed" | "unknown" => {
                update(&mut state, delivery.unwrap());
            }
            "notice" | "dismiss ordinary notice" => {
                update(&mut state, Msg::Saved(Err("write failed".into())));
                if event == "dismiss ordinary notice" {
                    update(&mut state, Msg::DismissNotice);
                }
            }
            "another delete" => {
                current = delete(&mut state, "two");
                update(&mut state, Msg::DraftUndoExpired(token));
                assert!(update(&mut state, Msg::UndoDraftDelete(token)).is_empty());
            }
            "switch project" => {
                let other = Repo {
                    root: "/other".into(),
                    ..repo()
                };
                update(
                    &mut state,
                    Msg::RepoLoaded(Ok((other, vec![entry("a", WorkspaceReview::default())]))),
                );
            }
            "expiry" => {
                update(&mut state, Msg::DraftUndoExpired(token));
            }
            _ => {}
        }
        if state.draft_undo_token() != undo.then_some(current) {
            failures.push(format!("{event}: unexpected undo availability"));
        }
        if undo && notice_text(&state) != Some("Comentario eliminado") {
            failures.push(format!("{event}: wrong notice while undo was available"));
        }
        update(&mut state, Msg::UndoDraftDelete(current));
        if event == "replacement after undo before replay" {
            update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![replacement]))));
        }
        let ids: Vec<_> = state.workspaces[0]
            .review
            .drafts
            .iter()
            .map(|d| d.id.as_str())
            .collect();
        if ids != expected {
            failures.push(format!("{event}: restored {ids:?}, expected {expected:?}"));
        }
        if event == "edited then delivered"
            && state.workspaces[0]
                .review
                .drafts
                .first()
                .map(|d| d.body.as_str())
                != Some("Edited during delivery")
        {
            failures.push(format!("{event}: undo did not restore the edited text"));
        }
        if event == "notice" && notice_text(&state) != Some("No se pudo guardar") {
            failures.push(format!(
                "{event}: the ordinary notice did not return after undo"
            ));
        }
        if event == "dismiss ordinary notice" && notice_text(&state).is_some() {
            failures.push(format!("{event}: the dismissed notice returned after undo"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_stale_edit_cannot_recreate_sent_text_without_an_open_editor_or_a_change() {
    let (mut state, ports, _) = fixture(
        vec![here("own")],
        WorkspaceReview {
            drafts: vec![draft("sent", "Original")],
            ..WorkspaceReview::default()
        },
    );
    open(&mut state, &ports);
    let effect = only(send(&mut state));
    update(&mut state, run_effect(&ports, effect));
    let edit = |body: &str| Msg::EditDraft {
        workspace: "a".into(),
        id: "sent".into(),
        body: body.into(),
    };
    assert!(update(&mut state, edit("Changed but no editor")).is_empty());
    update(&mut state, Msg::SetComposerSession { session: Some(1) });
    assert!(update(&mut state, edit("Original")).is_empty());
    assert!(state.workspaces[0].review.drafts.is_empty());
}

#[test]
fn a_new_thread_uses_the_same_preview_with_the_checkout_path_and_receives_a_receipt() {
    let (mut state, ports, threads) = fixture(
        vec![],
        WorkspaceReview {
            note: "  \n ".into(),
            ..WorkspaceReview::default()
        },
    );
    let empty = open(&mut state, &ports);
    assert!(empty.show_empty && !empty.can_copy && empty.sent.is_none());
    update(
        &mut state,
        Msg::SetReviewNote {
            workspace: "a".into(),
            note: "  Look at this  ".into(),
        },
    );
    let note_only = panel(&state).unwrap();
    assert!(note_only.show_empty && note_only.can_copy && !note_only.can_send);
    choose(&mut state, Choice::New);
    let message = sent_message(&state);
    assert!(message.contains("\nRuta del workspace: /repo/a\n\n"));
    let effect = only(send(&mut state));
    update(&mut state, run_effect(&ports, effect));
    assert_eq!(
        threads.calls.lock().unwrap().last(),
        Some(&Call::Start(
            "/repo".into(),
            "Feedback de a".into(),
            message
        ))
    );
    let delivered = panel(&state).unwrap();
    assert!(!delivered.show_empty && !delivered.can_copy);
    let sent = delivered.sent.unwrap();
    assert_eq!(sent.text, "Enviado a «Feedback de a»");
    assert_eq!(sent.url.as_deref(), Some("https://t3.example/started"));
    assert!(state.workspaces[0].review.note.is_empty());
    assert!(send(&mut state).is_empty());
    update(
        &mut state,
        Msg::SetReviewNote {
            workspace: "a".into(),
            note: "One more thing".into(),
        },
    );
    let new_feedback = panel(&state).unwrap();
    assert!(new_feedback.sent.is_none() && new_feedback.show_empty && new_feedback.can_copy);
    assert_eq!(new_feedback.target.id.as_deref(), Some("started"));
}

#[test]
fn a_candidates_list_started_before_delivery_cannot_redirect_the_next_send() {
    let candidates = vec![here("own"), thread("handoff")];
    let (mut state, mut ports, threads) = fixture(
        candidates,
        WorkspaceReview {
            note: "First message".into(),
            ..WorkspaceReview::default()
        },
    );
    with_handoff(&mut ports, "/repo/a", "handoff");
    assert_eq!(
        open(&mut state, &ports).target.id.as_deref(),
        Some("handoff")
    );
    choose(&mut state, Choice::New);
    let delivery = only(send(&mut state));
    let pending_lookup = only(update(&mut state, Msg::Feedback(FeedbackMsg::Open)));
    let stale = run_effect(&ports, pending_lookup);

    let effects = update(&mut state, run_effect(&ports, delivery));
    update(&mut state, stale);
    update(
        &mut state,
        Msg::SetReviewNote {
            workspace: "a".into(),
            note: "Second message".into(),
        },
    );
    assert!(send(&mut state).is_empty());

    let mut effects = effects.into_iter();
    assert!(matches!(effects.next(), Some(Effect::SaveReview { .. })));
    let lookup = effects.next().expect("fresh lookup after start");
    assert!(matches!(
        lookup,
        Effect::Feedback(FeedbackEffect::Candidates { .. })
    ));
    update(&mut state, run_effect(&ports, lookup));
    assert_eq!(panel(&state).unwrap().target.id.as_deref(), Some("started"));
    let message = sent_message(&state);
    let next = only(send(&mut state));
    run_effect(&ports, next);
    assert_eq!(
        threads.calls.lock().unwrap().last(),
        Some(&Call::Send("started".into(), message))
    );
}

#[test]
fn a_newer_list_with_an_explicit_settlement_releases_the_created_target() {
    let (mut state, ports, _) = fixture(
        vec![here("own")],
        WorkspaceReview {
            note: "First message".into(),
            ..Default::default()
        },
    );
    open(&mut state, &ports);
    choose(&mut state, Choice::New);
    let delivery = only(send(&mut state));
    let finished = run_effect(&ports, delivery);
    update(&mut state, finished);
    assert_eq!(panel(&state).unwrap().target.id.as_deref(), Some("started"));

    let Effect::Feedback(FeedbackEffect::Candidates { request, .. }) =
        only(update(&mut state, Msg::Feedback(FeedbackMsg::Open)))
    else {
        panic!("expected a candidates lookup");
    };
    update(
        &mut state,
        Msg::Feedback(FeedbackMsg::CandidatesLoaded {
            request,
            handoff: None,
            result: Ok(ThreadCandidates {
                available: vec![here("own")],
                settled: vec!["started".into()],
            }),
        }),
    );
    assert_eq!(panel(&state).unwrap().target.id.as_deref(), Some("own"));
}

#[test]
fn recording_a_handoff_updates_an_open_panel_without_accepting_its_older_lookup() {
    let (mut state, mut ports, _) = fixture(
        vec![thread("first"), thread("newer")],
        WorkspaceReview::default(),
    );
    with_handoff(&mut ports, "/repo/a", "first");
    let older = run_effect(
        &ports,
        only(update(&mut state, Msg::Feedback(FeedbackMsg::Open))),
    );
    with_handoff(&mut ports, "/repo/a", "newer");
    let lookup = only(update(
        &mut state,
        Msg::Feedback(FeedbackMsg::HandoffRecorded(repo().root)),
    ));
    update(&mut state, run_effect(&ports, lookup));
    update(&mut state, older);
    assert_eq!(panel(&state).unwrap().target.id.as_deref(), Some("newer"));
}

#[test]
fn starting_a_thread_in_one_workspace_leaves_the_list_of_another_alone() {
    let (mut state, ports, _) = fixture(
        vec![here("own")],
        WorkspaceReview {
            note: "For a".into(),
            ..WorkspaceReview::default()
        },
    );
    open(&mut state, &ports);
    choose(&mut state, Choice::New);
    let delivery = only(send(&mut state));
    update(&mut state, Msg::OpenWorkspace("b".into()));
    let ticket = panel(&state).unwrap().ticket;

    let saved = only(update(&mut state, run_effect(&ports, delivery)));
    assert!(matches!(saved, Effect::SaveReview { workspace, .. } if workspace == "a"));
    assert_eq!(panel(&state).unwrap().ticket, ticket);
}

#[test]
fn list_failure_can_be_retried_without_touching_or_blocking_new_thread_feedback() {
    let review = WorkspaceReview {
        note: "Local note".into(),
        ..WorkspaceReview::default()
    };
    let (mut state, ports, threads) = fixture(vec![], review.clone());
    *threads.candidates.lock().unwrap() = Err("No se pudo leer".into());
    let failed = open(&mut state, &ports);
    assert_eq!(failed.load_error.as_deref(), Some("No se pudo leer"));
    choose(&mut state, Choice::New);
    assert!(panel(&state).unwrap().can_send);
    *threads.candidates.lock().unwrap() = Ok(vec![here("ready")]);
    let retry = only(update(
        &mut state,
        Msg::Feedback(FeedbackMsg::RetryCandidates(failed.ticket)),
    ));
    update(&mut state, run_effect(&ports, retry));
    let reloaded = panel(&state).unwrap();
    assert_eq!(reloaded.choices.len(), 2);
    assert_eq!(reloaded.target.label, "Nuevo hilo");
    assert_eq!(state.workspaces[0].review, review);
}

#[test]
fn delivery_failures_preserve_the_snapshot_and_explain_the_next_action() {
    let initial = WorkspaceReview {
        drafts: vec![draft("keep", "local")],
        note: "Local note".into(),
        ..WorkspaceReview::default()
    };
    for (error, warning, link, label) in [
        (
            PortError::ThreadAwaitingUser,
            "El hilo espera",
            true,
            "Enviar",
        ),
        (
            PortError::ThreadAnswered,
            "Tu mensaje ha llegado como respuesta a una pregunta del hilo. Míralo antes de volver a enviarlo.",
            true,
            "Enviar",
        ),
        (
            PortError::ThreadDeliveryUnknown,
            "No sabemos",
            true,
            "Enviar",
        ),
        (port_err("offline".into()), "offline", false, "Reintentar"),
    ] {
        let (mut state, ports, threads) = fixture(vec![here("own")], initial.clone());
        open(&mut state, &ports);
        threads.results.lock().unwrap().push_back(Err(error));
        let effect = only(send(&mut state));
        assert!(update(&mut state, run_effect(&ports, effect)).is_empty());
        assert_eq!(state.workspaces[0].review, initial);
        let failed = panel(&state).unwrap();
        let notice = failed.notice.unwrap();
        assert!(notice.text.starts_with(warning));
        assert_eq!(notice.url.is_some(), link);
        assert_eq!(failed.send_label, label);
        assert_eq!(failed.can_send, warning != "No sabemos");
        if warning == "No sabemos" {
            assert_eq!(failed.send_description, notice.text);
            assert!(send(&mut state).is_empty());
            let url = notice.url.unwrap();
            let reopened = open(&mut state, &ports);
            for (ticket, url) in [
                (failed.ticket, url.clone()),
                (reopened.ticket, "https://example.test/other".into()),
            ] {
                assert!(
                    update(
                        &mut state,
                        Msg::Feedback(FeedbackMsg::ThreadOpened { ticket, url })
                    )
                    .is_empty()
                );
                assert!(send(&mut state).is_empty());
            }
            assert!(
                update(
                    &mut state,
                    Msg::Feedback(FeedbackMsg::ThreadOpened {
                        ticket: reopened.ticket,
                        url
                    })
                )
                .is_empty()
            );
            assert!(panel(&state).unwrap().can_send);
            assert_eq!(panel(&state).unwrap().send_label, "Reenviar");
            assert_eq!(
                threads
                    .calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|call| matches!(call, Call::Send(..)))
                    .count(),
                1
            );
        }
        if warning == "El hilo espera" {
            assert!(failed.target.waiting);
        }
        let retry = only(send(&mut state));
        assert!(matches!(
            only(update(&mut state, run_effect(&ports, retry))),
            Effect::SaveReview { .. }
        ));
    }
}

#[test]
fn uncertain_delivery_without_a_usable_link_allows_explicit_resend_immediately() {
    let candidate = ThreadInfo {
        url: "file:///private/thread".into(),
        ..here("own")
    };
    for (candidates, choice) in [
        (vec![candidate], Choice::Existing("own".into())),
        (vec![], Choice::New),
    ] {
        let initial = WorkspaceReview {
            drafts: vec![draft("keep", "local")],
            ..WorkspaceReview::default()
        };
        let (mut state, ports, threads) = fixture(candidates, initial.clone());
        open(&mut state, &ports);
        choose(&mut state, choice);
        threads
            .results
            .lock()
            .unwrap()
            .push_back(Err(PortError::ThreadDeliveryUnknown));
        let first = only(send(&mut state));
        assert!(update(&mut state, run_effect(&ports, first)).is_empty());
        assert_eq!(state.workspaces[0].review, initial);

        let failed = panel(&state).unwrap();
        assert_eq!(failed.notice.unwrap().url, None);
        assert_eq!(failed.send_label, "Reenviar");
        assert!(failed.can_send);
        let retry = only(send(&mut state));
        assert!(matches!(
            only(update(&mut state, run_effect(&ports, retry))),
            Effect::SaveReview { .. }
        ));
    }
}

#[test]
fn listed_waiting_thread_warns_before_sending_and_non_web_links_are_not_exposed() {
    let candidate = ThreadInfo {
        awaiting_user: true,
        url: "file:///private/thread".into(),
        ..here("waiting")
    };
    let (mut state, ports, _) = fixture(
        vec![candidate],
        WorkspaceReview {
            note: "Local note".into(),
            ..WorkspaceReview::default()
        },
    );
    let before = open(&mut state, &ports);
    assert!(before.target.waiting);
    assert!(before.notice.unwrap().url.is_none());
    assert!(before.can_send);
}

#[test]
fn pending_send_holds_a_closed_and_hidden_checkout_until_the_original_can_be_saved() {
    let original = WorkspaceReview {
        note: "Only the original".into(),
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], original);
    open(&mut state, &ports);
    let effect = only(send(&mut state));
    update(&mut state, Msg::Feedback(FeedbackMsg::Close));
    update(
        &mut state,
        Msg::SetHidden {
            workspace: "a".into(),
            hidden: true,
        },
    );
    assert_eq!(state.route, Route::Home);
    let mut replacement = entry("a", WorkspaceReview::default());
    replacement.workspace.path = "/repo/replacement".into();
    let mut listed = vec![
        replacement.clone(),
        entry("renamed", WorkspaceReview::default()),
    ];
    listed[1].workspace.path = "/repo/a".into();
    state.retain_compositions(&mut listed, |_| false);
    state.accept_background(Msg::RepoLoaded(Ok((repo(), listed))));
    assert_eq!(state.workspaces[0].workspace.path, PathBuf::from("/repo/a"));
    let Effect::SaveReview { review, .. } = only(update(&mut state, run_effect(&ports, effect)))
    else {
        panic!("expected a review save")
    };
    assert!(review.hidden);
    assert_eq!(review.feedback_thread, Some(receipt("own", "/repo/a")));
    assert!(review.note.is_empty());

    let mut listed = vec![replacement];
    state.retain_compositions(&mut listed, |_| false);
    state.accept_background(Msg::RepoLoaded(Ok((repo(), listed))));
    let effects = update(&mut state, Msg::OpenWorkspace("a".into()));
    assert!(update(&mut state, Msg::Feedback(FeedbackMsg::Open)).is_empty());
    // The old candidate is still in the project, but no longer belongs to this checkout.
    let [
        Effect::LoadDiff { .. },
        Effect::Feedback(FeedbackEffect::Candidates { request, .. }),
    ] = effects.as_slice()
    else {
        panic!("expected candidates load")
    };
    update(
        &mut state,
        Msg::Feedback(FeedbackMsg::CandidatesLoaded {
            request: *request,
            handoff: None,
            result: Ok(ThreadCandidates {
                available: vec![thread("own")],
                settled: Vec::new(),
            }),
        }),
    );
    assert!(panel(&state).unwrap().sent.is_none());
    assert!(panel(&state).unwrap().target.id.is_none());
}

#[test]
fn a_renamed_workspace_cannot_send_again_until_its_checkout_finishes_sending() {
    let (mut state, ports, _) = fixture(
        vec![here("own")],
        WorkspaceReview {
            note: "Original feedback".into(),
            ..WorkspaceReview::default()
        },
    );
    open(&mut state, &ports);
    let delivery = only(send(&mut state));
    update(&mut state, Msg::Feedback(FeedbackMsg::Close));
    let mut renamed = entry(
        "renamed",
        WorkspaceReview {
            note: "More feedback".into(),
            ..WorkspaceReview::default()
        },
    );
    renamed.workspace.path = "/repo/a".into();
    let mut listed = vec![renamed];
    state.retain_compositions(&mut listed, |_| false);
    state.accept_background(Msg::RepoLoaded(Ok((repo(), listed))));
    for effect in update(&mut state, Msg::OpenWorkspace("renamed".into())) {
        update(&mut state, run_effect(&ports, effect));
    }

    let pending = open(&mut state, &ports);
    assert_eq!(pending.send_label, "Enviando…");
    assert!(pending.sending);
    assert!(!pending.can_send);
    choose(&mut state, Choice::New);
    assert_eq!(panel(&state).unwrap().target.id.as_deref(), Some("own"));
    assert!(send(&mut state).is_empty());

    let saved = only(update(&mut state, run_effect(&ports, delivery)));
    assert!(matches!(saved, Effect::SaveReview { workspace, .. } if workspace == "a"));
    assert!(panel(&state).unwrap().can_send);
}

#[test]
fn mismatched_repository_or_checkout_cannot_receive_an_old_send_result() {
    for change_root in [true, false] {
        let (mut state, ports, _) = fixture(
            vec![here("dest")],
            WorkspaceReview {
                note: "Original".into(),
                ..WorkspaceReview::default()
            },
        );
        open(&mut state, &ports);
        let effect = only(send(&mut state));
        let mut different_repo = repo();
        let next_review = WorkspaceReview {
            note: "Other".into(),
            ..WorkspaceReview::default()
        };
        let mut replacement = entry("a", next_review.clone());
        if change_root {
            different_repo.root = "/other".into()
        } else {
            replacement.workspace.path = "/repo/other".into()
        }
        update(
            &mut state,
            Msg::RepoLoaded(Ok((different_repo, vec![replacement]))),
        );
        assert!(update(&mut state, run_effect(&ports, effect)).is_empty());
        assert_eq!(state.workspaces[0].review, next_review);
    }
}

fn sent_comment(id: &str, body: &str, thread: &str) -> SentComment {
    SentComment {
        id: id.into(),
        comment: draft(id, body),
        head: CommitId::new("head"),
        thread: thread.into(),
    }
}

fn sent_target(id: &str, target: Target, body: &str) -> SentComment {
    SentComment {
        id: id.into(),
        comment: Comment {
            id: id.into(),
            target,
            body: body.into(),
            reply_to: None,
            made_at: CommitId::new("head"),
        },
        head: CommitId::new("head"),
        thread: "own".into(),
    }
}

#[test]
fn delivery_moves_the_sent_drafts_and_keeps_one_edited_while_sending() {
    let initial = WorkspaceReview {
        drafts: vec![
            draft("one", "First"),
            draft("two", "Second"),
            draft("edited", "Original"),
        ],
        note: "General note".into(),
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], initial);
    open(&mut state, &ports);
    let message = review_preview(&state).message;
    assert!(message.contains("First") && message.contains("Original"));
    let effect = only(send(&mut state));
    update(
        &mut state,
        Msg::EditDraft {
            workspace: "a".into(),
            id: "edited".into(),
            body: "Cambiado".into(),
        },
    );
    let saved = update(&mut state, run_effect(&ports, effect));
    let Effect::SaveReview { review, .. } = only(saved) else {
        panic!("expected a review save");
    };
    assert_eq!(review.drafts, [draft("edited", "Cambiado")]);
    assert_eq!(
        review
            .sent_comments
            .iter()
            .map(|sent| sent.comment.id.as_str())
            .collect::<Vec<_>>(),
        ["one", "two", "edited"]
    );
    let edited_sent = review
        .sent_comments
        .iter()
        .find(|sent| sent.comment.id == "edited")
        .unwrap();
    assert_eq!(edited_sent.comment.body, "Original");
    assert_eq!(edited_sent.head, CommitId::new("head"));
    assert_eq!(edited_sent.thread, "own");
    assert!(review.note.is_empty());
    assert_eq!(review.feedback_sent_at, Some(CommitId::new("head")));
    assert_eq!(review.last_mark, Some(ReviewMark::Feedback));

    let mut reloaded = AppState::new();
    update(
        &mut reloaded,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a", review.clone())]))),
    );
    assert_eq!(reloaded.workspaces[0].review, review);
    assert_eq!(reloaded.workspaces[0].review.sent_comments.len(), 3);
}

#[test]
fn deferred_delivery_moves_sent_drafts_once_and_repairing_does_not_repeat() {
    let initial = WorkspaceReview {
        drafts: vec![draft("one", "First")],
        note: "General note".into(),
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], initial.clone());
    open(&mut state, &ports);
    let effect = only(send(&mut state));
    let mut unreadable = entry("a", WorkspaceReview::default());
    unreadable.review_error = Some("unreadable".into());
    refresh_workspaces(&mut state, &repo(), vec![unreadable]).unwrap();
    assert!(state.workspaces[0].review_error.is_some());
    let delivered = run_effect(&ports, effect);
    assert!(update(&mut state, delivered).is_empty());
    assert!(state.has_deferred_deliveries());

    let effects =
        refresh_workspaces(&mut state, &repo(), vec![entry("a", initial.clone())]).unwrap();
    assert!(!state.has_deferred_deliveries());
    let review = &state.workspaces[0].review;
    assert!(review.drafts.is_empty());
    assert_eq!(
        review
            .sent_comments
            .iter()
            .map(|sent| sent.comment.id.as_str())
            .collect::<Vec<_>>(),
        ["one"]
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::SaveReview { review, .. } if review.sent_comments.len() == 1))
    );

    let _ = refresh_workspaces(&mut state, &repo(), vec![entry("a", initial)]);
    let review = &state.workspaces[0].review;
    assert!(review.drafts.is_empty());
    assert_eq!(review.sent_comments.len(), 1);
}

#[test]
fn a_deferred_delivery_is_saved_before_its_workspace_shows_at_a_new_path() {
    let initial = WorkspaceReview {
        drafts: vec![draft("one", "First")],
        note: "General note".into(),
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], initial.clone());
    open(&mut state, &ports);
    let effect = only(send(&mut state));
    let poll = |state: &mut AppState, path: &str, readable: bool| {
        let mut listed = entry("a", initial.clone());
        listed.workspace.path = path.into();
        if !readable {
            listed.review = WorkspaceReview::default();
            listed.review_error = Some("unreadable".into());
        }
        let mut listed = vec![listed];
        state.retain_compositions(&mut listed, |_| false);
        refresh_workspaces(state, &repo(), listed).unwrap_or_default()
    };
    poll(&mut state, "/repo/a", false);
    assert!(update(&mut state, run_effect(&ports, effect)).is_empty());
    assert!(state.has_deferred_deliveries());

    poll(&mut state, "/repo/moved", false);
    assert!(state.has_deferred_deliveries());
    assert!(state.review_is_locked(&repo().root, "a"));

    let effects = poll(&mut state, "/repo/moved", true);
    assert!(!state.has_deferred_deliveries());
    let saved = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::SaveReview { review, .. } => Some(review.clone()),
            _ => None,
        })
        .expect("the receipt is saved");
    assert!(saved.drafts.is_empty());
    assert!(saved.note.is_empty());
    assert_eq!(saved.sent_comments.len(), 1);

    poll(&mut state, "/repo/moved", true);
    let moved = &state.workspaces[0];
    assert_eq!(moved.workspace.path, PathBuf::from("/repo/moved"));
    assert_eq!(moved.review, saved);
}

#[test]
fn repairing_an_older_file_keeps_the_text_held_and_revives_nothing_sent_or_deleted() {
    let on_disk = WorkspaceReview {
        drafts: vec![
            draft("sent", "Older sent"),
            draft("edited", "Older"),
            draft("deleted", "Deleted"),
            draft("resolved", "Older resolved"),
            draft("only on disk", "Kept"),
        ],
        note: "Older note".into(),
        ..WorkspaceReview::default()
    };
    let mut resolved = sent_comment("receipt", "Resolved", "own");
    resolved.comment.id = "resolved".into();
    let mut sent = sent_comment("other receipt", "Newer sent", "own");
    sent.comment.id = "sent".into();
    let (mut state, _, _) = fixture(
        vec![here("own")],
        WorkspaceReview {
            drafts: vec![draft("edited", "Older"), draft("deleted", "Deleted")],
            sent_comments: vec![resolved, sent],
            ..WorkspaceReview::default()
        },
    );
    let workspace = || "a".to_owned();
    for edit in [
        Msg::EditDraft {
            workspace: workspace(),
            id: "edited".into(),
            body: "Newer".into(),
        },
        Msg::DeleteDraft {
            workspace: workspace(),
            id: "deleted".into(),
        },
        Msg::ResolveSentComment {
            workspace: workspace(),
            id: "receipt".into(),
        },
        Msg::SetReviewNote {
            workspace: workspace(),
            note: "Newer note".into(),
        },
    ] {
        update(&mut state, edit);
    }
    state.workspaces[0].review_error = Some("unreadable".into());

    let mut listed = vec![entry("a", on_disk)];
    state.merge_repaired_reviews(&repo(), &mut listed, |_| true);
    let review = &listed[0].review;
    assert_eq!(
        review.drafts,
        [draft("edited", "Newer"), draft("only on disk", "Kept")]
    );
    assert_eq!(review.note, "Newer note");
    assert_eq!(review.sent_comments.len(), 1);
}

#[test]
fn a_note_that_arrives_once_the_review_is_unreadable_is_saved_when_it_reads() {
    let initial = WorkspaceReview {
        note: "Older note".into(),
        ..WorkspaceReview::default()
    };
    let (mut state, _, _) = fixture(vec![here("own")], initial.clone());
    let mut unreadable = entry("a", WorkspaceReview::default());
    unreadable.review_error = Some("unreadable".into());
    refresh_workspaces(&mut state, &repo(), vec![unreadable]).unwrap();
    let note = Msg::SetReviewNote {
        workspace: "a".into(),
        note: "Newer note".into(),
    };
    assert!(update(&mut state, note).is_empty());
    assert_eq!(state.workspaces[0].review.note, "Newer note");
    assert!(state.ask_before_closing(false));
    assert!(!state.has_deferred_deliveries(), "nothing was sent");

    // Moved while another project was open: the review file is the same one.
    let mut other = repo();
    other.root = "/other".into();
    update(&mut state, Msg::RepoLoaded(Ok((other, Vec::new()))));
    assert!(state.ask_before_closing(false));
    let mut moved = entry("a", initial);
    moved.workspace.path = "/moved/a".into();
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![moved]))));
    assert!(!state.ask_before_closing(false));
    assert!(effects.iter().any(
        |effect| matches!(effect, Effect::SaveReview { review, .. } if review.note == "Newer note")
    ));
}

#[test]
fn resolving_sent_comments_removes_one_or_all_and_survives_a_stale_reload() {
    let mut second = sent_comment("two", "Second", "own");
    second.comment.id = "one".into();
    let initial = WorkspaceReview {
        drafts: vec![draft("one", "Keep")],
        sent_comments: vec![sent_comment("one", "First", "own"), second],
        ..WorkspaceReview::default()
    };
    let (mut state, _ports, _) = fixture(vec![here("own")], initial.clone());
    let effects = update(
        &mut state,
        Msg::ResolveSentComment {
            workspace: "a".into(),
            id: "one".into(),
        },
    );
    let Effect::SaveReview { review, .. } = only(effects) else {
        panic!("expected a save");
    };
    assert_eq!(
        review
            .sent_comments
            .iter()
            .map(|sent| sent.id.as_str())
            .collect::<Vec<_>>(),
        ["two"]
    );
    assert_eq!(review.drafts, [draft("one", "Keep")]);
    let effects = update(
        &mut state,
        Msg::ResolveAllSent {
            workspace: "a".into(),
        },
    );
    let Effect::SaveReview { review, .. } = only(effects) else {
        panic!("expected a save");
    };
    assert!(review.sent_comments.is_empty());
    assert_eq!(review.drafts, [draft("one", "Keep")]);

    for (resolve_all, expected) in [(false, &["two"][..]), (true, &[][..])] {
        let (mut state, _ports, _) = fixture(vec![here("own")], initial.clone());
        update(&mut state, Msg::GoHome);
        assert!(matches!(
            update(&mut state, Msg::Reload).as_slice(),
            [Effect::LoadRepo { .. }]
        ));
        let effects = if resolve_all {
            update(
                &mut state,
                Msg::ResolveAllSent {
                    workspace: "a".into(),
                },
            )
        } else {
            update(
                &mut state,
                Msg::ResolveSentComment {
                    workspace: "a".into(),
                    id: "one".into(),
                },
            )
        };
        assert!(matches!(effects.as_slice(), [Effect::SaveReview { .. }]));
        update(&mut state, Msg::Saved(Err("disk full".into())));
        update(
            &mut state,
            Msg::RepoLoaded(Ok((repo(), vec![entry("a", initial.clone())]))),
        );
        let review = &state.workspaces[0].review;
        assert_eq!(
            review
                .sent_comments
                .iter()
                .map(|sent| sent.id.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(review.drafts, [draft("one", "Keep")]);
    }
}

#[test]
fn sent_comments_are_not_drafts_or_sent_again_and_state_their_code_change() {
    let mut review = WorkspaceReview {
        drafts: vec![draft("active", "Nuevo")],
        sent_comments: vec![
            sent_target(
                "same",
                Target::Lines(Anchor {
                    path: RepoPath::new("a.rs"),
                    side: Side::New,
                    start: 1,
                    end: 1,
                    excerpt: "x".into(),
                    following_lines: Vec::new(),
                    context_base: None,
                    old_path: None,
                }),
                "Sin cambios",
            ),
            sent_target(
                "changed",
                Target::Lines(Anchor {
                    path: RepoPath::new("a.rs"),
                    side: Side::New,
                    start: 1,
                    end: 1,
                    excerpt: "old".into(),
                    following_lines: Vec::new(),
                    context_base: None,
                    old_path: None,
                }),
                "Ha cambiado",
            ),
            sent_target(
                "unknown",
                Target::Lines(Anchor {
                    path: RepoPath::new("a.rs"),
                    side: Side::New,
                    start: 9,
                    end: 9,
                    excerpt: "gone".into(),
                    following_lines: Vec::new(),
                    context_base: None,
                    old_path: None,
                }),
                "No está en el diff",
            ),
            sent_target(
                "guide",
                Target::Guide {
                    point: "intro".into(),
                    title: "Introducción".into(),
                },
                "Sobre la guía",
            ),
        ],
        ..WorkspaceReview::default()
    };
    review
        .sent_comments
        .push(sent_comment("file", "Solo enviado", "own"));
    let (mut state, ports, _) = fixture(vec![here("own")], review);
    let panel = open(&mut state, &ports);
    assert_eq!(panel.count, 1);
    assert!(!panel.show_empty);

    let preview = review_preview(&state);
    assert!(preview.message.contains("Nuevo"));
    for sent in [
        "Sin cambios",
        "Ha cambiado",
        "No está en el diff",
        "Sobre la guía",
        "Solo enviado",
    ] {
        assert!(
            !preview.message.contains(sent),
            "{sent} leaked into the message"
        );
    }
    let items: Vec<_> = preview
        .sent
        .files
        .iter()
        .flat_map(|group| &group.items)
        .map(|item| (item.id.as_str(), item.code))
        .collect();
    assert!(items.contains(&("same", SentCodeState::Unchanged)));
    assert!(items.contains(&("changed", SentCodeState::Changed)));
    assert!(items.contains(&("unknown", SentCodeState::Unknown)));
    assert!(items.contains(&("file", SentCodeState::Unknown)));
    assert_eq!(preview.sent.guide.len(), 1);
    assert_eq!(preview.sent.guide[0].body, "Sobre la guía");

    state.open.as_mut().unwrap().diff = Load::Loading;
    let loading = review_preview(&state);
    assert!(
        loading
            .sent
            .files
            .iter()
            .flat_map(|group| &group.items)
            .all(|item| item.code == SentCodeState::Unknown)
    );
}

#[test]
fn sent_line_badges_need_checkout_evidence_and_reveals_follow_the_nearest_match() {
    use reviu_core::app::state::Comparison;
    use reviu_core::app::view::{ComposerAnchor, composer_row};

    let line = |side, start, end, excerpt: &str, following: &[&str]| {
        Target::Lines(Anchor {
            path: RepoPath::new("a.rs"),
            side,
            start,
            end,
            excerpt: excerpt.into(),
            following_lines: following.iter().map(|text| (*text).into()).collect(),
            context_base: (side == Side::Old).then(|| CommitId::new("base")),
            old_path: None,
        })
    };
    let mut moved = sent_target("moved", line(Side::New, 6, 7, "match", &["tail"]), "Moved");
    moved.comment.id = "draft".into();
    let initial = WorkspaceReview {
        drafts: vec![Comment {
            target: line(Side::New, 6, 6, "draft", &[]),
            ..draft("draft", "Draft")
        }],
        sent_comments: vec![
            moved,
            sent_target("changed", line(Side::New, 2, 3, "x", &["tail"]), "Changed"),
            sent_target(
                "gap",
                line(Side::New, 8, 9, "edge", &["tail"]),
                "Not contiguous",
            ),
            sent_target(
                "partial",
                line(Side::New, 9, 10, "gone", &["gone"]),
                "Only partly loaded",
            ),
            sent_target(
                "invalid",
                line(Side::New, 6, 7, "match", &[]),
                "Missing text",
            ),
            sent_target("old", line(Side::Old, 2, 2, "replaced", &[]), "Old side"),
            sent_target(
                "absent",
                Target::Lines(Anchor {
                    path: RepoPath::new("absent.rs"),
                    side: Side::New,
                    start: 1,
                    end: 1,
                    excerpt: "gone".into(),
                    following_lines: Vec::new(),
                    context_base: None,
                    old_path: None,
                }),
                "Absent file",
            ),
        ],
        ..WorkspaceReview::default()
    };
    let (mut state, _, _) = fixture(vec![], initial);
    let mut diff = Diff {
        range: DiffRange { base: CommitId::new("base"), head: CommitId::new("head") },
        files: parse_git_patch(concat!(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n",
            "@@ -1,2 +1,9 @@\n prior\n-replaced\n+x\n+other\n+match\n+tail\n+draft\n+match\n+tail\n+edge\n",
            "@@ -14,1 +15,2 @@\n-edge\n+tail\n+else\n",
        )).unwrap(),
    };
    let request = state.open.as_ref().unwrap().request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff.clone()),
        },
    );
    let cards = |state: &AppState| {
        review_preview(state)
            .sent
            .files
            .into_iter()
            .flat_map(|group| group.items)
    };
    let status = |state: &AppState, id: &str| cards(state).find(|card| card.id == id).unwrap().code;
    for (id, expected) in [
        ("moved", SentCodeState::Unchanged),
        ("changed", SentCodeState::Changed),
        ("gap", SentCodeState::Changed),
        ("partial", SentCodeState::Unknown),
        ("invalid", SentCodeState::Unknown),
        ("old", SentCodeState::Unchanged),
        ("absent", SentCodeState::Unknown),
    ] {
        assert_eq!(status(&state, id), expected, "{id}");
    }
    assert_eq!(
        cards(&state)
            .find(|card| card.id == "moved")
            .unwrap()
            .range
            .as_deref(),
        Some("L6–L7")
    );
    for (message, line) in [
        (
            Msg::RevealSent {
                workspace: "a".into(),
                id: "moved".into(),
            },
            7,
        ),
        (
            Msg::RevealDraft {
                workspace: "a".into(),
                id: "draft".into(),
            },
            6,
        ),
    ] {
        update(&mut state, message);
        let expected = composer_row(
            &state,
            ComposerAnchor {
                workspace: "a",
                base: None,
                head: None,
                path: "a.rs",
                side: Side::New,
                line,
                outdated: false,
                draft_id: None,
            },
        )
        .unwrap();
        assert_eq!(
            state.open.as_ref().unwrap().scroll_to.unwrap().row,
            expected
        );
    }

    diff.range.base = CommitId::new("other-base");
    state.open.as_mut().unwrap().diff = Load::Ready(Arc::new(diff.clone()));
    assert_eq!(status(&state, "old"), SentCodeState::Unknown);
    state.open.as_mut().unwrap().comparison = Comparison::Range {
        base: diff.range.base.clone(),
        head: None,
    };
    diff.range.base = CommitId::new("base");
    state.open.as_mut().unwrap().diff = Load::Ready(Arc::new(diff.clone()));
    assert_eq!(status(&state, "old"), SentCodeState::Unknown);
    assert_eq!(status(&state, "moved"), SentCodeState::Unchanged);
    diff.range.head = CommitId::new("historical");
    state.open.as_mut().unwrap().diff = Load::Ready(Arc::new(diff));
    assert!(cards(&state).all(|card| card.code == SentCodeState::Unknown));
}

#[test]
fn a_replayed_sent_edit_does_not_duplicate_the_sent_comment() {
    let initial = WorkspaceReview {
        drafts: vec![draft("one", "First")],
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], initial);
    open(&mut state, &ports);
    let effect = only(send(&mut state));
    update(&mut state, Msg::GoHome);
    assert!(matches!(
        update(&mut state, Msg::Reload).as_slice(),
        [Effect::LoadRepo { .. }]
    ));
    let delivered = run_effect(&ports, effect);
    update(&mut state, delivered);
    let after = state.workspaces[0].review.clone();
    assert!(after.drafts.is_empty());
    assert_eq!(after.sent_comments.len(), 1);

    let mut loaded = after;
    loaded.sent_comments[0].thread = "first-thread".into();
    loaded.drafts = vec![draft("one", "First")];
    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a", loaded)]))),
    );
    let review = &state.workspaces[0].review;
    assert!(review.drafts.is_empty());
    assert_eq!(review.sent_comments.len(), 1);
    assert_eq!(review.sent_comments[0].thread, "first-thread");
}

#[test]
fn thread_message_ids_match_stored_sent_ids_for_every_target_and_delivery() {
    let line = Comment {
        id: "line".into(),
        target: Target::Lines(Anchor {
            path: RepoPath::new("a.rs"),
            side: Side::New,
            start: 1,
            end: 1,
            excerpt: "x".into(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        }),
        body: "Line body".into(),
        reply_to: None,
        made_at: CommitId::new("head"),
    };
    let file = Comment {
        id: "file".into(),
        target: Target::File(RepoPath::new("a.rs")),
        body: "File body".into(),
        reply_to: None,
        made_at: CommitId::new("head"),
    };
    let guide = Comment {
        id: "guide".into(),
        target: Target::Guide {
            point: "fecha".into(),
            title: "La fecha".into(),
        },
        body: "Guide body".into(),
        reply_to: None,
        made_at: CommitId::new("head"),
    };
    let drafts = vec![line, file, guide];
    for deferred in [false, true] {
        let initial = WorkspaceReview {
            drafts: drafts.clone(),
            ..WorkspaceReview::default()
        };
        let (mut state, ports, threads, reviews) =
            fixture_harness(vec![here("own")], initial.clone());
        open(&mut state, &ports);
        let preview = review_preview(&state);
        assert_eq!(
            preview.message,
            "\
Feedback de revisión · a (rev head)

a.rs:L1
> x
Line body

a.rs:Archivo
File body

Sobre la guía
La fecha
Guide body"
        );
        let preview_message = preview.message.clone();
        let effect = only(send(&mut state));
        if deferred {
            let mut unreadable = entry("a", WorkspaceReview::default());
            unreadable.review_error = Some("unreadable".into());
            reviu_core::app::state::refresh_workspaces(&mut state, &repo(), vec![unreadable])
                .unwrap();
            let delivered = run_effect(&ports, effect);
            assert!(update(&mut state, delivered).is_empty());
            let effects = reviu_core::app::state::refresh_workspaces(
                &mut state,
                &repo(),
                vec![entry("a", initial)],
            )
            .unwrap();
            let save = effects
                .into_iter()
                .find(|effect| matches!(effect, Effect::SaveReview { .. }))
                .expect("deferred delivery saves the review");
            update(&mut state, run_effect(&ports, save));
        } else {
            let saved = update(&mut state, run_effect(&ports, effect));
            let save = only(saved);
            assert!(matches!(save, Effect::SaveReview { .. }));
            update(&mut state, run_effect(&ports, save));
        }
        let calls = threads.calls.lock().unwrap();
        let Some(Call::Send(_, sent_message)) = calls.last() else {
            panic!("expected a send");
        };
        let saved = reviews
            .saved
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(workspace, _)| workspace == "a")
            .expect("saved review")
            .1
            .clone();
        assert_eq!(saved.sent_comments.len(), 3);
        let line_sent = saved
            .sent_comments
            .iter()
            .find(|sent| sent.comment.body == "Line body")
            .expect("line sent comment");
        let file_sent = saved
            .sent_comments
            .iter()
            .find(|sent| sent.comment.body == "File body")
            .expect("file sent comment");
        let guide_sent = saved
            .sent_comments
            .iter()
            .find(|sent| sent.comment.body == "Guide body")
            .expect("guide sent comment");
        for (sent, location) in [
            (line_sent, "a.rs:L1"),
            (file_sent, "a.rs:Archivo"),
            (guide_sent, "La fecha"),
        ] {
            let location_line = format!("{location} · {}", sent.id);
            assert!(
                sent_message.lines().any(|line| line == location_line),
                "missing {location_line:?} in:
{sent_message}"
            );
            assert!(
                sent_message
                    .lines()
                    .any(|line| line == sent.comment.body.as_str()),
                "missing body {:?} in:
{sent_message}",
                sent.comment.body
            );
            assert!(
                !preview_message.contains(&sent.id),
                "the copied preview carries ids"
            );
        }
        assert_eq!(
            sent_message,
            &format!(
                "\
Feedback de revisión · a (rev head)

a.rs:L1 · {line_id}
> x
Line body

a.rs:Archivo · {file_id}
File body

Sobre la guía
La fecha · {guide_id}
Guide body

Para responder a cada comentario ejecuta:

```sh
reviu feedback reply <id> \"<respuesta>\" --workspace /repo/a
```

Responder no resuelve el comentario: solo «Resuelto» lo hace. Lo que necesite más discusión va en el hilo.",
                line_id = line_sent.id,
                file_id = file_sent.id,
                guide_id = guide_sent.id,
            )
        );
        assert!(saved.drafts.is_empty());
    }
}
#[test]
fn a_reply_draft_round_trips_and_sends_with_its_reference_without_resolving() {
    let sent = sent_target(
        "orig",
        Target::File(RepoPath::new("a.rs")),
        "Comentario original",
    );
    let initial = WorkspaceReview {
        sent_comments: vec![sent],
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], initial);
    open(&mut state, &ports);
    let effects = update(
        &mut state,
        Msg::AddReplyDraft {
            id: "reply".into(),
            workspace: "a".into(),
            sent_id: "orig".into(),
            body: "  Te contesto  ".into(),
        },
    );
    let Effect::SaveReview { review, .. } = only(effects) else {
        panic!("expected a reply draft save");
    };
    let [reply] = review.drafts.as_slice() else {
        panic!("expected one draft");
    };
    assert_eq!(reply.body, "Te contesto");
    assert_eq!(reply.reply_to.as_deref(), Some("orig"));
    assert_eq!(
        review
            .sent_comments
            .iter()
            .map(|sent| sent.id.as_str())
            .collect::<Vec<_>>(),
        ["orig"],
        "the sent comment stays unresolved"
    );
    let json = serde_json::to_string(&review).unwrap();
    assert!(json.contains("\"reply_to\":\"orig\""));
    let reloaded: WorkspaceReview = serde_json::from_str(&json).unwrap();
    assert_eq!(reloaded.drafts[0].reply_to.as_deref(), Some("orig"));

    update(
        &mut state,
        Msg::EditDraft {
            workspace: "a".into(),
            id: "reply".into(),
            body: "Te contesto mejor".into(),
        },
    );
    assert_eq!(
        state.workspaces[0].review.drafts[0].reply_to.as_deref(),
        Some("orig")
    );

    let message = sent_message(&state);
    let preview = review_preview(&state);
    assert!(
        message
            .lines()
            .any(|line| line.starts_with("Sobre tu respuesta a orig · ")),
        "{message}"
    );
    assert_eq!(preview.files[0].items[0].reply_to.as_deref(), Some("orig"));
    assert_eq!(
        preview.message,
        "Feedback de revisión · a (rev head)\n\na.rs:Archivo\nTe contesto mejor"
    );
    assert!(!preview.message.contains("Sobre tu respuesta"));

    let effect = only(send(&mut state));
    update(&mut state, run_effect(&ports, effect));
    let review = &state.workspaces[0].review;
    assert!(review.drafts.is_empty());
    assert_eq!(
        review
            .sent_comments
            .iter()
            .map(|sent| sent.id.as_str())
            .collect::<Vec<_>>()
            .len(),
        2,
        "original plus the follow-up"
    );
    assert!(
        review.sent_comments.iter().any(|sent| sent.id == "orig"),
        "the original sent comment is not resolved by a follow-up"
    );
    let follow_up = review
        .sent_comments
        .iter()
        .find(|sent| sent.id != "orig")
        .expect("follow-up sent comment");
    assert_eq!(follow_up.comment.reply_to.as_deref(), Some("orig"));
    assert_eq!(follow_up.comment.body, "Te contesto mejor");
}

#[test]
fn deleting_and_undoing_a_reply_draft_keeps_its_reference() {
    let sent = sent_target(
        "orig",
        Target::File(RepoPath::new("a.rs")),
        "Comentario original",
    );
    let initial = WorkspaceReview {
        sent_comments: vec![sent],
        ..WorkspaceReview::default()
    };
    let (mut state, _, _) = fixture(vec![here("own")], initial);
    open(&mut state, &ports_for_fixture());
    let effects = update(
        &mut state,
        Msg::AddReplyDraft {
            id: "reply".into(),
            workspace: "a".into(),
            sent_id: "orig".into(),
            body: "Borrador".into(),
        },
    );
    assert!(matches!(effects.as_slice(), [Effect::SaveReview { .. }]));
    let effects = update(
        &mut state,
        Msg::DeleteDraft {
            workspace: "a".into(),
            id: "reply".into(),
        },
    );
    let token = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::ExpireDraftUndo { token, .. } => Some(*token),
            _ => None,
        })
        .expect("undo offer");
    assert!(state.workspaces[0].review.drafts.is_empty());
    let effects = update(&mut state, Msg::UndoDraftDelete(token));
    let Effect::SaveReview { review, .. } = only(effects) else {
        panic!("expected restore save");
    };
    assert_eq!(review.drafts[0].reply_to.as_deref(), Some("orig"));
}

fn ports_for_fixture() -> Ports {
    new_harness().ports()
}

#[test]
fn thread_message_footer_needs_an_id_and_uses_its_own_fenced_block() {
    let head = CommitId::new("head");
    let (mut state, ports, _) = fixture(
        vec![here("own")],
        WorkspaceReview {
            note: "Solo nota".into(),
            ..WorkspaceReview::default()
        },
    );
    open(&mut state, &ports);
    let note = thread_message(&state, &head);
    assert_eq!(
        note,
        "Feedback de revisión · a (rev head)\n\nNota general\nSolo nota"
    );
    assert!(!note.contains("feedback reply"));

    let (mut state, ports, _) = fixture(
        vec![here("own")],
        WorkspaceReview {
            drafts: vec![draft("d", "Comentario")],
            ..WorkspaceReview::default()
        },
    );
    open(&mut state, &ports);
    let message = thread_message(&state, &head);
    assert!(message.contains(
        "Para responder a cada comentario ejecuta:\n\n```sh\nreviu feedback reply <id> \"<respuesta>\" --workspace /repo/a\n```\n\nResponder no resuelve el comentario: solo «Resuelto» lo hace. Lo que necesite más discusión va en el hilo."
    ));
    assert!(!message.contains("ejecuta `reviu feedback"));
}

#[test]
fn two_follow_ups_to_the_same_comment_keep_separate_ids_and_both_references() {
    let sent = sent_target(
        "orig",
        Target::File(RepoPath::new("a.rs")),
        "Comentario original",
    );
    let initial = WorkspaceReview {
        sent_comments: vec![sent],
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], initial);
    open(&mut state, &ports);
    for (id, body) in [("one", "Primera respuesta"), ("two", "Segunda respuesta")] {
        update(
            &mut state,
            Msg::AddReplyDraft {
                id: id.into(),
                workspace: "a".into(),
                sent_id: "orig".into(),
                body: body.into(),
            },
        );
    }
    let effect = only(send(&mut state));
    update(&mut state, run_effect(&ports, effect));
    let review = &state.workspaces[0].review;
    let follow_ups: Vec<_> = review
        .sent_comments
        .iter()
        .filter(|sent| sent.id != "orig")
        .collect();
    assert_eq!(follow_ups.len(), 2);
    assert_ne!(follow_ups[0].id, follow_ups[1].id);
    for sent in follow_ups {
        assert_eq!(sent.comment.reply_to.as_deref(), Some("orig"));
    }
    assert!(review.sent_comments.iter().any(|sent| sent.id == "orig"));
}

#[test]
fn a_follow_up_on_a_moved_unloaded_range_is_outdated() {
    let sent = sent_target(
        "orig",
        Target::Lines(Anchor {
            path: RepoPath::new("a.rs"),
            side: Side::New,
            start: 100,
            end: 100,
            excerpt: "vieja".into(),
            following_lines: Vec::new(),
            context_base: Some(CommitId::new("base")),
            old_path: None,
        }),
        "Comentario original",
    );
    let mut sent = sent;
    sent.comment.made_at = CommitId::new("old-head");
    let initial = WorkspaceReview {
        sent_comments: vec![sent],
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], initial);
    open(&mut state, &ports);
    update(
        &mut state,
        Msg::AddReplyDraft {
            id: "reply".into(),
            workspace: "a".into(),
            sent_id: "orig".into(),
            body: "Sigue".into(),
        },
    );
    let preview = review_preview(&state);
    assert_eq!(preview.files[0].items[0].reply_to.as_deref(), Some("orig"));
    assert!(
        preview.files[0].items[0].outdated,
        "the follow-up keeps the sent comment's made_at"
    );
}

#[test]
fn resolving_sent_comments_keeps_resolved_targets_and_saves_parked_replies_once() {
    let one = sent_target("one", Target::File(RepoPath::new("a.rs")), "Primero");
    let two = sent_target("two", Target::File(RepoPath::new("a.rs")), "Segundo");
    let initial = WorkspaceReview {
        sent_comments: vec![one.clone(), two.clone()],
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], initial);
    open(&mut state, &ports);
    let scope = state.workspace_scope("a").expect("workspace scope");
    state
        .comment_buffers
        .keep(&scope, "diff:reply:one", "Respuesta aparcada", "");
    state
        .comment_buffers
        .keep(&scope, "diff:reply:two", "   ", "");
    let effects = update(
        &mut state,
        Msg::ResolveSentComment {
            workspace: "a".into(),
            id: "one".into(),
        },
    );
    assert!(
        matches!(effects.as_slice(), [Effect::SaveReview { review, .. }] if review.sent_comments.len() == 1)
    );
    let review = &state.workspaces[0].review;
    assert_eq!(review.drafts.len(), 1);
    assert_eq!(review.drafts[0].body, "Respuesta aparcada");
    assert_eq!(review.drafts[0].reply_to.as_deref(), Some("one"));
    assert_eq!(review.drafts[0].made_at, one.comment.made_at);
    assert_eq!(
        state.comment_buffers.read(&scope, "diff:reply:two"),
        Some("   "),
        "resolving one comment leaves another's buffer alone"
    );

    let effects = update(
        &mut state,
        Msg::ResolveSentComment {
            workspace: "a".into(),
            id: "two".into(),
        },
    );
    let Effect::SaveReview { review, .. } = only(effects) else {
        panic!("expected a save");
    };
    assert_eq!(review.drafts.len(), 1, "a blank buffer makes no draft");
    assert!(review.sent_comments.is_empty());
    assert!(!state.comment_buffers.has_diff_buffers());

    let again = update(
        &mut state,
        Msg::ResolveSentComment {
            workspace: "a".into(),
            id: "one".into(),
        },
    );
    assert!(again.is_empty());
    assert_eq!(state.workspaces[0].review.drafts.len(), 1);

    let effects = update(
        &mut state,
        Msg::AddReplyDraft {
            id: "active".into(),
            workspace: "a".into(),
            sent_id: "one".into(),
            body: "Sigue abierto".into(),
        },
    );
    let Effect::SaveReview { review, .. } = only(effects) else {
        panic!("expected a save");
    };
    let active = review
        .drafts
        .iter()
        .find(|draft| draft.id == "active")
        .expect("active reply draft");
    assert_eq!(active.reply_to.as_deref(), Some("one"));
    assert_eq!(active.made_at, one.comment.made_at);
}

#[test]
fn closing_a_reply_editor_saves_its_text_only_once_its_comment_is_resolved() {
    let target = Target::File(RepoPath::new("a.rs"));
    let initial = WorkspaceReview {
        sent_comments: vec![
            sent_target("one", target.clone(), "Primero"),
            sent_target("two", target, "Segundo"),
        ],
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], initial);
    open(&mut state, &ports);
    let scope = state.workspace_scope("a").expect("workspace scope");
    let park = |state: &mut AppState, id: &str| {
        state
            .comment_buffers
            .keep(&scope, &format!("diff:reply:{id}"), "Misma respuesta", "");
        update(
            state,
            Msg::ParkReply {
                workspace: "a".into(),
                sent_id: id.into(),
            },
        )
    };
    assert!(park(&mut state, "one").is_empty());
    assert!(state.comment_buffers.has_diff_buffers());

    update(
        &mut state,
        Msg::ResolveAllSent {
            workspace: "a".into(),
        },
    );
    assert_eq!(state.workspaces[0].review.drafts.len(), 1);
    assert!(matches!(
        park(&mut state, "two").as_slice(),
        [Effect::SaveReview { review, .. }] if review.drafts.len() == 2
    ));
    assert!(!state.comment_buffers.has_diff_buffers());
    let drafts = &state.workspaces[0].review.drafts;
    assert_eq!(
        drafts
            .iter()
            .map(|draft| (draft.body.as_str(), draft.reply_to.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("Misma respuesta", Some("one")),
            ("Misma respuesta", Some("two"))
        ]
    );
    let head = CommitId::new("head");
    let sent_id = |draft: &Comment| {
        reviu_core::domain::review::sent_comment_id(&draft.id, &draft.target, &draft.body, &head)
    };
    assert_ne!(
        sent_id(&drafts[0]),
        sent_id(&drafts[1]),
        "equal follow-ups to different comments keep their own receipt"
    );
}

#[test]
fn repairing_an_older_file_keeps_a_comment_resolved_and_its_reply_once() {
    let initial = WorkspaceReview {
        sent_comments: vec![sent_comment("one", "First", "own")],
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], initial.clone());
    open(&mut state, &ports);
    let scope = state.workspace_scope("a").expect("workspace scope");
    state
        .comment_buffers
        .keep(&scope, "diff:reply:one", "Respuesta", "");
    update(
        &mut state,
        Msg::ResolveSentComment {
            workspace: "a".into(),
            id: "one".into(),
        },
    );
    state.workspaces[0].review_error = Some("unreadable".into());
    let mut listed = vec![entry("a", initial)];
    assert_eq!(
        state
            .merge_repaired_reviews(&repo(), &mut listed, |_| true)
            .len(),
        1
    );
    assert!(listed[0].review.sent_comments.is_empty());
    assert_eq!(listed[0].review.drafts.len(), 1);
}

#[test]
fn a_reply_closed_while_the_review_is_unreadable_becomes_a_draft_once_it_reads() {
    let initial = WorkspaceReview {
        sent_comments: vec![sent_comment("one", "First", "own")],
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], initial);
    open(&mut state, &ports);
    let scope = state.workspace_scope("a").expect("workspace scope");
    update(
        &mut state,
        Msg::ResolveSentComment {
            workspace: "a".into(),
            id: "one".into(),
        },
    );
    let saved = state.workspaces[0].review.clone();
    let mut unreadable = entry("a", WorkspaceReview::default());
    unreadable.review_error = Some("unreadable".into());
    refresh_workspaces(&mut state, &repo(), vec![unreadable]).expect("the error shows");

    state
        .comment_buffers
        .keep(&scope, "diff:reply:one", "Respuesta", "");
    let park = Msg::ParkReply {
        workspace: "a".into(),
        sent_id: "one".into(),
    };
    assert!(update(&mut state, park).is_empty());
    assert!(state.comment_buffers.has_diff_buffers());

    let effects =
        refresh_workspaces(&mut state, &repo(), vec![entry("a", saved)]).expect("the repair shows");
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::SaveReview { review, .. }
            if review.drafts.len() == 1
                && review.drafts[0].body == "Respuesta"
                && review.drafts[0].reply_to.as_deref() == Some("one")
    )));
    assert!(!state.comment_buffers.has_diff_buffers());
}

#[test]
fn a_parked_follow_up_is_saved_once_and_never_reuses_an_id() {
    let initial = WorkspaceReview {
        sent_comments: vec![sent_comment("one", "First", "own")],
        ..WorkspaceReview::default()
    };
    let (mut state, ports, _) = fixture(vec![here("own")], initial);
    open(&mut state, &ports);
    let scope = state.workspace_scope("a").expect("workspace scope");
    update(
        &mut state,
        Msg::ResolveSentComment {
            workspace: "a".into(),
            id: "one".into(),
        },
    );
    let park = |state: &mut AppState, body: &str| {
        state
            .comment_buffers
            .keep(&scope, "diff:reply:one", body, "");
        update(
            state,
            Msg::ParkReply {
                workspace: "a".into(),
                sent_id: "one".into(),
            },
        )
    };
    update(
        &mut state,
        Msg::AddReplyDraft {
            id: "typed".into(),
            workspace: "a".into(),
            sent_id: "one".into(),
            body: "Guardada".into(),
        },
    );
    assert!(park(&mut state, " Guardada ").is_empty());
    assert!(!state.comment_buffers.has_diff_buffers());
    assert_eq!(state.workspaces[0].review.drafts.len(), 1);

    park(&mut state, "Primera");
    let first = state.workspaces[0].review.drafts[1].clone();
    let deleted = update(
        &mut state,
        Msg::DeleteDraft {
            workspace: "a".into(),
            id: first.id.clone(),
        },
    );
    let token = deleted
        .iter()
        .find_map(|effect| match effect {
            Effect::ExpireDraftUndo { token, .. } => Some(*token),
            _ => None,
        })
        .expect("undo offer");
    park(&mut state, "Segunda");
    update(&mut state, Msg::UndoDraftDelete(token));
    let bodies: BTreeSet<&str> = state.workspaces[0]
        .review
        .drafts
        .iter()
        .map(|draft| draft.body.as_str())
        .collect();
    assert_eq!(bodies, ["Guardada", "Primera", "Segunda"].into());

    let review = &mut state.workspaces[0].review;
    review.drafts.clear();
    let mut receipt = sent_comment("receipt", "Primera", "own");
    receipt.comment.id = first.id.clone();
    review.sent_comments.push(receipt);
    park(&mut state, "Primera");
    assert_ne!(state.workspaces[0].review.drafts[0].id, first.id);
}
