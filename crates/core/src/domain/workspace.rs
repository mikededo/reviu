use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RepoPath(String);

impl RepoPath {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RepoPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommitId(String);

const SHORT_ID_LEN: usize = 12;
const WORKTREE_PREFIX: &str = "worktree:";
const UNBORN_HEAD: &str = "unborn";
const NO_COMMITS_LABEL: &str = "Sin commits";
const LOCAL_CHANGES_MARK: &str = "*";

impl CommitId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn checkout_id(&self) -> &str {
        match self.0.strip_prefix(WORKTREE_PREFIX) {
            Some(rest) => rest.rsplit_once(':').map_or(rest, |(head, _)| head),
            None => self.as_str(),
        }
    }

    pub fn short(&self) -> String {
        if self.0.starts_with(WORKTREE_PREFIX) {
            let head = self.checkout_id();
            if head == UNBORN_HEAD || head.is_empty() {
                return NO_COMMITS_LABEL.to_string();
            }
            return format!("{}{LOCAL_CHANGES_MARK}", shorten(head));
        }
        shorten(&self.0).to_string()
    }
}

fn shorten(value: &str) -> &str {
    let end = value
        .char_indices()
        .nth(SHORT_ID_LEN)
        .map_or(value.len(), |(index, _)| index);
    &value[..end]
}

impl fmt::Display for CommitId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChangeId(String);

impl ChangeId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ChangeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repo {
    pub root: PathBuf,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    pub commit: CommitId,
    pub change: ChangeId,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub name: String,
    pub path: PathBuf,
    pub head: Revision,
    pub is_default: bool,
    /// When its head was last written, in Unix seconds: the committer time,
    /// which jj moves on every snapshot of the working copy and Git on each
    /// commit. `None` when the backend could not say.
    #[serde(default)]
    pub active_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffRange {
    pub base: CommitId,
    pub head: CommitId,
}

mod parents;
pub use parents::workspace_parents;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceParent {
    pub name: String,
    pub tip: CommitId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackGraph {
    pub base: CommitId,
    pub base_name: String,
    pub head: CommitId,
    pub nodes: Vec<StackNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackNode {
    pub commit: CommitId,
    pub parents: Vec<CommitId>,
    pub description: String,
    pub refs: Vec<String>,
    pub workspaces: Vec<String>,
    pub empty: bool,
}
