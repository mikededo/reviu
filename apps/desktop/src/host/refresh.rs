use std::future::{Future, poll_fn};
use std::pin::pin;
use std::rc::Rc;
use std::task::Poll;
use std::time::{Duration, Instant};

use zgx::task::LatestReceiver;

use reviu_core::app::state::{AppState, Effect, Msg};
use zgx_script::{PathKey, Value};

use super::{Comparison, Desktop, RepoPath, Route, one_based_index};

fn split_open_diff(mut reads: Vec<Effect>) -> (Option<Effect>, Vec<Effect>) {
    let index = reads.iter().position(|effect| {
        matches!(
            effect,
            Effect::LoadDiff { .. } | Effect::LoadComparison { .. }
        )
    });
    let open = index.map(|index| reads.remove(index));
    (open, reads)
}
use crate::model;

const GUIDE_PAUSE: Duration = Duration::from_secs(4);
const MIN_PAUSE: Duration = Duration::from_secs(4);
const MAX_PAUSE: Duration = Duration::from_secs(30);
const EXPIRY_INTERVAL: Duration = Duration::from_secs(60 * 60);
const EXPIRY_RETRY_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq)]
enum RefreshRead {
    Complete,
    Incomplete,
    Stop,
}

async fn wait_for_refresh(touches: &mut LatestReceiver<()>, ended: Instant, pause: Duration) {
    let early = {
        let mut timer = pin!(zgx::timer::sleep_until(ended + pause));
        let mut touched = pin!(touches.recv());
        poll_fn(|cx| {
            if matches!(touched.as_mut().poll(cx), Poll::Ready(Some(()))) {
                return Poll::Ready(true);
            }
            timer.as_mut().poll(cx).map(|()| false)
        })
        .await
    };
    if early {
        zgx::timer::sleep_until(ended + MIN_PAUSE).await;
        let mut coalesced = pin!(touches.recv());
        poll_fn(|cx| {
            let _ = coalesced.as_mut().poll(cx);
            Poll::Ready(())
        })
        .await;
    }
}

impl Desktop {
    fn ensure_watch(&self) {
        let path = {
            let state = self.state.borrow();
            let super::Route::Workspace { name, .. } = &state.route else {
                self.workspace_watch.borrow_mut().take();
                return;
            };
            state
                .workspaces
                .iter()
                .find(|entry| &entry.workspace.name == name)
                .and_then(|entry| {
                    entry
                        .workspace
                        .checkout_path()
                        .map(std::path::Path::to_path_buf)
                })
        };
        let Some(path) = path else {
            self.workspace_watch.borrow_mut().take();
            return;
        };
        if self
            .workspace_watch
            .borrow()
            .as_ref()
            .is_some_and(|watch| watch.path() == path)
        {
            return;
        }
        *self.workspace_watch.borrow_mut() =
            super::watch::WorkspaceWatch::start(path, self.touched.clone());
    }

    pub(crate) async fn watch_project(self: Rc<Self>) {
        let mut turn = 0usize;
        let mut pause = MIN_PAUSE;
        let Some(mut touches) = self.touches.take() else {
            return;
        };
        let mut ended = zgx::clock::now();
        let mut last_expiry = ended;
        let mut last_retry = last_expiry;
        loop {
            self.ensure_watch();
            wait_for_refresh(&mut touches, ended, pause).await;
            if self.shutting_down.get() {
                return;
            }
            let started = zgx::clock::now();
            let hourly = started.duration_since(last_expiry) >= EXPIRY_INTERVAL;
            if hourly {
                last_expiry = started;
            }
            if hourly
                || (started.duration_since(last_retry) >= EXPIRY_RETRY_INTERVAL
                    && self.state.borrow().guide_expiry_needs_retry())
            {
                last_retry = started;
                self.apply(Msg::CheckGuideExpiry { hourly });
            }
            self.refresh_once(turn).await;
            turn = turn.wrapping_add(1);
            // Slow repositories get a longer pause. Never queue another pass.
            ended = zgx::clock::now();
            pause = (ended - started)
                .saturating_mul(4)
                .clamp(MIN_PAUSE, MAX_PAUSE);
        }
    }

    /// The project's pass slows down with the repository: follow an awaited guide apart.
    pub(crate) async fn watch_guide(self: Rc<Self>) {
        let mut turn = 0usize;
        loop {
            zgx::timer::sleep(GUIDE_PAUSE).await;
            if self.shutting_down.get() {
                return;
            }
            turn = if self.state.borrow().awaits_guide() {
                self.watch_guide_once(turn).await;
                turn.wrapping_add(1)
            } else {
                0
            };
        }
    }

    pub(super) async fn watch_guide_once(&self, turn: usize) {
        if self.diff_started.get().is_some() {
            return;
        }
        let reads = self.state.borrow_mut().background_guide_reads(turn);
        for effect in reads {
            if self.refresh_read(effect).await == RefreshRead::Stop {
                return;
            }
        }
    }

    pub(super) async fn refresh_once(&self, turn: usize) {
        if self.shutting_down.get() || self.diff_started.get().is_some() {
            return;
        }
        // The open diff is what the reader is waiting on. The listing can follow it.
        let reads = self.state.borrow_mut().background_reads(turn);
        let (open_diff, reads) = split_open_diff(reads);
        let mut complete = true;
        if let Some(effect) = open_diff {
            match self.refresh_read(effect).await {
                RefreshRead::Stop => return,
                RefreshRead::Incomplete => complete = false,
                RefreshRead::Complete => {}
            }
        }
        let Some(listing) = self.state.borrow().background_listing() else {
            return;
        };
        if self.refresh_read(listing).await == RefreshRead::Stop {
            return;
        }
        for effect in reads {
            // A new project can start loading while the rotating probe is in flight.
            let probe = matches!(
                effect,
                Effect::LoadStats { .. }
                    | Effect::LoadParentStats { .. }
                    | Effect::LoadLevelStats { .. }
            );
            if probe {
                let mut fanout = self.stats_fanout.borrow_mut();
                if fanout.active >= super::STATS_FANOUT_WORKERS {
                    continue;
                }
                fanout.active += 1;
            }
            let current = self.refresh_read(effect).await;
            if probe {
                self.stats_fanout.borrow_mut().active -= 1;
                self.pump_stats_fanout();
            }
            match current {
                RefreshRead::Stop => return,
                RefreshRead::Incomplete => complete = false,
                RefreshRead::Complete => {}
            }
        }
        let stack = self.state.borrow().background_stack();
        if let Some(effect) = stack {
            complete &= self.refresh_read(effect).await == RefreshRead::Complete;
        }
        if complete && self.state.borrow_mut().finish_background_refresh() {
            self.publish();
        }
    }

    /// Stop the pass if a newer foreground operation superseded this read.
    async fn refresh_read(&self, effect: Effect) -> RefreshRead {
        let generation = self
            .repo_generation
            .load(std::sync::atomic::Ordering::SeqCst);
        let project = self.project_generation.get();
        let request = self.state.borrow().next_request;
        let files = match &effect {
            Effect::ListFiles { workspace, .. } | Effect::ReadFile { workspace, .. } => {
                let state = self.state.borrow();
                if workspace.checkout_path().is_none()
                    && !state
                        .workspaces
                        .iter()
                        .any(|entry| entry.workspace == *workspace)
                {
                    // The bookmark left the list: nothing is left to read.
                    return RefreshRead::Complete;
                }
                Some(state.file_request_mark())
            }
            _ => None,
        };
        // A foreground read already in flight may finish first: this one would then be older.
        if files.is_some() && self.state.borrow().file_reads_pending() {
            return RefreshRead::Incomplete;
        }
        let snapshots = matches!(
            effect,
            Effect::ListFiles {
                snapshot: reviu_core::ports::Snapshot::Refresh,
                ..
            }
        );
        if snapshots && self.composer_open() {
            return RefreshRead::Incomplete;
        }
        let active = matches!(
            effect,
            Effect::LoadDiff { .. } | Effect::LoadComparison { .. }
        );
        if active && self.composer_open() {
            return RefreshRead::Incomplete;
        }
        // A listing read while a review was being saved can hold it as it was before.
        // Only an unreadable review takes what a listing says.
        let write_seq = self.feedback_seq.load(std::sync::atomic::Ordering::SeqCst);
        let crosses_write =
            matches!(effect, Effect::PollRepo { .. }).then(|| self.feedback_write_state().0);
        let previous = active
            .then(|| {
                self.state
                    .borrow()
                    .open
                    .as_ref()
                    .and_then(|o| o.diff.ready().cloned())
            })
            .flatten();
        let compare = previous.clone();
        let incremental = self.state.borrow().background_previous(&effect);
        let ports = if let Effect::LoadParentStats { repo, .. }
        | Effect::LoadLevelStats { repo, .. } = &effect
        {
            self.project_ports(self.project_vcs(&repo.root))
        } else {
            self.ports.borrow().clone()
        };
        let (send, mut receive) = zgx::task::latest();
        std::thread::spawn(move || {
            let msg = ports.run_background_effect_with_previous(effect, incremental.as_deref());
            // Drop a large unchanged patch on this worker.
            let unchanged = matches!(&msg, Some(Msg::DiffLoaded { result: Ok(diff), .. })
                if compare.as_deref() == Some(diff));
            let _ = send.send(msg.filter(|_| !unchanged));
        });
        let Some(msg) = receive.recv().await else {
            return RefreshRead::Stop;
        };
        if self.shutting_down.get()
            || generation
                != self
                    .repo_generation
                    .load(std::sync::atomic::Ordering::SeqCst)
            || project != self.project_generation.get()
            || request != self.state.borrow().next_request
            || self.diff_started.get().is_some()
        {
            return RefreshRead::Stop;
        }
        if active && self.composer_open() {
            return RefreshRead::Incomplete;
        }
        // A file opened or reloaded since: its own read is newer than this one.
        if files.is_some_and(|mark| mark != self.state.borrow().file_request_mark()) {
            return RefreshRead::Incomplete;
        }
        let Some(msg) = msg else {
            return RefreshRead::Complete;
        };
        if let Some(writing) = crosses_write
            && self.state.borrow().any_review_locked()
            && (writing || write_seq != self.feedback_seq.load(std::sync::atomic::Ordering::SeqCst))
        {
            return RefreshRead::Incomplete;
        }
        let incomplete = matches!(
            &msg,
            Msg::DiffLoaded { result: Err(_), .. } | Msg::StatsLoaded { result: Err(_), .. }
        );
        if !self.runtime.batch(|| self.apply_background(msg)) {
            RefreshRead::Stop
        } else if incomplete {
            RefreshRead::Incomplete
        } else {
            RefreshRead::Complete
        }
    }

    pub(super) fn apply_background(&self, mut msg: Msg) -> bool {
        let continue_pass = !matches!(msg, Msg::BackgroundJjFailed(_));
        let effects = {
            let mut state = self.state.borrow_mut();
            let mut repaired = std::collections::BTreeSet::new();
            if let Msg::RepoLoaded(result)
            | Msg::RepoPolled {
                listing: result, ..
            } = &mut msg
            {
                let Ok((repo, entries)) = result else {
                    return false;
                };
                if state.repo.ready() != Some(repo) {
                    return false;
                }
                state.retain_compositions(entries, |workspace| {
                    self.protects_workspace(&repo.root, workspace)
                });
                repaired = self.merge_repaired_reviews(&state, repo, entries);
            }
            let Some(mut effects) =
                self.reduce_at_reading_row(&mut state, msg, None, AppState::accept_background)
            else {
                return continue_pass;
            };
            super::extend_repaired_review_saves(&state, repaired, &mut effects);
            self.restore_task_anchor(&state);
            effects
        };
        self.publish();
        self.spawn_effects(effects);
        self.await_feedback_close();
        continue_pass
    }

    fn composer_open(&self) -> bool {
        let key = model::workspace_key(&self.state.borrow());
        self.composing.get().field(&key).and_then(super::as_bool) == Some(true)
    }

    pub(super) fn current_anchor(&self, state: &AppState) -> Option<(String, (RepoPath, usize))> {
        let key = model::reading_key(state);
        let row = self
            .reading_rows
            .get()
            .field(&key)
            .and_then(one_based_index)?;
        let open = state.open.as_ref()?;
        Some((key, open.rows.reading_anchor(open.diff.ready()?, row)?))
    }

    // Settings and patches may change while this task is off screen. Resolve
    // against the final projection, never an intermediate set of hidden files.
    pub(super) fn restore_task_anchor(&self, state: &AppState) {
        if self.reading_anchors.borrow().is_empty() || state.route == Route::Home {
            return;
        }
        let Some(open) = state
            .open
            .as_ref()
            .filter(|o| o.comparison == Comparison::Task)
        else {
            return;
        };
        let Some(diff) = open.diff.ready() else {
            return;
        };
        let key = model::reading_key(state);
        let Some((path, offset)) = self.reading_anchors.borrow_mut().remove(&key) else {
            return;
        };
        let row = open.rows.row_for_anchor(diff, &path, offset);
        let value = row.map_or(Value::Nil, |index| Value::Num((index + 1) as f64));
        if let Ok(updated) = self
            .reading_rows
            .get()
            .set_path(&[PathKey::Key(key.into())], value)
        {
            self.reading_rows.set(updated);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touches_wait_at_least_the_minimum_between_passes_but_wake_a_quiet_watch() {
        let clock = zgx::clock::VirtualClock::new();
        let (send, mut receive) = zgx::task::latest();
        let times = Rc::new(std::cell::RefCell::new(Vec::new()));
        let record = times.clone();
        let mut executor = zgx::task::LocalExecutor::default();
        executor.spawn(async move {
            let mut ended = zgx::clock::now();
            for _ in 0..3 {
                wait_for_refresh(&mut receive, ended, MAX_PAUSE).await;
                record.borrow_mut().push(zgx::clock::now());
                ended = zgx::clock::now();
            }
        });
        executor.tick();
        for millis in (250..=8000).step_by(250) {
            let elapsed = Duration::from_millis(millis);
            clock.advance(elapsed, || {
                executor.tick();
            });
            if elapsed < 2 * MIN_PAUSE {
                send.send(());
                executor.tick();
            }
            assert_eq!(times.borrow().len(), (millis / 4000) as usize);
        }
        assert_eq!(
            &*times.borrow(),
            &[clock.start() + MIN_PAUSE, clock.start() + 2 * MIN_PAUSE]
        );

        let quiet_edit = 3 * MIN_PAUSE + Duration::from_secs(1);
        clock.advance(quiet_edit, || {
            executor.tick();
        });
        assert_eq!(times.borrow().len(), 2);
        send.send(());
        executor.tick();
        assert_eq!(times.borrow()[2], clock.start() + quiet_edit);
    }
}
