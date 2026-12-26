use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use crate::domain::diff::{FileDiff, FileStatus, Hunk, Line, LineKind, LineText};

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

pub(crate) fn gap_start(file: &FileDiff, gap: usize) -> (u32, u32) {
    let (old, new) = preceding(file, gap);
    (old.saturating_add(1), new.saturating_add(1))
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
    expand_gaps(file, &[gap], source)
}

pub(crate) fn expand_gaps(file: &FileDiff, gaps: &[usize], source: &str) -> Option<ExpandedFile> {
    let lines: Vec<_> = source.split_terminator('\n').collect();
    let total = u32::try_from(lines.len()).ok()?;
    for line in file.hunks.iter().flat_map(|hunk| &hunk.lines) {
        if let Some(number) = line.old_no
            && *lines.get(number.checked_sub(1)? as usize)? != line.text.as_str()
        {
            return None;
        }
    }
    let mut expanded = file.clone();
    for &gap in gaps {
        insert_gap(file, &mut expanded, gap, source, &lines, total)?;
    }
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

pub(crate) fn whole(file: &FileDiff, source: &str) -> Option<ExpandedFile> {
    let lines: Vec<_> = source.split_terminator('\n').collect();
    let total = u32::try_from(lines.len()).ok()?;
    let mut body = Vec::new();
    let mut previous = (0, 0);
    for hunk in &file.hunks {
        let count = offset(hunk.old_start, hunk.old_len).checked_sub(previous.0)?;
        if offset(hunk.new_start, hunk.new_len).checked_sub(previous.1)? != count {
            return None;
        }
        for line in &hunk.lines {
            if let Some(number) = line.old_no
                && *lines.get(number.checked_sub(1)? as usize)? != line.text.as_str()
            {
                return None;
            }
        }
        body.extend(context_lines(previous, count, &lines, total, source)?);
        previous = end(hunk);
        body.extend_from_slice(&hunk.lines);
    }
    let count = total.checked_sub(previous.0)?;
    body.extend(context_lines(previous, count, &lines, total, source)?);
    let expanded = FileDiff {
        hunks: vec![Hunk {
            old_start: 1,
            new_start: 1,
            old_len: total,
            new_len: previous.1.checked_add(count)?,
            heading: String::new(),
            lines: body,
        }],
        ..file.clone()
    };
    let mut key = DefaultHasher::new();
    (file.fingerprint, source).hash(&mut key);
    Some(ExpandedFile {
        file: Arc::new(expanded),
        total,
        syntax_key: key.finish(),
    })
}

fn context_lines(
    (old, new): (u32, u32),
    count: u32,
    lines: &[&str],
    total: u32,
    source: &str,
) -> Option<Vec<Line>> {
    let stop = old.checked_add(count)?;
    new.checked_add(count)?;
    let selected = lines.get(old as usize..stop as usize)?;
    let backing = Arc::new(selected.concat());
    let mut offset = 0;
    Some(
        selected
            .iter()
            .enumerate()
            .map(|(index, text)| {
                let start = offset;
                offset += text.len();
                let step = index as u32 + 1;
                Line {
                    kind: LineKind::Context,
                    old_no: Some(old + step),
                    new_no: Some(new + step),
                    text: LineText::from_shared(Arc::clone(&backing), start, offset),
                    no_newline: old + step == total && !source.ends_with('\n'),
                }
            })
            .collect(),
    )
}

fn insert_gap(
    file: &FileDiff,
    expanded: &mut FileDiff,
    gap: usize,
    source: &str,
    lines: &[&str],
    total: u32,
) -> Option<()> {
    let (old, new) = preceding(file, gap);
    let at_end = gap == file.hunks.len();
    let count = if at_end {
        total.checked_sub(old)?
    } else {
        gap_before(file, gap)?
    };
    let mut context = context_lines((old, new), count, lines, total, source)?;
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

    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::diff::parse_git_patch;

    #[test]
    fn whole_context_fills_both_ends_and_every_gap_with_shifted_line_numbers() {
        let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,0 +2 @@\n+extra\n@@ -4 +5 @@\n-old\n+new\n";
        let file = parse_git_patch(patch).unwrap().remove(0);
        let full = whole(&file, "one\ntwo\nthree\nold\nend").unwrap();
        let lines = &full.file.hunks[0].lines;
        assert_eq!(
            lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["one", "extra", "two", "three", "old", "new", "end"]
        );
        assert_eq!((lines[6].old_no, lines[6].new_no), (Some(5), Some(6)));
        assert!(lines[6].no_newline);
        assert!(whole(&file, "one\ntwo\nthree\nother\nend").is_none());
    }

    #[test]
    fn expanded_context_shares_one_backing_and_does_not_claim_patch_source() {
        let patch =
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -3,1 +3,1 @@\n-old\n+new\n";
        let file = parse_git_patch(patch).unwrap().remove(0);
        let expanded = expand(&file, 0, "1\n2\nold\n").expect("expanded");
        let lines = &expanded.file.hunks[0].lines;
        let context: Vec<_> = lines
            .iter()
            .filter(|line| line.kind == LineKind::Context)
            .collect();
        assert_eq!(
            context
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            vec!["1", "2"]
        );
        assert_eq!(
            context[1].text.as_str().as_ptr(),
            context[0].text.as_str().as_ptr().wrapping_add(1)
        );
        assert_eq!(expanded.file.source_patch(), None);
        assert!(lines.iter().any(|line| line.text == "new"));
    }
}
