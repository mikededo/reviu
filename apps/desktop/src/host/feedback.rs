use std::panic::{AssertUnwindSafe, catch_unwind};

use reviu_core::app::state::feedback::{Choice, DeliveryFailure, FeedbackMsg};
use zgx_script::Value;

use super::{Desktop, Effect, Msg, Reply, as_text, as_u64, run_effect, update};

pub(super) fn parse(kind: &str, value: Option<&Value>) -> Option<Msg> {
    let msg = match kind {
        "feedback_toggle" => FeedbackMsg::Toggle,
        "feedback_close" => FeedbackMsg::Close,
        "feedback_retry_candidates" => FeedbackMsg::RetryCandidates(as_u64(value?)?),
        "feedback_send" => FeedbackMsg::Send(as_u64(value?)?),
        "feedback_thread_opened" => {
            let value = value?;
            FeedbackMsg::ThreadOpened {
                ticket: as_u64(value.field("ticket")?)?,
                url: as_text(value.field("url")?)?.into(),
            }
        }
        "feedback_choose" => {
            let value = value?;
            let choice = match value.field("id") {
                None | Some(Value::Nil) => Choice::New,
                Some(id) => Choice::Existing(as_text(id)?.to_owned()),
            };
            FeedbackMsg::Choose {
                ticket: as_u64(value.field("ticket")?)?,
                choice,
            }
        }
        _ => return None,
    };
    Some(Msg::Feedback(msg))
}

fn unknown(request: u64) -> Msg {
    Msg::Feedback(FeedbackMsg::Delivered {
        request,
        result: Err(DeliveryFailure::Unknown),
    })
}

impl Desktop {
    pub(super) fn deliver_feedback(&self, request: u64, effect: Effect) {
        let ports = self.ports.borrow().clone();
        let results = self.results.clone();
        let worker = std::thread::spawn(move || {
            let msg = catch_unwind(AssertUnwindSafe(|| run_effect(&ports, effect)))
                .unwrap_or_else(|_| unknown(request));
            results.push(Reply::FeedbackReady(request));
            msg
        });
        self.deliveries.borrow_mut().insert(request, worker);
    }

    pub(super) fn complete_delivery(&self, request: u64) {
        let worker = self.deliveries.borrow_mut().remove(&request);
        if let Some(worker) = worker {
            self.apply(worker.join().unwrap_or_else(|_| unknown(request)));
        }
        self.resume_delivery_waiters();
    }

    pub(super) fn await_feedback_close(&self) {
        if self.state.borrow().ready_to_close_after_feedback()
            && !self.feedback_close_waiting.replace(true)
        {
            self.wait_for_save_barrier(|| Reply::FeedbackCloseReady);
        }
    }

    pub(super) fn close_after_feedback_save(&self) {
        self.feedback_close_waiting.set(false);
        if !self.state.borrow().ready_to_close_after_feedback() {
            return;
        }
        let (pending, failed) = self.feedback_write_state();
        if pending {
            self.await_feedback_close();
            return;
        }
        self.state.borrow_mut().cancel_close_after_feedback();
        if failed {
            self.cancel_reload_for_failed_feedback();
        } else {
            self.publish();
            self.request_window_close();
        }
    }

    fn resume_delivery_waiters(&self) {
        if self.deliveries.borrow().is_empty() {
            let replies = self.delivery_waiters.take();
            for reply in replies {
                self.apply_reply(reply);
            }
        }
    }

    pub(super) fn drain_deliveries(&self) {
        for (request, worker) in self.deliveries.take() {
            let msg = worker.join().unwrap_or_else(|_| unknown(request));
            let effects = update(&mut self.state.borrow_mut(), msg);
            self.spawn_effects(effects);
        }
    }

    pub(super) fn prepare_to_close(&self) -> bool {
        self.retry_failed_feedback();
        if let Some(done) = self.save_barrier() {
            let _ = done.recv();
        }
        // Refuse once so the reader learns what is at risk; a disk that keeps
        // failing must not trap them in the window.
        if self.state.borrow().has_deferred_deliveries() {
            self.cancel_reload_for_failed_feedback();
            return false;
        }
        if !self.feedback_write_state().1 || self.close_refused.replace(true) {
            return true;
        }
        self.cancel_reload_for_failed_feedback();
        self.resume_delivery_waiters();
        false
    }
}
