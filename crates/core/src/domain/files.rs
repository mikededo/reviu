use crate::domain::workspace::CommitId;
use crate::domain::{fnv1a_64, markdown};

pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const BINARY_PROBE_BYTES: usize = 8000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileContent {
    Text(FileText),
    Binary,
    TooLarge { bytes: u64 },
    Missing,
}

impl FileContent {
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Self::TooLarge {
                bytes: bytes.len() as u64,
            };
        }
        let probe = &bytes[..bytes.len().min(BINARY_PROBE_BYTES)];
        if probe.contains(&0) {
            return Self::Binary;
        }
        Self::Text(FileText::new(String::from_utf8_lossy(&bytes).into_owned()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileText {
    text: String,
    starts: Vec<usize>,
    columns: usize,
    longest_line_chars: usize,
    tables_fit: bool,
    fingerprint: u64,
}

impl FileText {
    pub fn new(text: String) -> Self {
        let starts = line_starts(&text);
        let (mut columns, mut longest_line_chars) = (0, 0);
        for index in 0..starts.len() {
            if let Some(line) = line_at(&text, &starts, index) {
                let (chars, wide) = line.chars().fold((0, 0), |(chars, wide), ch| {
                    (chars + 1, wide + usize::from(ch == '\t' || !ch.is_ascii()))
                });
                columns = columns.max(chars + wide);
                longest_line_chars = longest_line_chars.max(chars);
            }
        }
        let fingerprint = fnv1a_64(text.as_bytes());
        let tables_fit = markdown::tables_fit(&text, markdown::MAX_TABLE_CELLS);
        Self {
            text,
            starts,
            columns,
            longest_line_chars,
            tables_fit,
            fingerprint,
        }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn line_count(&self) -> usize {
        self.starts.len()
    }

    pub fn line(&self, index: usize) -> Option<&str> {
        line_at(&self.text, &self.starts, index)
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    pub fn longest_line_chars(&self) -> usize {
        self.longest_line_chars
    }

    pub fn tables_fit(&self) -> bool {
        self.tables_fit
    }

    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }
}

pub fn line_columns(line: &str) -> usize {
    line.chars()
        .map(|char| {
            if char == '\t' || !char.is_ascii() {
                2
            } else {
                1
            }
        })
        .sum()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameLine {
    pub commit: Option<CommitId>,
    pub author: String,
    pub time: Option<i64>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileBlame {
    lines: Vec<u32>,
    entries: Vec<BlameLine>,
}

impl FileBlame {
    pub fn new(lines: Vec<u32>, entries: Vec<BlameLine>) -> Self {
        Self { lines, entries }
    }

    pub fn uncommitted(text: &str) -> Self {
        let count = text.split_terminator('\n').count().max(1);
        Self::new(
            vec![0; count],
            vec![BlameLine {
                commit: None,
                author: String::new(),
                time: None,
                summary: String::new(),
            }],
        )
    }

    pub fn line(&self, index: usize) -> Option<&BlameLine> {
        let entry = usize::try_from(*self.lines.get(index)?).ok()?;
        self.entries.get(entry)
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const WEEK: i64 = 7 * DAY;
const MONTH: i64 = 30 * DAY;
const YEAR: i64 = 365 * DAY;

pub fn relative_time(time: i64, now: i64) -> String {
    let elapsed = now.saturating_sub(time);
    if elapsed < MINUTE {
        return "ahora".to_string();
    }
    if elapsed < HOUR {
        return format!("hace {} min", elapsed / MINUTE);
    }
    if elapsed < DAY {
        return format!("hace {} h", elapsed / HOUR);
    }
    if elapsed < 2 * DAY {
        return "ayer".to_string();
    }
    if elapsed < WEEK {
        return format!("hace {} días", elapsed / DAY);
    }
    if elapsed < MONTH {
        return format!("hace {} sem", elapsed / WEEK);
    }
    if elapsed < 2 * MONTH {
        return "hace 1 mes".to_string();
    }
    if elapsed < YEAR {
        return format!("hace {} meses", elapsed / MONTH);
    }
    if elapsed < 2 * YEAR {
        return "hace 1 año".to_string();
    }
    format!("hace {} años", elapsed / YEAR)
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' && index + 1 < text.len() {
            starts.push(index + 1);
        }
    }
    starts
}

fn line_at<'a>(text: &'a str, starts: &[usize], index: usize) -> Option<&'a str> {
    let start = *starts.get(index)?;
    let end = starts.get(index + 1).copied().unwrap_or(text.len());
    let line = &text[start..end];
    Some(match line.strip_suffix('\n') {
        Some(line) => line.strip_suffix('\r').unwrap_or(line),
        None => line,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_time_uses_spanish_units() {
        let now = 1_700_000_000_i64;
        assert_eq!(relative_time(now + 30, now), "ahora");
        assert_eq!(relative_time(now - 59, now), "ahora");
        assert_eq!(relative_time(now - 5 * MINUTE, now), "hace 5 min");
        assert_eq!(relative_time(now - 3 * HOUR, now), "hace 3 h");
        assert_eq!(relative_time(now - DAY, now), "ayer");
        assert_eq!(relative_time(now - 6 * DAY, now), "hace 6 días");
        assert_eq!(relative_time(now - 3 * WEEK, now), "hace 3 sem");
        assert_eq!(relative_time(now - 4 * MONTH, now), "hace 4 meses");
        assert_eq!(relative_time(now - 2 * YEAR, now), "hace 2 años");
        assert_eq!(relative_time(now - MONTH, now), "hace 1 mes");
        assert_eq!(relative_time(now - YEAR, now), "hace 1 año");
    }

    #[test]
    fn file_blame_shares_entries_and_bounds_lines() {
        let entry = BlameLine {
            commit: Some(CommitId::new("abc")),
            author: "Ana".to_string(),
            time: Some(10),
            summary: "change".to_string(),
        };
        let blame = FileBlame::new(vec![0, 0, 0], vec![entry.clone()]);
        assert_eq!(blame.len(), 3);
        assert!(!blame.is_empty());
        assert_eq!(blame.line(0), Some(&entry));
        assert_eq!(blame.line(2), Some(&entry));
        assert_eq!(blame.line(3), None);
        assert!(FileBlame::new(Vec::new(), Vec::new()).is_empty());
    }
}
