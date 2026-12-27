use std::collections::BTreeSet;
use std::sync::Arc;

use crate::domain::diff::Diff;
use crate::domain::workspace::Workspace;
use crate::ports::{PortError, Snapshot};

use super::{
    AppState, Comparison, DiffStats, Effect, Msg, NoticeKind, Route, WorkspaceIdentity,
    accept_comparison_diff, accept_task_diff, active_request, comparison_effect,
    refresh_workspaces, stats_loaded,
};
use super::{Ports, Stack, WorkspaceEntry, run_effect, update};

impl AppState {
    /// Keep a missing workspace accessible for recovery without reading its
    /// missing (or replaced) directory or delaying reads of other workspaces.
    pub fn retain_compositions(
        &mut self,
        listed: &mut Vec<WorkspaceEntry>,
        protected: impl Fn(&Workspace) -> bool,
    ) {
        self.unfiltered_listing = Some(
            listed
                .iter()
                .map(|entry| entry.workspace.name.clone())
                .collect(),
        );
        let mut missing = BTreeSet::new();
        for entry in &self.workspaces {
            let name = &entry.workspace.name;
            let protected = protected(&entry.workspace)
                || self.repo_root.as_deref().is_some_and(|root| {
                    let identity = WorkspaceIdentity::new(root, &entry.workspace);
                    self.protects_feedback(root, name)
                        || self.deferred_deliveries.contains_key(&identity)
                        || self
                            .held_notes
                            .contains_key(&(root.to_path_buf(), name.clone()))
                });
            if let Some(current) = listed.iter_mut().find(|e| e.workspace.name == *name) {
                if super::same_checkout(&current.workspace, &entry.workspace) {
                    continue;
                }
                if !protected {
                    // Reviews are keyed by name. A listing may predate the
                    // last save, but checkout data must come from the new path.
                    if entry.review_error.is_none() {
                        current.review.clone_from(&entry.review);
                    }
                    continue;
                }
                // The review file belongs to the name, so the new path can already read it.
                let repaired = (entry.review_error.is_some() && current.review_error.is_none())
                    .then(|| std::mem::take(&mut current.review));
                current.clone_from(entry);
                if let Some(review) = repaired {
                    current.review = review;
                    current.review_error = None;
                }
                missing.insert(name.clone());
                continue;
            }
            let keep_saved = !entry.review.drafts.is_empty()
                && (self.recovery.contains(name)
                    || entry.workspace.checkout_path().is_some_and(|path| {
                        listed
                            .iter()
                            .any(|e| e.workspace.checkout_path() == Some(path))
                    }));
            if !keep_saved && !protected {
                continue;
            }
            listed.push(entry.clone());
            missing.insert(name.clone());
        }
        self.stats_requests
            .retain(|name, _| !missing.contains(name));
        self.recovery = missing;
    }

    pub(super) fn update_guide_listing(&mut self, listed: &[WorkspaceEntry]) {
        self.guide_listed = self.unfiltered_listing.take().unwrap_or_else(|| {
            listed
                .iter()
                .map(|entry| entry.workspace.name.clone())
                .collect()
        });
        self.guide_listed.sort();
    }

    pub fn guide_expiry_needs_retry(&self) -> bool {
        self.guide_settle_retry || self.guide_gone_retry
    }

    pub fn background_listing(&self) -> Option<Effect> {
        if self.review_load_mark.is_some() {
            return None;
        }
        Some(Effect::PollRepo {
            cwd: self.repo.ready()?.root.clone(),
        })
    }

    /// Probe the open working copy and at most one other task per pass.
    /// A fixed comparison still has a live task in the sidebar.
    pub fn background_reads(&mut self, turn: usize) -> Vec<Effect> {
        let Some(repo) = self.repo.ready() else {
            return Vec::new();
        };
        if self.review_load_mark.is_some() {
            return Vec::new();
        }
        let mut reads = Vec::new();
        let active = self
            .open
            .as_ref()
            .filter(|open| active_request(self, open.request));
        let mut active_read = None;
        if let Some(open) = active
            && !self.recovery.contains(&open.name)
            && open.pending_comparison.is_none()
            && !matches!(open.comparison, Comparison::Range { head: Some(_), .. })
            && let Some(entry) = self
                .workspaces
                .iter()
                .find(|e| e.workspace.name == open.name)
        {
            reads.push(comparison_effect(
                open.comparison.clone(),
                open.request,
                repo.clone(),
                entry.workspace.clone(),
            ));
            reads.extend(self.background_parent_stats(repo, &entry.workspace));
            active_read = Some(&open.name);
        }

        let snapshotted = active_read.is_some();

        let mut candidates = self.workspaces.iter().filter(|entry| {
            let name = &entry.workspace.name;
            !self.recovery.contains(name)
                && !self.stats_requests.contains_key(name)
                && !active
                    .is_some_and(|open| &open.name == name && open.comparison == Comparison::Task)
        });
        let count = candidates.clone().count();
        if count > 0
            && let Some(entry) = candidates.nth(turn % count)
        {
            reads.push(Effect::LoadStats {
                repo: repo.clone(),
                workspace: entry.workspace.clone(),
                request: self.next_stats,
            });
            if active_read != Some(&entry.workspace.name) {
                reads.extend(self.background_parent_stats(repo, &entry.workspace));
            }
        }
        if !self.awaits_guide() {
            reads.extend(self.background_guide_reads(turn));
        }
        if let Some(effect) = self.request_answers_if_sent() {
            reads.push(effect);
        }
        reads.extend(super::files::background_reads(self, snapshotted));
        reads
    }

    pub fn background_stack(&self) -> Option<Effect> {
        let request = self.stack_refresh?;
        let open = self.open.as_ref()?;
        if !active_request(self, request) || self.recovery.contains(&open.name) {
            return None;
        }
        let entry = self
            .workspaces
            .iter()
            .find(|e| e.workspace.name == open.name)?;
        Some(Effect::LoadStack {
            workspace: entry.workspace.clone(),
            request,
            known: self
                .workspaces
                .iter()
                .map(|item| item.workspace.clone())
                .collect(),
        })
    }

    pub fn background_previous(&self, effect: &Effect) -> Option<Arc<Diff>> {
        match effect {
            Effect::LoadDiff {
                request, workspace, ..
            } => {
                let open = self.open.as_ref()?;
                if open.name != workspace.name
                    || open.request != *request
                    || open.comparison != Comparison::Task
                    || !matches!(&self.route, Route::Workspace { name, .. } if name == &workspace.name)
                {
                    return None;
                }
                open.diff.ready().cloned()
            }
            Effect::LoadStats { workspace, .. } => {
                let name = &workspace.name;
                if matches!(&self.route, Route::Workspace { name: route, .. } if route == name)
                    && self.open.as_ref().is_some_and(|open| {
                        &open.name == name && open.comparison == Comparison::Task
                    })
                {
                    return None;
                }
                let entry = self
                    .workspaces
                    .iter()
                    .find(|entry| entry.workspace.name == *name)?;
                if !super::same_checkout(&entry.workspace, workspace) {
                    return None;
                }
                let cached = self.cached(name)?;
                if entry.workspace.head.commit != cached.diff.range.head
                    || entry.stats.ready() != Some(&DiffStats::of(&cached.diff))
                {
                    return None;
                }
                Some(Arc::clone(&cached.diff))
            }
            _ => None,
        }
    }

    pub fn finish_background_refresh(&mut self) -> bool {
        let count = self.notice_parts.len();
        self.notice_parts
            .retain(|part| part.kind != NoticeKind::JjRefresh);
        if count == self.notice_parts.len() {
            return false;
        }
        self.sync_notice();
        true
    }

    /// Passive failures leave the last successful view in place. Reserve request
    /// IDs only when committing changes, so polling never preempts a user action.
    pub fn accept_background(&mut self, msg: Msg) -> Option<Vec<Effect>> {
        if self.review_load_mark.is_some() {
            return None;
        }
        match msg {
            Msg::BackgroundJjFailed(text) => {
                if self
                    .notice_parts
                    .iter()
                    .any(|part| part.kind == NoticeKind::JjRefresh && part.text == text)
                {
                    return None;
                }
                self.notice_parts
                    .retain(|part| part.kind != NoticeKind::JjRefresh);
                self.notice_parts.push(super::NoticePart {
                    kind: NoticeKind::JjRefresh,
                    text: text.into(),
                });
                self.sync_notice();
                Some(Vec::new())
            }
            Msg::RepoLoaded(Ok((repo, entries))) => {
                let mut effects = refresh_workspaces(self, &repo, entries)?;
                super::feedback::sync_checkout(self, &mut effects);
                // A new checkout may extend the stack even if this patch is unchanged.
                self.stack_refresh = self
                    .open
                    .as_ref()
                    .filter(|o| active_request(self, o.request) && o.diff.ready().is_some())
                    .map(|o| o.request);
                Some(effects)
            }
            Msg::StackLoaded { request, stack }
                if active_request(self, request) && self.stack_refresh == Some(request) =>
            {
                self.stack_refresh = None;
                if self.open.as_ref()?.stack == stack {
                    return None;
                }
                Some(update(self, Msg::StackLoaded { request, stack }))
            }
            Msg::DiffLoaded {
                request,
                result: Ok(diff),
            } if active_request(self, request) => {
                let open = self.open.as_mut()?;
                if open.pending_comparison.is_some()
                    || matches!(open.comparison, Comparison::Range { head: Some(_), .. })
                    || open.diff.ready().is_some_and(|old| **old == diff)
                {
                    return None;
                }
                let comparison = open.comparison.clone();
                open.stack = open.stack.take().filter(|stack| match comparison {
                    Comparison::Task => stack.matches_task(&diff.range),
                    _ => stack.checkout.as_str() == diff.range.head.checkout_id(),
                });
                self.next_request += 1;
                open.request = self.next_request;
                if self.notice.is_some() {
                    self.notice_parts
                        .retain(|part| part.kind != NoticeKind::DiffLoad);
                    self.sync_notice();
                }
                self.stack_refresh = Some(self.next_request);
                let effects = match comparison {
                    Comparison::Task => accept_task_diff(self, diff),
                    choice => accept_comparison_diff(self, diff, choice),
                };
                Some(effects)
            }
            Msg::StatsLoaded {
                workspace,
                request,
                result: Ok(diff),
            } if request == self.next_stats && !self.stats_requests.contains_key(&workspace) => {
                let entry = self
                    .workspaces
                    .iter()
                    .find(|e| e.workspace.name == workspace)?;
                if matches!(&self.route, Route::Workspace { name, .. } if name == &workspace)
                    && self
                        .open
                        .as_ref()
                        .is_some_and(|open| open.comparison == Comparison::Task)
                {
                    return None;
                }
                if entry.workspace.head.commit == diff.range.head
                    && entry.stats.ready() == Some(&DiffStats::of(&diff))
                    && self.cached(&workspace).is_none_or(|c| *c.diff == diff)
                {
                    return None;
                }
                self.next_stats += 1;
                self.stats_requests
                    .insert(workspace.clone(), self.next_stats);
                let effects = stats_loaded(self, workspace, self.next_stats, Ok(diff));
                Some(effects)
            }
            Msg::ParentStatsLoaded {
                root,
                workspace,
                request,
                result: Ok(stats),
            } => self.accept_background_parent_stats(&root, &workspace, request, stats),
            msg @ Msg::RefsVersionLoaded { .. } => {
                Some(update(self, msg)).filter(|effects| !effects.is_empty())
            }
            Msg::RepoPolled { listing, refs } => {
                let root = listing.as_ref().ok().map(|(repo, _)| repo.root.clone());
                let listed = self.accept_background(Msg::RepoLoaded(listing));
                // After the listing, whose own head changes may already read the layout.
                let polled = root.and_then(|root| {
                    self.accept_background(Msg::RefsVersionLoaded {
                        root,
                        version: refs,
                    })
                });
                match (listed, polled) {
                    (None, None) => None,
                    (listed, polled) => Some(listed.into_iter().chain(polled).flatten().collect()),
                }
            }
            Msg::AnswersLoaded {
                request,
                repo_root,
                workspace,
                result,
            } => {
                super::answers_loaded(self, request, &repo_root, &workspace, result).then(Vec::new)
            }
            msg @ (Msg::GuideLoaded { .. }
            | Msg::GuideCandidatesLoaded { .. }
            | Msg::GuideProgressLoaded { .. }) => self.accept_guide_background(msg),
            Msg::Files(msg) => super::files::accept_background(self, msg),
            _ => None,
        }
    }
}

pub(super) fn background_reply<T>(
    result: Result<T, PortError>,
    reply: impl FnOnce(Result<T, String>) -> Msg,
) -> Msg {
    if let Some(text) = result.as_ref().err().and_then(super::jj_recovery_hint) {
        return Msg::BackgroundJjFailed(text);
    }
    reply(result.map_err(super::vcs_error))
}

pub fn run_background_effect(ports: &Ports, effect: Effect) -> Option<Msg> {
    ports.run_background_effect_with_previous(effect, None)
}

impl Ports {
    pub fn run_background_effect_with_previous(
        &self,
        effect: Effect,
        previous: Option<&Diff>,
    ) -> Option<Msg> {
        let diff = |repo, workspace, snapshot| match previous {
            Some(previous) => self
                .vcs
                .diff_if_changed(repo, workspace, snapshot, previous),
            None => self.vcs.diff(repo, workspace, snapshot).map(Some),
        };
        match effect {
            Effect::LoadDiff {
                request,
                repo,
                workspace,
                snapshot,
            } => {
                let result = diff(&repo, &workspace, snapshot).transpose()?;
                Some(background_reply(result, |result| Msg::DiffLoaded {
                    request,
                    result,
                }))
            }
            Effect::LoadComparison {
                request,
                repo,
                workspace,
                base,
                head,
                snapshot,
            } => {
                let result = self
                    .vcs
                    .compare(&repo, &workspace, &base, head.as_ref(), snapshot);
                Some(background_reply(result, |result| Msg::DiffLoaded {
                    request,
                    result,
                }))
            }
            Effect::LoadStats {
                repo,
                workspace,
                request,
            } => {
                let result = diff(&repo, &workspace, Snapshot::Skip).transpose()?;
                Some(background_reply(result, |result| Msg::StatsLoaded {
                    workspace: workspace.name,
                    request,
                    result,
                }))
            }
            Effect::LoadStack {
                workspace,
                request,
                known,
            } => match self.vcs.stack_with_known(&workspace, &known) {
                Ok(graph) => Some(Msg::StackLoaded {
                    request,
                    stack: graph.and_then(Stack::from_graph),
                }),
                Err(error) => super::jj_recovery_hint(&error).map(Msg::BackgroundJjFailed),
            },
            other => Some(run_effect(self, other)),
        }
    }
}
