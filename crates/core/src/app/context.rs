use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use crate::domain::diff::{FileDiff, FileStatus, Hunk, Line, LineKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpandedFile {
    pub file: Arc<FileDiff>,
    pub total: u32,
    pub syntax_key: u64,
}

// A zero-length range starts immediately after the numbered line.
fn offset(start: u32, len: u32) -> u32 {
    if len == 0 {
        start
    } else {
        start.saturating_sub(1)
    }
}

fn end(hunk: &Hunk) -> (u32, u32) {
    (
        offset(hunk.old_start, hunk.old_len).saturating_add(hunk.old_len),
        offset(hunk.new_start, hunk.new_len).saturating_add(hunk.new_len),
    )
}

fn preceding(file: &FileDiff, gap: usize) -> (u32, u32) {
    gap.checked_sub(1)
        .and_then(|i| file.hunks.get(i))
        .map_or((0, 0), end)
}

pub(crate) fn gap_before(file: &FileDiff, gap: usize) -> Option<u32> {
    let hunk = file.hunks.get(gap)?;
    let (old, new) = preceding(file, gap);
    let count = offset(hunk.old_start, hunk.old_len).checked_sub(old)?;
    let right = offset(hunk.new_start, hunk.new_len).checked_sub(new)?;
    (count > 0 && count == right).then_some(count)
}

pub(crate) fn tail(file: &FileDiff, total: Option<u32>) -> bool {
    let Some(last) = file.hunks.last() else {
        return false;
    };
    if let Some(total) = total {
        return total > end(last).0;
    }
    // Both adapters request three context lines. A shorter suffix has already reached EOF.
    !matches!(file.status, FileStatus::Added | FileStatus::Deleted)
        && last
            .lines
            .iter()
            .rev()
            .take_while(|line| line.kind == LineKind::Context && !line.no_newline)
            .take(3)
            .count()
            == 3
}

pub(crate) fn tail_count(file: &ExpandedFile) -> Option<u32> {
    file.total.checked_sub(end(file.file.hunks.last()?).0)
}

pub fn expand(file: &FileDiff, gap: usize, source: &str) -> Option<ExpandedFile> {
    let lines: Vec<_> = source.split_terminator('\n').collect();
    let total = u32::try_from(lines.len()).ok()?;
    for line in file.hunks.iter().flat_map(|hunk| &hunk.lines) {
        if let Some(number) = line.old_no
            && *lines.get(number.checked_sub(1)? as usize)? != line.text
        {
            return None;
        }
    }
    let (old, new) = preceding(file, gap);
    let at_end = gap == file.hunks.len();
    let count = if at_end {
        total.checked_sub(old)?
    } else {
        gap_before(file, gap)?
    };
    let stop = old.checked_add(count)?;
    new.checked_add(count)?;
    let mut context: Vec<_> = lines
        .get(old as usize..stop as usize)?
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let step = index as u32 + 1;
            Line {
                kind: LineKind::Context,
                old_no: Some(old + step),
                new_no: Some(new + step),
                text: (*text).to_owned(),
                no_newline: old + step == total && !source.ends_with('\n'),
            }
        })
        .collect();

    let mut expanded = file.clone();
    let hunk = if at_end {
        expanded.hunks.last_mut()?
    } else {
        expanded.hunks.get_mut(gap)?
    };
    if at_end {
        hunk.lines.append(&mut context);
    } else {
        context.append(&mut hunk.lines);
        hunk.lines = context;
    }
    hunk.old_len = hunk.old_len.checked_add(count)?;
    hunk.new_len = hunk.new_len.checked_add(count)?;
    if let Some(number) = hunk.lines.iter().find_map(|line| line.old_no) {
        hunk.old_start = number;
    }
    if let Some(number) = hunk.lines.iter().find_map(|line| line.new_no) {
        hunk.new_start = number;
    }

    // Review identity belongs to the patch. Highlight offsets belong to this projection.
    let mut key = DefaultHasher::new();
    file.fingerprint.hash(&mut key);
    source.hash(&mut key);
    for hunk in &expanded.hunks {
        (hunk.old_start, hunk.old_len).hash(&mut key);
    }
    Some(ExpandedFile {
        file: Arc::new(expanded),
        total,
        syntax_key: key.finish(),
    })
}
