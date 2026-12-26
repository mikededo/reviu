use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gix::prelude::Find as _;
use reviu_core::domain::files::MAX_FILE_BYTES;
use reviu_core::domain::workspace::{CommitId, RepoPath, Workspace};
use reviu_core::ports::{ContentId, PortError, SourceFile, SourceReader, SourceTree};

use crate::{
    GitCli, IsolatedIndexDir, ResolvedWorktreeEntry, RunOptions, is_gone, resolve_worktree_entry,
};

pub(super) fn build(
    cli: &GitCli,
    ws: &Workspace,
    revision: &CommitId,
    wanted: &dyn Fn(&str) -> bool,
) -> Result<Arc<dyn SourceTree>, PortError> {
    let repo = gix::ThreadSafeRepository::open_opts(&ws.path, gix::open::Options::isolated())
        .map_err(gix_error)?;
    let entries = if is_worktree_revision(revision) {
        worktree_entries(cli, ws, wanted)?
    } else {
        commit_entries(&repo, revision, wanted)?
    };
    Ok(Arc::new(GitSourceTree::new(repo, ws.path.clone(), entries)))
}

fn is_worktree_revision(revision: &CommitId) -> bool {
    revision.as_str() == "unborn" || revision.as_str().starts_with("worktree:")
}

fn commit_entries(
    repo: &gix::ThreadSafeRepository,
    revision: &CommitId,
    wanted: &dyn Fn(&str) -> bool,
) -> Result<Vec<(RepoPath, Source)>, PortError> {
    let oid_text = crate::validated_oid(revision, "revision")?;
    let oid = gix::ObjectId::from_hex(oid_text.as_bytes()).map_err(gix_error)?;
    let local = repo.to_thread_local();
    let object = local.find_object(oid).map_err(gix_error)?;
    let tree_id = match object.kind {
        gix::objs::Kind::Tree => oid,
        gix::objs::Kind::Commit => object
            .try_into_commit()
            .map_err(gix_error)?
            .tree_id()
            .map_err(gix_error)?
            .detach(),
        _ => {
            return Err(PortError::InvalidData(format!(
                "git object {oid_text} is not a commit or tree"
            )));
        }
    };
    let mut entries = Vec::new();
    let mut prefix = String::new();
    walk_tree(&local, tree_id, &mut prefix, wanted, &mut entries)?;
    Ok(entries)
}

fn walk_tree(
    repo: &gix::Repository,
    tree_id: gix::ObjectId,
    prefix: &mut String,
    wanted: &dyn Fn(&str) -> bool,
    entries: &mut Vec<(RepoPath, Source)>,
) -> Result<(), PortError> {
    let tree = repo.find_tree(tree_id).map_err(gix_error)?;
    for entry in tree.iter() {
        let entry = entry.map_err(gix_error)?;
        let name = std::str::from_utf8(entry.filename())
            .map_err(|error| PortError::InvalidData(format!("invalid git path: {error}")))?;
        let parent_len = prefix.len();
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(name);
        match entry.kind() {
            gix::objs::tree::EntryKind::Tree => {
                walk_tree(repo, entry.object_id(), prefix, wanted, entries)?;
            }
            gix::objs::tree::EntryKind::Blob | gix::objs::tree::EntryKind::BlobExecutable
                if wanted(prefix) =>
            {
                entries.push((
                    RepoPath::new(prefix.clone()),
                    Source::Blob(entry.object_id()),
                ));
            }
            _ => {}
        }
        prefix.truncate(parent_len);
    }
    Ok(())
}

enum Tracked {
    Blob(String),
    Disk,
}

fn worktree_entries(
    cli: &GitCli,
    ws: &Workspace,
    wanted: &dyn Fn(&str) -> bool,
) -> Result<Vec<(RepoPath, Source)>, PortError> {
    let (git_dir, common_dir) = cli.git_dirs(&ws.path)?;
    let isolated = cli.isolated_index_dir(&ws.path, &git_dir, &common_dir)?;
    let isolated_dir = isolated.as_ref().map(IsolatedIndexDir::git_dir);
    let filters = cli.filter_config(&ws.path)?;
    let options = RunOptions {
        filters: &filters,
        temp: None,
        git_dir: isolated_dir,
    };
    let (listed, changed) = std::thread::scope(|scope| {
        let changed = scope.spawn(|| {
            cli.run_opts(
                &ws.path,
                &[
                    "diff-files",
                    "--numstat",
                    "-z",
                    "--no-renames",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--",
                ],
                &options,
            )
        });
        let listed = cli.run_opts(
            &ws.path,
            &[
                "ls-files",
                "-t",
                "--stage",
                "--cached",
                "--others",
                "--exclude-standard",
                "-z",
            ],
            &options,
        );
        (listed, changed.join())
    });
    let listed = listed?;
    let changed = changed
        .map_err(|_| PortError::InvalidData("the git diff-files reader panicked".into()))??;
    let mut tracked = BTreeMap::new();
    let mut untracked = Vec::new();
    for record in listed.split('\0').filter(|record| !record.is_empty()) {
        let Some(path) = record.strip_prefix("? ") else {
            let (header, path) = record.split_once('\t').ok_or_else(|| {
                PortError::InvalidData(format!("malformed ls-files entry `{record}`"))
            })?;
            if !wanted(path) {
                continue;
            }
            let mut fields = header.split(' ');
            let _tag = fields.next();
            let (Some(mode), Some(oid), Some(stage), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                return Err(PortError::InvalidData(format!(
                    "malformed ls-files entry `{record}`"
                )));
            };
            if mode != "100644" && mode != "100755" {
                continue;
            }
            if stage == "0" {
                tracked
                    .entry(path.to_string())
                    .or_insert_with(|| Tracked::Blob(oid.to_string()));
            } else {
                tracked.insert(path.to_string(), Tracked::Disk);
            }
            continue;
        };
        if wanted(path) {
            untracked.push(path.to_string());
        }
    }
    let mut changed_paths = BTreeSet::new();
    for record in changed.split('\0').filter(|record| !record.is_empty()) {
        let mut fields = record.splitn(3, '\t');
        let (Some(_added), Some(_deleted), Some(path), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(PortError::InvalidData(format!(
                "malformed git diff-files entry `{record}`"
            )));
        };
        if wanted(path) {
            changed_paths.insert(path.to_string());
        }
    }
    let mut entries = Vec::new();
    for (path, state) in tracked {
        match state {
            Tracked::Blob(oid) if !changed_paths.contains(&path) => {
                let object = gix::ObjectId::from_hex(oid.as_bytes()).map_err(gix_error)?;
                entries.push((RepoPath::new(path), Source::Blob(object)));
            }
            _ => push_disk_entry(&ws.path, path, &mut entries)?,
        }
    }
    for path in untracked {
        push_disk_entry(&ws.path, path, &mut entries)?;
    }
    Ok(entries)
}

fn push_disk_entry(
    worktree: &Path,
    path: String,
    entries: &mut Vec<(RepoPath, Source)>,
) -> Result<(), PortError> {
    let repo_path = RepoPath::new(path);
    if is_regular_file(worktree, &repo_path)? {
        entries.push((repo_path, Source::Disk));
    }
    Ok(())
}

fn is_regular_file(worktree: &Path, path: &RepoPath) -> Result<bool, PortError> {
    match resolve_worktree_entry(worktree, path) {
        Ok(ResolvedWorktreeEntry::File(_)) => Ok(true),
        Ok(ResolvedWorktreeEntry::Symlink(_)) => Ok(false),
        Err(PortError::Io(error)) if is_gone(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

fn content_id(bytes: &[u8]) -> ContentId {
    let mut first = [0u8; 16];
    let len = bytes.len().min(first.len());
    first[..len].copy_from_slice(&bytes[..len]);
    ContentId(u128::from_be_bytes(first))
}

fn gix_error(error: impl std::fmt::Display) -> PortError {
    PortError::InvalidData(format!("git object store: {error}"))
}

#[derive(Clone, Copy)]
enum Source {
    Blob(gix::ObjectId),
    Disk,
}

struct GitSourceTree {
    files: Vec<SourceFile>,
    sources: Vec<Source>,
    repo: gix::ThreadSafeRepository,
    worktree: PathBuf,
}

impl GitSourceTree {
    fn new(
        repo: gix::ThreadSafeRepository,
        worktree: PathBuf,
        mut entries: Vec<(RepoPath, Source)>,
    ) -> Self {
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        let mut files = Vec::with_capacity(entries.len());
        let mut sources = Vec::with_capacity(entries.len());
        for (path, source) in entries {
            let content = match source {
                Source::Blob(object) => Some(content_id(object.as_slice())),
                Source::Disk => None,
            };
            files.push(SourceFile { path, content });
            sources.push(source);
        }
        Self {
            files,
            sources,
            repo,
            worktree,
        }
    }
}

impl SourceTree for GitSourceTree {
    fn files(&self) -> &[SourceFile] {
        &self.files
    }

    fn reader(&self) -> Result<Box<dyn SourceReader + '_>, PortError> {
        Ok(Box::new(GitSourceReader {
            tree: self,
            repo: self.repo.to_thread_local(),
            buffer: Vec::new(),
        }))
    }
}

struct GitSourceReader<'a> {
    tree: &'a GitSourceTree,
    repo: gix::Repository,
    buffer: Vec<u8>,
}

impl SourceReader for GitSourceReader<'_> {
    fn read(&mut self, index: usize) -> Result<Option<&[u8]>, PortError> {
        let Some(source) = self.tree.sources.get(index).copied() else {
            return Err(PortError::InvalidData(format!(
                "source file index {index} is out of range"
            )));
        };
        match source {
            Source::Blob(id) => read_blob(&self.repo, id, &mut self.buffer),
            Source::Disk => {
                let tree = self.tree;
                let path = &tree.files[index].path;
                read_disk(&tree.worktree, path, &mut self.buffer)
            }
        }
    }
}

fn read_blob<'a>(
    repo: &gix::Repository,
    id: gix::ObjectId,
    buffer: &'a mut Vec<u8>,
) -> Result<Option<&'a [u8]>, PortError> {
    if id.is_empty_blob() {
        return Ok(Some(&[]));
    }
    let Some(header) = repo.try_find_header(id).map_err(gix_error)? else {
        return Ok(None);
    };
    if header.kind() != gix::objs::Kind::Blob || header.size() > MAX_FILE_BYTES {
        return Ok(None);
    }
    let Some(data) = repo.objects.try_find(&id, buffer).map_err(gix_error)? else {
        return Ok(None);
    };
    if data.kind != gix::objs::Kind::Blob || data.data.len() as u64 > MAX_FILE_BYTES {
        return Ok(None);
    }
    Ok(Some(data.data))
}

fn read_disk<'a>(
    worktree: &Path,
    path: &RepoPath,
    buffer: &'a mut Vec<u8>,
) -> Result<Option<&'a [u8]>, PortError> {
    let resolved = match resolve_worktree_entry(worktree, path) {
        Ok(ResolvedWorktreeEntry::File(resolved)) => resolved,
        Ok(ResolvedWorktreeEntry::Symlink(_)) => return Ok(None),
        Err(PortError::Io(error)) if is_gone(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    let metadata = match fs::metadata(&resolved) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(PortError::Io(error)),
    };
    if metadata.len() > MAX_FILE_BYTES {
        return Ok(None);
    }
    buffer.clear();
    let mut file = match fs::File::open(&resolved) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(PortError::Io(error)),
    };
    let read = (&mut file).take(MAX_FILE_BYTES + 1).read_to_end(buffer)?;
    if read as u64 > MAX_FILE_BYTES {
        return Ok(None);
    }
    Ok(Some(buffer.as_slice()))
}
