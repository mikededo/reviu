use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::app::state::{Load, WorkspaceEntry};
use crate::domain::config::Config;
use crate::domain::workspace::{Repo, WorkspaceBookmarks, WorkspaceParent};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSlot {
    pub path: PathBuf,
    pub declared: bool,
    pub overview: Load<ProjectOverview>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectOverview {
    pub repo: Repo,
    pub stats_request: u64,
    pub workspaces: Vec<WorkspaceEntry>,
    pub parents: BTreeMap<String, WorkspaceParent>,
    pub bookmarks: BTreeMap<String, WorkspaceBookmarks>,
}

pub fn project_paths(config: &Config, discovered: &[PathBuf]) -> Vec<(PathBuf, bool)> {
    let mut seen: BTreeSet<&Path> = BTreeSet::new();
    config
        .projects
        .iter()
        .map(|path| (path, true))
        .chain(discovered.iter().map(|path| (path, false)))
        .filter(|(path, _)| seen.insert(path))
        .map(|(path, declared)| (path.components().collect(), declared))
        .collect()
}
