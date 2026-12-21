use std::path::PathBuf;

use super::{
    AppState, Comparison, Effect, Load, NoticeKind, Route, Tab, initial_comparison,
    open_workspace_with_comparison, projects, reduce, start_repo_load,
};
use crate::app::state::Msg;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutRequest {
    pub id: u64,
    pub path: PathBuf,
    pub tab: Tab,
    pub fresh_parents: bool,
}

/// What became of a `CheckoutRequest`, so whoever sent it can tell an agent
/// why a workspace did not open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckoutOutcome {
    Opened {
        workspace: String,
    },
    NotFound {
        root: PathBuf,
        listed: Vec<(String, PathBuf)>,
    },
    Cancelled,
    ListingFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingCheckout {
    request: CheckoutRequest,
    relisted: bool,
    waiting_for_parents: bool,
}

const NOT_FOUND: &str = "No se encontró ese workspace en el proyecto";

pub(super) fn open_checkout(state: &mut AppState, request: CheckoutRequest) -> Vec<Effect> {
    cancel(state);
    state.clear_pending_open();
    state.pending_checkout = Some(PendingCheckout {
        request,
        relisted: false,
        waiting_for_parents: false,
    });
    resolve(state)
}

/// Opens the pending checkout once the workspaces are listed. A checkout the
/// listing does not have yet, such as a workspace created after the last
/// discovery pass, gets one fresh listing before Reviu gives up.
pub(super) fn resolve(state: &mut AppState) -> Vec<Effect> {
    if waiting_for_parents(state) {
        return Vec::new();
    }
    let repo = match &state.repo {
        Load::Ready(repo) => repo.clone(),
        Load::Failed(text) => {
            let text = text.clone();
            finish(state, CheckoutOutcome::ListingFailed(text));
            return Vec::new();
        }
        Load::Idle | Load::Loading => return Vec::new(),
    };
    let Some(pending) = state.pending_checkout.take() else {
        return Vec::new();
    };
    if let Some(name) = workspace_holding(state, &pending.request) {
        if pending.request.fresh_parents {
            state.pending_checkout = Some(PendingCheckout {
                waiting_for_parents: true,
                ..pending
            });
            return vec![projects::wait_for_checkout_parents(state, &repo, name)];
        }
        let comparison = initial_comparison(state.parents.get(&name));
        return show(state, pending.request, name, comparison);
    }
    if pending.relisted {
        not_found(state, pending.request.id, repo.root);
        return Vec::new();
    }
    state.pending_checkout = Some(PendingCheckout {
        relisted: true,
        ..pending
    });
    start_repo_load(state, repo.root)
}

fn waiting_for_parents(state: &AppState) -> bool {
    state
        .pending_checkout
        .as_ref()
        .is_some_and(|pending| pending.waiting_for_parents)
}

pub(super) fn cancel_parent_wait(state: &mut AppState) {
    if waiting_for_parents(state) {
        cancel(state);
    }
}

pub(super) fn parents_ready(
    state: &mut AppState,
    name: &str,
    comparison: &Comparison,
) -> Option<Vec<Effect>> {
    if !waiting_for_parents(state) {
        return None;
    }
    let root = state.repo.ready()?.root.clone();
    let pending = state.pending_checkout.take()?;
    if workspace_holding(state, &pending.request).as_deref() == Some(name) {
        Some(show(
            state,
            pending.request,
            name.to_string(),
            comparison.clone(),
        ))
    } else {
        not_found(state, pending.request.id, root);
        Some(Vec::new())
    }
}

fn not_found(state: &mut AppState, id: u64, root: PathBuf) {
    state.set_notice(NoticeKind::Checkout, NOT_FOUND);
    let listed = state
        .workspaces
        .iter()
        .filter(|entry| !state.recovery.contains(&entry.workspace.name))
        .filter_map(|entry| {
            Some((
                entry.workspace.name.clone(),
                entry.workspace.checkout_path()?.to_path_buf(),
            ))
        })
        .collect();
    state
        .checkout_outcomes
        .push((id, CheckoutOutcome::NotFound { root, listed }));
}

pub(super) fn cancel(state: &mut AppState) {
    finish(state, CheckoutOutcome::Cancelled);
}

pub(super) fn listing_failed(state: &mut AppState, text: &str) {
    finish(state, CheckoutOutcome::ListingFailed(text.to_string()));
}

fn finish(state: &mut AppState, outcome: CheckoutOutcome) {
    if let Some(pending) = state.pending_checkout.take() {
        state.checkout_outcomes.push((pending.request.id, outcome));
    }
}

fn workspace_holding(state: &AppState, request: &CheckoutRequest) -> Option<String> {
    state
        .workspaces
        .iter()
        .filter(|entry| !state.recovery.contains(&entry.workspace.name))
        .filter_map(|entry| Some((entry.workspace.checkout_path()?, &entry.workspace.name)))
        .filter(|(path, _)| request.path.starts_with(path))
        .max_by_key(|(path, _)| path.components().count())
        .map(|(_, name)| name.clone())
}

fn show(
    state: &mut AppState,
    request: CheckoutRequest,
    name: String,
    comparison: Comparison,
) -> Vec<Effect> {
    let already_open = matches!(&state.route, Route::Workspace { name: open, .. } if open == &name);
    let mut effects = if already_open {
        Vec::new()
    } else {
        open_workspace_with_comparison(state, name.clone(), comparison)
    };
    effects.extend(reduce(state, Msg::SetTab(request.tab)));
    state
        .checkout_outcomes
        .push((request.id, CheckoutOutcome::Opened { workspace: name }));
    effects
}
