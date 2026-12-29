//! Driven adapter: jj behind the `Vcs` port, loaded in process.

mod copies;
mod library;
mod patches;
mod source_tree;

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use reviu_core::domain::diff::Diff;
use reviu_core::domain::files::{FileBlame, FileContent, MAX_FILE_BYTES};
use reviu_core::domain::pull_request::Distance;
use reviu_core::domain::workspace::{
    CommitId, HistoryCommit, RefsVersion, Repo, RepoPath, StackGraph, Workspace, WorkspaceLayout,
};
use reviu_core::ports::{DiffTarget, PortError, Snapshot, Vcs};

const SHA1_HEX_LEN: usize = 40;
const SHA256_HEX_LEN: usize = 64;

const FILE_CACHE_ENTRIES: usize = 64;
const FILE_CACHE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Default)]
struct FileTextCache {
    order: VecDeque<(String, String)>,
    texts: HashMap<(String, String), String>,
    bytes: usize,
}

impl FileTextCache {
    fn get(&self, commit: &str, path: &str) -> Option<String> {
        self.texts
            .get(&(commit.to_string(), path.to_string()))
            .cloned()
    }

    fn remember(&mut self, commit: &str, path: &str, text: &str) {
        let key = (commit.to_string(), path.to_string());
        if self.texts.contains_key(&key) {
            return;
        }
        self.bytes += text.len();
        self.texts.insert(key.clone(), text.to_string());
        self.order.push_back(key);
        while self.order.len() > FILE_CACHE_ENTRIES || self.bytes > FILE_CACHE_BYTES {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(stored) = self.texts.remove(&old) {
                self.bytes = self.bytes.saturating_sub(stored.len());
            }
        }
    }
}

pub struct JjCli {
    files: Arc<Mutex<FileTextCache>>,
    library: library::Library,
}

impl Default for JjCli {
    fn default() -> Self {
        Self::new()
    }
}

impl JjCli {
    pub fn new() -> Self {
        Self {
            files: Arc::new(Mutex::new(FileTextCache::default())),
            library: library::Library::new(None),
        }
    }

    /// Keeps the line diffs of large files in `dir`, so a range that shares a
    /// file pair with an earlier read, in this run or a past one, skips them.
    pub fn with_patch_cache(dir: PathBuf) -> Self {
        Self {
            files: Arc::new(Mutex::new(FileTextCache::default())),
            library: library::Library::new(Some(patches::PatchCache::new(dir))),
        }
    }
}

impl Vcs for JjCli {
    fn checkout_root(&self, cwd: &Path) -> Result<PathBuf, PortError> {
        self.library.checkout_root(cwd)
    }

    fn repo(&self, cwd: &Path) -> Result<Repo, PortError> {
        self.library.repo_at(cwd)
    }

    fn workspaces(&self, repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        self.library.workspaces(&repo.root)
    }

    fn workspace_layout(&self, repo: &Repo) -> Result<WorkspaceLayout, PortError> {
        self.library.layout(&repo.root)
    }

    fn refs_version(&self, repo: &Repo) -> Result<Option<RefsVersion>, PortError> {
        self.library.refs_version(&repo.root).map(Some)
    }

    fn stack_graph(&self, ws: &Workspace) -> Result<Option<StackGraph>, PortError> {
        self.library.stack(ws, &[])
    }

    fn stack_with_known(
        &self,
        ws: &Workspace,
        known: &[Workspace],
    ) -> Result<Option<StackGraph>, PortError> {
        self.library.stack(ws, known)
    }

    fn file_at(
        &self,
        ws: &Workspace,
        revision: &CommitId,
        path: &RepoPath,
    ) -> Result<String, PortError> {
        if let Some(text) = self
            .files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(revision.as_str(), path.as_str())
        {
            return Ok(text);
        }
        let text = self.library.file_at(&ws.path, revision, path)?;
        // A commit id names immutable text. The next expansion of the same
        // base file must not start another process.
        self.files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remember(revision.as_str(), path.as_str(), &text);
        Ok(text)
    }

    fn list_files(&self, ws: &Workspace, snapshot: Snapshot) -> Result<Vec<RepoPath>, PortError> {
        self.library.list_files(ws, snapshot)
    }

    fn read_file(&self, ws: &Workspace, path: &RepoPath) -> Result<FileContent, PortError> {
        match ws.checkout_path() {
            Some(root) => read_worktree_content(root, path),
            None => self.library.read_committed_file(ws, path),
        }
    }

    fn source_tree(
        &self,
        ws: &Workspace,
        revision: &CommitId,
        wanted: &dyn Fn(&str) -> bool,
    ) -> Result<Arc<dyn reviu_core::ports::SourceTree>, PortError> {
        self.library.source_tree(ws, revision, wanted)
    }

    fn blame(&self, ws: &Workspace, path: &RepoPath, text: &str) -> Result<FileBlame, PortError> {
        if let Some(root) = ws.checkout_path() {
            resolve_worktree_entry(root, path)?;
        }
        self.library.blame(ws, path, text)
    }

    fn diff(&self, _repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError> {
        self.library.prepare(ws, DiffTarget::Task, snapshot)?.full()
    }

    fn diff_if_changed(
        &self,
        _repo: &Repo,
        ws: &Workspace,
        snapshot: Snapshot,
        previous: &Diff,
    ) -> Result<Option<Diff>, PortError> {
        let prepared = self.library.prepare(ws, DiffTarget::Task, snapshot)?;
        if prepared.range == previous.range {
            return Ok(None);
        }
        prepared.full().map(Some)
    }

    fn open_diff(
        &self,
        _repo: &Repo,
        ws: &Workspace,
        target: DiffTarget<'_>,
        snapshot: Snapshot,
        preview: &mut dyn FnMut(Diff),
    ) -> Result<Diff, PortError> {
        let prepared = self.library.prepare(ws, target, snapshot)?;
        if let Some(diff) = prepared.preview() {
            preview(diff);
        }
        prepared.full()
    }

    fn branches(&self, ws: &Workspace) -> Result<Vec<String>, PortError> {
        self.library.branches(ws)
    }

    fn distance(&self, ws: &Workspace, published: &CommitId) -> Result<Distance, PortError> {
        self.library.distance(ws, published)
    }

    fn list_revisions(&self, ws: &Workspace) -> Result<Vec<HistoryCommit>, PortError> {
        self.library.revisions(ws)
    }

    fn compare(
        &self,
        _repo: &Repo,
        ws: &Workspace,
        base: &CommitId,
        head: Option<&CommitId>,
        snapshot: Snapshot,
    ) -> Result<Diff, PortError> {
        self.library
            .prepare(ws, DiffTarget::Compare { base, head }, snapshot)?
            .full()
    }
}

fn read_bounded(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut data)?;
    Ok(data)
}

fn is_gone(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

fn safe_worktree_path(path: &RepoPath) -> Result<PathBuf, PortError> {
    let relative = Path::new(path.as_str());
    if relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
    {
        return Err(PortError::InvalidData(format!(
            "invalid working tree path `{path}`"
        )));
    }
    Ok(relative.to_path_buf())
}

enum ResolvedWorktreeEntry {
    File(PathBuf),
    Symlink(PathBuf),
}

fn resolve_worktree_entry(
    worktree: &Path,
    path: &RepoPath,
) -> Result<ResolvedWorktreeEntry, PortError> {
    let relative_buf = safe_worktree_path(path)?;
    let relative = relative_buf.as_path();
    let root = fs::canonicalize(worktree)?;
    let outside =
        || PortError::InvalidData(format!("working tree path `{path}` escapes the checkout"));
    let parent = relative.parent().ok_or_else(outside)?;
    let parent = fs::canonicalize(root.join(parent))?;
    if !parent.starts_with(&root) {
        return Err(outside());
    }
    let file = parent.join(relative.file_name().ok_or_else(outside)?);
    let kind = fs::symlink_metadata(&file)?.file_type();
    if kind.is_symlink() {
        return Ok(ResolvedWorktreeEntry::Symlink(fs::read_link(&file)?));
    }
    if !kind.is_file() {
        return Err(PortError::InvalidData(format!(
            "working tree path `{path}` is not a file"
        )));
    }
    let resolved = fs::canonicalize(&file)?;
    if !resolved.starts_with(&root) {
        return Err(outside());
    }
    Ok(ResolvedWorktreeEntry::File(resolved))
}

fn read_worktree_content(worktree: &Path, path: &RepoPath) -> Result<FileContent, PortError> {
    let resolved = match resolve_worktree_entry(worktree, path) {
        Ok(ResolvedWorktreeEntry::File(resolved)) => resolved,
        Ok(ResolvedWorktreeEntry::Symlink(target)) => {
            return Ok(FileContent::from_bytes(
                target.to_string_lossy().into_owned().into_bytes(),
            ));
        }
        Err(PortError::Io(error)) if is_gone(&error) => return Ok(FileContent::Missing),
        Err(error) => return Err(error),
    };
    let metadata = match fs::metadata(&resolved) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(FileContent::Missing),
        Err(error) => return Err(PortError::Io(error)),
    };
    let bytes = metadata.len();
    if bytes > MAX_FILE_BYTES {
        return Ok(FileContent::TooLarge { bytes });
    }
    let data = match read_bounded(&resolved) {
        Ok(data) => data,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(FileContent::Missing),
        Err(error) => return Err(PortError::Io(error)),
    };
    Ok(FileContent::from_bytes(data))
}

fn validated_oid<'a>(id: &'a CommitId, label: &str) -> Result<&'a str, PortError> {
    let value = id.as_str();
    if is_full_hex_oid(value) {
        Ok(value)
    } else {
        Err(PortError::InvalidData(format!(
            "{label} is not a full hexadecimal commit id: {value}"
        )))
    }
}

fn is_full_hex_oid(value: &str) -> bool {
    matches!(value.len(), SHA1_HEX_LEN | SHA256_HEX_LEN)
        && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
