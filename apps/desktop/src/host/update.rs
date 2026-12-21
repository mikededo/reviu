use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use reviu_core::app::state::RestartState;

use super::{Desktop, Effect, LatestReceiver, Msg, Value, WriteStatus, lock, view};
use crate::instance::{Incoming, Installed};

impl Desktop {
    pub(crate) async fn receive_installs(&self, mut receiver: LatestReceiver<Incoming<Installed>>) {
        while let Some(incoming) = receiver.recv().await {
            let Installed { build, bundle } = incoming.request;
            self.apply(Msg::BuildInstalled { build, bundle });
            let _ = incoming.reply.send(Ok(String::new()));
        }
    }

    pub(crate) fn on_update_restart(&self, request_close: impl Fn() + 'static) {
        self.request_close.replace(Some(Box::new(request_close)));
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
            .filter(|(_, status)| *lock(status) == WriteStatus::Failed)
            .map(|(effect, _)| effect.clone())
            .collect();
        self.spawn_effects(retries, false);
    }

    fn check_update_restart(&self, discard_unsaved: bool) {
        let unsaved_settings = self
            .settings_writes
            .borrow()
            .values()
            .any(|(_, status)| *lock(status) != WriteStatus::Saved);
        self.apply(Msg::RestartForUpdate {
            unsaved_editor: matches!(self.unsaved_editors.get(), Value::Bool(true)),
            unsaved_settings,
            discard_unsaved,
        });
    }

    pub(super) fn request_update_restart(&self, discard_unsaved: bool) {
        if !self.restarting() && view::update_notice(&self.state.borrow()).is_some() {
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
        view::update_notice(&self.state.borrow())
            .filter(|notice| notice.restart == RestartState::Requested)
            .map(|notice| notice.bundle.clone())
    }

    pub(crate) fn close_requested(&self) -> bool {
        if !self.restarting() {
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
