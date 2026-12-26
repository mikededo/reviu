use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use crate::domain::diff::Diff;
use crate::domain::review::{Anchor, AnchorState, Side};
use crate::domain::workspace::{DiffRange, RepoPath, Workspace, WorkspaceKind};

use super::{
    AppState, Comment, Comparison, Effect, ReviewEdit, WorkspaceEntry, WorkspaceIdentity,
    WorkspaceReview, make_line_anchor, rebuild_draft_rows, record_review_edit, workspace_location,
};

const DRAFT_UNDO_WINDOW: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Buffers {
    text: BTreeMap<(String, String), String>,
    parked: Vec<ParkedDiff>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffBufferPlace {
    pub range: DiffRange,
    pub path: RepoPath,
    pub lines: Option<(Side, u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParkedDiff {
    workspace: String,
    place: DiffBufferPlace,
    comparison: Option<Comparison>,
    anchor: Option<Anchor>,
    body: String,
}

pub fn workspace_identity(root: &Path, workspace: &Workspace) -> String {
    workspace_scope(root, workspace_location(workspace))
}

fn workspace_scope(root: &Path, (name, path, kind): (&str, &Path, WorkspaceKind)) -> String {
    let root: Vec<_> = root.iter().collect();
    let path: Vec<_> = path.iter().collect();
    format!("{kind:?}:{root:?}:{path:?}:{name}")
}

impl AppState {
    pub fn workspace_scope(&self, name: &str) -> Option<String> {
        let root = &self.repo.ready()?.root;
        let entry = self
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == name)?;
        Some(workspace_identity(root, &entry.workspace))
    }
}

pub fn park_diff_buffer(state: &mut AppState, workspace: &str, place: DiffBufferPlace, body: &str) {
    if body.is_empty() {
        return;
    }
    let current = state.open.as_ref().and_then(|open| {
        let diff = open.diff.ready()?;
        if state.workspace_scope(&open.name)?.as_str() != workspace || diff.range != place.range {
            return None;
        }
        let index = diff.files.iter().position(|file| file.path == place.path)?;
        Some((open.comparison.clone(), open.anchor_file(index)?))
    });
    let source = current.or_else(|| {
        let cached = state.ready_cache.iter().find(|cached| {
            workspace_scope(&cached.root, (&cached.name, &cached.path, cached.kind)) == workspace
                && cached.diff.range == place.range
        })?;
        let file = cached
            .diff
            .files
            .iter()
            .find(|file| file.path == place.path)?;
        Some((Comparison::Task, file))
    });
    let comparison = source.as_ref().map(|(comparison, _)| comparison.clone());
    let anchor = source
        .zip(place.lines)
        .and_then(|((_, file), (side, start, end))| {
            make_line_anchor(file, place.path.clone(), side, start, end)
        });
    state.comment_buffers.parked.push(ParkedDiff {
        workspace: workspace.to_owned(),
        place,
        comparison,
        anchor,
        body: body.to_owned(),
    });
}

impl Buffers {
    pub fn keep(&mut self, workspace: &str, place: &str, body: &str, original: &str) {
        let key = (workspace.to_owned(), place.to_owned());
        if body == original {
            self.text.remove(&key);
        } else {
            self.text.insert(key, body.to_owned());
        }
    }

    pub fn read(&self, workspace: &str, place: &str) -> Option<&str> {
        self.text
            .get(&(workspace.to_owned(), place.to_owned()))
            .map(String::as_str)
    }

    pub fn take(&mut self, workspace: &str, place: &str) -> Option<String> {
        self.text.remove(&(workspace.to_owned(), place.to_owned()))
    }

    pub fn read_diff(&self, workspace: &str, place: &DiffBufferPlace) -> Option<&str> {
        self.parked
            .iter()
            .find(|buffer| buffer.workspace == workspace && buffer.place == *place)
            .map(|buffer| buffer.body.as_str())
    }

    pub fn take_diff(&mut self, workspace: &str, place: &DiffBufferPlace) -> Option<String> {
        let index = self
            .parked
            .iter()
            .position(|buffer| buffer.workspace == workspace && buffer.place == *place)?;
        Some(self.parked.remove(index).body)
    }

    pub(super) fn refresh_diff(&mut self, workspace: &str, comparison: &Comparison, diff: &Diff) {
        self.parked.retain_mut(|buffer| {
            if buffer.workspace != workspace
                || buffer.place.range == diff.range
                || buffer
                    .comparison
                    .as_ref()
                    .is_some_and(|source| source != comparison)
            {
                return true;
            }
            let matches = match buffer.place.lines {
                Some(_) => buffer
                    .anchor
                    .as_ref()
                    .is_some_and(|anchor| anchor.state(diff) == AnchorState::Valid),
                None => diff.files.iter().any(|file| file.path == buffer.place.path),
            };
            if matches {
                buffer.place.range.clone_from(&diff.range);
            }
            matches
        });
    }

    pub fn has_diff_buffers(&self) -> bool {
        !self.parked.is_empty()
            || self
                .text
                .keys()
                .any(|(_, place)| place.starts_with("diff:"))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DeletedDraft {
    token: u64,
    identity: WorkspaceIdentity,
    comment: Comment,
    index: usize,
}

pub(super) fn offer_undo(
    state: &mut AppState,
    identity: WorkspaceIdentity,
    comment: Comment,
    index: usize,
) -> Effect {
    state.next_request += 1;
    let token = state.next_request;
    state.deleted_draft = Some(DeletedDraft {
        token,
        identity,
        comment,
        index,
    });
    Effect::ExpireDraftUndo {
        token,
        delay: DRAFT_UNDO_WINDOW,
    }
}

pub(super) fn undo_token(state: &AppState) -> Option<u64> {
    let deleted = state.deleted_draft.as_ref()?;
    undo_target(state, deleted).map(|_| deleted.token)
}

pub(super) fn undo_holds(state: &AppState, id: &str) -> bool {
    state
        .deleted_draft
        .as_ref()
        .is_some_and(|deleted| deleted.comment.id == id)
}

fn undo_target(state: &AppState, deleted: &DeletedDraft) -> Option<usize> {
    if state.repo.ready()?.root != deleted.identity.root {
        return None;
    }
    state.workspaces.iter().position(|entry| {
        entry.review_error.is_none() && deleted.identity.matches(&entry.workspace)
    })
}

pub(super) fn retain_checkout(state: &mut AppState, root: &Path, workspaces: &[WorkspaceEntry]) {
    if state.deleted_draft.as_ref().is_some_and(|deleted| {
        deleted.identity.root != root
            || !workspaces
                .iter()
                .any(|entry| deleted.identity.matches(&entry.workspace))
    }) {
        state.deleted_draft = None;
    }
}

pub(super) fn discard_delivered(
    state: &mut AppState,
    identity: &WorkspaceIdentity,
    was_delivered: impl FnOnce(&Comment) -> bool,
) {
    if state
        .deleted_draft
        .as_ref()
        .is_some_and(|deleted| deleted.identity == *identity && was_delivered(&deleted.comment))
    {
        state.deleted_draft = None;
    }
}

pub(super) fn expire(state: &mut AppState, token: u64) {
    if state
        .deleted_draft
        .as_ref()
        .is_some_and(|deleted| deleted.token == token)
    {
        state.deleted_draft = None;
    }
}

pub(super) fn undo(state: &mut AppState, token: u64) -> Vec<Effect> {
    let Some(target) = state
        .deleted_draft
        .as_ref()
        .filter(|deleted| deleted.token == token)
        .and_then(|deleted| undo_target(state, deleted))
    else {
        return Vec::new();
    };
    let (
        Some(repo),
        Some(DeletedDraft {
            identity,
            comment,
            index,
            ..
        }),
    ) = (state.repo.ready().cloned(), state.deleted_draft.take())
    else {
        return Vec::new();
    };
    let entry = &mut state.workspaces[target];
    let workspace = identity.name.clone();
    if !insert(&mut entry.review, &comment, index) {
        return Vec::new();
    }
    let review = entry.review.clone();
    rebuild_draft_rows(state, &workspace, [&comment.target]);
    record_review_edit(
        state,
        &workspace,
        ReviewEdit::DraftRestored {
            identity,
            comment,
            index,
        },
    );
    vec![Effect::SaveReview {
        repo,
        workspace,
        review,
    }]
}

pub(super) fn insert(review: &mut WorkspaceReview, comment: &Comment, index: usize) -> bool {
    if review.drafts.iter().any(|draft| draft.id == comment.id) {
        return false;
    }
    review
        .drafts
        .insert(index.min(review.drafts.len()), comment.clone());
    true
}
