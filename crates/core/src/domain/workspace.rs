use std::collections::BTreeMap;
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

    pub fn is_full_object_id(&self) -> bool {
        matches!(self.0.len(), 40 | 64) && self.0.bytes().all(|byte| byte.is_ascii_hexdigit())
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

/// A commit of a checkout's history and the ones it builds on, two in a merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryCommit {
    pub commit: CommitId,
    pub description: String,
    pub parents: Vec<CommitId>,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum WorkspaceKind {
    #[default]
    Checkout,
    Bookmark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub name: String,
    pub path: PathBuf,
    pub head: Revision,
    pub is_default: bool,
    #[serde(default)]
    pub kind: WorkspaceKind,
    /// When its head was last written, in Unix seconds: the committer time,
    /// which jj moves on every snapshot of the working copy and Git on each
    /// commit. `None` when the backend could not say.
    #[serde(default)]
    pub active_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum WorkspaceKey {
    Checkout(PathBuf),
    Bookmark { path: PathBuf, name: String },
}

impl From<&Workspace> for WorkspaceKey {
    fn from(workspace: &Workspace) -> Self {
        match workspace.kind {
            WorkspaceKind::Checkout => Self::Checkout(workspace.path.clone()),
            WorkspaceKind::Bookmark => Self::Bookmark {
                path: workspace.path.clone(),
                name: workspace.name.clone(),
            },
        }
    }
}

impl Workspace {
    pub fn checkout_path(&self) -> Option<&std::path::Path> {
        (self.kind == WorkspaceKind::Checkout).then_some(self.path.as_path())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffRange {
    pub base: CommitId,
    pub head: CommitId,
}

mod parents;
pub use parents::workspace_layout;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceParent {
    pub name: String,
    pub tip: CommitId,
}

/// The stacking and bookmark levels of every workspace, from one read of the
/// repository's nodes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceLayout {
    pub parents: BTreeMap<String, WorkspaceParent>,
    pub bookmarks: BTreeMap<String, WorkspaceBookmarks>,
    /// The refs the layout was read against, taken before its nodes, so a
    /// later version tells that a bookmark or branch may have changed since.
    pub refs: Option<RefsVersion>,
}

/// A value that changes whenever a repository's bookmarks or branches may
/// have: jj's current operation, a hash of Git's local branches. Only
/// equality means anything, and only within one adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefsVersion(String);

impl RefsVersion {
    pub fn new(version: impl Into<String>) -> Self {
        Self(version.into())
    }
}

/// The bookmarked commits in a workspace's own changes, from its base up to its
/// head. `tip` is the commit the head folds into: the level it stands on
/// shows the working copy's edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceBookmarks {
    pub base: CommitId,
    pub tip: CommitId,
    pub levels: Vec<BookmarkLevel>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookmarkLevel {
    pub commit: CommitId,
    pub refs: Vec<String>,
}

impl WorkspaceBookmarks {
    /// Whether the levels show as sub-rows: a single level is the task itself.
    pub fn unfolds(&self) -> bool {
        self.levels.len() >= 2
    }

    /// Each level's `(base, head)` range: from the level below it, or the
    /// workspace base for the first one, up to the level itself.
    pub fn level_ranges(&self) -> impl Iterator<Item = (&CommitId, &CommitId)> {
        let below =
            std::iter::once(&self.base).chain(self.levels.iter().map(|level| &level.commit));
        below.zip(self.levels.iter().map(|level| &level.commit))
    }

    /// The range the level at `commit` shows: from the level below it up to
    /// the level, or up to the working copy (`None`) for the level the head
    /// folds into, so its local edits show.
    pub fn level_range(&self, commit: &CommitId) -> Option<(&CommitId, Option<&CommitId>)> {
        self.level_ranges()
            .find(|(_, head)| *head == commit)
            .map(|(base, head)| (base, self.opened_head(head)))
    }

    /// The head a level at `commit` opens on: the level itself, or the working
    /// copy (`None`) for the level the head folds into.
    pub fn opened_head<'a>(&self, commit: &'a CommitId) -> Option<&'a CommitId> {
        (*commit != self.tip).then_some(commit)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackGraph {
    pub base: CommitId,
    pub base_name: String,
    pub base_refs: Vec<String>,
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
