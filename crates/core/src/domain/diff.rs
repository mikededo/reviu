use std::fmt;
use std::mem::size_of;
use std::ops::Deref;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

use crate::domain::workspace::{DiffRange, RepoPath};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diff {
    pub range: DiffRange,
    pub files: Vec<FileDiff>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    pub path: RepoPath,
    pub old_path: Option<RepoPath>,
    pub status: FileStatus,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
    pub additions: u32,
    pub deletions: u32,
    pub fingerprint: u64,
    /// Section hash that survives a rebase shifting its line numbers and index line.
    pub content_fingerprint: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_mode: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_mode: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub old_start: u32,
    pub old_len: u32,
    pub new_start: u32,
    pub new_len: u32,
    pub heading: String,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

impl FileDiff {
    pub fn facts_fingerprint(&self) -> u64 {
        let mut hash = fnv1a_64(b"file-facts");
        let status = match self.status {
            FileStatus::Added => 1,
            FileStatus::Modified => 2,
            FileStatus::Deleted => 3,
            FileStatus::Renamed => 4,
            FileStatus::Copied => 5,
        };
        hash = fnv1a_64_update(hash, &[status]);
        let path = self.old_path.as_ref().map_or("", |path| path.as_str());
        hash = fnv1a_64_update(hash, &(path.len() as u32).to_be_bytes());
        hash = fnv1a_64_update(hash, path.as_bytes());
        for mode in [self.old_mode, self.new_mode] {
            match mode {
                Some(mode) => {
                    hash = fnv1a_64_update(hash, &[1]);
                    hash = fnv1a_64_update(hash, &mode.to_be_bytes());
                }
                None => hash = fnv1a_64_update(hash, &[0]),
            }
        }
        hash
    }

    /// Raw patch section backing this file's parsed lines.
    ///
    /// Only canonical parser output can be reused. Context expansion, replacement
    /// text or deserialization may leave a file with mixed or missing sources.
    pub fn source_patch(&self) -> Option<&str> {
        let mut lines = self.hunks.iter().flat_map(|hunk| &hunk.lines);
        let first = &lines.next()?.text;
        if !lines.all(|line| Arc::ptr_eq(&first.source, &line.text.source)) {
            return None;
        }
        first.patch_source()
    }
}

#[derive(Clone)]
pub struct LineText {
    source: Arc<String>,
    start: usize,
    end: usize,
}

impl LineText {
    pub fn as_str(&self) -> &str {
        self.source.get(self.start..self.end).unwrap_or("")
    }

    pub(crate) fn from_shared(source: Arc<String>, start: usize, end: usize) -> Self {
        let len = source.len();
        let start = start.min(len);
        let end = end.min(len).max(start);
        Self { source, start, end }
    }

    pub(crate) fn allocation_id(&self) -> usize {
        Arc::as_ptr(&self.source) as usize
    }

    pub(crate) fn allocation_bytes(&self) -> usize {
        self.source
            .capacity()
            .saturating_add(size_of::<String>())
            .saturating_add(2 * size_of::<usize>())
    }

    fn from_string(text: String) -> Self {
        let end = text.len();
        Self {
            source: Arc::new(text),
            start: 0,
            end,
        }
    }

    fn patch_source(&self) -> Option<&str> {
        self.source.get(self.start..self.end)?;
        let source = self.source.as_str();
        if self.start == 0 || !source.starts_with("diff --git ") {
            return None;
        }
        Some(source)
    }
}

impl fmt::Debug for LineText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("LineText").field(&self.as_str()).finish()
    }
}

impl fmt::Display for LineText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Deref for LineText {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for LineText {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl From<String> for LineText {
    fn from(text: String) -> Self {
        Self::from_string(text)
    }
}

impl From<&str> for LineText {
    fn from(text: &str) -> Self {
        Self::from_string(text.to_owned())
    }
}

impl PartialEq for LineText {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for LineText {}

impl PartialEq<str> for LineText {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for LineText {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<LineText> for &str {
    fn eq(&self, other: &LineText) -> bool {
        *self == other.as_str()
    }
}

impl Serialize for LineText {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for LineText {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer).map(Self::from)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    pub text: LineText,
    pub no_newline: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PatchError {
    #[error("line {line}: expected a diff header")]
    ExpectedDiffHeader { line: usize },
    #[error("line {line}: malformed diff header: {reason}")]
    MalformedDiffHeader { line: usize, reason: String },
    #[error("line {line}: malformed hunk header: {header}")]
    MalformedHunkHeader { line: usize, header: String },
    #[error("line {line}: malformed hunk line")]
    MalformedHunkLine { line: usize },
    #[error("line {line}: hunk ended before its declared length")]
    TruncatedHunk { line: usize },
    #[error("line {line}: invalid quoted path")]
    InvalidPath { line: usize },
    #[error("line {line}: unexpected no-newline marker")]
    UnexpectedNoNewline { line: usize },
    #[error("line {line}: unrecognized patch line: {text}")]
    UnrecognizedLine { line: usize, text: String },
}

struct SourceLine<'a> {
    number: usize,
    start: usize,
    text: &'a str,
}

pub fn parse_git_patch(patch: &str) -> Result<Vec<FileDiff>, PatchError> {
    parse_git_patch_with_fingerprints(patch, &[])
}

/// [`parse_git_patch`] for a caller that already holds the first sections'
/// fingerprints: `known[i]` is the [`fnv1a_64`] of the `i`th file's section,
/// from its `diff --git` line to the next one.
pub fn parse_git_patch_with_fingerprints(
    patch: &str,
    known: &[u64],
) -> Result<Vec<FileDiff>, PatchError> {
    let mut lines = source_lines(patch).peekable();
    let mut files = Vec::new();

    while let Some(header) = lines.next() {
        if header.text.is_empty() {
            continue;
        }
        let Some(header_rest) = header.text.strip_prefix("diff --git ") else {
            return Err(PatchError::ExpectedDiffHeader {
                line: header.number,
            });
        };
        let (git_old, git_new) = parse_diff_git_paths(header_rest, header.number)?;
        let header_start = header.start;
        let section_end = patch
            .get(header_start..)
            .and_then(|rest| rest.find("\ndiff --git "))
            .map_or(patch.len(), |offset| {
                header_start.saturating_add(offset).saturating_add(1)
            });
        let section = patch.get(header_start..section_end).unwrap_or("");
        let mut source: Option<Arc<String>> = None;

        let mut new_file = false;
        let mut deleted_file = false;
        let mut renamed = false;
        let mut copied = false;
        let mut rename_from: Option<String> = None;
        let mut rename_to: Option<String> = None;
        let mut copy_from: Option<String> = None;
        let mut copy_to: Option<String> = None;
        let mut header_old: Option<String> = None;
        let mut header_new: Option<String> = None;
        let mut old_null = false;
        let mut new_null = false;
        let mut binary = false;
        let mut hunks: Vec<Hunk> = Vec::new();
        let mut additions = 0u32;
        let mut deletions = 0u32;
        let mut old_mode: Option<u32> = None;
        let mut new_mode: Option<u32> = None;

        while let Some(line) = lines.next_if(|line| !line.text.starts_with("diff --git ")) {
            let text = line.text;
            let line_no = line.number;
            if text.starts_with("@@") {
                let header = parse_hunk_header(text, line_no)?;
                // Both sides include context. Reserve the lower bound, capped because
                // the header is untrusted until we have consumed the hunk.
                let reserve = header.old_len.max(header.new_len).min(4096) as usize;
                let mut hunk_lines: Vec<Line> = Vec::with_capacity(reserve);
                let mut old_seen = 0u32;
                let mut new_seen = 0u32;
                let mut old_no = header.old_start;
                let mut new_no = header.new_start;

                while old_seen < header.old_len || new_seen < header.new_len {
                    let Some(line) = lines.next() else {
                        return Err(PatchError::TruncatedHunk { line: line_no });
                    };
                    let raw = line.text;
                    let content_line_no = line.number;
                    if raw.starts_with('\\') {
                        mark_no_newline(&mut hunks, &mut hunk_lines, content_line_no)?;
                        continue;
                    }
                    let Some(prefix) = raw.chars().next() else {
                        return Err(PatchError::MalformedHunkLine {
                            line: content_line_no,
                        });
                    };
                    let content = &raw[prefix.len_utf8()..];
                    let text_start = line
                        .start
                        .saturating_add(prefix.len_utf8())
                        .saturating_sub(header_start);
                    let text_end = text_start.saturating_add(content.len());
                    let source = source.get_or_insert_with(|| Arc::new(section.to_string()));
                    let text = || LineText::from_shared(Arc::clone(source), text_start, text_end);
                    match prefix {
                        ' ' => {
                            if old_seen >= header.old_len || new_seen >= header.new_len {
                                return Err(PatchError::MalformedHunkLine {
                                    line: content_line_no,
                                });
                            }
                            hunk_lines.push(Line {
                                kind: LineKind::Context,
                                old_no: Some(old_no),
                                new_no: Some(new_no),
                                text: text(),
                                no_newline: false,
                            });
                            old_no = old_no.saturating_add(1);
                            new_no = new_no.saturating_add(1);
                            old_seen += 1;
                            new_seen += 1;
                        }
                        '+' => {
                            if new_seen >= header.new_len {
                                return Err(PatchError::MalformedHunkLine {
                                    line: content_line_no,
                                });
                            }
                            hunk_lines.push(Line {
                                kind: LineKind::Added,
                                old_no: None,
                                new_no: Some(new_no),
                                text: text(),
                                no_newline: false,
                            });
                            new_no = new_no.saturating_add(1);
                            new_seen += 1;
                            additions += 1;
                        }
                        '-' => {
                            if old_seen >= header.old_len {
                                return Err(PatchError::MalformedHunkLine {
                                    line: content_line_no,
                                });
                            }
                            hunk_lines.push(Line {
                                kind: LineKind::Removed,
                                old_no: Some(old_no),
                                new_no: None,
                                text: text(),
                                no_newline: false,
                            });
                            old_no = old_no.saturating_add(1);
                            old_seen += 1;
                            deletions += 1;
                        }
                        _ => {
                            return Err(PatchError::MalformedHunkLine {
                                line: content_line_no,
                            });
                        }
                    }
                }

                hunks.push(Hunk {
                    old_start: header.old_start,
                    old_len: header.old_len,
                    new_start: header.new_start,
                    new_len: header.new_len,
                    heading: header.heading,
                    lines: hunk_lines,
                });
                continue;
            }
            if text.starts_with('\\') {
                mark_no_newline(&mut hunks, &mut [], line_no)?;
                continue;
            }
            if text.is_empty() {
                continue;
            }
            if let Some(mode) = text.strip_prefix("new file mode ") {
                new_file = true;
                new_mode = parse_file_mode(mode);
                continue;
            }
            if let Some(mode) = text.strip_prefix("deleted file mode ") {
                deleted_file = true;
                old_mode = parse_file_mode(mode);
                continue;
            }
            if let Some(mode) = text.strip_prefix("old mode ") {
                old_mode = parse_file_mode(mode);
                continue;
            }
            if let Some(mode) = text.strip_prefix("new mode ") {
                new_mode = parse_file_mode(mode);
                continue;
            }
            if let Some(rest) = text.strip_prefix("index ") {
                if old_mode.is_none()
                    && new_mode.is_none()
                    && let Some(mode) = rest.split_whitespace().nth(1).and_then(parse_file_mode)
                {
                    old_mode = Some(mode);
                    new_mode = Some(mode);
                }
                continue;
            }
            if text.starts_with("similarity index ") || text.starts_with("dissimilarity index ") {
                continue;
            }
            if let Some(rest) = text.strip_prefix("rename from ") {
                renamed = true;
                rename_from = Some(unquote_path(rest, line_no)?);
                continue;
            }
            if let Some(rest) = text.strip_prefix("rename to ") {
                renamed = true;
                rename_to = Some(unquote_path(rest, line_no)?);
                continue;
            }
            if let Some(rest) = text.strip_prefix("copy from ") {
                copied = true;
                copy_from = Some(unquote_path(rest, line_no)?);
                continue;
            }
            if let Some(rest) = text.strip_prefix("copy to ") {
                copied = true;
                copy_to = Some(unquote_path(rest, line_no)?);
                continue;
            }
            if let Some(rest) = text.strip_prefix("--- ") {
                if rest == "/dev/null" {
                    old_null = true;
                } else {
                    header_old = Some(header_path(rest, "a/", line_no)?);
                }
                continue;
            }
            if let Some(rest) = text.strip_prefix("+++ ") {
                if rest == "/dev/null" {
                    new_null = true;
                } else {
                    header_new = Some(header_path(rest, "b/", line_no)?);
                }
                continue;
            }
            if text.starts_with("Binary files ") {
                binary = true;
                continue;
            }
            if text == "GIT binary patch" {
                binary = true;
                while lines
                    .next_if(|line| !line.text.starts_with("diff --git "))
                    .is_some()
                {}
                break;
            }
            return Err(PatchError::UnrecognizedLine {
                line: line_no,
                text: text.to_string(),
            });
        }

        let status = if new_file || old_null {
            FileStatus::Added
        } else if deleted_file || new_null {
            FileStatus::Deleted
        } else if renamed {
            FileStatus::Renamed
        } else if copied {
            FileStatus::Copied
        } else {
            FileStatus::Modified
        };

        let (path, old_path) = match status {
            FileStatus::Added => (
                header_new.or(rename_to).or(copy_to).unwrap_or(git_new),
                None,
            ),
            FileStatus::Deleted => (
                header_old.or(rename_from).or(copy_from).unwrap_or(git_old),
                None,
            ),
            FileStatus::Renamed => (
                rename_to.or(header_new).unwrap_or(git_new),
                Some(rename_from.or(header_old).unwrap_or(git_old)),
            ),
            FileStatus::Copied => (
                copy_to.or(header_new).unwrap_or(git_new),
                Some(copy_from.or(header_old).unwrap_or(git_old)),
            ),
            FileStatus::Modified => (header_new.unwrap_or(git_new), None),
        };

        let fingerprint = known
            .get(files.len())
            .copied()
            .unwrap_or_else(|| fnv1a_64(section.as_bytes()));
        let content_fingerprint = content_fingerprint(section, &hunks, binary, fingerprint);

        files.push(FileDiff {
            path: RepoPath::new(path),
            old_path: old_path.map(RepoPath::new),
            status,
            binary,
            hunks,
            additions,
            deletions,
            fingerprint,
            content_fingerprint,
            old_mode,
            new_mode,
        });
    }

    Ok(files)
}

struct HunkHeader {
    old_start: u32,
    old_len: u32,
    new_start: u32,
    new_len: u32,
    heading: String,
}

fn source_lines(patch: &str) -> impl Iterator<Item = SourceLine<'_>> {
    let mut offset = 0;
    patch
        .split_terminator('\n')
        .enumerate()
        .map(move |(index, text)| {
            let start = offset;
            offset += text.len() + 1;
            SourceLine {
                number: index + 1,
                start,
                text,
            }
        })
}

pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

pub(crate) fn fnv1a_64_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn content_fingerprint(section: &str, hunks: &[Hunk], binary: bool, fallback: u64) -> u64 {
    if binary || hunks.is_empty() {
        return fallback;
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut remaining: Option<(u32, u32)> = None;
    let mut parsed = hunks.iter();
    for raw in section.split_inclusive('\n') {
        let line = raw.strip_suffix('\n').unwrap_or(raw);
        if let Some((old_left, new_left)) = remaining.as_mut() {
            hash = fnv1a_64_update(hash, raw.as_bytes());
            match line.as_bytes().first() {
                Some(b' ') => {
                    *old_left = old_left.saturating_sub(1);
                    *new_left = new_left.saturating_sub(1);
                }
                Some(b'+') => *new_left = new_left.saturating_sub(1),
                Some(b'-') => *old_left = old_left.saturating_sub(1),
                _ => {}
            }
            if *old_left == 0 && *new_left == 0 {
                remaining = None;
            }
            continue;
        }
        if line.starts_with("@@") {
            hash = fnv1a_64_update(hash, b"@@");
            if raw.ends_with('\n') {
                hash = fnv1a_64_update(hash, b"\n");
            }
            if let Some(hunk) = parsed.next() {
                remaining = Some((hunk.old_len, hunk.new_len));
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("index ") {
            hash = fnv1a_64_update(hash, b"index");
            if let Some(mode) = rest.split_whitespace().nth(1) {
                hash = fnv1a_64_update(hash, b" ");
                hash = fnv1a_64_update(hash, mode.as_bytes());
            }
            if raw.ends_with('\n') {
                hash = fnv1a_64_update(hash, b"\n");
            }
            continue;
        }
        hash = fnv1a_64_update(hash, raw.as_bytes());
    }
    hash
}

fn parse_file_mode(text: &str) -> Option<u32> {
    let text = text.trim();
    u32::from_str_radix(text, 8).ok()
}

fn mark_no_newline(
    hunks: &mut [Hunk],
    current: &mut [Line],
    line_no: usize,
) -> Result<(), PatchError> {
    if let Some(line) = current.last_mut() {
        line.no_newline = true;
        return Ok(());
    }
    if let Some(line) = hunks.last_mut().and_then(|hunk| hunk.lines.last_mut()) {
        line.no_newline = true;
        return Ok(());
    }
    Err(PatchError::UnexpectedNoNewline { line: line_no })
}

fn malformed_hunk(line: usize, header: &str) -> PatchError {
    PatchError::MalformedHunkHeader {
        line,
        header: header.to_string(),
    }
}

fn parse_hunk_header(text: &str, line_no: usize) -> Result<HunkHeader, PatchError> {
    let rest = text
        .strip_prefix("@@ -")
        .ok_or_else(|| malformed_hunk(line_no, text))?;
    let (old_part, rest) = rest
        .split_once(' ')
        .ok_or_else(|| malformed_hunk(line_no, text))?;
    let new_part_and_after = rest
        .strip_prefix('+')
        .ok_or_else(|| malformed_hunk(line_no, text))?;
    let (new_part, after) = new_part_and_after
        .split_once(" @@")
        .ok_or_else(|| malformed_hunk(line_no, text))?;
    let (old_start, old_len) =
        parse_range(old_part).ok_or_else(|| malformed_hunk(line_no, text))?;
    let (new_start, new_len) =
        parse_range(new_part).ok_or_else(|| malformed_hunk(line_no, text))?;
    if old_start.checked_add(old_len.saturating_sub(1)).is_none()
        || new_start.checked_add(new_len.saturating_sub(1)).is_none()
    {
        return Err(malformed_hunk(line_no, text));
    }
    let heading = after.strip_prefix(' ').unwrap_or(after).to_string();
    Ok(HunkHeader {
        old_start,
        old_len,
        new_start,
        new_len,
        heading,
    })
}

fn parse_range(part: &str) -> Option<(u32, u32)> {
    match part.split_once(',') {
        Some((start, len)) => Some((start.parse().ok()?, len.parse().ok()?)),
        None => Some((part.parse().ok()?, 1)),
    }
}

fn parse_diff_git_paths(rest: &str, line_no: usize) -> Result<(String, String), PatchError> {
    if rest.starts_with('"') {
        let (first, consumed) = parse_quoted(rest, line_no)?;
        let after =
            rest[consumed..]
                .strip_prefix(' ')
                .ok_or_else(|| PatchError::MalformedDiffHeader {
                    line: line_no,
                    reason: "missing second path".to_string(),
                })?;
        let second = if after.starts_with('"') {
            let (second, consumed) = parse_quoted(after, line_no)?;
            if consumed != after.len() {
                return Err(PatchError::InvalidPath { line: line_no });
            }
            second
        } else {
            after.to_string()
        };
        return Ok((strip_prefix(&first, "a/"), strip_prefix(&second, "b/")));
    }

    if let Some(quote_index) = rest.find('"') {
        let first = rest[..quote_index].strip_suffix(' ').ok_or_else(|| {
            PatchError::MalformedDiffHeader {
                line: line_no,
                reason: "missing space before quoted path".to_string(),
            }
        })?;
        let (second, consumed) = parse_quoted(&rest[quote_index..], line_no)?;
        if quote_index + consumed != rest.len() {
            return Err(PatchError::InvalidPath { line: line_no });
        }
        return Ok((strip_prefix(first, "a/"), strip_prefix(&second, "b/")));
    }

    if !rest.starts_with("a/") {
        return Err(PatchError::MalformedDiffHeader {
            line: line_no,
            reason: "missing a/ prefix".to_string(),
        });
    }

    let mut search = 0;
    while let Some(found) = rest[search..].find(" b/") {
        let index = search + found;
        let old = &rest[2..index];
        let new = &rest[index + 3..];
        if old == new {
            return Ok((old.to_string(), new.to_string()));
        }
        search = index + 1;
    }

    if let Some(index) = rest.find(" b/")
        && index >= 2
    {
        let old = &rest[2..index];
        let new = &rest[index + 3..];
        if !new.is_empty() {
            return Ok((old.to_string(), new.to_string()));
        }
    }

    Err(PatchError::MalformedDiffHeader {
        line: line_no,
        reason: "could not split paths".to_string(),
    })
}

fn parse_quoted(input: &str, line_no: usize) -> Result<(String, usize), PatchError> {
    let bytes = input.as_bytes();
    if bytes.first() != Some(&b'"') {
        return Err(PatchError::InvalidPath { line: line_no });
    }
    let mut out = Vec::new();
    let mut i = 1;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                let value = String::from_utf8(out)
                    .map_err(|_| PatchError::InvalidPath { line: line_no })?;
                return Ok((value, i + 1));
            }
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    return Err(PatchError::InvalidPath { line: line_no });
                }
                match bytes[i] {
                    b'a' => {
                        out.push(0x07);
                        i += 1;
                    }
                    b'b' => {
                        out.push(0x08);
                        i += 1;
                    }
                    b'f' => {
                        out.push(0x0c);
                        i += 1;
                    }
                    b'n' => {
                        out.push(b'\n');
                        i += 1;
                    }
                    b'r' => {
                        out.push(b'\r');
                        i += 1;
                    }
                    b't' => {
                        out.push(b'\t');
                        i += 1;
                    }
                    b'v' => {
                        out.push(0x0b);
                        i += 1;
                    }
                    b'\\' => {
                        out.push(b'\\');
                        i += 1;
                    }
                    b'"' => {
                        out.push(b'"');
                        i += 1;
                    }
                    b'0'..=b'7' => {
                        let mut value: u32 = 0;
                        let mut digits = 0;
                        while digits < 3 && i < bytes.len() && (b'0'..=b'7').contains(&bytes[i]) {
                            value = value * 8 + u32::from(bytes[i] - b'0');
                            i += 1;
                            digits += 1;
                        }
                        if value > 255 {
                            return Err(PatchError::InvalidPath { line: line_no });
                        }
                        out.push(value as u8);
                    }
                    other => {
                        out.push(other);
                        i += 1;
                    }
                }
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    Err(PatchError::InvalidPath { line: line_no })
}

fn unquote_path(input: &str, line_no: usize) -> Result<String, PatchError> {
    if input.starts_with('"') {
        let (path, consumed) = parse_quoted(input, line_no)?;
        if consumed != input.len() {
            return Err(PatchError::InvalidPath { line: line_no });
        }
        Ok(path)
    } else {
        Ok(input.to_string())
    }
}

fn header_path(rest: &str, prefix: &str, line_no: usize) -> Result<String, PatchError> {
    let path = rest.strip_suffix('\t').unwrap_or(rest);
    let unquoted = unquote_path(path, line_no)?;
    Ok(strip_prefix(&unquoted, prefix))
}

fn strip_prefix(value: &str, prefix: &str) -> String {
    value.strip_prefix(prefix).unwrap_or(value).to_string()
}
