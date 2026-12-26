use std::sync::Arc;

use futures::StreamExt as _;
use gix::prelude::Find as _;
use jj_lib::backend::TreeValue;
use jj_lib::commit::Commit;
use jj_lib::git::get_git_repo;
use jj_lib::object_id::ObjectId as _;
use jj_lib::repo::ReadonlyRepo;
use jj_lib::repo::Repo as _;
use pollster::FutureExt as _;
use reviu_core::domain::files::MAX_FILE_BYTES;
use reviu_core::domain::workspace::RepoPath as ReviewPath;
use reviu_core::ports::{ContentId, PortError, SourceFile, SourceReader, SourceTree};

pub(super) fn build(
    repo: &ReadonlyRepo,
    commit: &Commit,
    wanted: &dyn Fn(&str) -> bool,
) -> Result<Arc<dyn SourceTree>, PortError> {
    let git_repo = get_git_repo(repo.store()).map_err(gix_error)?.into_sync();
    let tree = commit.tree();
    let mut entries = Vec::new();
    let mut stream = tree.entries();
    while let Some((path, value)) = stream.next().block_on() {
        let value = value.map_err(|error| PortError::InvalidData(error.to_string()))?;
        let Some(Some(TreeValue::File { id, .. })) = value.as_resolved() else {
            continue;
        };
        let path_text = path.as_internal_file_string();
        if !wanted(path_text) {
            continue;
        }
        let object = gix::ObjectId::try_from(id.as_bytes()).map_err(gix_error)?;
        entries.push((ReviewPath::new(path_text.to_owned()), object));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let mut files = Vec::with_capacity(entries.len());
    let mut blobs = Vec::with_capacity(entries.len());
    for (path, object) in entries {
        files.push(SourceFile {
            path,
            content: Some(content_id(object.as_slice())),
        });
        blobs.push(object);
    }
    Ok(Arc::new(JjSourceTree {
        files,
        blobs,
        repo: git_repo,
    }))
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

struct JjSourceTree {
    files: Vec<SourceFile>,
    blobs: Vec<gix::ObjectId>,
    repo: gix::ThreadSafeRepository,
}

impl SourceTree for JjSourceTree {
    fn files(&self) -> &[SourceFile] {
        &self.files
    }

    fn reader(&self) -> Result<Box<dyn SourceReader + '_>, PortError> {
        Ok(Box::new(JjSourceReader {
            tree: self,
            repo: self.repo.to_thread_local(),
            buffer: Vec::new(),
        }))
    }
}

struct JjSourceReader<'a> {
    tree: &'a JjSourceTree,
    repo: gix::Repository,
    buffer: Vec<u8>,
}

impl SourceReader for JjSourceReader<'_> {
    fn read(&mut self, index: usize) -> Result<Option<&[u8]>, PortError> {
        let Some(id) = self.tree.blobs.get(index).copied() else {
            return Err(PortError::InvalidData(format!(
                "source file index {index} is out of range"
            )));
        };
        if id.is_empty_blob() {
            return Ok(Some(&[]));
        }
        let Some(header) = self.repo.try_find_header(id).map_err(gix_error)? else {
            return Ok(None);
        };
        if header.kind() != gix::objs::Kind::Blob || header.size() > MAX_FILE_BYTES {
            return Ok(None);
        }
        let Some(data) = self
            .repo
            .objects
            .try_find(&id, &mut self.buffer)
            .map_err(gix_error)?
        else {
            return Ok(None);
        };
        if data.kind != gix::objs::Kind::Blob || data.data.len() as u64 > MAX_FILE_BYTES {
            return Ok(None);
        }
        Ok(Some(data.data))
    }
}
