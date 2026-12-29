use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::domain::pull_request::{Distance, PullRequest};
use crate::domain::workspace::{Repo, Workspace};

use super::{AppState, Effect, Ports, Route};

pub const REFRESH_DELAY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedPullRequest {
    pub pull_request: PullRequest,
    pub distance: Option<Distance>,
}

/// What a reading found, and the branches the checkout was on. They are missing
/// when even they could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub branches: Option<Vec<String>>,
    pub result: Result<Option<LoadedPullRequest>, String>,
}

/// The workspace on screen, and the refs its listing knows at its top: when they
/// change the checkout may be on another branch, so its pull request is read again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Scope {
    root: PathBuf,
    name: String,
    refs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    scope: Option<Scope>,
    request: Option<u64>,
    loading: bool,
    open: bool,
    /// What the head on screen says of itself. In Git it is the branch, which
    /// can change without any ref moving.
    head: Option<String>,
    known: BTreeMap<Scope, Known>,
    distance: Option<Distance>,
    stale: bool,
    now: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Known {
    branches: Option<Vec<String>>,
    pull_request: PullRequest,
}

impl State {
    pub(crate) fn current(&self) -> Option<&PullRequest> {
        let known = self.known.get(self.scope.as_ref()?)?;
        Some(&known.pull_request)
    }

    pub(crate) fn distance(&self) -> Option<Distance> {
        self.distance
    }

    pub(crate) fn stale(&self) -> bool {
        self.stale
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn now(&self) -> i64 {
        self.now
    }
}

fn on_screen(state: &AppState) -> Option<(Scope, Repo, Workspace)> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    let settled = state.provisional_listing.is_none() && state.parent_reads.live_refs_known();
    if !settled || state.recovery.contains(name) {
        return None;
    }
    let repo = state.repo.ready()?.clone();
    let workspace = state
        .workspaces
        .iter()
        .find(|entry| &entry.workspace.name == name)?
        .workspace
        .clone();
    let refs = state
        .bookmarks
        .get(name)
        .and_then(|bookmarks| bookmarks.levels.last())
        .map(|level| level.refs.clone())
        .unwrap_or_default();
    let scope = Scope {
        root: repo.root.clone(),
        name: name.clone(),
        refs,
    };
    Some((scope, repo, workspace))
}

pub(super) fn reconcile(state: &mut AppState, effects: &mut Vec<Effect>) {
    let (scope, head) = on_screen(state)
        .map(|(scope, _, workspace)| (scope, workspace.head.description))
        .unzip();
    let pull = &mut state.pull_request;
    let moved = pull.head != head;
    pull.head = head;
    if pull.scope == scope {
        // jj changes it on every describe, so what is on screen stays meanwhile.
        if moved {
            effects.extend(load(state));
        }
        return;
    }
    pull.scope = scope;
    pull.open = false;
    pull.loading = false;
    pull.request = None;
    pull.distance = None;
    pull.stale = false;
    effects.extend(load(state));
}

fn load(state: &mut AppState) -> Option<Effect> {
    let (_, repo, workspace) = on_screen(state)?;
    state.next_request += 1;
    let request = state.next_request;
    state.pull_request.request = Some(request);
    state.pull_request.loading = true;
    Some(Effect::LoadPullRequest {
        request,
        repo,
        workspace,
    })
}

pub(super) fn open(state: &mut AppState, now: i64) -> Vec<Effect> {
    if state.pull_request.current().is_none() {
        return Vec::new();
    }
    state.pull_request.now = now;
    state.pull_request.open = true;
    if state.pull_request.loading {
        return Vec::new();
    }
    load(state).into_iter().collect()
}

pub(super) fn close(state: &mut AppState) {
    state.pull_request.open = false;
}

pub(super) fn due(state: &mut AppState, request: u64, now: i64) -> Vec<Effect> {
    if !state.pull_request.open || state.pull_request.request != Some(request) {
        return Vec::new();
    }
    state.pull_request.now = now;
    load(state).into_iter().collect()
}

pub(super) fn loaded(
    state: &mut AppState,
    request: u64,
    Found { branches, result }: Found,
) -> Vec<Effect> {
    let pull = &mut state.pull_request;
    if pull.request != Some(request) {
        return Vec::new();
    }
    let Some(key) = pull.scope.clone() else {
        return Vec::new();
    };
    pull.loading = false;
    match result {
        Ok(Some(loaded)) => {
            let known = Known {
                branches,
                pull_request: loaded.pull_request,
            };
            pull.known.insert(key, known);
            pull.distance = loaded.distance;
            pull.stale = false;
        }
        Ok(None) => {
            pull.known.remove(&key);
            pull.distance = None;
            pull.stale = false;
            pull.open = false;
        }
        // The one on screen belongs to a branch the checkout has left.
        Err(_)
            if branches.is_some()
                && pull
                    .known
                    .get(&key)
                    .is_some_and(|known| known.branches != branches) =>
        {
            pull.known.remove(&key);
            pull.distance = None;
            pull.stale = false;
            pull.open = false;
        }
        Err(_) => pull.stale = pull.current().is_some(),
    }
    let refresh = pull.open && pull.current().is_some_and(|pr| pr.state.is_open());
    if refresh {
        vec![Effect::RefreshPullRequest {
            request,
            delay: REFRESH_DELAY,
        }]
    } else {
        Vec::new()
    }
}

pub(super) fn find(ports: &Ports, repo: &Repo, workspace: &Workspace) -> Found {
    let branches = match ports.vcs.branches(workspace) {
        Ok(branches) => branches,
        Err(error) => {
            return Found {
                branches: None,
                result: Err(error.to_string()),
            };
        }
    };
    let loaded = |pull_request: PullRequest| {
        let distance = ports.vcs.distance(workspace, &pull_request.head).ok();
        // The checkout may have changed branch while the request was away.
        let same = ports
            .vcs
            .branches(workspace)
            .is_ok_and(|now| now == branches);
        LoadedPullRequest {
            pull_request,
            distance: distance.filter(|_| same),
        }
    };
    let result = ports
        .pull_requests
        .find(repo, &branches)
        .map(|found| found.map(loaded))
        .map_err(|error| error.to_string());
    Found {
        branches: Some(branches),
        result,
    }
}
