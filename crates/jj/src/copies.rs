//! Renames and copies as jj's Git backend finds them, without line-diffing two
//! files whose shared lines could never make them similar enough.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::convert::Infallible;
use std::hash::{BuildHasher as _, RandomState};
use std::ops::ControlFlow;

use gix::bstr::{BStr, BString, ByteSlice as _};
use gix::diff::blob::platform::prepare_diff::Operation;
use gix::diff::blob::{Diff, InternedInput, ResourceKind};
use gix::diff::rewrites::Tracker;
use gix::diff::rewrites::tracker::Change as _;
use gix::diff::tree::visit::{Change as TreeChange, Relation};
use gix::object::tree::diff::Change;
use gix::objs::tree::{EntryKind, EntryMode};
use jj_lib::backend::{CopyRecord, FileId};
use jj_lib::commit::Commit;
use jj_lib::git::get_git_repo;
use jj_lib::object_id::ObjectId as _;
use jj_lib::repo::{ReadonlyRepo, Repo as _};
use jj_lib::repo_path::RepoPathBuf;
use pollster::FutureExt as _;
use reviu_core::ports::PortError;

// The options jj 0.47's Git backend passes to gix.
const SIMILARITY: f32 = 0.5;
const PAIR_LIMIT: usize = 1000;
// gix starts capping its checks at this many tracked changes.
const TRACKER_ITEM_LIMIT: usize = 100_000;
// gix takes a file for binary when one of its first bytes is NUL.
const BINARY_CHECK_BYTES: usize = 8000;

pub(super) fn copy_records(
    repo: &ReadonlyRepo,
    base: &Commit,
    head: &Commit,
) -> Result<Vec<CopyRecord>, PortError> {
    let Ok(git_repo) = get_git_repo(repo.store()) else {
        return backend_records(repo, base, head);
    };
    let changes = tree_changes(
        &find_tree(&git_repo, tree_id(base)?)?,
        &find_tree(&git_repo, tree_id(head)?)?,
    )?;
    if changes.len() >= TRACKER_ITEM_LIMIT {
        return backend_records(repo, base, head);
    }
    pairs(&git_repo, changes)?
        .iter()
        .filter(|pair| pair.source.mode.is_blob() && pair.target.mode.is_blob())
        .map(|pair| {
            Ok(CopyRecord {
                target: repo_path(&pair.target.path)?,
                target_commit: head.id().clone(),
                source: repo_path(&pair.source.path)?,
                source_file: FileId::from_bytes(pair.source.id.as_bytes()),
                source_commit: base.id().clone(),
            })
        })
        .collect()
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

fn tree_changes(
    before: &gix::Tree<'_>,
    after: &gix::Tree<'_>,
) -> Result<Vec<(TreeChange, BString)>, PortError> {
    let mut changes = Vec::new();
    before
        .changes()
        .map_err(failed)?
        .options(|options| {
            options.track_path().track_rewrites(None);
        })
        .for_each_to_obtain_tree(after, |change| {
            changes.extend(tracked(change));
            Ok(ControlFlow::Continue(()))
        })
        .map_err(failed)?;
    Ok(changes)
}

fn tracked(change: Change<'_, '_, '_>) -> Option<(TreeChange, BString)> {
    let (change, location) = match change {
        Change::Addition {
            location,
            entry_mode,
            relation,
            id,
        } => (
            TreeChange::Addition {
                entry_mode,
                oid: id.detach(),
                relation,
            },
            location,
        ),
        Change::Deletion {
            location,
            entry_mode,
            relation,
            id,
        } => (
            TreeChange::Deletion {
                entry_mode,
                oid: id.detach(),
                relation,
            },
            location,
        ),
        Change::Modification {
            location,
            previous_entry_mode,
            previous_id,
            entry_mode,
            id,
        } if !entry_mode.is_tree() => (
            TreeChange::Modification {
                previous_entry_mode,
                previous_oid: previous_id.detach(),
                entry_mode,
                oid: id.detach(),
            },
            location,
        ),
        Change::Modification { .. } | Change::Rewrite { .. } => return None,
    };
    Some((change, location.to_owned()))
}

/// One side of a change. A modified entry holds its version after the change,
/// the one gix compares.
#[derive(Clone)]
struct Entry {
    path: BString,
    mode: EntryMode,
    id: gix::ObjectId,
    in_changed_directory: bool,
}

impl Entry {
    fn new(change: &TreeChange, path: &BStr) -> Self {
        let (id, mode) = change.id_and_entry_mode();
        Self {
            path: path.to_owned(),
            mode,
            id: id.to_owned(),
            in_changed_directory: matches!(change.relation(), Some(Relation::ChildOfParent(_))),
        }
    }

    fn name(&self) -> &[u8] {
        self.path
            .rsplit(|&byte| byte == b'/')
            .next()
            .unwrap_or_default()
    }

    fn has_kind_of(&self, other: &Self) -> bool {
        (is_file(self.mode) && is_file(other.mode)) || self.mode.kind() == other.mode.kind()
    }
}

struct Pair {
    source: Entry,
    target: Entry,
}

/// gix's order of matching: exact renames, similar renames, exact copies and
/// similar copies. A target takes part until it is matched.
fn pairs(
    git_repo: &gix::Repository,
    changes: Vec<(TreeChange, BString)>,
) -> Result<Vec<Pair>, PortError> {
    let mut platform = diff_platform(git_repo)?;
    let mut modified = Vec::new();
    let mut moved = Vec::new();
    for (change, path) in changes {
        match change {
            TreeChange::Modification { .. } => modified.push(Entry::new(&change, path.as_bstr())),
            TreeChange::Addition { .. } | TreeChange::Deletion { .. } => moved.push((change, path)),
        }
    }
    let ExactRenames {
        mut pairs,
        directories_with_edits,
        mut added,
        mut deleted,
    } = exact_renames(git_repo, &mut platform, moved)?;
    for entries in [&mut added, &mut deleted, &mut modified] {
        entries.sort_by(|left, right| (left.id, &left.path).cmp(&(right.id, &right.path)));
    }
    let mut similarity = Similarity::new(git_repo, platform);

    if within_limit(
        deleted.len() + directories_with_edits,
        added.len() + directories_with_edits,
    ) {
        let mut unmatched = Vec::with_capacity(added.len());
        for target in added {
            match similarity.closest(&target, &deleted)? {
                Some(source) => pairs.push(Pair {
                    source: deleted.remove(source),
                    target,
                }),
                None => unmatched.push(target),
            }
        }
        added = unmatched;
    }

    let mut unmatched = Vec::with_capacity(added.len());
    for target in added {
        match identical(&target, &modified) {
            Some(source) => pairs.push(Pair {
                source: source.clone(),
                target,
            }),
            None => unmatched.push(target),
        }
    }

    if within_limit(modified.len(), unmatched.len()) {
        for target in unmatched {
            if let Some(source) = similarity.closest(&target, &modified)? {
                pairs.push(Pair {
                    source: modified[source].clone(),
                    target,
                });
            }
        }
    }
    Ok(pairs)
}

fn within_limit(sources: usize, targets: usize) -> bool {
    sources.saturating_mul(targets) <= PAIR_LIMIT.pow(2)
}

struct ExactRenames {
    pairs: Vec<Pair>,
    /// Directories gix links because a file moved between them. It does so after
    /// similar renames, so they still count towards that step's limit.
    directories_with_edits: usize,
    added: Vec<Entry>,
    deleted: Vec<Entry>,
}

fn exact_renames(
    git_repo: &gix::Repository,
    platform: &mut gix::diff::blob::Platform,
    moved: Vec<(TreeChange, BString)>,
) -> Result<ExactRenames, PortError> {
    let mut tracker = Tracker::new(gix::diff::Rewrites {
        copies: None,
        percentage: None,
        limit: PAIR_LIMIT,
        track_empty: false,
    });
    for (change, path) in moved {
        tracker.try_push_change(change, path.as_bstr());
    }
    let mut found = ExactRenames {
        pairs: Vec::new(),
        directories_with_edits: 0,
        added: Vec::new(),
        deleted: Vec::new(),
    };
    tracker
        .emit(
            |target, source| {
                let entry = Entry::new(&target.change, target.location);
                match (source, &target.change) {
                    (Some(source), _) => {
                        let source = Entry::new(source.change, source.location);
                        if source.id != entry.id {
                            found.directories_with_edits += 1;
                        }
                        found.pairs.push(Pair {
                            source,
                            target: entry,
                        });
                    }
                    (None, TreeChange::Deletion { .. }) => found.deleted.push(entry),
                    (None, _) => found.added.push(entry),
                }
                ControlFlow::Continue(())
            },
            platform,
            &git_repo.objects,
            |_| Ok::<_, Infallible>(()),
        )
        .map_err(failed)?;
    Ok(found)
}

/// `sources` come sorted by id.
fn identical<'a>(target: &Entry, sources: &'a [Entry]) -> Option<&'a Entry> {
    if target.id.is_empty_blob() && !target.in_changed_directory {
        return None;
    }
    let first = sources.partition_point(|source| source.id < target.id);
    let matching = || {
        sources[first..]
            .iter()
            .take_while(|source| source.id == target.id)
            .filter(|source| source.has_kind_of(target))
    };
    matching()
        .find(|source| source.name() == target.name())
        .or_else(|| matching().next())
}

struct Similarity<'repo> {
    git_repo: &'repo gix::Repository,
    platform: gix::diff::blob::Platform,
    hasher: RandomState,
    sizes: HashMap<gix::ObjectId, u64>,
    /// Nothing for a binary file.
    lines: HashMap<gix::ObjectId, Option<Vec<Line>>>,
}

/// A distinct line, with the bytes all its repetitions take. Lines compare by
/// hash: a collision can only make two files look closer than they are, which
/// costs a diff and never hides a match.
struct Line {
    hash: u64,
    bytes: u64,
}

impl<'repo> Similarity<'repo> {
    fn new(git_repo: &'repo gix::Repository, platform: gix::diff::blob::Platform) -> Self {
        Self {
            git_repo,
            platform,
            hasher: RandomState::new(),
            sizes: HashMap::new(),
            lines: HashMap::new(),
        }
    }

    /// The most similar source, then one with the target's file name, then the
    /// first one.
    fn closest(&mut self, target: &Entry, sources: &[Entry]) -> Result<Option<usize>, PortError> {
        if !is_file(target.mode) || target.id.is_empty_blob() {
            return Ok(None);
        }
        let mut best: Option<(usize, f32, bool)> = None;
        for (index, source) in sources.iter().enumerate() {
            let needed = best.map_or(SIMILARITY, |(_, score, _)| score);
            if !is_file(source.mode) || !self.could_score(source, target, needed)? {
                continue;
            }
            let Some(score) = self.score(source, target)? else {
                continue;
            };
            let same_name = source.name() == target.name();
            let better = best.is_none_or(|(_, best, best_has_name)| match score.total_cmp(&best) {
                Ordering::Greater => true,
                Ordering::Equal => same_name && !best_has_name,
                Ordering::Less => false,
            });
            if score >= SIMILARITY && better {
                best = Some((index, score, same_name));
            }
        }
        Ok(best.map(|(index, _, _)| index))
    }

    /// No diff keeps more than the smaller file, nor more than the lines both
    /// files have in any order.
    fn could_score(
        &mut self,
        source: &Entry,
        target: &Entry,
        needed: f32,
    ) -> Result<bool, PortError> {
        let source_size = self.size(source.id)?;
        let target_size = self.size(target.id)?;
        let (smaller, larger, size, larger_size) = if source_size <= target_size {
            (source.id, target.id, source_size, target_size)
        } else {
            (target.id, source.id, target_size, source_size)
        };
        if share(size, larger_size) < needed {
            return Ok(false);
        }
        self.read_lines(smaller)?;
        self.read_lines(larger)?;
        let (Some(lines), Some(others)) = (&self.lines[&smaller], &self.lines[&larger]) else {
            return Ok(false);
        };
        let mut others = others.iter().peekable();
        let mut shared = size;
        for line in lines {
            while others.next_if(|other| other.hash < line.hash).is_some() {}
            let found = others
                .next_if(|other| other.hash == line.hash)
                .map_or(0, |other| other.bytes);
            shared -= line.bytes.saturating_sub(found);
            if share(shared, larger_size) < needed {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn size(&mut self, id: gix::ObjectId) -> Result<u64, PortError> {
        if let Some(&size) = self.sizes.get(&id) {
            return Ok(size);
        }
        let size = self.git_repo.find_header(id).map_err(failed)?.size();
        self.sizes.insert(id, size);
        Ok(size)
    }

    fn read_lines(&mut self, id: gix::ObjectId) -> Result<(), PortError> {
        if self.lines.contains_key(&id) {
            return Ok(());
        }
        let blob = self.git_repo.find_object(id).map_err(failed)?;
        let start = &blob.data[..blob.data.len().min(BINARY_CHECK_BYTES)];
        let lines = (!start.contains(&0)).then(|| {
            let mut bytes: HashMap<u64, u64> = HashMap::new();
            for line in blob.data.split_inclusive(|&byte| byte == b'\n') {
                *bytes.entry(self.hasher.hash_one(line)).or_default() += line.len() as u64;
            }
            let mut lines: Vec<Line> = bytes
                .into_iter()
                .map(|(hash, bytes)| Line { hash, bytes })
                .collect();
            lines.sort_unstable_by_key(|line| line.hash);
            lines
        });
        self.lines.insert(id, lines);
        Ok(())
    }

    /// gix's similarity, or nothing when it would not diff the pair.
    fn score(&mut self, source: &Entry, target: &Entry) -> Result<Option<f32>, PortError> {
        for (entry, side) in [
            (source, ResourceKind::OldOrSource),
            (target, ResourceKind::NewOrDestination),
        ] {
            self.platform
                .set_resource(
                    entry.id,
                    entry.mode.kind(),
                    entry.path.as_bstr(),
                    side,
                    &self.git_repo.objects,
                )
                .map_err(failed)?;
        }
        let prepared = self.platform.prepare_diff().map_err(failed)?;
        let Operation::InternalDiff { algorithm } = prepared.operation else {
            return Ok(None);
        };
        let input = InternedInput::new(prepared.old.intern_source(), prepared.new.intern_source());
        let diff = Diff::compute(algorithm, &input);
        let kept: usize = (0_u32..)
            .zip(&input.before)
            .filter(|(line, _)| !diff.is_removed(*line))
            .map(|(_, token)| input.interner[*token].len())
            .sum();
        let size = |data: gix::diff::blob::platform::resource::Data<'_>| {
            data.as_slice().map_or(0, <[u8]>::len)
        };
        let larger = size(prepared.old.data).max(size(prepared.new.data));
        Ok(Some(share(kept as u64, larger as u64)))
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "gix compares the similarity as f32"
)]
fn share(bytes: u64, larger: u64) -> f32 {
    bytes as f32 / larger as f32
}

fn is_file(mode: EntryMode) -> bool {
    matches!(mode.kind(), EntryKind::Blob | EntryKind::BlobExecutable)
}

fn repo_path(path: &BString) -> Result<RepoPathBuf, PortError> {
    RepoPathBuf::from_internal_string(path.to_str().map_err(failed)?).map_err(failed)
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
    use std::path::Path;

    use reviu_core::domain::workspace::CommitId as ReviewCommitId;

    use super::*;

    struct Case {
        name: &'static str,
        base: Vec<(&'static str, String)>,
        head: Vec<(&'static str, String)>,
    }

    fn lines(count: usize, label: &str) -> String {
        (0..count).map(|line| format!("{label} {line}\n")).collect()
    }

    fn edited(text: &str, from: &str, to: &str) -> String {
        assert!(text.contains(from), "{from:?} is not in the text");
        text.replacen(from, to, 1)
    }

    /// Exactly 10 bytes per line, so sizes land on the threshold.
    fn ten_byte_lines(count: usize, label: char) -> String {
        (0..count)
            .map(|line| format!("{label} line{line:02}\n"))
            .collect()
    }

    fn cases() -> Vec<Case> {
        let big = lines(20_000, "big");
        let notes = lines(10, "note");
        let edited_notes = edited(&notes, "note 3\n", "note three\n");
        let shared = ten_byte_lines(20, 'm');
        let source = edited(&shared, "m line19\n", "m LINE19\n");
        vec![
            Case {
                name: "identical rename",
                base: vec![("a.txt", lines(20, "a"))],
                head: vec![("b.txt", lines(20, "a"))],
            },
            Case {
                name: "rename with an edit",
                base: vec![("a.txt", lines(20, "a"))],
                head: vec![("b.txt", edited(&lines(20, "a"), "a 4\n", "a four\n"))],
            },
            Case {
                name: "copy from a modified file",
                base: vec![("notes.txt", notes.clone())],
                head: vec![
                    ("notes.txt", edited_notes.clone()),
                    ("copy.txt", format!("{edited_notes}copied\n")),
                ],
            },
            Case {
                name: "large modified file beside small new files",
                base: vec![("big.pen", big.clone()), ("notes.txt", notes.clone())],
                head: vec![
                    ("big.pen", edited(&big, "big 7\n", "big seven\n")),
                    ("notes.txt", edited_notes.clone()),
                    ("copy.txt", format!("{edited_notes}copied\n")),
                    ("other.txt", lines(5, "other")),
                ],
            },
            Case {
                name: "large file alone in its folder, with a new sibling and a rename",
                base: vec![
                    ("design/big.pen", big.clone()),
                    ("old/moved.txt", lines(12, "moved")),
                ],
                head: vec![
                    ("design/big.pen", edited(&big, "big 9\n", "big nine\n")),
                    ("design/moved.txt", lines(12, "moved")),
                ],
            },
            Case {
                name: "empty files beside a large file alone in its folder",
                base: vec![
                    ("design/big.pen", big.clone()),
                    ("gone/empty.txt", String::new()),
                ],
                head: vec![
                    ("design/big.pen", edited(&big, "big 11\n", "big eleven\n")),
                    ("design/empty.txt", String::new()),
                ],
            },
            Case {
                name: "large file alone in its folder, with a new sibling two folders could have lost",
                base: vec![
                    ("design/big.pen", big.clone()),
                    ("kept/a.txt", "shared\n".to_string()),
                    ("kept/b.txt", "kept\n".to_string()),
                    ("zgone/a.txt", "shared\n".to_string()),
                ],
                head: vec![
                    ("design/big.pen", edited(&big, "big 12\n", "big twelve\n")),
                    ("design/a.txt", "shared\n".to_string()),
                    ("kept/b.txt", "kept\n".to_string()),
                ],
            },
            Case {
                name: "a whole new folder copied from a modified file",
                base: vec![("big.pen", big.clone()), ("src/notes.ts", notes.clone())],
                head: vec![
                    ("big.pen", edited(&big, "big 13\n", "big thirteen\n")),
                    ("src/notes.ts", edited_notes.clone()),
                    ("fresh/notes.ts", format!("{edited_notes}copied\n")),
                    ("fresh/other.ts", lines(4, "fresh")),
                ],
            },
            Case {
                name: "new file exactly half the size of its source",
                base: vec![("big.pen", big.clone()), ("m.txt", shared.clone())],
                head: vec![
                    ("big.pen", edited(&big, "big 15\n", "big fifteen\n")),
                    ("m.txt", source.clone()),
                    ("half.txt", ten_byte_lines(10, 'm')),
                ],
            },
            Case {
                name: "new file just under half the size of its source",
                base: vec![("m.txt", shared.clone())],
                head: vec![
                    ("m.txt", source.clone()),
                    ("under.txt", format!("{}m line9\n", ten_byte_lines(9, 'm'))),
                ],
            },
            Case {
                name: "copies of one modified file, one of them with its name",
                base: vec![
                    ("a/notes.txt", notes.clone()),
                    ("b/other.txt", notes.clone()),
                ],
                head: vec![
                    ("a/notes.txt", edited_notes.clone()),
                    ("b/other.txt", edited_notes.clone()),
                    ("c/other.txt", edited_notes.clone()),
                    ("d/fresh.txt", format!("{edited_notes}copied\n")),
                ],
            },
            Case {
                name: "two new files as close to the one deleted",
                base: vec![("a.txt", lines(12, "a"))],
                head: vec![
                    ("b.txt", format!("{}b\n", lines(12, "a"))),
                    ("c.txt", format!("{}c\n", lines(12, "a"))),
                ],
            },
            Case {
                name: "deleted files as close to a new one, one of them with its name",
                base: vec![
                    ("a/x.txt", format!("{}a\n", lines(12, "m"))),
                    ("b/kept.txt", format!("{}b\n", lines(12, "m"))),
                ],
                head: vec![("c/kept.txt", format!("{}c\n", lines(12, "m")))],
            },
            Case {
                name: "same lines in another order",
                base: vec![("a.txt", lines(12, "a"))],
                head: vec![(
                    "b.txt",
                    lines(12, "a")
                        .lines()
                        .rev()
                        .map(|line| format!("{line}\n"))
                        .collect(),
                )],
            },
            Case {
                name: "binary file with an edit",
                base: vec![("a.bin", format!("\0{}", lines(12, "a")))],
                head: vec![("b.bin", format!("\0{}b\n", lines(12, "a")))],
            },
            Case {
                name: "file with a NUL past the bytes checked for binary",
                base: vec![("a.txt", format!("{}\0\n", lines(2_000, "a")))],
                head: vec![("b.txt", format!("{}\0\nb\n", lines(2_000, "a")))],
            },
            Case {
                name: "line repeated more times in the new file",
                base: vec![("a.txt", "same\n".repeat(12))],
                head: vec![
                    ("b.txt", "same\n".repeat(20)),
                    ("c.txt", "same\n".repeat(30)),
                ],
            },
            Case {
                name: "Windows line endings and no final newline",
                base: vec![("a.txt", lines(12, "a").replace('\n', "\r\n"))],
                head: vec![
                    (
                        "b.txt",
                        format!("{}b", lines(12, "a").replace('\n', "\r\n")),
                    ),
                    ("c.txt", lines(12, "a")),
                ],
            },
            Case {
                name: "new file identical to a deleted one and to a modified one",
                base: vec![
                    ("gone.txt", edited_notes.clone()),
                    ("notes.txt", notes.clone()),
                ],
                head: vec![
                    ("notes.txt", edited_notes.clone()),
                    ("x/first.txt", edited_notes.clone()),
                    ("x/notes.txt", edited_notes.clone()),
                ],
            },
            Case {
                name: "folder moved with an edit inside",
                base: vec![
                    ("old/a.txt", lines(12, "a")),
                    ("old/b.txt", lines(12, "b")),
                    ("old/empty.txt", String::new()),
                ],
                head: vec![
                    ("new/a.txt", lines(12, "a")),
                    ("new/b.txt", format!("{}b\n", lines(12, "b"))),
                    ("new/empty.txt", String::new()),
                ],
            },
        ]
    }

    fn run_jj(root: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("jj")
            .current_dir(root)
            .env("JJ_USER", "Reviu Test")
            .env("JJ_EMAIL", "reviu@example.test")
            .args(["--config", "snapshot.max-new-file-size=0"])
            .args(args)
            .output()
            .expect("run jj");
        assert!(
            output.status.success(),
            "jj {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("utf-8")
    }

    fn write_tree(root: &Path, files: &[(&str, String)]) {
        for entry in std::fs::read_dir(root).expect("read checkout") {
            let path = entry.expect("entry").path();
            if path
                .file_name()
                .is_some_and(|name| name == ".jj" || name == ".git")
            {
                continue;
            }
            if path.is_dir() {
                std::fs::remove_dir_all(&path).expect("clear dir");
            } else {
                std::fs::remove_file(&path).expect("clear file");
            }
        }
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("create dir");
            std::fs::write(path, text).expect("write");
        }
    }

    fn commit(root: &Path, files: &[(&str, String)]) -> ReviewCommitId {
        write_tree(root, files);
        run_jj(root, &["commit", "-m", "case"]);
        let id = run_jj(root, &["log", "-r", "@-", "--no-graph", "-T", "commit_id"]);
        ReviewCommitId::new(id.trim())
    }

    fn by_target(mut records: Vec<CopyRecord>) -> Vec<CopyRecord> {
        records.sort_by(|left, right| left.target.cmp(&right.target));
        records
    }

    #[test]
    fn records_match_jj_in_every_case() {
        let jj_runs = std::process::Command::new("jj")
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success());
        if !jj_runs {
            return;
        }
        let temp = tempfile::tempdir().expect("temp dir");
        run_jj(temp.path(), &["git", "init", "repo"]);
        let root = temp.path().join("repo");
        let ranges: Vec<_> = cases()
            .into_iter()
            .map(|case| {
                run_jj(&root, &["new", "root()"]);
                let base = commit(&root, &case.base);
                let head = commit(&root, &case.head);
                (case, base, head)
            })
            .collect();

        for (case, base, head) in ranges {
            let (repo, base, head) =
                super::super::library::commit_pair(&root, &base, &head).expect("commits");
            assert_eq!(
                by_target(copy_records(&repo, &base, &head).expect("ours")),
                by_target(backend_records(&repo, &base, &head).expect("jj's")),
                "{}",
                case.name
            );
        }
    }
}
