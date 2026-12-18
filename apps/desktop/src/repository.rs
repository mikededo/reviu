use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use reviu_core::domain::diff::Diff;
use reviu_core::domain::workspace::{Repo, Workspace};
use reviu_core::ports::{PortError, Snapshot, Vcs, VcsFor};
use reviu_git::GitCli;
use reviu_jj::JjCli;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Selection {
    Jj,
    Git,
    None,
}

pub(crate) struct PathVcs;

impl VcsFor for PathVcs {
    fn vcs(&self, path: &Path) -> Arc<dyn Vcs> {
        vcs(path)
    }
}

pub(crate) fn vcs(cwd: &Path) -> Arc<dyn Vcs> {
    match select(cwd) {
        Selection::Jj => Arc::new(JjCli::new()),
        Selection::Git => Arc::new(GitCli::new()),
        Selection::None => Arc::new(NoRepository::new(cwd.to_path_buf())),
    }
}

fn select(cwd: &Path) -> Selection {
    for dir in cwd.ancestors().filter(|dir| !dir.as_os_str().is_empty()) {
        if is_dir(&dir.join(".jj")) {
            return Selection::Jj;
        }
        if is_git_marker(&dir.join(".git")) {
            return Selection::Git;
        }
    }
    Selection::None
}

fn is_dir(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

fn is_git_marker(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.is_dir() || metadata.is_file())
}

struct NoRepository {
    cwd: PathBuf,
}

impl NoRepository {
    fn new(cwd: PathBuf) -> Self {
        Self { cwd }
    }
}

impl Vcs for NoRepository {
    fn repo(&self, cwd: &Path) -> Result<Repo, PortError> {
        Err(PortError::NotARepo(cwd.to_path_buf()))
    }

    fn workspaces(&self, _repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        Err(PortError::NotARepo(self.cwd.clone()))
    }

    fn diff(&self, _repo: &Repo, _ws: &Workspace, _snapshot: Snapshot) -> Result<Diff, PortError> {
        Err(PortError::NotARepo(self.cwd.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "reviu-repository-test-{}-{}",
                std::process::id(),
                NEXT_ID.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn make_dir(path: &Path) {
        fs::create_dir_all(path).expect("create dir");
    }

    fn make_file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            make_dir(parent);
        }
        fs::write(path, content).expect("write file");
    }

    #[test]
    fn no_marker_selects_none() {
        let temp = TempDir::new();
        let nested = temp.path().join("a").join("b");
        make_dir(&nested);
        assert_eq!(select(&nested), Selection::None);
    }

    #[test]
    fn jj_wins_tie_with_git_in_the_same_directory() {
        let temp = TempDir::new();
        make_dir(&temp.path().join(".jj"));
        make_file(&temp.path().join(".git"), "gitdir: /elsewhere\n");
        let nested = temp.path().join("src").join("deep");
        make_dir(&nested);
        assert_eq!(select(&nested), Selection::Jj);
        assert_eq!(select(temp.path()), Selection::Jj);
    }

    #[test]
    fn nearest_enclosing_marker_wins_even_inside_an_outer_other_repo() {
        let jj_outer = TempDir::new();
        make_dir(&jj_outer.path().join(".jj"));
        let git_inner = jj_outer.path().join("pkg");
        make_file(&git_inner.join(".git"), "gitdir: /elsewhere\n");
        let deep_in_git = git_inner.join("src").join("deep");
        make_dir(&deep_in_git);
        assert_eq!(select(&deep_in_git), Selection::Git);

        let git_outer = TempDir::new();
        make_dir(&git_outer.path().join(".git"));
        let jj_inner = git_outer.path().join("pkg");
        make_dir(&jj_inner.join(".jj"));
        let deep_in_jj = jj_inner.join("src").join("deep");
        make_dir(&deep_in_jj);
        assert_eq!(select(&deep_in_jj), Selection::Jj);
    }

    #[test]
    fn linked_git_worktree_marker_file_selects_git_from_a_subdirectory() {
        let temp = TempDir::new();
        make_file(
            &temp.path().join(".git"),
            "gitdir: /primary/.git/worktrees/linked\n",
        );
        let nested = temp.path().join("apps").join("desktop").join("src");
        make_dir(&nested);
        assert_eq!(select(&nested), Selection::Git);
    }
}
