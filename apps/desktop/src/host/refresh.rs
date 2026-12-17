use std::rc::Rc;
use std::time::{Duration, Instant};

use reviu_core::app::state::{AppState, Effect, Msg};
use reviu_core::domain::diff::Diff;
use zgx_script::{PathKey, Value};

use super::{Comparison, Desktop, RepoPath, Route, one_based_index};
use crate::model;

const MIN_PAUSE: Duration = Duration::from_secs(4);
const MAX_PAUSE: Duration = Duration::from_secs(30);

impl Desktop {
    pub(crate) async fn watch_project(self: Rc<Self>) {
        let mut turn = 0usize;
        let mut pause = MIN_PAUSE;
        loop {
            zgx::timer::sleep(pause).await;
            if self.shutting_down.get() {
                return;
            }
            let started = Instant::now();
            self.refresh_once(turn).await;
            turn = turn.wrapping_add(1);
            // Slow repositories get a longer pause. Never queue another pass.
            pause = started
                .elapsed()
                .saturating_mul(4)
                .clamp(MIN_PAUSE, MAX_PAUSE);
        }
    }

    pub(super) async fn refresh_once(&self, turn: usize) {
        if self.shutting_down.get() || self.diff_started.get().is_some() {
            return;
        }
        let Some(listing) = self.state.borrow().background_listing() else {
            return;
        };
        if !self.refresh_read(listing).await {
            return;
        }
        // Resolve paths only after removing forgotten and replaced workspaces.
        let reads = self.state.borrow().background_reads(turn);
        for effect in reads {
            // A new project can start loading while the rotating probe is in flight.
            let probe = matches!(effect, Effect::LoadStats { .. });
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
            if !current {
                return;
            }
        }
        let stack = self.state.borrow().background_stack();
        if let Some(effect) = stack {
            self.refresh_read(effect).await;
        }
    }

    /// Stop the pass if a newer foreground operation superseded this read.
    async fn refresh_read(&self, effect: Effect) -> bool {
        let generation = self.repo_generation.get();
        let project = self.project_generation.get();
        let request = self.state.borrow().next_request;
        let active = matches!(
            effect,
            Effect::LoadDiff { .. } | Effect::LoadComparison { .. }
        );
        if active && self.composer_open() {
            return true;
        }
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
        let ports = self.ports.borrow().clone();
        let (send, mut receive) = zgx::task::latest();
        std::thread::spawn(move || {
            let started = Instant::now();
            let msg = ports.run_background_effect_with_previous(effect, incremental.as_deref());
            // Drop a large unchanged patch on this worker.
            let unchanged = matches!(&msg, Some(Msg::DiffLoaded { result: Ok(diff), .. })
                if compare.as_deref() == Some(diff));
            let _ = send.send((msg.filter(|_| !unchanged), started.elapsed()));
        });
        let Some((msg, elapsed)) = receive.recv().await else {
            return false;
        };
        if self.shutting_down.get()
            || generation != self.repo_generation.get()
            || project != self.project_generation.get()
            || request != self.state.borrow().next_request
            || self.diff_started.get().is_some()
        {
            return false;
        }
        if active && self.composer_open() {
            return true;
        }
        let Some(mut msg) = msg else { return true };
        let effects =
            {
                let mut state = self.state.borrow_mut();
                if let Msg::RepoLoaded(result) = &mut msg {
                    let Ok((repo, entries)) = result else {
                        return false;
                    };
                    if state.repo.ready() != Some(repo) {
                        return false;
                    }
                    let composing = self.composing.get();
                    state.retain_compositions(entries, |name| {
                        let key = model::workspace_identity(&repo.root, name);
                        composing.field(&key).and_then(super::as_bool) == Some(true)
                            || self.review_writes.borrow().get(name).is_some_and(|status| {
                                *super::lock(status) != super::ReviewWrite::Saved
                            })
                    });
                }
                let key = previous.as_ref().map(|_| model::reading_key(&state));
                let route = state.route.clone();
                let Some(effects) = state.accept_background(msg) else {
                    return true;
                };
                self.restore_task_anchor(&state);
                if active || route != state.route {
                    self.performance.reset();
                }
                if active {
                    self.performance.record_diff(elapsed);
                    if let (Some(key), Some(diff)) = (key, previous) {
                        self.remap_refresh(&state, &key, &diff);
                    }
                }
                effects
            };
        self.publish();
        self.spawn_effects(effects, false);
        true
    }

    fn composer_open(&self) -> bool {
        let key = model::workspace_key(&self.state.borrow());
        self.composing.get().field(&key).and_then(super::as_bool) == Some(true)
    }

    pub(super) fn current_anchor(&self, state: &AppState) -> Option<(String, (RepoPath, usize))> {
        let key = model::workspace_key(state);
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
        let key = model::workspace_key(state);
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

    fn remap_refresh(&self, state: &AppState, key: &str, previous: &Diff) {
        let presentation = self.code_presentation.borrow();
        let (Some(before), Some(open)) = (presentation.as_ref(), state.open.as_ref()) else {
            return;
        };
        let positions = self.reading_rows.get();
        let Some(row) = positions.field(key).and_then(one_based_index) else {
            return;
        };
        let Some(diff) = open.diff.ready() else {
            return;
        };
        let next = open
            .rows
            .row_after_refresh(&before.rows, previous, diff, row);
        let new_key = model::reading_key(state);
        let value = next.map_or(Value::Nil, |index| Value::Num((index + 1) as f64));
        if let Ok(updated) = positions.set_path(&[PathKey::Key(new_key.as_str().into())], value) {
            self.reading_rows.set(updated);
        }
        if new_key != key
            && let Ok(updated) = self
                .reading_rows
                .get()
                .set_path(&[PathKey::Key(key.into())], Value::Nil)
        {
            self.reading_rows.set(updated);
        }
    }
}
