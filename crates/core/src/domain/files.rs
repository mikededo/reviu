use crate::domain::fnv1a_64;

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
    fingerprint: u64,
}

impl FileText {
    pub fn new(text: String) -> Self {
        let starts = line_starts(&text);
        let columns = starts
            .iter()
            .enumerate()
            .filter_map(|(index, _)| line_at(&text, &starts, index))
            .map(line_columns)
            .max()
            .unwrap_or_default();
        let fingerprint = fnv1a_64(text.as_bytes());
        Self {
            text,
            starts,
            columns,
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
