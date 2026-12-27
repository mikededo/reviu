use std::collections::VecDeque;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use reviu_core::app::state::Msg;
use reviu_core::domain::review::{Comment, Target};
use reviu_core::domain::workspace::{CommitId, Repo, RepoPath};
use reviu_core::ports::{PortError, ThreadInfo, Threads};
use zgx::input::{InputEvent, Key};
use zgx_script::driver::parse_keys;

use super::{Desktop, Harness, TestApp, harness, mount_shell_with_ports};

struct Gate {
    started: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

#[derive(Default)]
struct ThreadsFake {
    listed: Vec<ThreadInfo>,
    messages: Mutex<Vec<(String, String)>>,
    results: Mutex<VecDeque<Result<(), PortError>>>,
    gate: Mutex<Option<Gate>>,
    candidates_gate: Mutex<Option<Gate>>,
}

impl Threads for ThreadsFake {
    fn for_workspace(&self, _: &std::path::Path) -> Result<Vec<ThreadInfo>, PortError> {
        Ok(Vec::new())
    }

    fn candidates(&self, _: &Repo, _: &std::path::Path) -> Result<Vec<ThreadInfo>, PortError> {
        if let Some(gate) = self.candidates_gate.lock().unwrap().take() {
            gate.started.send(()).unwrap();
            gate.release.recv().unwrap();
        }
        Ok(self.listed.clone())
    }

    fn send(&self, id: &str, message: &str) -> Result<(), PortError> {
        self.messages
            .lock()
            .unwrap()
            .push((id.into(), message.into()));
        if let Some(gate) = self.gate.lock().unwrap().take() {
            gate.started.send(()).unwrap();
            gate.release.recv().unwrap();
        }
        self.results.lock().unwrap().pop_front().unwrap_or(Ok(()))
    }

    fn start(&self, _: &Repo, _: &str, _: &str) -> Result<ThreadInfo, PortError> {
        panic!("the fixture only sends to existing threads");
    }
}

fn candidate(id: &str, here: bool, awaiting_user: bool) -> ThreadInfo {
    ThreadInfo {
        id: id.into(),
        title: format!("Hilo {id}"),
        working: false,
        awaiting_user,
        url: format!("https://example.test/{id}"),
        updated_at: String::new(),
        here,
    }
}

fn fixture() -> Harness {
    let mut harness = harness();
    Arc::get_mut(&mut harness.reviews)
        .unwrap()
        .load
        .as_mut()
        .unwrap()
        .note = "Revisa este cambio.".into();
    harness
}

fn open(
    harness: &Harness,
    threads: Arc<ThreadsFake>,
    size: (f32, f32),
) -> (std::rc::Rc<Desktop>, TestApp) {
    let mut ports = harness.ports();
    ports.threads = threads;
    let (desktop, mut app) = mount_shell_with_ports(ports, Some(size));
    app.ui.scene.borrow_mut().resize(size.0, size.1);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("code-ready")));
    app.click("comments-toggle");
    assert!(app.wait_until(|app| app.shown("feedback-picker")
        && !app.texts().iter().any(|text| text == "Buscando hilos…")));
    app.frames(20);
    assert!(app.error().is_none(), "{:?}", app.error());
    (desktop, app)
}

#[test]
fn opening_a_workspace_publishes_feedback_loading_before_candidates_reply() {
    use zgx_script::Value;

    let harness = fixture();
    let (started, waiting) = mpsc::channel();
    let (unblock, release) = mpsc::channel();
    let mut ports = harness.ports();
    ports.threads = Arc::new(ThreadsFake {
        listed: vec![candidate("own", true, false)],
        candidates_gate: Mutex::new(Some(Gate { started, release })),
        ..ThreadsFake::default()
    });
    let (desktop, mut app) = mount_shell_with_ports(ports, None);
    assert!(app.wait_until(|app| app.shown("workspace-a")));

    desktop.apply(Msg::OpenWorkspace("a".into()));
    waiting
        .recv_timeout(Duration::from_secs(30))
        .expect("the candidate lookup never started");
    let label = desktop.model.with_untracked(|model| {
        model
            .field("code")?
            .field("feedback")?
            .field("target")?
            .field("label")
            .cloned()
    });
    unblock.send(()).unwrap();
    assert_eq!(label, Some(Value::from("Buscando hilos…")));
}

#[test]
fn keyboard_picker_and_send_follow_the_selected_thread_and_show_a_receipt() {
    let harness = fixture();
    let threads = Arc::new(ThreadsFake {
        listed: vec![
            candidate("one", false, false),
            candidate("two", false, false),
        ],
        ..ThreadsFake::default()
    });
    let (desktop, mut app) = open(&harness, threads.clone(), (1100., 720.));
    assert!(app.texts().iter().any(|text| text == "Elige un hilo"));
    app.click("review-note");
    app.keys("cmd+Enter");
    assert!(threads.messages.lock().unwrap().is_empty());
    app.click("feedback-picker");
    assert!(
        app.wait_until(|app| app.shown("feedback-choice-1")),
        "error {:?}, texts {:?}",
        app.error(),
        app.texts()
    );
    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("feedback-choice-1")));
    app.keys("ArrowDown");
    assert!(app.wait_until(|app| app.shown("feedback-choice-1")));
    app.keys("Home");
    app.keys("Enter");
    assert!(
        app.wait_until(|app| !app.shown("feedback-choice-1")
            && app.texts().iter().any(|text| text == "Hilo one")),
        "error {:?}, texts {:?}",
        app.error(),
        app.texts()
    );
    assert!(app.texts().iter().any(|text| text == "Cambiar"));
    app.click("feedback-picker");
    assert!(app.wait_until(|app| app.shown("feedback-choice-2")));
    app.click("feedback-choice-2");
    assert!(app.wait_until(|app| app.texts().iter().any(|text| text == "Hilo two")));

    // A file filter with no matches lets Enter through; ⌘↵ there must not send.
    app.click("filter");
    app.fill("filter", "sin-coincidencias");
    app.frames(1);
    app.keys("cmd+Enter");
    app.frames(3);
    assert!(threads.messages.lock().unwrap().is_empty());
    app.fill("filter", "");
    app.frames(1);

    let message = reviu_core::app::view::review_preview(&desktop.state.borrow()).message;
    assert_eq!(
        message,
        "Feedback de revisión · a (rev bbbbbbbbbbbb)\n\nNota general\nRevisa este cambio."
    );
    let thread_text = {
        let state = desktop.state.borrow();
        let head = state
            .open
            .as_ref()
            .and_then(|open| open.diff.ready())
            .map(|diff| diff.range.head.clone())
            .expect("diff loaded");
        reviu_core::app::view::thread_message(&state, &head)
    };
    assert_eq!(thread_text, message);
    app.click("feedback-copy");
    assert_eq!(
        app.desktop.as_ref().unwrap().clipboard(),
        "Feedback de revisión · a (rev bbbbbbbbbbbb)\n\nNota general\nRevisa este cambio."
    );
    assert_eq!(app.text("feedback-copy-hint"), "Copiado");
    app.click("comments-close");
    app.frames(20);
    assert!(!app.shown("comments-panel"));
    app.ui.input.focus(&app.ui.scene, None);
    app.keys("cmd+Enter");
    assert!(threads.messages.lock().unwrap().is_empty());
    app.click("comments-toggle");
    assert!(app.wait_until(|app| app.shown("feedback-picker")));
    app.frames(20);
    app.click("review-note");
    assert_eq!(app.ui.input.focused(), app.find("review-note"));
    app.keys("cmd+alt+Enter");
    app.keys(if cfg!(target_os = "macos") {
        "cmd+ctrl+Enter"
    } else {
        "cmd+meta+Enter"
    });
    let (_, modifiers) = parse_keys("cmd+Enter").unwrap();
    app.ui.dispatch(InputEvent::KeyDown {
        key: Key::Enter,
        modifiers,
        repeat: true,
    });
    app.frames(3);
    assert!(threads.messages.lock().unwrap().is_empty());
    assert!(
        reviu_core::app::state::feedback::panel(&desktop.state.borrow())
            .unwrap()
            .can_send
    );
    app.keys("cmd+Enter");
    assert!(
        app.wait_until(|app| app.shown("feedback-sent") && app.shown("feedback-open-thread")),
        "error {:?}, panel {:?}, sent {:?}, focus {:?}",
        app.error(),
        reviu_core::app::state::feedback::panel(&desktop.state.borrow()),
        threads.messages.lock().unwrap(),
        app.ui.input.focused()
    );
    assert_eq!(app.text("feedback-sent"), "Enviado a «Hilo two»");
    assert!(!app.shown("feedback-picker"));
    let sent = threads.messages.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0], ("two".to_string(), thread_text));
}

#[test]
fn the_send_button_says_send_and_explains_why_it_is_disabled() {
    let harness = fixture();
    let threads = Arc::new(ThreadsFake {
        listed: vec![candidate("one", false, false)],
        ..ThreadsFake::default()
    });
    let (_desktop, mut app) = open(&harness, threads, (1100., 720.));
    assert_eq!(app.text("feedback-send-label"), "Enviar");
    assert_eq!(
        app.texts()
            .iter()
            .filter(|text| *text == "Elige un hilo")
            .count(),
        1,
        "only the picker keeps the prompt: {:?}",
        app.texts()
    );
    let send = app.find("feedback-send").unwrap();
    let semantics = app.ui.semantics.borrow();
    let send_semantics = semantics.get(send).unwrap();
    assert!(send_semantics.disabled);
    assert_eq!(send_semantics.description.as_deref(), Some("Elige un hilo"));
}

#[test]
fn waiting_and_failed_sends_keep_the_draft_visible_and_the_controls_reachable() {
    let harness = fixture();
    let error = "Sin conexión. ".repeat(256);
    let threads = Arc::new(ThreadsFake {
        listed: vec![candidate("waiting", true, true)],
        results: Mutex::new(VecDeque::from([
            Err(PortError::ThreadAwaitingUser),
            Err(PortError::InvalidData(error.clone())),
        ])),
        ..ThreadsFake::default()
    });
    let (_, mut app) = open(&harness, threads, (760., 500.));
    assert!(app.shown("feedback-notice"));
    assert!(app.shown("feedback-open-thread"));
    assert!(
        app.find("feedback-send-count").is_none() && app.text("comments-count") == "0",
        "a note does not add to the header count, and Send has no count"
    );
    let footer = app.bounds("feedback-footer");
    app.click("feedback-send");
    assert!(app.wait_until(|app| app.text("feedback-send-label") == "Enviar"));
    app.click("feedback-send");
    assert!(app.wait_until(|app| app.text("feedback-send-label") == "Reintentar"));
    assert!(app.texts().iter().any(|text| text.contains(&error)));
    assert!(app.texts().iter().any(|text| text == "Revisa este cambio."));
    assert_eq!(
        super::bottom_edge(app.bounds("feedback-footer")),
        super::bottom_edge(footer)
    );
    let panel = app.bounds("comments-panel");
    for id in ["feedback-picker", "feedback-copy", "feedback-send"] {
        let control = app.bounds(id);
        assert!(
            super::bottom_edge(control) <= super::bottom_edge(panel),
            "{id}: {control:?} outside {panel:?}"
        );
    }
    let before = app.bounds("feedback-notice");
    app.scroll("feedback-notices", 200.);
    assert!(
        app.bounds("feedback-notice").y < before.y,
        "the full notice cannot be scrolled"
    );
}

#[test]
fn opening_the_notice_link_unlocks_an_explicit_resend() {
    let harness = fixture();
    let target = candidate("own", true, false);
    let threads = Arc::new(ThreadsFake {
        listed: vec![target.clone()],
        results: Mutex::new(VecDeque::from([Err(PortError::ThreadDeliveryUnknown)])),
        ..ThreadsFake::default()
    });
    let (desktop, mut app) = open(&harness, threads.clone(), (860., 550.));
    app.click("feedback-send");
    assert!(app.wait_until(
        |app| app.text("feedback-send-label") == "Enviar" && app.shown("feedback-open-thread")
    ));
    app.click("feedback-send");
    assert_eq!(threads.messages.lock().unwrap().len(), 1);
    app.click(r#"role:link "Abrir hilo""#);
    assert_eq!(app.desktop.as_ref().unwrap().opened(), [target.url]);
    assert!(
        reviu_core::app::state::feedback::panel(&desktop.state.borrow())
            .unwrap()
            .can_send
    );
    assert_eq!(threads.messages.lock().unwrap().len(), 1);
    app.click("feedback-send");
    assert!(app.wait_until(|app| app.shown("feedback-sent")));
    assert_eq!(threads.messages.lock().unwrap().len(), 2);
}

fn gated() -> (Arc<ThreadsFake>, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (started, received) = mpsc::channel();
    let (unblock, release) = mpsc::channel();
    let threads = Arc::new(ThreadsFake {
        listed: vec![candidate("own", true, false)],
        gate: Mutex::new(Some(Gate { started, release })),
        ..ThreadsFake::default()
    });
    (threads, received, unblock)
}

#[test]
fn command_enter_saves_a_code_edit_instead_of_sending_an_enabled_review() {
    let mut harness = fixture();
    Arc::get_mut(&mut harness.reviews)
        .unwrap()
        .load
        .as_mut()
        .unwrap()
        .drafts
        .push(Comment {
            id: "editing".into(),
            target: Target::File(RepoPath::new("a.rs")),
            body: "Versión original".into(),
            reply_to: None,
            made_at: CommitId::new("bbbbbbbbbbbb2222"),
        });
    let threads = Arc::new(ThreadsFake {
        listed: vec![candidate("own", true, false)],
        ..ThreadsFake::default()
    });
    let (desktop, mut app) = open(&harness, threads.clone(), (1100., 720.));
    app.click("comment-list-edit-editing");
    assert!(app.wait_until(|app| app.shown("comment-composer-input")));
    app.fill("comment-composer-input", "Versión editada");
    assert_eq!(app.ui.input.focused(), app.find("comment-composer-input"));
    assert!(
        reviu_core::app::state::feedback::panel(&desktop.state.borrow())
            .unwrap()
            .can_send
    );
    app.keys("cmd+Enter");
    assert!(app.wait_until(
        |app| app.texts().iter().any(|text| text == "Versión editada")
            && !app.shown("comment-composer-input")
    ));
    assert!(threads.messages.lock().unwrap().is_empty());
    assert!(
        reviu_core::app::state::feedback::panel(&desktop.state.borrow())
            .unwrap()
            .can_send
    );
}

#[test]
fn saving_an_open_edit_after_delivery_keeps_it_as_pending_feedback() {
    save_open_edit_after_delivery(false);
}

#[test]
fn saving_an_open_edit_after_delivery_while_on_home_keeps_it_as_pending_feedback() {
    save_open_edit_after_delivery(true);
}

fn save_open_edit_after_delivery(visit_home: bool) {
    let mut harness = fixture();
    let original = Comment {
        id: "editing".into(),
        target: Target::File(RepoPath::new("a.rs")),
        body: "Versión enviada".into(),
        reply_to: None,
        made_at: CommitId::new("bbbbbbbbbbbb2222"),
    };
    Arc::get_mut(&mut harness.reviews)
        .unwrap()
        .load
        .as_mut()
        .unwrap()
        .drafts
        .push(original.clone());
    let (threads, started, unblock) = gated();
    let (desktop, mut app) = open(&harness, threads.clone(), (1100., 720.));
    app.click("feedback-send");
    assert!(app.wait_until(|_| started.try_recv().is_ok()));
    app.click("comment-list-edit-editing");
    assert!(app.wait_until(|app| app.shown("comment-composer-input")));
    app.fill("comment-composer-input", "Versión editada durante el envío");
    if visit_home {
        desktop.apply(Msg::GoHome);
        assert!(app.wait_until(
            |app| app.shown("home-workspace-/repo/a") && !app.shown("comment-composer-input")
        ));
        unblock.send(()).unwrap();
        assert!(app.wait_until(|_| {
            harness
                .reviews
                .saved
                .lock()
                .unwrap()
                .iter()
                .any(|(_, review)| review.feedback_sent_at.is_some() && review.drafts.is_empty())
        }));
        app.click("workspace-a");
        assert!(app.wait_until(|app| app.shown("comment-composer-input")));
    } else {
        unblock.send(()).unwrap();
        assert!(app.wait_until(|app| app.shown("feedback-sent")));
        assert!(app.shown("comment-composer-input"));
    }
    app.click("comment-composer-save");
    let edited = Comment {
        body: "Versión editada durante el envío".into(),
        ..original
    };
    assert!(app.wait_until(|app| {
        !app.shown("feedback-sent")
            && !app.shown("comment-composer-input")
            && desktop
                .state
                .borrow()
                .workspaces
                .iter()
                .any(|entry| entry.workspace.name == "a" && entry.review.drafts == [edited.clone()])
    }));
    assert!(app.wait_until(|_| {
        harness
            .reviews
            .saved
            .lock()
            .unwrap()
            .last()
            .is_some_and(|(_, review)| review.drafts == [edited.clone()])
    }));
    assert_eq!(threads.messages.lock().unwrap().len(), 1);
}

#[test]
fn switching_projects_waits_for_delivery_and_its_review_save() {
    let harness = fixture();
    let (threads, started, unblock) = gated();
    let (desktop, mut app) = open(&harness, threads, (1100., 720.));
    app.click("feedback-send");
    assert!(
        app.wait_until(|_| started.try_recv().is_ok()),
        "error {:?}, texts {:?}",
        app.error(),
        app.texts()
    );
    let mut next = super::harness();
    let new_repo = Repo {
        root: "/work/other".into(),
        name: "other".into(),
    };
    Arc::get_mut(&mut next.vcs).unwrap().repo = Ok(new_repo.clone());
    let _switch = desktop.switch_project_with_vcs(new_repo.root.clone(), next.vcs.clone());
    desktop.apply(Msg::GoHome);
    app.frames(8);
    assert!(
        !next.log.contains("repo:"),
        "the project was read during delivery"
    );
    assert!(harness.reviews.saved.lock().unwrap().is_empty());
    unblock.send(()).unwrap();
    assert!(app.wait_until(|_| desktop.state.borrow().repo.ready() == Some(&new_repo)));
    assert_saved(&harness);
}

#[test]
fn requesting_close_keeps_the_window_responsive_until_delivery_and_saves_once() {
    let harness = fixture();
    let (threads, started, unblock) = gated();
    let (desktop, mut app) = open(&harness, threads.clone(), (1100., 720.));
    let requests = std::rc::Rc::new(std::cell::Cell::new(0));
    let requested = requests.clone();
    desktop.on_request_close(move || requested.set(requested.get() + 1));
    app.click("feedback-send");
    assert!(app.wait_until(|_| started.try_recv().is_ok()));

    assert!(!desktop.close_requested());
    assert!(!desktop.close_requested());
    assert!(app.wait_until(|app| {
        app.texts()
            .iter()
            .any(|text| text == "Enviando feedback… Reviu se cerrará al terminar.")
    }));
    assert_eq!(requests.get(), 0);
    assert!(harness.reviews.saved.lock().unwrap().is_empty());

    unblock.send(()).unwrap();
    assert!(app.wait_until(|_| requests.get() == 1));
    assert!(desktop.close_requested());
    assert_saved(&harness);
    assert_eq!(threads.messages.lock().unwrap().len(), 1);
}

#[test]
fn choosing_to_lose_text_lasts_until_that_close_ends() {
    for delivered in [true, false] {
        let harness = fixture();
        let (threads, started, unblock) = gated();
        if !delivered {
            threads
                .results
                .lock()
                .unwrap()
                .push_back(Err(PortError::InvalidData("offline".into())));
        }
        let (desktop, mut app) = open(&harness, threads, (1100., 720.));
        let requests = std::rc::Rc::new(std::cell::Cell::new(0));
        let requested = requests.clone();
        desktop.on_request_close(move || requested.set(requested.get() + 1));
        app.click("feedback-send");
        assert!(app.wait_until(|_| started.try_recv().is_ok()));
        desktop.unsaved_text.set(true.into());

        assert!(!desktop.close_requested());
        assert!(desktop.state.borrow().asks_before_closing());
        desktop.close_anyway();
        assert_eq!(requests.get(), 1);
        assert!(!desktop.close_requested(), "the delivery is not over");
        assert!(app.wait_until(|app| app.shown("close-question-notice")));
        assert_eq!(
            app.text("close-question-notice"),
            "Enviando feedback… Reviu se cerrará al terminar."
        );

        unblock.send(()).unwrap();
        assert!(app.wait_until(|_| desktop.deliveries.borrow().is_empty()));
        if delivered {
            assert!(app.wait_until(|_| requests.get() == 2));
            assert!(desktop.close_requested());
        } else {
            assert!(
                app.wait_until(|_| !desktop.state.borrow().asks_before_closing()),
                "the question hides why the delivery failed"
            );
            assert!(!desktop.close_requested());
            assert!(desktop.state.borrow().asks_before_closing());
            assert_eq!(requests.get(), 1);
        }
        desktop.shutdown();
    }
}

#[test]
fn delivery_outcome_survives_review_reads_and_only_a_saved_receipt_closes() {
    use reviu_core::app::state::feedback::{FeedbackMsg, panel};

    for outcome in ["success", "unknown", "failed"] {
        for (unreadable, repaired) in [(false, false), (true, false), (true, true)] {
            for close in [false, true] {
                let case = format!(
                    "{outcome}, unreadable={unreadable}, repaired={repaired}, close={close}"
                );
                let mut harness = fixture();
                Arc::get_mut(&mut harness.reviews)
                    .unwrap()
                    .load
                    .as_mut()
                    .unwrap()
                    .drafts
                    .push(Comment {
                        id: "submitted".into(),
                        target: Target::File(RepoPath::new("a.rs")),
                        body: "Comentario enviado".into(),
                        reply_to: None,
                        made_at: CommitId::new("bbbbbbbbbbbb2222"),
                    });
                let (threads, started, unblock) = gated();
                let result = match outcome {
                    "success" => Ok(()),
                    "unknown" => Err(PortError::ThreadDeliveryUnknown),
                    _ => Err(PortError::InvalidData("No se pudo enviar".into())),
                };
                threads.results.lock().unwrap().push_back(result);
                let (desktop, mut app) = open(&harness, threads.clone(), (1100., 720.));
                let closes = std::rc::Rc::new(std::cell::Cell::new(0));
                let requested = closes.clone();
                desktop.on_request_close(move || requested.set(requested.get() + 1));
                let ticket = panel(&desktop.state.borrow()).unwrap().ticket;
                desktop.apply(Msg::Feedback(FeedbackMsg::Send(ticket)));
                started.recv().unwrap();
                if close {
                    assert!(!desktop.close_requested(), "{case}");
                }
                let (repo, original) = {
                    let state = desktop.state.borrow();
                    (
                        state.repo.ready().unwrap().clone(),
                        state.workspaces.clone(),
                    )
                };
                let read = |entries| {
                    assert!(desktop.apply_background(Msg::RepoLoaded(Ok((repo.clone(), entries)))));
                };
                if unreadable {
                    let mut broken = original.clone();
                    for entry in &mut broken {
                        entry.review_error = Some("unreadable".into());
                        entry.review = Default::default();
                    }
                    read(broken);
                }
                desktop.apply(Msg::Feedback(FeedbackMsg::Send(ticket)));
                unblock.send(()).unwrap();
                assert!(
                    app.wait_until(|_| desktop.deliveries.borrow().is_empty()),
                    "{case}"
                );
                if unreadable {
                    assert_eq!(closes.get(), 0, "{case}");
                    assert!(harness.reviews.saved.lock().unwrap().is_empty(), "{case}");
                    if repaired {
                        read(original);
                    }
                }
                let sent = outcome == "success";
                let saved = sent && (!unreadable || repaired);
                if saved && close {
                    assert!(app.wait_until(|_| closes.get() == 1), "{case}");
                }
                if let Some(done) = desktop.save_barrier() {
                    done.recv().unwrap();
                }
                let view = panel(&desktop.state.borrow()).unwrap();
                assert_eq!(view.sent.is_some(), sent, "{case}");
                assert_eq!(view.notice.is_some(), !sent, "{case}");
                assert_eq!(closes.get(), usize::from(saved && close), "{case}");
                if saved {
                    let reviews = harness.reviews.saved.lock().unwrap();
                    assert_eq!(reviews.len(), 1, "{case}");
                    assert!(reviews[0].1.feedback_thread.is_some(), "{case}");
                    assert!(reviews[0].1.drafts.is_empty(), "{case}");
                }
                if sent || outcome == "unknown" || (unreadable && !repaired) {
                    assert!(!view.can_send, "{case}");
                    desktop.apply(Msg::Feedback(FeedbackMsg::Send(view.ticket)));
                } else {
                    assert!(view.can_send, "{case}");
                }
                if outcome == "unknown" {
                    assert_eq!(view.send_label, "Enviar", "{case}");
                    assert!(view.notice.unwrap().url.is_some(), "{case}");
                }
                assert_eq!(threads.messages.lock().unwrap().len(), 1, "{case}");
                if sent && unreadable && !repaired {
                    assert!(
                        desktop.has_unsaved_feedback(),
                        "{case}: another project would leave the receipt behind"
                    );
                    assert!(!desktop.close_requested(), "{case}");
                    let notice = desktop
                        .state
                        .borrow()
                        .notice
                        .as_ref()
                        .map(|notice| notice.text.clone());
                    assert!(
                        desktop.close_requested(),
                        "{case}: second close was refused"
                    );
                    assert_eq!(
                        notice.as_deref(),
                        Some("No se pudo guardar el recibo del feedback enviado."),
                        "{case}"
                    );
                }
                desktop.shutdown();
            }
        }
    }
}

#[test]
fn sent_deliveries_survive_edits_deferral_and_repair() {
    use reviu_core::app::state::feedback::{FeedbackMsg, panel};
    use reviu_core::app::state::{Effect, Tab};
    use reviu_core::domain::review::{ReviewMark, WorkspaceReview};
    use reviu_core::ports::{GuideStore, ReviewStore};

    for edited in [true, false] {
        for deferred in [false, true] {
            for repair in [None, Some("reload"), Some("refresh")] {
                let case = format!("edited={edited}, deferred={deferred}, repair={repair:?}");
                let dir = std::env::temp_dir().join(format!(
                    "reviu-sent-{}-{edited}-{deferred}-{repair:?}",
                    std::process::id()
                ));
                let _cleanup = super::RemoveDir(&dir);
                let store = Arc::new(reviu_store::FsStore::new(dir.clone()));
                let harness = harness();
                let repo = harness.vcs.repo.as_ref().unwrap().clone();
                let initial = WorkspaceReview {
                    drafts: vec![Comment {
                        id: "draft".into(),
                        target: Target::File(RepoPath::new("a.rs")),
                        body: "Original".into(),
                        reply_to: None,
                        made_at: CommitId::new("bbbbbbbbbbbb2222"),
                    }],
                    ..WorkspaceReview::default()
                };
                ReviewStore::save(&*store, &repo, "a", &initial).unwrap();
                let images = store.images_dir(&repo, "a");
                let review_path = images
                    .parent()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .join("review.json");
                let backup = std::fs::read(&review_path).unwrap();
                let threads = Arc::new(ThreadsFake {
                    listed: vec![candidate("own", true, false)],
                    ..ThreadsFake::default()
                });
                let mut ports = harness.ports();
                ports.threads = threads.clone();
                ports.reviews = store.clone();
                let (desktop, mut app) = mount_shell_with_ports(ports, None);
                assert!(app.wait_until(|app| app.shown("workspace-a")), "{case}");
                desktop.apply(Msg::OpenWorkspace("a".into()));
                desktop.apply(Msg::SetTab(Tab::Code));
                assert!(app.wait_until(|app| app.shown("code-ready")), "{case}");
                desktop.apply(Msg::Feedback(FeedbackMsg::Open));
                assert!(
                    app.wait_until(|_| panel(&desktop.state.borrow()).is_some_and(|p| p.can_send)),
                    "{case}"
                );

                let poll = || {
                    let msg = super::super::run_effect(
                        &desktop.ports.borrow(),
                        Effect::PollRepo {
                            cwd: repo.root.clone(),
                        },
                    );
                    assert!(desktop.apply_background(msg), "{case}");
                };
                let bodies: &[_] = if edited {
                    &["Original", "Edited"]
                } else {
                    &["Original"]
                };
                for (delivery, _) in bodies.iter().enumerate() {
                    let (started, waiting) = mpsc::channel();
                    let (unblock, release) = mpsc::channel();
                    *threads.gate.lock().unwrap() = Some(Gate { started, release });
                    let ticket = panel(&desktop.state.borrow()).unwrap().ticket;
                    desktop.apply(Msg::Feedback(FeedbackMsg::Send(ticket)));
                    waiting.recv_timeout(Duration::from_secs(5)).expect(&case);
                    if delivery == 0 && edited {
                        desktop.apply(Msg::EditDraft {
                            workspace: "a".into(),
                            id: "draft".into(),
                            body: "Edited".into(),
                        });
                        desktop.save_barrier().unwrap().recv().unwrap();
                    }
                    let readable = desktop.state.borrow().workspaces.clone();
                    if deferred || repair.is_some() {
                        std::fs::write(&review_path, "unreadable").unwrap();
                    }
                    if deferred {
                        poll();
                        assert!(
                            desktop.state.borrow().review_is_locked(&repo.root, "a"),
                            "{case}"
                        );
                    }
                    unblock.send(()).unwrap();
                    assert!(
                        app.wait_until(|_| desktop.deliveries.borrow().is_empty()),
                        "{case}"
                    );
                    if deferred {
                        assert!(desktop.state.borrow().has_deferred_deliveries(), "{case}");
                        if repair.is_none() {
                            std::fs::write(&review_path, &backup).unwrap();
                        }
                        // The file can become unreadable between an accepted read and its save.
                        assert!(
                            desktop.apply_background(Msg::RepoLoaded(Ok((repo.clone(), readable)))),
                            "{case}"
                        );
                        assert!(!desktop.state.borrow().has_deferred_deliveries(), "{case}");
                    }
                    desktop.save_barrier().unwrap().recv().unwrap();
                    assert_eq!(desktop.feedback_write_state().1, repair.is_some(), "{case}");
                }
                if let Some(repair) = repair {
                    poll();
                    assert!(
                        desktop.state.borrow().review_is_locked(&repo.root, "a"),
                        "{case}"
                    );
                    std::fs::write(&review_path, &backup).unwrap();
                    if repair == "reload" {
                        desktop.apply(Msg::GoHome);
                        desktop.apply(Msg::Reload);
                        assert!(
                            app.wait_until(|_| !desktop.state.borrow().repo_reload_pending()),
                            "{case}"
                        );
                    } else {
                        poll();
                    }
                    desktop.save_barrier().unwrap().recv().unwrap();
                }
                assert_eq!(desktop.feedback_write_state(), (false, false), "{case}");
                let review = ReviewStore::load(&*store, &repo, "a").unwrap();
                assert_eq!(
                    review
                        .sent_comments
                        .iter()
                        .map(|sent| sent.comment.body.as_str())
                        .collect::<Vec<_>>(),
                    bodies,
                    "{case}"
                );
                let ids: std::collections::BTreeSet<_> = review
                    .sent_comments
                    .iter()
                    .map(|sent| sent.id.as_str())
                    .collect();
                assert_eq!(ids.len(), bodies.len(), "{case}");
                assert!(
                    ids.iter().all(|id| id.len() == 12
                        && id
                            .bytes()
                            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))),
                    "{case}"
                );
                assert!(review.drafts.is_empty(), "{case}");
                assert_eq!(
                    review.feedback_sent_at,
                    Some(CommitId::new("bbbbbbbbbbbb2222")),
                    "{case}"
                );
                assert_eq!(
                    review
                        .feedback_thread
                        .as_ref()
                        .map(|thread| thread.id.as_str()),
                    Some("own"),
                    "{case}"
                );
                assert_eq!(review.last_mark, Some(ReviewMark::Feedback), "{case}");
                let state = desktop.state.borrow();
                let memory = state
                    .workspaces
                    .iter()
                    .find(|entry| entry.workspace.name == "a")
                    .unwrap();
                assert_eq!(memory.review, review, "{case}");
                assert_eq!(
                    threads.messages.lock().unwrap().len(),
                    bodies.len(),
                    "{case}"
                );
                drop(state);
                desktop.shutdown();
            }
        }
    }
}

#[test]
fn shutting_down_during_delivery_persists_the_result_before_returning() {
    let harness = fixture();
    let (threads, started, unblock) = gated();
    let (desktop, mut app) = open(&harness, threads, (1100., 720.));
    app.click("feedback-send");
    assert!(
        app.wait_until(|_| started.try_recv().is_ok()),
        "error {:?}, texts {:?}",
        app.error(),
        app.texts()
    );
    // Do not pump the UI after the worker starts: shutdown owns the completion.
    let helper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(40));
        unblock.send(()).unwrap();
    });
    desktop.shutdown();
    assert_saved(&harness);
    helper.join().unwrap();
}

fn assert_saved(harness: &Harness) {
    let saved = harness.reviews.saved.lock().unwrap();
    assert_eq!(saved.len(), 1);
    let (workspace, review) = &saved[0];
    assert_eq!(workspace, "a");
    assert_eq!(
        review.feedback_sent_at,
        Some(CommitId::new("bbbbbbbbbbbb2222"))
    );
    assert!(review.note.is_empty());
}

#[test]
fn a_failed_receipt_save_cancels_the_automatic_close() {
    let mut harness = fixture();
    Arc::get_mut(&mut harness.reviews).unwrap().save = Err("disk full".into());
    let (threads, started, unblock) = gated();
    let (desktop, mut app) = open(&harness, threads, (1100., 720.));
    desktop.on_request_close(|| panic!("a failed receipt save must not close"));
    app.click("feedback-send");
    started.recv().unwrap();
    assert!(!desktop.close_requested());
    unblock.send(()).unwrap();
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .notice
            .as_ref()
            .is_some_and(|notice| notice.text.contains("pendientes de guardar"))
    }));
    assert!(app.shown("feedback-sent"));
}

#[test]
fn closing_warns_once_about_an_unsaved_receipt_and_then_lets_go() {
    let mut harness = fixture();
    Arc::get_mut(&mut harness.reviews).unwrap().save = Err("disk full".into());
    let threads = Arc::new(ThreadsFake {
        listed: vec![candidate("own", true, false)],
        ..ThreadsFake::default()
    });
    let (desktop, mut app) = open(&harness, threads, (1100., 720.));
    app.click("feedback-send");
    assert!(app.wait_until(|app| app.shown("feedback-sent")));
    assert!(!desktop.close_requested());
    assert!(
        desktop
            .state
            .borrow()
            .notice
            .as_ref()
            .is_some_and(|notice| notice.text.contains("pendientes de guardar"))
    );
    assert!(desktop.close_requested());
}
