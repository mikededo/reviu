use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use reviu_core::app::{
    state::{RestartState, Tab, UpdateNotice},
    updates,
};
use reviu_core::domain::workspace::CommitId;

use super::{Desktop, Effect, LatestReceiver, Msg, Reply, Value, WriteStatus, lock, view};
use crate::instance::{Incoming, Installed};
use crate::update::{self, Stamp};

impl Desktop {
    pub(crate) fn check_for_updates(&self, stamp: Stamp<'static>, interval: Duration) {
        if view::update_notice(&self.state.borrow()) == Some(UpdateNotice::Updating) {
            return;
        }
        let Some(check) = self.update_checks.start(Instant::now(), interval) else {
            return;
        };
        let results = self.results.clone();
        std::thread::spawn(move || {
            let _check = check;
            if let Some(remote) = update::check_remote(stamp.origin, |cmd| {
                update::check_output(cmd, update::CHECK_TIMEOUT)
            }) {
                results.push(Reply::Msg(Msg::UpdateChecked {
                    current: CommitId::new(stamp.baseline),
                    remote,
                }));
            }
        });
    }

    pub(super) fn open_update_details(&self) {
        let now = std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |time| time.as_secs() as i64);
        self.apply(Msg::UpdateDetailsRequested(now));
        if let Some(stamp) = Stamp::embedded() {
            self.check_for_updates(stamp, update::DETAILS_CHECK_INTERVAL);
        }
    }

    pub(super) fn load_update_details(&self, target: CommitId) {
        let results = self.results.clone();
        std::thread::spawn(move || {
            let commits =
                Stamp::embedded().and_then(|stamp| update::read_changelog(stamp, &target).ok());
            results.push(Reply::Msg(Msg::UpdateDetailsLoaded { target, commits }));
        });
    }

    pub(crate) fn resume_update_build(&self) {
        if let Ok(Some(lock)) = update::BuildLock::running() {
            self.apply(Msg::UpdateBuildResumed);
            self.watch_update_build(move || lock.wait_for_build().is_ok());
        }
    }

    pub(super) fn start_update_build(&self) {
        self.watch_update_build(|| update::launch_build().unwrap_or(false));
    }

    fn watch_update_build(&self, wait: impl FnOnce() -> bool + Send + 'static) {
        let results = self.results.clone();
        std::thread::spawn(move || results.push(Reply::UpdateBuildFinished(wait())));
    }

    pub(super) fn finish_update_build(&self, succeeded: bool) {
        self.apply(Msg::UpdateBuildFinished { succeeded });
        if succeeded
            && view::installed_update(&self.state.borrow()).is_none()
            && let Some(stamp) = Stamp::embedded()
        {
            self.check_for_updates(stamp, update::FOCUS_CHECK_INTERVAL);
        }
    }

    pub(super) fn open_update_log(&self) {
        std::thread::spawn(|| {
            let _ = update::open_log();
        });
    }

    pub(crate) async fn receive_installs(&self, mut receiver: LatestReceiver<Incoming<Installed>>) {
        while let Some(incoming) = receiver.recv().await {
            let Installed {
                build,
                bundle,
                commit,
            } = incoming.request;
            self.apply(Msg::BuildInstalled {
                build,
                bundle,
                commit,
            });
            let _ = incoming.reply.send(Ok(String::new()));
        }
    }

    pub(crate) fn on_request_close(&self, request_close: impl Fn() + 'static) {
        self.request_close.replace(Some(Box::new(request_close)));
    }

    pub(super) fn keep_editing(&self) {
        self.guide_rules_close_waiting.set(None);
        self.apply(Msg::KeepEditing);
    }

    /// The question stays up while a save delays the close, so no newer text is discarded.
    pub(super) fn close_anyway(&self) {
        self.request_window_close(true);
    }

    pub(super) fn request_window_close(&self, discard_text: bool) {
        self.close_discards_text.set(discard_text);
        if let Some(request_close) = self.request_close.borrow().as_ref() {
            request_close();
        }
    }

    pub(super) fn close_after_guide_rules_save(&self) {
        let state = self.state.borrow();
        let Some(discard_text) = self.guide_rules_close_waiting.get() else {
            return;
        };
        if state.repo_guide_rules_saving() {
            return;
        }
        self.guide_rules_close_waiting.set(None);
        let unsaved = state.has_unsaved_repo_guide_rules();
        drop(state);
        if unsaved {
            self.state.borrow_mut().ask_before_closing(true);
            self.publish();
        } else {
            self.request_window_close(discard_text);
        }
    }

    pub(super) fn track_settings_write(&self, effect: &Effect) -> Option<Arc<Mutex<WriteStatus>>> {
        let key = match effect {
            Effect::SaveSettings(_) => None,
            Effect::SaveGuideRules { repo, .. } => Some(repo.root.clone()),
            _ => return None,
        };
        let status = Arc::new(Mutex::new(WriteStatus::Pending));
        let mut writes = self.settings_writes.borrow_mut();
        writes.retain(|_, (_, status)| *lock(status) != WriteStatus::Saved);
        writes.insert(key, (effect.clone(), Arc::clone(&status)));
        Some(status)
    }

    fn retry_failed_settings(&self) {
        let retries = self
            .settings_writes
            .borrow()
            .values()
            .filter(|(effect, status)| {
                matches!(effect, Effect::SaveSettings(_)) && *lock(status) == WriteStatus::Failed
            })
            .map(|(effect, _)| effect.clone())
            .collect();
        self.spawn_effects(retries);
        self.apply(Msg::SaveRepoGuideRules);
    }

    fn check_update_restart(&self, discard_unsaved: bool) {
        let unsaved_settings = self
            .settings_writes
            .borrow()
            .values()
            .any(|(_, status)| *lock(status) != WriteStatus::Saved);
        self.apply(Msg::RestartForUpdate {
            unsaved_editor: self.unsaved_text() || self.settings_open.get() == Value::Bool(true),
            unsaved_settings,
            discard_unsaved,
        });
    }

    pub(super) fn request_update_restart(&self, discard_unsaved: bool) {
        if !self.restarting() && view::installed_update(&self.state.borrow()).is_some() {
            self.retry_failed_settings();
            self.check_update_restart(discard_unsaved);
            if self.restarting()
                && let Some(request_close) = self.request_close.borrow().as_ref()
            {
                request_close();
            }
        }
    }

    pub(crate) fn restarting(&self) -> bool {
        self.restart_bundle().is_some()
    }

    pub(crate) fn restart_bundle(&self) -> Option<PathBuf> {
        view::installed_update(&self.state.borrow())
            .filter(|notice| notice.restart == RestartState::Requested)
            .map(|notice| notice.bundle.clone())
    }

    pub(crate) fn reopen_after_restart(&self) -> Option<(PathBuf, Tab)> {
        updates::reopen_after_restart(&self.state.borrow())
    }

    pub(super) fn unsaved_text(&self) -> bool {
        self.unsaved_text.get() == Value::Bool(true)
    }

    pub(crate) fn close_requested(&self) -> bool {
        let discard_text = self.close_discards_text.take();
        if !self.restarting() && !discard_text {
            let asks = self
                .state
                .borrow_mut()
                .ask_before_closing(self.unsaved_text());
            if asks {
                self.publish();
                return false;
            }
        }
        if self
            .state
            .borrow_mut()
            .defer_close_for_feedback(discard_text)
        {
            self.publish();
            return false;
        }
        if !self.restarting() {
            self.apply(Msg::SaveGuideRules);
            // Rules that already failed to save go with the text the reader gave up.
            if discard_text && self.state.borrow().repo_guide_rules_save_failed() {
                return self.prepare_to_close();
            }
            self.apply(Msg::SaveRepoGuideRules);
            if self.state.borrow().repo_guide_rules_saving() {
                self.guide_rules_close_waiting.set(Some(discard_text));
                return false;
            }
            return self.prepare_to_close();
        }
        self.check_update_restart(false);
        if !self.restarting() {
            return false;
        }
        if self.prepare_to_close() && !self.feedback_write_state().1 {
            self.check_update_restart(false);
            return self.restarting();
        }
        self.apply(Msg::UpdateRestartCancelled);
        false
    }
}
