//! Renames and copies as jj's Git backend finds them, without line-diffing
//! a modified file against new files its size could never match.

use std::ops::ControlFlow;

use gix::bstr::{BString, ByteSlice as _};
use gix::object::tree::diff::Change;
use gix::objs::tree::{EntryKind, EntryMode};
use jj_lib::backend::{CommitId, CopyRecord, FileId};
use jj_lib::commit::Commit;
use jj_lib::git::get_git_repo;
use jj_lib::object_id::ObjectId as _;
use jj_lib::repo::{ReadonlyRepo, Repo as _};
use jj_lib::repo_path::RepoPathBuf;
use pollster::FutureExt as _;
use reviu_core::ports::PortError;

// The options jj 0.47's Git backend passes to gix. Its threshold bounds the
// similarity, (shared bytes) / (larger size), by (smaller size) / (larger size).
const SIMILARITY: f32 = 0.5;
const PAIR_LIMIT: usize = 1000;
// gix starts capping similarity checks at this many tracked changes.
const TRACKER_ITEM_LIMIT: usize = 100_000;
// Below the threshold, so float rounding on sizes past 2^24 never drops a pair
// gix would still check.
const SIZE_RATIO_PER_MILLE: u128 = 499;

pub(super) fn copy_records(
    repo: &ReadonlyRepo,
    base: &Commit,
    head: &Commit,
) -> Result<Vec<CopyRecord>, PortError> {
    let Ok(git_repo) = get_git_repo(repo.store()) else {
        return backend_records(repo, base, head);
    };
    let before = tree_id(base)?;
    let after = tree_id(head)?;
    let changes = TreeChanges::between(
        &git_repo,
        &find_tree(&git_repo, before)?,
        &find_tree(&git_repo, after)?,
    )?;
    if changes.additions == 0 {
        return Ok(Vec::new());
    }
    let unmatchable = changes.unmatchable_modifications();
    if unmatchable.is_empty() || changes.reaches_gix_limits() {
        return backend_records(repo, base, head);
    }
    let memory = git_repo.with_object_memory();
    let before = find_tree(&memory, before)?;
    let after = unchanged(&memory, after, &unmatchable)?;
    tracked_records(&memory, &before, &after, base.id(), head.id())
}

fn backend_records(
    repo: &ReadonlyRepo,
    base: &Commit,
    head: &Commit,
) -> Result<Vec<CopyRecord>, PortError> {
    jj_cli::diff_util::get_copy_records(
        repo.store(),
        base.id(),
        head.id(),
        &jj_lib::matchers::EverythingMatcher,
    )
    .block_on()
    .map_err(failed)
}

#[derive(Default)]
struct TreeChanges {
    additions: usize,
    added_blob_sizes: Vec<u64>,
    deletions: usize,
    modified_blobs: Vec<ModifiedBlob>,
    other_modifications: usize,
}

struct ModifiedBlob {
    path: BString,
    before: (EntryKind, gix::ObjectId),
    sizes: [u64; 2],
}

impl TreeChanges {
    fn between(
        git_repo: &gix::Repository,
        before: &gix::Tree<'_>,
        after: &gix::Tree<'_>,
    ) -> Result<Self, PortError> {
        let mut changes = Self::default();
        let mut failure = None;
        before
            .clone()
            .changes()
            .map_err(failed)?
            .options(|options| {
                options.track_path().track_rewrites(None);
            })
            .for_each_to_obtain_tree(after, |change| {
                if let Err(error) = changes.record(git_repo, change) {
                    failure = Some(error);
                    return Ok(ControlFlow::Break(()));
                }
                Ok(ControlFlow::Continue(()))
            })
            .map_err(failed)?;
        match failure {
            Some(error) => Err(error),
            None => Ok(changes),
        }
    }

    fn record(
        &mut self,
        git_repo: &gix::Repository,
        change: Change<'_, '_, '_>,
    ) -> Result<(), PortError> {
        match change {
            Change::Addition { entry_mode, id, .. } => {
                self.additions += 1;
                if is_blob(entry_mode) {
                    self.added_blob_sizes
                        .push(blob_size(git_repo, id.detach())?);
                }
            }
            Change::Deletion { .. } => self.deletions += 1,
            Change::Modification {
                location,
                previous_entry_mode,
                previous_id,
                entry_mode,
                id,
            } if is_blob(previous_entry_mode) && is_blob(entry_mode) => {
                self.modified_blobs.push(ModifiedBlob {
                    path: location.to_owned(),
                    before: (previous_entry_mode.kind(), previous_id.detach()),
                    sizes: [
                        blob_size(git_repo, previous_id.detach())?,
                        blob_size(git_repo, id.detach())?,
                    ],
                });
            }
            Change::Modification { .. } => self.other_modifications += 1,
            Change::Rewrite { .. } => {
                return Err(PortError::InvalidData(
                    "a tree diff without rename tracking reported a rewrite".into(),
                ));
            }
        }
        Ok(())
    }

    /// A modified file is a copy source for added files only, and only when its
    /// size is within half of theirs. Added trees, links and submodules pair
    /// only with their own kind.
    fn unmatchable_modifications(&self) -> Vec<&ModifiedBlob> {
        self.modified_blobs
            .iter()
            .filter(|modified| {
                modified.sizes.iter().all(|&source| {
                    self.added_blob_sizes
                        .iter()
                        .all(|&added| !sizes_could_match(source, added))
                })
            })
            .collect()
    }

    /// Dropping sources could bring gix back under a limit it applied to the
    /// whole set, and so find pairs it would have skipped.
    fn reaches_gix_limits(&self) -> bool {
        let additions = self.additions as u128;
        let sources =
            (self.deletions + self.modified_blobs.len() + self.other_modifications) as u128;
        let items =
            self.additions + self.deletions + self.modified_blobs.len() + self.other_modifications;
        additions * sources > (PAIR_LIMIT as u128).pow(2) || items >= TRACKER_ITEM_LIMIT
    }
}

fn sizes_could_match(left: u64, right: u64) -> bool {
    let (smaller, larger) = if left <= right {
        (left, right)
    } else {
        (right, left)
    };
    u128::from(smaller) * 1000 >= u128::from(larger) * SIZE_RATIO_PER_MILLE
}

fn is_blob(mode: EntryMode) -> bool {
    matches!(mode.kind(), EntryKind::Blob | EntryKind::BlobExecutable)
}

fn blob_size(git_repo: &gix::Repository, id: gix::ObjectId) -> Result<u64, PortError> {
    Ok(git_repo.find_header(id).map_err(failed)?.size())
}

fn tree_id(commit: &Commit) -> Result<gix::ObjectId, PortError> {
    gix::ObjectId::try_from(commit.tree_ids().first().as_bytes()).map_err(failed)
}

fn find_tree(git_repo: &gix::Repository, id: gix::ObjectId) -> Result<gix::Tree<'_>, PortError> {
    git_repo
        .find_object(id)
        .map_err(failed)?
        .try_into_tree()
        .map_err(failed)
}

/// Gives each file its base version in `head`, so it is no longer a change.
/// Removing it instead could empty a directory on one side and make its
/// siblings look added as a whole.
fn unchanged<'repo>(
    memory: &'repo gix::Repository,
    head: gix::ObjectId,
    files: &[&ModifiedBlob],
) -> Result<gix::Tree<'repo>, PortError> {
    let mut editor = memory.edit_tree(head).map_err(failed)?;
    for file in files {
        let (kind, id) = file.before;
        editor
            .upsert(file.path.as_bstr(), kind, id)
            .map_err(failed)?;
    }
    let id = editor.write().map_err(failed)?.detach();
    find_tree(memory, id)
}

/// jj 0.47's `GitBackend::get_copy_records`, on a head tree that may leave
/// unchanged the files no rename or copy can involve.
fn tracked_records(
    git_repo: &gix::Repository,
    before: &gix::Tree<'_>,
    after: &gix::Tree<'_>,
    base: &CommitId,
    head: &CommitId,
) -> Result<Vec<CopyRecord>, PortError> {
    let mut records = Vec::new();
    let mut failure = None;
    before
        .clone()
        .changes()
        .map_err(failed)?
        .options(|options| {
            options
                .track_path()
                .track_rewrites(Some(gix::diff::Rewrites {
                    copies: Some(gix::diff::rewrites::Copies {
                        source: gix::diff::rewrites::CopySource::FromSetOfModifiedFiles,
                        percentage: Some(SIMILARITY),
                    }),
                    percentage: Some(SIMILARITY),
                    limit: PAIR_LIMIT,
                    track_empty: false,
                }));
        })
        .for_each_to_obtain_tree_with_cache(after, &mut diff_platform(git_repo)?, |change| {
            match copy_record(change, base, head) {
                Ok(Some(record)) => records.push(record),
                Ok(None) => {}
                Err(error) => {
                    failure = Some(error);
                    return Ok(ControlFlow::Break(()));
                }
            }
            Ok(ControlFlow::Continue(()))
        })
        .map_err(failed)?;
    match failure {
        Some(error) => Err(error),
        None => Ok(records),
    }
}

fn copy_record(
    change: Change<'_, '_, '_>,
    base: &CommitId,
    head: &CommitId,
) -> Result<Option<CopyRecord>, PortError> {
    let Change::Rewrite {
        source_location,
        source_entry_mode,
        source_id,
        entry_mode,
        location,
        ..
    } = change
    else {
        return Ok(None);
    };
    if !source_entry_mode.is_blob() || !entry_mode.is_blob() {
        return Ok(None);
    }
    let path = |location: &gix::bstr::BStr| {
        let text = location.to_str().map_err(failed)?;
        RepoPathBuf::from_internal_string(text).map_err(failed)
    };
    Ok(Some(CopyRecord {
        target: path(location)?,
        target_commit: head.clone(),
        source: path(source_location)?,
        source_file: FileId::from_bytes(source_id.as_bytes()),
        source_commit: base.clone(),
    }))
}

/// The blob platform jj's Git backend builds for similarity checks.
fn diff_platform(git_repo: &gix::Repository) -> Result<gix::diff::blob::Platform, PortError> {
    let attributes = gix::worktree::Stack::new(
        std::path::Path::new(""),
        gix::worktree::stack::State::AttributesStack(Default::default()),
        gix::worktree::glob::pattern::Case::Sensitive,
        Vec::new(),
        Vec::new(),
    );
    let filter = gix::diff::blob::Pipeline::new(
        Default::default(),
        gix::filter::plumbing::Pipeline::new(
            git_repo.command_context().map_err(failed)?,
            git_repo.object_hash(),
            Default::default(),
        ),
        Vec::new(),
        Default::default(),
    );
    Ok(gix::diff::blob::Platform::new(
        Default::default(),
        filter,
        gix::diff::blob::pipeline::Mode::ToGit,
        attributes,
    ))
}

fn failed(error: impl std::fmt::Display) -> PortError {
    PortError::InvalidData(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_match_only_within_the_similarity_threshold() {
        assert!(sizes_could_match(100, 200));
        assert!(sizes_could_match(200, 100));
        assert!(sizes_could_match(0, 0));
        assert!(!sizes_could_match(100, 202));
        assert!(!sizes_could_match(1_000, 58_000_000));
    }
}
