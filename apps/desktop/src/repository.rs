use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use reviu_core::domain::diff::Diff;
use reviu_core::domain::workspace::{Repo, Workspace};
use reviu_core::ports::{PortError, Snapshot, Vcs, VcsFor};
use reviu_git::GitCli;
use reviu_jj::JjCli;

use crate::instance::CheckoutLocation;

pub(crate) fn checkout_location(path: &Path) -> Result<CheckoutLocation, PortError> {
    let path = fs::canonicalize(path)?;
    let cwd = if path.is_file() {
        path.parent()
            .ok_or_else(|| PortError::NotARepo(path.clone()))?
    } else {
        &path
    };
    let vcs = vcs(cwd, None);
    Ok(CheckoutLocation {
        checkout_path: vcs.checkout_root(cwd)?,
        repo_root: vcs.repo(cwd)?.root,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Selection {
    Jj,
    Git,
    None,
}

#[derive(Default)]
pub(crate) struct PathVcs {
    patch_cache: Option<PathBuf>,
}

impl PathVcs {
    pub(crate) fn with_patch_cache(dir: PathBuf) -> Self {
        Self {
            patch_cache: Some(dir),
        }
    }
}

impl VcsFor for PathVcs {
    fn vcs(&self, path: &Path) -> Arc<dyn Vcs> {
        // One adapter per repository, so a file-text cache survives the next read.
        let key = marker_root(path).unwrap_or_else(|| path.to_path_buf());
        let mut adapters = lock_adapters();
        if let Some(hit) = adapters.get(&key) {
            return Arc::clone(hit);
        }
        let created = vcs(path, self.patch_cache.as_deref());
        adapters.insert(key, Arc::clone(&created));
        created
    }
}

fn adapters() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, Arc<dyn Vcs>>> {
    static ADAPTERS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<PathBuf, Arc<dyn Vcs>>>,
    > = std::sync::OnceLock::new();
    ADAPTERS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn lock_adapters()
-> std::sync::MutexGuard<'static, std::collections::HashMap<PathBuf, Arc<dyn Vcs>>> {
    adapters()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn marker_root(cwd: &Path) -> Option<PathBuf> {
    cwd.ancestors()
        .find(|dir| is_dir(&dir.join(".jj")) || is_git_marker(&dir.join(".git")))
        .map(Path::to_path_buf)
}

/// `patch_cache` keeps jj's line diffs of large files between reads and runs.
pub(crate) fn vcs(cwd: &Path, patch_cache: Option<&Path>) -> Arc<dyn Vcs> {
    match select(cwd) {
        Selection::Jj => Arc::new(match patch_cache {
            Some(dir) => JjCli::with_patch_cache(dir.to_path_buf()),
            None => JjCli::new(),
        }),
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

    fn run(binary: &str, cwd: &Path, args: &[&str]) {
        let output = std::process::Command::new(binary)
            .current_dir(cwd)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn assert_nested_checkout(root: &Path, checkout: &Path) {
        let from = checkout.join("src/deep/file");
        make_file(&from, "not part of the checkout's committed state");
        assert_eq!(
            checkout_location(&from).unwrap(),
            CheckoutLocation {
                repo_root: root.canonicalize().unwrap(),
                checkout_path: checkout.canonicalize().unwrap(),
            }
        );
    }

    #[test]
    fn jj_resolves_the_nested_workspace_root_and_the_shared_repo() {
        let temp = TempDir::new();
        run("jj", temp.path(), &["git", "init", "--no-colocate", "."]);
        run("jj", temp.path(), &["workspace", "add", "nested"]);
        assert_nested_checkout(temp.path(), &temp.path().join("nested"));
    }

    #[test]
    fn git_resolves_the_nested_worktree_root_and_the_shared_repo() {
        let temp = TempDir::new();
        run("git", temp.path(), &["init", "-q"]);
        run(
            "git",
            temp.path(),
            &[
                "-c",
                "user.name=Reviu Test",
                "-c",
                "user.email=reviu@example.test",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--allow-empty",
                "-qm",
                "seed",
            ],
        );
        run(
            "git",
            temp.path(),
            &["worktree", "add", "-qb", "nested-task", "nested"],
        );
        assert_nested_checkout(temp.path(), &temp.path().join("nested"));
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
