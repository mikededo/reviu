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
        let discard_text = self.state.borrow_mut().cancel_close_after_feedback();
        if failed {
            self.cancel_reload_for_failed_feedback();
        } else {
            self.publish();
            self.request_window_close(discard_text);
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
        let at_risk = CloseWarnings {
            failed_save: self.feedback_write_state().1,
            unsaved_receipt: self.state.borrow().has_deferred_deliveries(),
        };
        if at_risk == CloseWarnings::default() {
            return true;
        }
        if !(at_risk.unsaved_receipt && self.restarting()) {
            let warned = self.close_refused.get();
            self.close_refused.set(warned.with(at_risk));
            if warned.covers(at_risk) {
                return true;
            }
        }
        self.cancel_reload_for_failed_feedback();
        self.resume_delivery_waiters();
        false
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct CloseWarnings {
    failed_save: bool,
    unsaved_receipt: bool,
}

impl CloseWarnings {
    fn with(self, other: Self) -> Self {
        Self {
            failed_save: self.failed_save || other.failed_save,
            unsaved_receipt: self.unsaved_receipt || other.unsaved_receipt,
        }
    }

    fn covers(self, at_risk: Self) -> bool {
        (self.failed_save || !at_risk.failed_save)
            && (self.unsaved_receipt || !at_risk.unsaved_receipt)
    }
}

#[cfg(test)]
mod close_warning_tests {
    use super::CloseWarnings;

    #[test]
    fn a_warning_about_a_failed_save_does_not_cover_a_later_unsaved_receipt() {
        let failed_save = CloseWarnings {
            failed_save: true,
            unsaved_receipt: false,
        };
        let unsaved_receipt = CloseWarnings {
            failed_save: false,
            unsaved_receipt: true,
        };
        let warned = CloseWarnings::default().with(failed_save);

        assert!(warned.covers(failed_save));
        assert!(!warned.covers(unsaved_receipt));
        assert!(warned.with(unsaved_receipt).covers(unsaved_receipt));
    }
}
