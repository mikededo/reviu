use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

#[cfg(debug_assertions)]
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(debug_assertions)]
static MOVE_COMPARISONS: AtomicU64 = AtomicU64::new(0);

#[cfg(debug_assertions)]
#[doc(hidden)]
pub fn move_comparisons() -> u64 {
    MOVE_COMPARISONS.load(Ordering::Relaxed)
}

use crate::domain::diff::{Diff, FileDiff, Line, LineKind};
use crate::domain::review::Side;
use crate::domain::workspace::RepoPath;

const MAX_WORD_DIFF_BYTES: usize = 1000;
const MAX_WORD_TOKEN_PRODUCT: usize = 62_500;
const MIN_MOVE_LINES: usize = 3;
const MIN_MOVE_ALNUM_LINES: usize = 3;
const MAX_MOVE_DIFF_LINES: u32 = 50_000;

const WHITESPACE_EXTENSIONS: &[&str] = &[
    "rs", "js", "mjs", "cjs", "ts", "mts", "cts", "go", "json", "c", "h", "cc", "cpp", "c++",
    "cxx", "hpp", "hh", "hxx", "cs", "java", "lua", "luau",
];

const OPERATOR_CHARS: &str = "+-*/=<>!&|^%?:.~@$";
const LINE_END_KEYWORDS: &[&str] = &[
    "return", "throw", "break", "continue", "yield", "async", "goto",
];

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WordMarks {
    pub removed: Vec<Range<usize>>,
    pub added: Vec<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveTarget {
    pub file: usize,
    pub path: RepoPath,
    pub side: Side,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDetail {
    path: RepoPath,
    whitespace: BTreeSet<(Side, u32)>,
    moved: BTreeMap<(Side, u32), Option<MoveTarget>>,
}

impl FileDetail {
    pub fn path(&self) -> &RepoPath {
        &self.path
    }

    pub fn is_whitespace(&self, side: Side, line: u32) -> bool {
        self.whitespace.contains(&(side, line))
    }

    pub fn is_moved(&self, side: Side, line: u32) -> bool {
        self.moved.contains_key(&(side, line))
    }

    pub fn move_link(&self, side: Side, line: u32) -> Option<&MoveTarget> {
        self.moved.get(&(side, line))?.as_ref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiffDetail {
    files: Vec<FileDetail>,
    qualified_names: BTreeMap<RepoPath, String>,
}

impl DiffDetail {
    pub fn analyze(diff: &Diff) -> DiffDetail {
        let mut files: Vec<FileDetail> = diff
            .files
            .iter()
            .map(|file| FileDetail {
                path: file.path.clone(),
                whitespace: whitespace_lines(file),
                moved: BTreeMap::new(),
            })
            .collect();
        compute_moves(diff, &mut files);
        let qualified_names = qualified_names(diff);
        DiffDetail {
            files,
            qualified_names,
        }
    }

    pub fn file(&self, index: usize) -> Option<&FileDetail> {
        self.files.get(index)
    }

    pub fn file_for_path(&self, path: &str) -> Option<&FileDetail> {
        self.files.iter().find(|file| file.path.as_str() == path)
    }

    pub(crate) fn short_path<'a>(&'a self, path: &'a RepoPath) -> &'a str {
        self.qualified_names
            .get(path)
            .map(String::as_str)
            .unwrap_or_else(|| path.as_str().rsplit('/').next().unwrap_or(path.as_str()))
    }
}

fn path_suffixes(path: &str) -> impl Iterator<Item = &str> {
    path.rmatch_indices('/')
        .map(|(index, _)| &path[index + 1..])
        .chain(std::iter::once(path))
}

fn qualified_names(diff: &Diff) -> BTreeMap<RepoPath, String> {
    let mut counts = HashMap::new();
    for file in &diff.files {
        for suffix in path_suffixes(file.path.as_str()) {
            *counts.entry(suffix).or_insert(0usize) += 1;
        }
    }
    diff.files
        .iter()
        .filter_map(|file| {
            let path = file.path.as_str();
            let mut suffixes = path_suffixes(path);
            let name = suffixes.next()?;
            (counts[name] > 1).then(|| {
                let shortest = suffixes.find(|suffix| counts[suffix] == 1).unwrap_or(path);
                (file.path.clone(), shortest.to_owned())
            })
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    Word,
    Whitespace,
    Operator,
    Other,
}

#[derive(Debug, Clone, Copy)]
struct Token<'a> {
    start: usize,
    end: usize,
    text: &'a str,
    kind: TokenKind,
}

fn is_operator(ch: char) -> bool {
    OPERATOR_CHARS.contains(ch)
}

fn tokenize(text: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, first)) = chars.next() {
        let kind = if first.is_whitespace() {
            TokenKind::Whitespace
        } else if first.is_alphanumeric() || first == '_' {
            TokenKind::Word
        } else if is_operator(first) {
            TokenKind::Operator
        } else {
            TokenKind::Other
        };
        let mut end = start + first.len_utf8();
        if kind != TokenKind::Other {
            while let Some(&(next, ch)) = chars.peek() {
                let continues = match kind {
                    TokenKind::Whitespace => ch.is_whitespace(),
                    TokenKind::Word => ch.is_alphanumeric() || ch == '_',
                    TokenKind::Operator => is_operator(ch),
                    TokenKind::Other => false,
                };
                if !continues {
                    break;
                }
                chars.next();
                end = next + ch.len_utf8();
            }
        }
        tokens.push(Token {
            start,
            end,
            text: &text[start..end],
            kind,
        });
    }
    tokens
}

fn non_whitespace_chars(tokens: &[Token<'_>]) -> usize {
    tokens
        .iter()
        .filter(|token| token.kind != TokenKind::Whitespace)
        .map(|token| token.text.chars().count())
        .sum()
}

fn token_weight(token: &Token<'_>) -> u64 {
    let mut non_whitespace = 0u64;
    let mut whitespace = 0u64;
    for ch in token.text.chars() {
        if ch.is_whitespace() {
            whitespace += 1;
        } else {
            non_whitespace += 1;
        }
    }
    (non_whitespace << 32) | whitespace
}

fn token_ranges(text: &str, tokens: &[Token<'_>], changed: &[bool]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (token, &is_changed) in tokens.iter().zip(changed) {
        if !is_changed {
            continue;
        }
        if let Some(last) = ranges.last_mut() {
            let gap = &text[last.end..token.start];
            if last.end >= token.start || gap.chars().all(char::is_whitespace) {
                last.end = token.end;
                continue;
            }
        }
        ranges.push(token.start..token.end);
    }
    ranges
}

fn lcs_matches(left: &[Token<'_>], right: &[Token<'_>]) -> (Vec<bool>, Vec<bool>) {
    let n = left.len();
    let m = right.len();
    let mut left_matched = vec![false; n];
    let mut right_matched = vec![false; m];
    if n == 0 || m == 0 {
        return (left_matched, right_matched);
    }
    let width = m + 1;
    let mut table = vec![0u64; (n + 1) * width];
    for i in 1..=n {
        let left_weight = token_weight(&left[i - 1]);
        for j in 1..=m {
            table[i * width + j] = if left[i - 1].text == right[j - 1].text {
                table[(i - 1) * width + j - 1] + left_weight
            } else {
                table[(i - 1) * width + j].max(table[i * width + j - 1])
            };
        }
    }
    let mut i = n;
    let mut j = m;
    while i > 0 && j > 0 {
        if left[i - 1].text == right[j - 1].text
            && table[i * width + j] == table[(i - 1) * width + j - 1] + token_weight(&left[i - 1])
        {
            left_matched[i - 1] = true;
            right_matched[j - 1] = true;
            i -= 1;
            j -= 1;
        } else if table[(i - 1) * width + j] >= table[i * width + j - 1] {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    (left_matched, right_matched)
}

pub fn word_marks(removed: &str, added: &str) -> WordMarks {
    if removed.len() > MAX_WORD_DIFF_BYTES || added.len() > MAX_WORD_DIFF_BYTES {
        return WordMarks::default();
    }
    let left = tokenize(removed);
    let right = tokenize(added);
    if left.is_empty() && right.is_empty() {
        return WordMarks::default();
    }
    if left.len().saturating_mul(right.len()) > MAX_WORD_TOKEN_PRODUCT {
        return WordMarks::default();
    }
    let mut prefix = 0;
    while prefix < left.len() && prefix < right.len() && left[prefix].text == right[prefix].text {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < left.len() - prefix
        && suffix < right.len() - prefix
        && left[left.len() - 1 - suffix].text == right[right.len() - 1 - suffix].text
    {
        suffix += 1;
    }
    let mut left_matched = vec![false; left.len()];
    let mut right_matched = vec![false; right.len()];
    for index in 0..prefix {
        left_matched[index] = true;
        right_matched[index] = true;
    }
    for index in 0..suffix {
        left_matched[left.len() - 1 - index] = true;
        right_matched[right.len() - 1 - index] = true;
    }
    let left_mid = &left[prefix..left.len() - suffix];
    let right_mid = &right[prefix..right.len() - suffix];
    let (mid_left, mid_right) = lcs_matches(left_mid, right_mid);
    left_matched[prefix..prefix + mid_left.len()].copy_from_slice(&mid_left);
    right_matched[prefix..prefix + mid_right.len()].copy_from_slice(&mid_right);

    let shared: usize = left
        .iter()
        .zip(&left_matched)
        .filter(|(token, matched)| **matched && token.kind != TokenKind::Whitespace)
        .map(|(token, _)| token.text.chars().count())
        .sum();
    let longer = non_whitespace_chars(&left).max(non_whitespace_chars(&right));
    if longer == 0 || shared * 2 < longer {
        return WordMarks::default();
    }
    let left_changed: Vec<bool> = left_matched.iter().map(|matched| !matched).collect();
    let right_changed: Vec<bool> = right_matched.iter().map(|matched| !matched).collect();
    WordMarks {
        removed: token_ranges(removed, &left, &left_changed),
        added: token_ranges(added, &right, &right_changed),
    }
}

pub fn paired_line(lines: &[Line], index: usize) -> Option<usize> {
    let line = lines.get(index)?;
    let kind = line.kind;
    if kind == LineKind::Context {
        return None;
    }
    let run_start = |mut at: usize, kind: LineKind| {
        while at > 0 && lines[at - 1].kind == kind {
            at -= 1;
        }
        at
    };
    let run_end = |mut at: usize, kind: LineKind| {
        while at < lines.len() && lines[at].kind == kind {
            at += 1;
        }
        at
    };
    let start = run_start(index, kind);
    let end = run_end(index, kind);
    let offset = index - start;
    match kind {
        LineKind::Removed => {
            if end < lines.len() && lines[end].kind == LineKind::Added {
                let added_end = run_end(end, LineKind::Added);
                let added_len = added_end - end;
                (offset < added_len).then_some(end + offset)
            } else {
                None
            }
        }
        LineKind::Added => {
            if start > 0 && lines[start - 1].kind == LineKind::Removed {
                let removed_start = run_start(start - 1, LineKind::Removed);
                let removed_len = start - removed_start;
                (offset < removed_len).then_some(removed_start + offset)
            } else {
                None
            }
        }
        LineKind::Context => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Language {
    Rust,
    Javascript,
    Typescript,
    Lua,
    Luau,
    Other,
}

fn file_extension(path: &str) -> Option<&str> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let (_, extension) = name.rsplit_once('.')?;
    (!extension.is_empty()).then_some(extension)
}

fn supports_whitespace(path: &str) -> bool {
    file_extension(path).is_some_and(|extension| {
        WHITESPACE_EXTENSIONS
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

fn language_of(path: &str) -> Language {
    let Some(extension) = file_extension(path) else {
        return Language::Other;
    };
    if extension.eq_ignore_ascii_case("rs") {
        Language::Rust
    } else if ["js", "mjs", "cjs"]
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
    {
        Language::Javascript
    } else if ["ts", "mts", "cts"]
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
    {
        Language::Typescript
    } else if extension.eq_ignore_ascii_case("lua") {
        Language::Lua
    } else if extension.eq_ignore_ascii_case("luau") {
        Language::Luau
    } else {
        Language::Other
    }
}

fn whitespace_side<'a>(lines: &[&'a Line], language: Language) -> Option<Vec<&'a str>> {
    let mut tokens = Vec::new();
    for line in lines {
        let text = line.text.as_str();
        if text.starts_with('#')
            || text.contains("//")
            || text.contains("/*")
            || text.contains("*/")
            || text.contains('\\')
            || text.contains('`')
            || text.contains("\"\"\"")
            || text.contains("[[")
            || text.contains("[=")
        {
            return None;
        }
        if matches!(language, Language::Lua | Language::Luau) && text.contains("--") {
            return None;
        }
        if language == Language::Rust && text.contains('\'') {
            return None;
        }
        let trimmed = text.trim_start_matches(|ch: char| ch.is_ascii_whitespace());
        if trimmed.starts_with("++") || trimmed.starts_with("--") {
            return None;
        }
        let line_tokens = whitespace_line_tokens(text, language)?;
        if let Some(&last) = line_tokens.last()
            && LINE_END_KEYWORDS.contains(&last)
        {
            return None;
        }
        tokens.extend(line_tokens);
    }
    Some(tokens)
}

fn whitespace_line_tokens(text: &str, language: Language) -> Option<Vec<&str>> {
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < text.len() {
        let ch = text[index..].chars().next()?;
        if ch.is_ascii_whitespace() {
            index += ch.len_utf8();
            continue;
        }
        if ch == '"' || ch == '\'' {
            if let Some(previous) = text[..index].chars().next_back()
                && (previous.is_alphanumeric() || matches!(previous, '_' | '#' | '@' | '$'))
            {
                return None;
            }
            let start = index;
            let quote = ch;
            index += ch.len_utf8();
            let mut escaped = false;
            let mut closed = false;
            while index < text.len() {
                let next = text[index..].chars().next()?;
                index += next.len_utf8();
                if escaped {
                    escaped = false;
                } else if next == '\\' {
                    escaped = true;
                } else if next == quote {
                    closed = true;
                    break;
                }
            }
            if !closed {
                return None;
            }
            tokens.push(&text[start..index]);
            continue;
        }
        if ch.is_alphanumeric() || ch == '_' {
            let start = index;
            index += ch.len_utf8();
            while index < text.len() {
                let next = text[index..].chars().next()?;
                if !(next.is_alphanumeric() || next == '_') {
                    break;
                }
                index += next.len_utf8();
            }
            tokens.push(&text[start..index]);
            continue;
        }
        if is_operator(ch) {
            let start = index;
            index += ch.len_utf8();
            while index < text.len() {
                let next = text[index..].chars().next()?;
                if !is_operator(next) {
                    break;
                }
                index += next.len_utf8();
            }
            let token = &text[start..index];
            if matches!(language, Language::Javascript | Language::Typescript)
                && token.contains('/')
            {
                return None;
            }
            tokens.push(token);
            continue;
        }
        tokens.push(&text[index..index + ch.len_utf8()]);
        index += ch.len_utf8();
    }
    Some(tokens)
}

fn is_blank(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_whitespace())
}

fn whitespace_lines(file: &FileDiff) -> BTreeSet<(Side, u32)> {
    let mut whitespace = BTreeSet::new();
    if file.binary || !supports_whitespace(file.path.as_str()) {
        return whitespace;
    }
    let language = language_of(file.path.as_str());
    for hunk in &file.hunks {
        let mut index = 0;
        while index < hunk.lines.len() {
            if hunk.lines[index].kind == LineKind::Context {
                index += 1;
                continue;
            }
            let start = index;
            while index < hunk.lines.len() && hunk.lines[index].kind != LineKind::Context {
                index += 1;
            }
            let block = &hunk.lines[start..index];
            let removed: Vec<(usize, &Line)> = block
                .iter()
                .enumerate()
                .filter(|(_, line)| line.kind == LineKind::Removed)
                .collect();
            let added: Vec<(usize, &Line)> = block
                .iter()
                .enumerate()
                .filter(|(_, line)| line.kind == LineKind::Added)
                .collect();
            let same_block = match (removed.is_empty(), added.is_empty()) {
                (false, false) => {
                    let same_last_line = removed.last().map(|(_, line)| line.no_newline)
                        == added.last().map(|(_, line)| line.no_newline);
                    if !same_last_line {
                        false
                    } else {
                        let removed_lines: Vec<&Line> =
                            removed.iter().map(|(_, line)| *line).collect();
                        let added_lines: Vec<&Line> = added.iter().map(|(_, line)| *line).collect();
                        match (
                            whitespace_side(&removed_lines, language),
                            whitespace_side(&added_lines, language),
                        ) {
                            (Some(left), Some(right)) => left == right,
                            _ => false,
                        }
                    }
                }
                (false, true) => removed.iter().all(|(_, line)| is_blank(line.text.as_str())),
                (true, false) => added.iter().all(|(_, line)| is_blank(line.text.as_str())),
                (true, true) => false,
            };
            if same_block {
                for (_, line) in removed {
                    if let Some(number) = line.old_no {
                        whitespace.insert((Side::Old, number));
                    }
                }
                for (_, line) in added {
                    if let Some(number) = line.new_no {
                        whitespace.insert((Side::New, number));
                    }
                }
            }
        }
    }
    whitespace
}

#[derive(Clone, Copy)]
struct RunLine<'a> {
    file: usize,
    side: Side,
    number: u32,
    text: &'a str,
}

struct Run<'a> {
    kind: LineKind,
    block: usize,
    lines: Vec<RunLine<'a>>,
}

fn has_alnum(text: &str) -> bool {
    text.chars().any(|ch| ch.is_alphanumeric())
}

fn change_runs<'a>(
    file: &'a FileDiff,
    file_index: usize,
    block: &mut usize,
    runs: &mut Vec<Run<'a>>,
) {
    for hunk in &file.hunks {
        let mut index = 0;
        while index < hunk.lines.len() {
            if hunk.lines[index].kind == LineKind::Context {
                index += 1;
                continue;
            }
            let block_id = *block;
            *block += 1;
            while index < hunk.lines.len() && hunk.lines[index].kind != LineKind::Context {
                let kind = hunk.lines[index].kind;
                let start = index;
                while index < hunk.lines.len()
                    && hunk.lines[index].kind == kind
                    && hunk.lines[index].kind != LineKind::Context
                {
                    index += 1;
                }
                if kind == LineKind::Context {
                    break;
                }
                let mut lines = Vec::with_capacity(index - start);
                for line in &hunk.lines[start..index] {
                    let (side, number) = match kind {
                        LineKind::Removed => (Side::Old, line.old_no),
                        LineKind::Added => (Side::New, line.new_no),
                        LineKind::Context => continue,
                    };
                    let Some(number) = number else {
                        continue;
                    };
                    lines.push(RunLine {
                        file: file_index,
                        side,
                        number,
                        text: line.text.as_str(),
                    });
                }
                if !lines.is_empty() {
                    runs.push(Run {
                        kind,
                        block: block_id,
                        lines,
                    });
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct AcceptedKey {
    file: usize,
    side: Side,
    number: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct WindowKey<'a>([&'a str; 3]);

fn exact_window<'a>(run: &Run<'a>, start: usize) -> WindowKey<'a> {
    WindowKey([
        run.lines[start].text,
        run.lines[start + 1].text,
        run.lines[start + 2].text,
    ])
}

fn loose_line(text: &str) -> &str {
    text.trim_start_matches(|ch: char| ch.is_ascii_whitespace())
}

fn loose_window<'a>(run: &Run<'a>, start: usize) -> WindowKey<'a> {
    WindowKey([
        loose_line(run.lines[start].text),
        loose_line(run.lines[start + 1].text),
        loose_line(run.lines[start + 2].text),
    ])
}

struct Occurrences {
    count: usize,
    first: (usize, usize),
}

fn record<'a>(
    map: &mut HashMap<WindowKey<'a>, Occurrences>,
    key: WindowKey<'a>,
    at: (usize, usize),
) {
    map.entry(key)
        .and_modify(|entry| entry.count += 1)
        .or_insert(Occurrences {
            count: 1,
            first: at,
        });
}

fn lines_match(removed: &RunLine<'_>, added: &RunLine<'_>, loose: bool) -> bool {
    #[cfg(debug_assertions)]
    MOVE_COMPARISONS.fetch_add(1, Ordering::Relaxed);
    if !loose {
        return removed.text == added.text;
    }
    let removed_blank = is_blank(removed.text);
    let added_blank = is_blank(added.text);
    if removed_blank || added_blank {
        return removed_blank && added_blank;
    }
    loose_line(removed.text) == loose_line(added.text)
}

fn leading_indent(text: &str) -> &str {
    let trimmed = text.trim_start_matches(|ch: char| ch.is_ascii_whitespace());
    &text[..text.len() - trimmed.len()]
}

fn common_prefix<'a>(left: &'a str, right: &str) -> &'a str {
    let mut end = 0;
    for (a, b) in left.bytes().zip(right.bytes()) {
        if a != b {
            break;
        }
        end += 1;
    }
    &left[..end]
}

fn uniform_indent_change(removed: &[RunLine<'_>], added: &[RunLine<'_>]) -> bool {
    let mut removed_common: Option<&str> = None;
    let mut added_common: Option<&str> = None;
    for (left, right) in removed.iter().zip(added) {
        if is_blank(left.text) {
            continue;
        }
        let left_indent = leading_indent(left.text);
        let right_indent = leading_indent(right.text);
        removed_common = Some(match removed_common {
            Some(current) => common_prefix(current, left_indent),
            None => left_indent,
        });
        added_common = Some(match added_common {
            Some(current) => common_prefix(current, right_indent),
            None => right_indent,
        });
    }
    let (Some(removed_common), Some(added_common)) = (removed_common, added_common) else {
        return true;
    };
    removed.iter().zip(added).all(|(left, right)| {
        if is_blank(left.text) {
            return true;
        }
        let left_rest = leading_indent(left.text)
            .strip_prefix(removed_common)
            .unwrap_or("");
        let right_rest = leading_indent(right.text)
            .strip_prefix(added_common)
            .unwrap_or("");
        left_rest == right_rest
    })
}

fn compute_moves(diff: &Diff, files: &mut [FileDetail]) {
    let total_changed: u64 = diff
        .files
        .iter()
        .map(|file| u64::from(file.additions) + u64::from(file.deletions))
        .fold(0u64, u64::saturating_add);
    if total_changed > u64::from(MAX_MOVE_DIFF_LINES) {
        return;
    }
    let eligible: Vec<bool> = diff
        .files
        .iter()
        .map(|file| supports_whitespace(file.path.as_str()))
        .collect();
    let mut runs: Vec<Run<'_>> = Vec::new();
    let mut block = 0;
    for (index, file) in diff.files.iter().enumerate() {
        if file.binary {
            continue;
        }
        change_runs(file, index, &mut block, &mut runs);
    }
    let mut removed_exact: HashMap<WindowKey<'_>, Occurrences> = HashMap::new();
    let mut added_exact: HashMap<WindowKey<'_>, Occurrences> = HashMap::new();
    let mut removed_loose: HashMap<WindowKey<'_>, Occurrences> = HashMap::new();
    let mut added_loose: HashMap<WindowKey<'_>, Occurrences> = HashMap::new();
    for (run_index, run) in runs.iter().enumerate() {
        if run.lines.len() < MIN_MOVE_LINES {
            continue;
        }
        let loose = eligible[run.lines[0].file];
        for start in 0..=run.lines.len() - MIN_MOVE_LINES {
            let exact = exact_window(run, start);
            let at = (run_index, start);
            if run.kind == LineKind::Removed {
                record(&mut removed_exact, exact, at);
                if loose {
                    record(&mut removed_loose, loose_window(run, start), at);
                }
            } else if run.kind == LineKind::Added {
                record(&mut added_exact, exact, at);
                if loose {
                    record(&mut added_loose, loose_window(run, start), at);
                }
            }
        }
    }
    let mut anchors: BTreeSet<(usize, usize, usize, usize)> = BTreeSet::new();
    for (removed_run_index, removed_run) in runs.iter().enumerate() {
        if removed_run.kind != LineKind::Removed || removed_run.lines.len() < MIN_MOVE_LINES {
            continue;
        }
        let removed_loose_eligible = eligible[removed_run.lines[0].file];
        for start in 0..=removed_run.lines.len() - MIN_MOVE_LINES {
            let exact_key = exact_window(removed_run, start);
            if removed_exact
                .get(&exact_key)
                .is_some_and(|entry| entry.count == 1)
                && let Some(added_occurrence) = added_exact.get(&exact_key)
                && added_occurrence.count == 1
            {
                let (added_run_index, added_start) = added_occurrence.first;
                let added_run = &runs[added_run_index];
                let both_loose = removed_loose_eligible && eligible[added_run.lines[0].file];
                let allowed = if both_loose {
                    let loose_key = loose_window(removed_run, start);
                    let added_loose_key = loose_window(added_run, added_start);
                    loose_key == added_loose_key
                        && removed_loose
                            .get(&loose_key)
                            .is_some_and(|entry| entry.count == 1)
                        && added_loose
                            .get(&loose_key)
                            .is_some_and(|entry| entry.count == 1)
                } else {
                    true
                };
                if allowed {
                    anchors.insert((removed_run_index, start, added_run_index, added_start));
                }
            }
            if removed_loose_eligible {
                let loose_key = loose_window(removed_run, start);
                if removed_loose
                    .get(&loose_key)
                    .is_some_and(|entry| entry.count == 1)
                    && let Some(added_occurrence) = added_loose.get(&loose_key)
                    && added_occurrence.count == 1
                {
                    let (added_run_index, added_start) = added_occurrence.first;
                    let added_run = &runs[added_run_index];
                    let removed_exact_key = exact_window(removed_run, start);
                    let added_exact_key = exact_window(added_run, added_start);
                    if removed_exact
                        .get(&removed_exact_key)
                        .is_some_and(|entry| entry.count == 1)
                        && added_exact
                            .get(&added_exact_key)
                            .is_some_and(|entry| entry.count == 1)
                    {
                        anchors.insert((removed_run_index, start, added_run_index, added_start));
                    }
                }
            }
        }
    }
    // Whitespace-only lines are never part of a move, but their windows were
    // counted above: a copy among them still makes a move ambiguous.
    let mut unavailable: BTreeSet<AcceptedKey> = files
        .iter()
        .enumerate()
        .flat_map(|(file, detail)| {
            detail
                .whitespace
                .iter()
                .map(move |&(side, number)| AcceptedKey { file, side, number })
        })
        .collect();
    for (removed_run_index, removed_start, added_run_index, added_start) in anchors {
        let removed_run = &runs[removed_run_index];
        let added_run = &runs[added_run_index];
        if removed_run.block == added_run.block {
            continue;
        }
        let key_of = |line: &RunLine<'_>| AcceptedKey {
            file: line.file,
            side: line.side,
            number: line.number,
        };
        if removed_run.lines[removed_start..removed_start + MIN_MOVE_LINES]
            .iter()
            .chain(&added_run.lines[added_start..added_start + MIN_MOVE_LINES])
            .any(|line| unavailable.contains(&key_of(line)))
        {
            continue;
        }
        let loose = eligible[removed_run.lines[0].file] && eligible[added_run.lines[0].file];
        if !(0..MIN_MOVE_LINES).all(|offset| {
            lines_match(
                &removed_run.lines[removed_start + offset],
                &added_run.lines[added_start + offset],
                loose,
            )
        }) {
            continue;
        }
        let mut removed_begin = removed_start;
        let mut added_begin = added_start;
        while removed_begin > 0 && added_begin > 0 {
            let removed_line = &removed_run.lines[removed_begin - 1];
            let added_line = &added_run.lines[added_begin - 1];
            if unavailable.contains(&key_of(removed_line))
                || unavailable.contains(&key_of(added_line))
                || !lines_match(removed_line, added_line, loose)
            {
                break;
            }
            removed_begin -= 1;
            added_begin -= 1;
        }
        let mut removed_end = removed_start + MIN_MOVE_LINES;
        let mut added_end = added_start + MIN_MOVE_LINES;
        while removed_end < removed_run.lines.len() && added_end < added_run.lines.len() {
            let removed_line = &removed_run.lines[removed_end];
            let added_line = &added_run.lines[added_end];
            if unavailable.contains(&key_of(removed_line))
                || unavailable.contains(&key_of(added_line))
                || !lines_match(removed_line, added_line, loose)
            {
                break;
            }
            removed_end += 1;
            added_end += 1;
        }
        let removed_span = &removed_run.lines[removed_begin..removed_end];
        let added_span = &added_run.lines[added_begin..added_end];
        for line in removed_span.iter().chain(added_span) {
            unavailable.insert(key_of(line));
        }
        if loose && !uniform_indent_change(removed_span, added_span) {
            continue;
        }
        let alnum = removed_span
            .iter()
            .filter(|line| has_alnum(line.text))
            .count();
        if alnum < MIN_MOVE_ALNUM_LINES {
            continue;
        }
        let removed_first = &removed_span[0];
        let added_first = &added_span[0];
        for (offset, line) in removed_span.iter().enumerate() {
            let target = (offset == 0).then(|| MoveTarget {
                file: added_first.file,
                path: diff.files[added_first.file].path.clone(),
                side: Side::New,
                line: added_first.number,
            });
            files[line.file]
                .moved
                .insert((Side::Old, line.number), target);
        }
        for (offset, line) in added_span.iter().enumerate() {
            let target = (offset == 0).then(|| MoveTarget {
                file: removed_first.file,
                path: diff.files[removed_first.file].path.clone(),
                side: Side::Old,
                line: removed_first.number,
            });
            files[line.file]
                .moved
                .insert((Side::New, line.number), target);
        }
    }
}
