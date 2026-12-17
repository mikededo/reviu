use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::domain::diff::Diff;
use crate::domain::guide::Guide;
use crate::domain::review::WorkspaceReview;
use crate::domain::settings::Settings;
use crate::domain::workspace::{CommitId, Repo, RepoPath, Revision, StackGraph, Workspace};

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
}

pub trait Vcs: Send + Sync {
    fn repo(&self, cwd: &Path) -> Result<Repo, PortError>;
    fn workspaces(&self, repo: &Repo) -> Result<Vec<Workspace>, PortError>;
    fn diff(&self, repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError>;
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
    fn stack_graph(&self, _ws: &Workspace) -> Result<Option<StackGraph>, PortError> {
        Ok(None)
    }
    fn list_revisions(&self, _ws: &Workspace) -> Result<Vec<Revision>, PortError> {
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
    fn load(&self, repo: &Repo, workspace: &str) -> Result<WorkspaceReview, PortError>;
    fn save(&self, repo: &Repo, workspace: &str, review: &WorkspaceReview)
    -> Result<(), PortError>;
}

pub trait GuideStore: Send + Sync {
    fn latest(&self, repo: &Repo, workspace: &str) -> Result<Option<Guide>, PortError>;
    fn path_for(&self, repo: &Repo, workspace: &str, head: &CommitId)
    -> Result<PathBuf, PortError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadInfo {
    pub id: String,
    pub title: String,
    pub working: bool,
    pub awaiting_user: bool,
    pub url: String,
}

pub trait Threads: Send + Sync {
    fn for_workspace(&self, workspace_path: &Path) -> Result<Vec<ThreadInfo>, PortError>;
}

pub trait SettingsStore: Send + Sync {
    fn load(&self) -> Result<Settings, PortError>;
    fn save(&self, settings: &Settings) -> Result<(), PortError>;
}
