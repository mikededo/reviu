use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::domain::files::FileText;
use crate::domain::workspace::RepoPath;

pub const MAX_RENDER_BYTES: usize = 256 * 1024;
pub const MAX_RENDER_LINES: usize = 5 * 1024;
pub const MAX_RENDER_LINE_CHARS: usize = 20_000;
pub const MAX_TABLE_COLUMNS: usize = 64;
pub const MAX_TABLE_CELLS: usize = 32 * 1024;
// An answer is drawn whole, a file only where it shows.
pub const MAX_ANSWER_CELLS: usize = 2_000;
pub const MAX_IMAGE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MarkdownView {
    #[default]
    Formatted,
    Text,
}

impl MarkdownView {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "formatted" => Some(Self::Formatted),
            "text" => Some(Self::Text),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Formatted => "formatted",
            Self::Text => "text",
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

pub fn is_markdown_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let Some((_, extension)) = name.rsplit_once('.') else {
        return false;
    };
    extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown")
}

pub fn fits_file(text: &FileText) -> bool {
    text.as_str().len() <= MAX_RENDER_BYTES
        && text.line_count() <= MAX_RENDER_LINES
        && text.longest_line_chars() <= MAX_RENDER_LINE_CHARS
        && text.tables_fit()
}

/// Whether the tables stay small once the parser fills their missing cells:
/// every row gets as many as the header, however short its source is.
pub fn tables_fit(text: &str, max_cells: usize) -> bool {
    let (mut columns, mut cells) = (0, 0);
    for line in text.lines() {
        let line = line.trim_matches([' ', '\t', '>']);
        if line.is_empty() {
            columns = 0;
        } else if columns == 0
            && line.contains('|')
            && line.contains('-')
            && line
                .bytes()
                .all(|byte| matches!(byte, b'|' | b'-' | b':' | b' ' | b'\t'))
        {
            columns = line
                .split('|')
                .filter(|cell| !cell.trim().is_empty())
                .count();
        }
        cells += columns;
        if columns > MAX_TABLE_COLUMNS || cells > max_cells {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MarkdownPresentation {
    pub available: bool,
    pub formatted: bool,
}

pub fn split_front_matter(text: &str) -> (Option<&str>, &str) {
    let Some(first_end) = text.find('\n') else {
        return (None, text);
    };
    let first = text[..first_end].trim_end_matches('\r');
    if first != "---" {
        return (None, text);
    }
    let start = first_end + 1;
    let first_property = text[start..].lines().next().unwrap_or_default();
    if !first_property.split_once(':').is_some_and(|(key, value)| {
        !key.is_empty()
            && key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            && (value.is_empty() || value.starts_with(char::is_whitespace))
    }) {
        return (None, text);
    }
    let mut cursor = start;
    while cursor <= text.len() {
        let line_end = text[cursor..]
            .find('\n')
            .map_or(text.len(), |offset| cursor + offset);
        let line = text[cursor..line_end]
            .trim_end_matches('\r')
            .trim_end_matches('\n');
        if line == "---" || line == "..." {
            let front_end = text[start..cursor]
                .trim_end_matches('\n')
                .trim_end_matches('\r');
            let body_start = if line_end < text.len() {
                line_end + 1
            } else {
                text.len()
            };
            return (Some(front_end), &text[body_start..]);
        }
        if line_end >= text.len() {
            break;
        }
        cursor = line_end + 1;
    }
    (None, text)
}

pub enum Destination<'a> {
    Web(&'a str),
    Local(PathBuf),
}

pub fn destination<'a>(document: &str, target: &'a str) -> Option<Destination<'a>> {
    let decoded = String::from_utf8(percent_decode(target.as_bytes())?).ok()?;
    if decoded.chars().any(char::is_control) {
        return None;
    }
    let target = target.trim();
    if let Some((protocol, rest)) = target.split_once("://") {
        let has_authority = !rest.starts_with(['/', '\\', '?', '#']) && !rest.is_empty();
        return (has_authority
            && (protocol.eq_ignore_ascii_case("https") || protocol.eq_ignore_ascii_case("http")))
        .then_some(Destination::Web(target));
    }
    let cut = target.find(['#', '?']).unwrap_or(target.len());
    let path = String::from_utf8(percent_decode(&target.as_bytes()[..cut])?).ok()?;
    if path.is_empty() || path.starts_with(['/', '\\']) || path.contains(':') {
        return None;
    }
    let parent = Path::new(document)
        .parent()
        .unwrap_or_else(|| Path::new(""));
    Some(Destination::Local(parent.join(path)))
}

fn percent_decode(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let high = hex(bytes[index + 1])?;
            let low = hex(bytes[index + 2])?;
            out.push(high * 16 + low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    Some(out)
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn relative_path(root: &Path, path: &Path) -> Option<RepoPath> {
    let relative = path.strip_prefix(root).ok()?.to_str()?;
    (!relative.is_empty()).then(|| RepoPath::new(relative))
}
