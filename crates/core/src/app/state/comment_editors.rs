use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use super::{
    AppState, Comment, Effect, ReviewEdit, WorkspaceReview, rebuild_draft_rows, record_review_edit,
};

const DRAFT_UNDO_WINDOW: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Buffers {
    text: BTreeMap<(String, String), String>,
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

    pub fn has_diff_buffers(&self) -> bool {
        self.text
            .keys()
            .any(|(_, place)| place.starts_with("diff:"))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DeletedDraft {
    token: u64,
    root: PathBuf,
    workspace: String,
    comment: Comment,
    index: usize,
}

pub(super) fn offer_undo(
    state: &mut AppState,
    root: PathBuf,
    workspace: String,
    comment: Comment,
    index: usize,
) -> Effect {
    state.next_request += 1;
    let token = state.next_request;
    state.deleted_draft = Some(DeletedDraft {
        token,
        root,
        workspace,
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
    let repo = state.repo.ready()?;
    (repo.root == deleted.root).then_some(deleted.token)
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
    if undo_token(state) != Some(token) {
        return Vec::new();
    }
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let Some(DeletedDraft {
        workspace,
        comment,
        index,
        ..
    }) = state.deleted_draft.take()
    else {
        return Vec::new();
    };
    let Some(entry) = state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == workspace && entry.review_error.is_none())
    else {
        return Vec::new();
    };
    if !insert(&mut entry.review, &comment, index) {
        return Vec::new();
    }
    let review = entry.review.clone();
    rebuild_draft_rows(state, &workspace, [&comment.target]);
    record_review_edit(
        state,
        &workspace,
        ReviewEdit::DraftRestored { comment, index },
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
