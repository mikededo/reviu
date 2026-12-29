use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use thiserror::Error;

use crate::domain::config::Config;
use crate::domain::diff::Diff;
use crate::domain::files::{FileBlame, FileContent};
use crate::domain::guide::Guide;
use crate::domain::pull_request::{Distance, PullRequest};
use crate::domain::review::{FeedbackAnswer, WorkspaceReview};
use crate::domain::settings::Settings;
use crate::domain::workspace::{
    CommitId, HistoryCommit, RefsVersion, Repo, RepoPath, StackGraph, Workspace, WorkspaceLayout,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Snapshot {
    Refresh,
    Skip,
}

#[derive(Debug, Error)]
pub enum PortError {
    #[error("not a repository: {}", .0.display())]
    NotARepo(PathBuf),
    #[error("command failed: {command}\n{stderr}")]
    CommandFailed { command: String, stderr: String },
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("invalid data: {0}")]
    InvalidData(String),
    #[error("jj has divergent operation heads")]
    JjDivergentOperations,
    #[error("the jj working copy is stale")]
    JjStaleWorkingCopy,
    #[error("another jj command holds the working copy")]
    JjWorkingCopyBusy,
    #[error("the thread is waiting for user input")]
    ThreadAwaitingUser,
    #[error("the message was used as an answer to a thread question")]
    ThreadAnswered,
    #[error("unknown or resolved sent comment")]
    UnknownSentComment,
    #[error("thread delivery could not be confirmed")]
    ThreadDeliveryUnknown,
}

pub enum DiffTarget<'a> {
    Task,
    Compare {
        base: &'a CommitId,
        head: Option<&'a CommitId>,
    },
}

/// Names one file's content, the same wherever that content is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContentId(pub u128);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub path: RepoPath,
    /// `None` when the content is only on disk.
    pub content: Option<ContentId>,
}

/// The files of one version of the code, to read many of them from several
/// threads without holding the repository.
pub trait SourceTree: Send + Sync {
    /// Sorted by path.
    fn files(&self) -> &[SourceFile];
    /// One per thread.
    fn reader(&self) -> Result<Box<dyn SourceReader + '_>, PortError>;
}

pub trait SourceReader {
    /// The bytes of `files()[index]`, or `None` when it is gone or past
    /// `MAX_FILE_BYTES`.
    fn read(&mut self, index: usize) -> Result<Option<&[u8]>, PortError>;
}

pub trait Vcs: Send + Sync {
    fn repo(&self, cwd: &Path) -> Result<Repo, PortError>;
    fn checkout_root(&self, cwd: &Path) -> Result<PathBuf, PortError> {
        Err(PortError::NotARepo(cwd.to_path_buf()))
    }
    fn workspaces(&self, repo: &Repo) -> Result<Vec<Workspace>, PortError>;
    fn workspace_layout(&self, _repo: &Repo) -> Result<WorkspaceLayout, PortError> {
        Ok(WorkspaceLayout::default())
    }
    /// A cheap read, taken on every pass, that tells whether the layout's
    /// bookmarks or branches may have changed. `None` when the adapter cannot
    /// tell, so only a change of heads reads the layout again.
    fn refs_version(&self, _repo: &Repo) -> Result<Option<RefsVersion>, PortError> {
        Ok(None)
    }
    fn diff(&self, repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError>;
    fn open_diff(
        &self,
        repo: &Repo,
        ws: &Workspace,
        target: DiffTarget<'_>,
        snapshot: Snapshot,
        _preview: &mut dyn FnMut(Diff),
    ) -> Result<Diff, PortError> {
        match target {
            DiffTarget::Task => self.diff(repo, ws, snapshot),
            DiffTarget::Compare { base, head } => self.compare(repo, ws, base, head, snapshot),
        }
    }
    fn diff_if_changed(
        &self,
        repo: &Repo,
        ws: &Workspace,
        snapshot: Snapshot,
        previous: &Diff,
    ) -> Result<Option<Diff>, PortError> {
        let diff = self.diff(repo, ws, snapshot)?;
        Ok((diff != *previous).then_some(diff))
    }
    fn file_at(
        &self,
        _ws: &Workspace,
        _revision: &CommitId,
        _path: &RepoPath,
    ) -> Result<String, PortError> {
        Err(PortError::InvalidData("file content unavailable".into()))
    }
    fn list_files(&self, _ws: &Workspace, _snapshot: Snapshot) -> Result<Vec<RepoPath>, PortError> {
        Err(PortError::InvalidData("file listing unavailable".into()))
    }
    fn read_file(&self, _ws: &Workspace, _path: &RepoPath) -> Result<FileContent, PortError> {
        Err(PortError::InvalidData("file content unavailable".into()))
    }
    /// The regular files of `revision` whose path is `wanted`. `revision` is a
    /// side of a diff's range, so it can be a checkout with local changes.
    fn source_tree(
        &self,
        _ws: &Workspace,
        _revision: &CommitId,
        _wanted: &dyn Fn(&str) -> bool,
    ) -> Result<Arc<dyn SourceTree>, PortError> {
        Err(PortError::InvalidData("source tree unavailable".into()))
    }
    fn blame(
        &self,
        _ws: &Workspace,
        _path: &RepoPath,
        _text: &str,
    ) -> Result<FileBlame, PortError> {
        Err(PortError::InvalidData("blame unavailable".into()))
    }
    fn stack_graph(&self, _ws: &Workspace) -> Result<Option<StackGraph>, PortError> {
        Ok(None)
    }
    /// The branches a pull request of this checkout would come from. Empty when
    /// it is on none, or on the trunk.
    fn branches(&self, _ws: &Workspace) -> Result<Vec<String>, PortError> {
        Ok(Vec::new())
    }
    fn distance(&self, _ws: &Workspace, _published: &CommitId) -> Result<Distance, PortError> {
        Err(PortError::InvalidData("distance unavailable".into()))
    }
    /// `known` is the workspace list the app already holds. An empty slice
    /// means the adapter should list them itself.
    fn stack_with_known(
        &self,
        ws: &Workspace,
        known: &[Workspace],
    ) -> Result<Option<StackGraph>, PortError> {
        let _ = known;
        self.stack_graph(ws)
    }
    fn list_revisions(&self, _ws: &Workspace) -> Result<Vec<HistoryCommit>, PortError> {
        Err(PortError::InvalidData(
            "revision listing unavailable".into(),
        ))
    }
    fn compare(
        &self,
        _repo: &Repo,
        _ws: &Workspace,
        _base: &CommitId,
        _head: Option<&CommitId>,
        _snapshot: Snapshot,
    ) -> Result<Diff, PortError> {
        Err(PortError::InvalidData(
            "revision comparison unavailable".into(),
        ))
    }
}

pub trait ReviewStore: Send + Sync {
    fn handoff_thread(&self, _repo: &Repo, _checkout: &Path) -> Result<Option<String>, PortError> {
        Ok(None)
    }
    fn load(&self, repo: &Repo, workspace: &str) -> Result<WorkspaceReview, PortError>;
    fn save(&self, repo: &Repo, workspace: &str, review: &WorkspaceReview)
    -> Result<(), PortError>;
}

pub trait AnswerStore: Send + Sync {
    fn load(
        &self,
        _repo: &Repo,
        _workspace: &str,
    ) -> Result<BTreeMap<String, FeedbackAnswer>, PortError> {
        Ok(BTreeMap::new())
    }
    /// Store one answer after dropping any whose comment left the review; one written while its comment is resolved is harmless and pruned next.
    fn reply(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _id: &str,
        _answer: &FeedbackAnswer,
    ) -> Result<(), PortError> {
        Ok(())
    }
}

pub trait GuideStore: Send + Sync {
    fn load(&self, repo: &Repo, workspace: &str) -> Result<Option<Guide>, PortError>;
    /// Copy the images, whose `file` is an absolute path, and replace the stored
    /// guide. On failure the previous guide stays as it was.
    fn save(&self, repo: &Repo, workspace: &str, guide: &Guide) -> Result<(), PortError>;
    /// The titles of the stops of a guide being written, to show while waiting for it.
    /// Saving the guide removes them. Empty when unknown.
    fn plan(&self, _repo: &Repo, _workspace: &str) -> Result<Vec<String>, PortError> {
        Ok(Vec::new())
    }
    fn save_plan(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _stops: &[String],
    ) -> Result<(), PortError> {
        Ok(())
    }
    /// Where a stored guide's `GuideImage::file` is relative to.
    fn images_dir(&self, repo: &Repo, workspace: &str) -> PathBuf;
    /// Start or stop the countdown for this head. Only call `verify_finished`
    /// if deletion is due, with the guide locked. Zero days never deletes.
    fn settle(
        &self,
        repo: &Repo,
        workspace: &str,
        reviewed_head: Option<&CommitId>,
        days: u32,
        verify_finished: &dyn Fn(&CommitId) -> Result<bool, PortError>,
    ) -> Result<bool, PortError>;
    /// Maintain a separate countdown for absences. Recheck the live names only
    /// if deletion is due.
    fn settle_gone(
        &self,
        repo: &Repo,
        live: &[String],
        days: u32,
        verify_live: &dyn Fn() -> Result<Vec<String>, PortError>,
    ) -> Result<(), PortError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadInfo {
    pub id: String,
    pub title: String,
    pub working: bool,
    pub awaiting_user: bool,
    pub url: String,
    /// RFC 3339 in UTC, with consistent precision for ordering by text. Empty if unknown.
    pub updated_at: String,
    /// The thread runs in this very workspace, not just in the same repository.
    pub here: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadMessage {
    pub from_user: bool,
    pub text: String,
    /// The turn it belongs to, if known: a message and what the agent says about it share it.
    pub turn: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ThreadCandidates {
    pub available: Vec<ThreadInfo>,
    pub settled: Vec<String>,
}
pub trait Threads: Send + Sync {
    fn for_workspace(&self, workspace_path: &Path) -> Result<Vec<ThreadInfo>, PortError>;
    /// Threads of the repository a reader can write to, never another agent's helpers:
    /// this workspace's first, then the rest, each most recent first.
    fn candidates(&self, repo: &Repo, workspace_path: &Path) -> Result<Vec<ThreadInfo>, PortError>;
    /// The thread's latest messages, oldest first. A turn in progress has the ones said so far.
    fn messages(&self, _thread_id: &str) -> Result<Vec<ThreadMessage>, PortError> {
        Ok(Vec::new())
    }
    fn feedback_candidates(
        &self,
        repo: &Repo,
        workspace_path: &Path,
    ) -> Result<ThreadCandidates, PortError> {
        Ok(ThreadCandidates {
            available: self.candidates(repo, workspace_path)?,
            settled: Vec::new(),
        })
    }
    /// Send without interrupting work. Check for pending user input
    /// immediately before sending; if detected, return `ThreadAwaitingUser` without sending.
    fn send(&self, thread_id: &str, message: &str) -> Result<(), PortError>;
    /// Start a thread in the repository's project. Once it has the message this succeeds,
    /// even if its url cannot be read.
    fn start(&self, repo: &Repo, title: &str, message: &str) -> Result<ThreadInfo, PortError>;
}

pub trait PullRequests: Send + Sync {
    fn find(&self, repo: &Repo, branches: &[String]) -> Result<Option<PullRequest>, PortError>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NoPullRequests;

impl PullRequests for NoPullRequests {
    fn find(&self, _repo: &Repo, _branches: &[String]) -> Result<Option<PullRequest>, PortError> {
        Ok(None)
    }
}

pub trait ConfigStore: Send + Sync {
    fn load(&self) -> Result<Config, PortError>;
    fn add_project(&self, path: &Path) -> Result<(), PortError>;
    fn remove_project(&self, path: &Path) -> Result<(), PortError>;
    fn seed_projects(&self, paths: &[PathBuf]) -> Result<bool, PortError>;
    fn discover(&self, roots: &[PathBuf]) -> Result<Vec<PathBuf>, PortError>;
}

pub trait Launcher: Send + Sync {
    fn open_with(&self, app: &str, path: &Path) -> Result<(), PortError>;
}

pub trait VcsFor: Send + Sync {
    fn vcs(&self, path: &Path) -> Arc<dyn Vcs>;
}

pub trait SettingsStore: Send + Sync {
    fn load(&self) -> Result<Settings, PortError>;
    fn save(&self, settings: &Settings) -> Result<(), PortError>;
    /// The reviewer's guide rules for one repository. Missing is empty.
    fn guide_rules(&self, repo: &Repo) -> Result<String, PortError>;
    fn save_guide_rules(&self, repo: &Repo, rules: &str) -> Result<(), PortError>;
}
