use serde::{Deserialize, Serialize};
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    pub text: String,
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
    start: usize,
    text: &'a str,
}

pub fn parse_git_patch(patch: &str) -> Result<Vec<FileDiff>, PatchError> {
    let lines = split_lines(patch);
    let mut files = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        if lines[i].text.is_empty() {
            i += 1;
            continue;
        }
        if !lines[i].text.starts_with("diff --git ") {
            return Err(PatchError::ExpectedDiffHeader { line: i + 1 });
        }
        let section_start = lines[i].start;
        let header_rest = lines[i].text.strip_prefix("diff --git ").unwrap_or("");
        let (git_old, git_new) = parse_diff_git_paths(header_rest, i + 1)?;
        i += 1;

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

        while i < lines.len() {
            let text = lines[i].text;
            let line_no = i + 1;

            if text.starts_with("diff --git ") {
                break;
            }
            if text.starts_with("@@") {
                let header = parse_hunk_header(text, line_no)?;
                i += 1;
                let mut hunk_lines: Vec<Line> = Vec::new();
                let mut old_seen = 0u32;
                let mut new_seen = 0u32;
                let mut old_no = header.old_start;
                let mut new_no = header.new_start;

                while old_seen < header.old_len || new_seen < header.new_len {
                    if i >= lines.len() {
                        return Err(PatchError::TruncatedHunk { line: line_no });
                    }
                    let raw = lines[i].text;
                    let content_line_no = i + 1;
                    if raw.starts_with('\\') {
                        mark_no_newline(&mut hunks, &mut hunk_lines, content_line_no)?;
                        i += 1;
                        continue;
                    }
                    let Some(prefix) = raw.chars().next() else {
                        return Err(PatchError::MalformedHunkLine {
                            line: content_line_no,
                        });
                    };
                    let content = &raw[prefix.len_utf8()..];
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
                                text: content.to_string(),
                                no_newline: false,
                            });
                            old_no += 1;
                            new_no += 1;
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
                                text: content.to_string(),
                                no_newline: false,
                            });
                            new_no += 1;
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
                                text: content.to_string(),
                                no_newline: false,
                            });
                            old_no += 1;
                            old_seen += 1;
                            deletions += 1;
                        }
                        _ => {
                            return Err(PatchError::MalformedHunkLine {
                                line: content_line_no,
                            });
                        }
                    }
                    i += 1;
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
                i += 1;
                continue;
            }
            if text.is_empty() {
                i += 1;
                continue;
            }
            if text.starts_with("new file mode ") {
                new_file = true;
                i += 1;
                continue;
            }
            if text.starts_with("deleted file mode ") {
                deleted_file = true;
                i += 1;
                continue;
            }
            if text.starts_with("old mode ") || text.starts_with("new mode ") {
                i += 1;
                continue;
            }
            if text.starts_with("similarity index ")
                || text.starts_with("dissimilarity index ")
                || text.starts_with("index ")
            {
                i += 1;
                continue;
            }
            if let Some(rest) = text.strip_prefix("rename from ") {
                renamed = true;
                rename_from = Some(unquote_path(rest, line_no)?);
                i += 1;
                continue;
            }
            if let Some(rest) = text.strip_prefix("rename to ") {
                renamed = true;
                rename_to = Some(unquote_path(rest, line_no)?);
                i += 1;
                continue;
            }
            if let Some(rest) = text.strip_prefix("copy from ") {
                copied = true;
                copy_from = Some(unquote_path(rest, line_no)?);
                i += 1;
                continue;
            }
            if let Some(rest) = text.strip_prefix("copy to ") {
                copied = true;
                copy_to = Some(unquote_path(rest, line_no)?);
                i += 1;
                continue;
            }
            if let Some(rest) = text.strip_prefix("--- ") {
                if rest == "/dev/null" {
                    old_null = true;
                } else {
                    header_old = Some(header_path(rest, "a/", line_no)?);
                }
                i += 1;
                continue;
            }
            if let Some(rest) = text.strip_prefix("+++ ") {
                if rest == "/dev/null" {
                    new_null = true;
                } else {
                    header_new = Some(header_path(rest, "b/", line_no)?);
                }
                i += 1;
                continue;
            }
            if text.starts_with("Binary files ") {
                binary = true;
                i += 1;
                continue;
            }
            if text == "GIT binary patch" {
                binary = true;
                i += 1;
                while i < lines.len() && !lines[i].text.starts_with("diff --git ") {
                    i += 1;
                }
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

        let section_end = if i < lines.len() {
            lines[i].start
        } else {
            patch.len()
        };
        let fingerprint = fnv1a_64(&patch.as_bytes()[section_start..section_end]);

        files.push(FileDiff {
            path: RepoPath::new(path),
            old_path: old_path.map(RepoPath::new),
            status,
            binary,
            hunks,
            additions,
            deletions,
            fingerprint,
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

fn split_lines(patch: &str) -> Vec<SourceLine<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in patch.bytes().enumerate() {
        if byte == b'\n' {
            lines.push(SourceLine {
                start,
                text: &patch[start..index],
            });
            start = index + 1;
        }
    }
    if start < patch.len() {
        lines.push(SourceLine {
            start,
            text: &patch[start..],
        });
    }
    lines
}

pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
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
