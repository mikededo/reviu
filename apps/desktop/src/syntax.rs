use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use reviu_core::app::view::CODE_TAB_WIDTH as TAB_WIDTH;
use reviu_core::domain::diff::{FileDiff, LineKind};
use zeron_syntax::{
    HighlightKind, HighlightLimits, HighlightRequest, LanguageId, highlight_with_limits,
    language_for_path,
};

pub(crate) const VERSION_KEY: &str = "app.syntax.version";

const CACHE_ENTRIES: usize = 64;
const DIFF_CACHE_BYTES: usize = 48 * 1024 * 1024;
const FILE_CACHE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SyntaxToken {
    Keyword,
    String,
    Type,
    Function,
    Number,
    Comment,
    Tag,
    Attribute,
    Property,
}

impl SyntaxToken {
    fn from_kind(kind: HighlightKind) -> Option<Self> {
        use HighlightKind as H;
        match kind {
            H::Comment => Some(Self::Comment),
            H::Keyword | H::Boolean | H::MarkupHeading | H::MarkupEmphasis | H::MarkupStrong => {
                Some(Self::Keyword)
            }
            H::String | H::StringSpecial | H::Escape | H::MarkupRaw => Some(Self::String),
            H::Number | H::Constant => Some(Self::Number),
            H::Type | H::TypeBuiltin | H::Constructor => Some(Self::Type),
            H::Function | H::FunctionBuiltin | H::Macro => Some(Self::Function),
            H::Property => Some(Self::Property),
            H::Tag | H::Label | H::Embedded => Some(Self::Tag),
            H::Attribute | H::MarkupLink | H::MarkupReference => Some(Self::Attribute),
            H::Variable
            | H::VariableSpecial
            | H::Parameter
            | H::Operator
            | H::Punctuation
            | H::Invalid => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Keyword => "keyword",
            Self::String => "string",
            Self::Type => "type",
            Self::Function => "function",
            Self::Number => "number",
            Self::Comment => "comment",
            Self::Tag => "tag",
            Self::Attribute => "attribute",
            Self::Property => "property",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SyntaxSpan {
    pub start: usize,
    pub end: usize,
    pub token: SyntaxToken,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RowSyntax {
    pub line: Vec<SyntaxSpan>,
    pub left: Vec<SyntaxSpan>,
    pub right: Vec<SyntaxSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct FileKey {
    pub path: String,
    pub fingerprint: u64,
}

impl FileKey {
    pub(crate) fn from_file(file: &FileDiff) -> Self {
        Self {
            path: file.path.as_str().to_string(),
            fingerprint: file.fingerprint,
        }
    }

    pub(crate) fn from_text(path: &str, fingerprint: u64) -> Self {
        Self {
            path: path.to_string(),
            fingerprint,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct LineHighlight {
    old: Vec<SyntaxSpan>,
    new: Vec<SyntaxSpan>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct HunkHighlight {
    lines: Vec<LineHighlight>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileHighlight {
    hunks: Vec<HunkHighlight>,
    bytes: usize,
}

impl FileHighlight {
    fn new(hunks: Vec<HunkHighlight>) -> Self {
        let bytes = 2 * size_of::<usize>()
            + size_of::<Self>()
            + allocation_bytes(&hunks)
            + hunks
                .iter()
                .map(|hunk| {
                    allocation_bytes(&hunk.lines)
                        + hunk
                            .lines
                            .iter()
                            .map(|line| allocation_bytes(&line.old) + allocation_bytes(&line.new))
                            .sum::<usize>()
                })
                .sum::<usize>();
        Self { hunks, bytes }
    }

    pub(crate) fn old_spans(&self, hunk: usize, line: usize) -> &[SyntaxSpan] {
        self.hunks
            .get(hunk)
            .and_then(|hunk| hunk.lines.get(line))
            .map_or(&[], |line| line.old.as_slice())
    }

    pub(crate) fn new_spans(&self, hunk: usize, line: usize) -> &[SyntaxSpan] {
        self.hunks
            .get(hunk)
            .and_then(|hunk| hunk.lines.get(line))
            .map_or(&[], |line| line.new.as_slice())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TextHighlight {
    lines: Vec<Vec<SyntaxSpan>>,
    bytes: usize,
}

fn allocation_bytes<T>(values: &Vec<T>) -> usize {
    values.capacity() * size_of::<T>()
}

impl TextHighlight {
    fn new(lines: Vec<Vec<SyntaxSpan>>) -> Self {
        let bytes = 2 * size_of::<usize>()
            + size_of::<Self>()
            + allocation_bytes(&lines)
            + lines.iter().map(allocation_bytes).sum::<usize>();
        Self { lines, bytes }
    }

    pub(crate) fn line_spans(&self, line: usize) -> Option<&[SyntaxSpan]> {
        self.lines.get(line).map(Vec::as_slice)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HighlightedFile {
    Plain,
    Highlighted(Arc<FileHighlight>),
    Text(Arc<TextHighlight>),
}

impl HighlightedFile {
    pub(crate) fn line_spans(&self, line: usize) -> &[SyntaxSpan] {
        match self {
            Self::Text(text) => text.line_spans(line).unwrap_or(&[]),
            Self::Plain | Self::Highlighted(_) => &[],
        }
    }

    fn allocated_bytes(&self) -> usize {
        match self {
            Self::Plain => 0,
            Self::Highlighted(file) => file.bytes,
            Self::Text(file) => file.bytes,
        }
    }
}

pub(crate) struct SyntaxCache {
    budget: usize,
    used: usize,
    entries: HashMap<FileKey, (HighlightedFile, usize)>,
    order: VecDeque<FileKey>,
}

impl Default for SyntaxCache {
    fn default() -> Self {
        Self::with_budget(DIFF_CACHE_BYTES)
    }
}

impl SyntaxCache {
    pub(crate) fn for_files() -> Self {
        Self::with_budget(FILE_CACHE_BYTES)
    }

    fn with_budget(budget: usize) -> Self {
        Self {
            budget,
            used: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub(crate) fn get(&mut self, key: &FileKey) -> Option<HighlightedFile> {
        let entry = self.entries.get(key)?.0.clone();
        if let Some(position) = self.order.iter().position(|known| known == key) {
            self.order.remove(position);
            self.order.push_back(key.clone());
        }
        Some(entry)
    }

    pub(crate) fn insert(&mut self, key: FileKey, value: HighlightedFile) {
        let overhead = 2 * (size_of::<FileKey>() + key.path.capacity())
            + size_of::<(HighlightedFile, usize)>();
        if overhead > self.budget {
            return;
        }
        let bytes = overhead + value.allocated_bytes();
        let (value, bytes) = if bytes <= self.budget {
            (value, bytes)
        } else {
            (HighlightedFile::Plain, overhead)
        };
        if let Some(position) = self.order.iter().position(|known| known == &key) {
            self.order.remove(position);
            self.remove(&key);
        }
        self.order.push_back(key.clone());
        self.used += bytes;
        self.entries.insert(key, (value, bytes));
        while self.used > self.budget || self.entries.len() > CACHE_ENTRIES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.remove(&oldest);
        }
    }

    fn remove(&mut self, key: &FileKey) {
        if let Some((_, bytes)) = self.entries.remove(key) {
            self.used -= bytes;
        }
    }
}

pub(crate) fn supports_fence(lang: &str) -> bool {
    zeron_syntax::language_for_alias(lang).is_some()
}

pub(crate) fn highlight_fenced(lang: &str, text: &str) -> HighlightedFile {
    let limits = HighlightLimits::default();
    if text.len() > limits.max_source_bytes {
        return HighlightedFile::Plain;
    }
    let normalized;
    let source = if text.contains("\r\n") {
        normalized = text.replace("\r\n", "\n");
        normalized.as_str()
    } else {
        text
    };
    let Ok(document) = highlight_with_limits(
        HighlightRequest {
            source,
            path: None,
            fence_tag: Some(lang),
        },
        limits,
        None,
    ) else {
        return HighlightedFile::Plain;
    };
    let lines: Vec<Vec<SyntaxSpan>> = source
        .split('\n')
        .enumerate()
        .map(|(index, line)| {
            document
                .lines
                .get(index)
                .map_or_else(Vec::new, |spans| convert_spans(line, spans))
        })
        .collect();
    if lines.iter().all(Vec::is_empty) {
        return HighlightedFile::Plain;
    }
    HighlightedFile::Text(Arc::new(TextHighlight::new(lines)))
}

pub(crate) fn highlight_text(path: &str, text: &str) -> HighlightedFile {
    let normalized;
    let source = if text.contains("\r\n") {
        normalized = text.replace("\r\n", "\n");
        normalized.as_str()
    } else {
        text
    };
    let lines = highlight_snippet(path, source, 1);
    if lines.is_empty() || lines.iter().all(Vec::is_empty) {
        return HighlightedFile::Plain;
    }
    HighlightedFile::Text(Arc::new(TextHighlight::new(lines)))
}

pub(crate) fn highlight_file(file: &FileDiff) -> HighlightedFile {
    if file.binary || file.hunks.is_empty() {
        return HighlightedFile::Plain;
    }
    let limits = HighlightLimits::default();
    if side_size(file, true) > limits.max_source_bytes
        || side_size(file, false) > limits.max_source_bytes
    {
        return HighlightedFile::Plain;
    }
    let mut hunks: Vec<HunkHighlight> = file
        .hunks
        .iter()
        .map(|hunk| HunkHighlight {
            lines: vec![LineHighlight::default(); hunk.lines.len()],
        })
        .collect();
    let mut any = false;
    let language = language_for_path(file.path.as_str());
    for old in [true, false] {
        let lines = side_lines(file, old);
        for run in highlight_runs(&lines, language) {
            any = true;
            let clipped = starts_in_jsx_props(run, language);
            let mut source = String::new();
            if clipped {
                source.push_str("<x\n");
            }
            for line in run {
                source.push_str(line.text);
                source.push('\n');
            }
            let Some(document) = highlight_source(file.path.as_str(), &source, limits) else {
                return HighlightedFile::Plain;
            };
            for (index, line) in run.iter().enumerate() {
                let Some(spans) = document.lines.get(index + usize::from(clipped)) else {
                    continue;
                };
                let converted = convert_spans(line.text, spans);
                let Some(target) = hunks
                    .get_mut(line.hunk)
                    .and_then(|hunk| hunk.lines.get_mut(line.line))
                else {
                    continue;
                };
                if old {
                    target.old = converted;
                } else {
                    target.new = converted;
                }
            }
        }
    }
    if !any {
        return HighlightedFile::Plain;
    }
    HighlightedFile::Highlighted(Arc::new(FileHighlight::new(hunks)))
}

fn side_size(file: &FileDiff, old: bool) -> usize {
    let mut bytes = 0usize;
    for hunk in &file.hunks {
        for line in &hunk.lines {
            let include = match line.kind {
                LineKind::Context => true,
                LineKind::Removed => old,
                LineKind::Added => !old,
            };
            if include {
                bytes = bytes.saturating_add(line.text.len().saturating_add(1));
            }
        }
    }
    bytes
}

struct SideLine<'a> {
    hunk: usize,
    line: usize,
    number: Option<u32>,
    text: &'a str,
}

fn side_lines(file: &FileDiff, old: bool) -> Vec<SideLine<'_>> {
    let mut lines = Vec::new();
    for (hunk_index, hunk) in file.hunks.iter().enumerate() {
        for (line_index, line) in hunk.lines.iter().enumerate() {
            let include = match line.kind {
                LineKind::Context => true,
                LineKind::Removed => old,
                LineKind::Added => !old,
            };
            if include {
                lines.push(SideLine {
                    hunk: hunk_index,
                    line: line_index,
                    number: if old { line.old_no } else { line.new_no },
                    text: line.text.as_str(),
                });
            }
        }
    }
    lines
}

fn highlight_runs<'a>(
    lines: &'a [SideLine<'a>],
    language: Option<LanguageId>,
) -> Vec<&'a [SideLine<'a>]> {
    let mut runs = Vec::new();
    for run in lines.chunk_by(|left, right| {
        matches!(
            (left.number, right.number),
            (Some(previous), Some(next)) if previous.checked_add(1) == Some(next)
        )
    }) {
        let split = match language {
            Some(LanguageId::Tsx | LanguageId::Jsx) if run[0].number.is_some_and(|n| n > 1) => {
                clipped_jsx_prefix(run)
            }
            _ => 0,
        };
        if split > 0 && split < run.len() {
            runs.push(&run[..split]);
            runs.push(&run[split..]);
        } else {
            runs.push(run);
        }
    }
    runs
}

// A closing tag whose opener is outside the diff can make the parser
// treat the next declaration as JSX text. Keep those tags in their own run.
fn clipped_jsx_prefix(lines: &[SideLine<'_>]) -> usize {
    let mut end = 0;
    for (index, line) in lines.iter().enumerate() {
        let text = line.text.trim();
        if text.is_empty() {
            continue;
        }
        let Some((_, tail)) = text.strip_prefix("</").and_then(|tag| tag.split_once('>')) else {
            break;
        };
        if is_tag_tail(tail) {
            end = index + 1;
        } else {
            break;
        }
    }
    end
}

fn is_tag_tail(rest: &str) -> bool {
    let rest = rest.trim_start_matches([' ', '\t', ')', '}', ']', ',', ';']);
    rest.is_empty() || rest.starts_with("//")
}

// A hunk can start inside a clipped tag's props with no opener in sight.
// Accept a leading run of complete props, or props closed by `/>`/`>`, and
// let the highlighter parse the values only when the hunk has that evidence.
fn starts_in_jsx_props(lines: &[SideLine<'_>], language: Option<LanguageId>) -> bool {
    if !matches!(language, Some(LanguageId::Tsx | LanguageId::Jsx))
        || !lines
            .first()
            .and_then(|line| line.number)
            .is_some_and(|n| n > 1)
    {
        return false;
    }
    let texts: Vec<&str> = lines
        .iter()
        .map(|line| line.text.trim())
        .filter(|text| !text.is_empty())
        .collect();
    jsx_prop_lines(&texts)
}

fn jsx_prop_lines(lines: &[&str]) -> bool {
    let mut cursor = PropsCursor::new(lines);
    scan_jsx_props(&mut cursor)
}

#[cfg(test)]
fn jsx_prop_lines_with_steps(lines: &[&str]) -> (bool, usize) {
    let mut cursor = PropsCursor::new(lines);
    let recovered = scan_jsx_props(&mut cursor);
    (recovered, cursor.steps)
}

fn scan_jsx_props(cursor: &mut PropsCursor<'_, '_>) -> bool {
    let mut props = 0usize;
    let mut tight = false;
    let mut first_on_line = true;
    loop {
        if cursor.line >= cursor.lines.len() {
            return false;
        }
        cursor.skip_horizontal();
        if cursor.at_end_of_line() {
            cursor.line += 1;
            cursor.col = 0;
            first_on_line = true;
            continue;
        }
        let rest = cursor.rest();
        if first_on_line {
            if let Some(tail) = rest.strip_prefix("/>") {
                return props > 0 && is_tag_tail(tail);
            }
            if let Some(tail) = rest.strip_prefix('>') {
                return tight && is_tag_tail(tail);
            }
        }
        match cursor.parse_prop() {
            Some(PropKind::TightValued) => {
                props += 1;
                tight = true;
            }
            Some(PropKind::LooseValued | PropKind::Unvalued) => {
                props += 1;
            }
            None => return false,
        }
        first_on_line = false;
    }
}

enum PropKind {
    TightValued,
    LooseValued,
    Unvalued,
}

enum BraceFailure {
    Unclosed,
    Uncertain,
}

#[derive(Clone, Copy)]
enum ExprMode {
    Normal { depth: usize, regex_ok: bool },
    Template,
}

struct PropsCursor<'a, 'text> {
    lines: &'a [&'text str],
    line: usize,
    col: usize,
    #[cfg(test)]
    steps: usize,
}

impl<'a, 'text> PropsCursor<'a, 'text> {
    fn new(lines: &'a [&'text str]) -> Self {
        Self {
            lines,
            line: 0,
            col: 0,
            #[cfg(test)]
            steps: 0,
        }
    }

    #[cfg(test)]
    fn count_step(&mut self) {
        self.steps += 1;
    }

    #[cfg(not(test))]
    fn count_step(&mut self) {}

    #[cfg(test)]
    fn count_bytes(&mut self, bytes: usize) {
        self.steps += bytes;
    }

    #[cfg(not(test))]
    fn count_bytes(&mut self, _bytes: usize) {}

    fn rest(&self) -> &str {
        &self.lines[self.line][self.col..]
    }

    fn at_end_of_line(&self) -> bool {
        self.col >= self.lines[self.line].len()
    }

    fn skip_horizontal(&mut self) {
        let bytes = self.lines[self.line].as_bytes();
        while matches!(bytes.get(self.col), Some(b' ' | b'\t')) {
            self.col += 1;
        }
    }

    fn parse_prop(&mut self) -> Option<PropKind> {
        if self.rest().starts_with('{') {
            let spread = self.rest()[1..].trim_start_matches([' ', '\t']);
            if !spread.starts_with("...") {
                return None;
            }
            let line = self.line;
            let col = self.col;
            match self.parse_brace_expression() {
                Ok(()) => {}
                Err(BraceFailure::Uncertain)
                    if self.line == line && self.legacy_single_line(line, col) =>
                {
                    self.line = line;
                    self.col = self.lines[line].len();
                }
                Err(_) => return None,
            }
            return Some(PropKind::Unvalued);
        }
        let bytes = self.rest().as_bytes();
        let first = *bytes.first()?;
        if !(first.is_ascii_alphabetic() || matches!(first, b'_' | b'$')) {
            return None;
        }
        let mut length = 1;
        while let Some(byte) = bytes.get(length) {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'-' | b':') {
                length += 1;
            } else {
                break;
            }
        }
        self.col += length;
        let after_name = self.col;
        self.skip_horizontal();
        let loose_before = self.col != after_name;
        if !self.rest().starts_with('=') {
            return Some(PropKind::Unvalued);
        }
        self.col += 1;
        let value_start = self.col;
        self.skip_horizontal();
        let loose_after = self.col != value_start;
        if self.at_end_of_line() {
            return None;
        }
        let line = self.line;
        let col = self.col;
        let value = *self.rest().as_bytes().first()?;
        match value {
            b'{' => match self.parse_brace_expression() {
                Ok(()) => {}
                Err(BraceFailure::Uncertain)
                    if self.line == line && self.legacy_single_line(line, col) =>
                {
                    self.line = line;
                    self.col = self.lines[line].len();
                }
                Err(_) => return None,
            },
            b'\'' | b'"' => {
                self.col += 1;
                self.skip_raw_quoted(value)?;
            }
            _ => return None,
        }
        if loose_before || loose_after {
            Some(PropKind::LooseValued)
        } else {
            Some(PropKind::TightValued)
        }
    }

    fn legacy_single_line(&self, line: usize, col: usize) -> bool {
        let rest = &self.lines[line][col..];
        rest.len() >= 2 && rest.starts_with('{') && rest.ends_with('}')
    }

    fn parse_brace_expression(&mut self) -> Result<(), BraceFailure> {
        self.col += 1;
        let mut modes = vec![ExprMode::Normal {
            depth: 1,
            regex_ok: true,
        }];
        loop {
            if self.line >= self.lines.len() {
                return Err(BraceFailure::Unclosed);
            }
            let bytes = self.lines[self.line].as_bytes();
            if self.col >= bytes.len() {
                self.line += 1;
                self.col = 0;
                continue;
            }
            self.count_step();
            match *modes.last().ok_or(BraceFailure::Unclosed)? {
                ExprMode::Normal { depth, regex_ok } => match bytes[self.col] {
                    b' ' | b'\t' | b'\r' => self.col += 1,
                    b'{' => {
                        *modes.last_mut().ok_or(BraceFailure::Unclosed)? = ExprMode::Normal {
                            depth: depth + 1,
                            regex_ok: true,
                        };
                        self.col += 1;
                    }
                    b'}' => {
                        self.col += 1;
                        if depth == 1 {
                            modes.pop();
                            if modes.is_empty() {
                                return Ok(());
                            }
                        } else {
                            *modes.last_mut().ok_or(BraceFailure::Unclosed)? = ExprMode::Normal {
                                depth: depth - 1,
                                regex_ok: false,
                            };
                        }
                    }
                    b'\'' | b'"' => {
                        let quote = bytes[self.col];
                        self.col += 1;
                        self.skip_quoted(quote).ok_or(BraceFailure::Unclosed)?;
                        *modes.last_mut().ok_or(BraceFailure::Unclosed)? = ExprMode::Normal {
                            depth,
                            regex_ok: false,
                        };
                    }
                    b'`' => {
                        modes.push(ExprMode::Template);
                        self.col += 1;
                    }
                    b'(' | b',' | b'=' | b':' | b'[' | b'!' | b'&' | b'|' | b'?' | b';' => {
                        *modes.last_mut().ok_or(BraceFailure::Unclosed)? = ExprMode::Normal {
                            depth,
                            regex_ok: true,
                        };
                        self.col += 1;
                    }
                    b'/' if bytes.get(self.col + 1) == Some(&b'/') => {
                        self.col = bytes.len();
                    }
                    b'/' if bytes.get(self.col + 1) == Some(&b'*') => {
                        self.skip_block_comment().ok_or(BraceFailure::Unclosed)?;
                    }
                    b'/' if regex_ok => {
                        self.skip_regex().ok_or(BraceFailure::Uncertain)?;
                        *modes.last_mut().ok_or(BraceFailure::Unclosed)? = ExprMode::Normal {
                            depth,
                            regex_ok: false,
                        };
                    }
                    _ => {
                        *modes.last_mut().ok_or(BraceFailure::Unclosed)? = ExprMode::Normal {
                            depth,
                            regex_ok: false,
                        };
                        self.col += 1;
                    }
                },
                ExprMode::Template => match bytes[self.col] {
                    b'\\' => {
                        self.col += 1;
                        if self.col < bytes.len() {
                            self.col += 1;
                        }
                    }
                    b'`' => {
                        modes.pop();
                        self.col += 1;
                        if let Some(ExprMode::Normal { regex_ok, .. }) = modes.last_mut() {
                            *regex_ok = false;
                        }
                    }
                    b'$' if bytes.get(self.col + 1) == Some(&b'{') => {
                        modes.push(ExprMode::Normal {
                            depth: 1,
                            regex_ok: true,
                        });
                        self.col += 2;
                    }
                    _ => self.col += 1,
                },
            }
        }
    }

    fn skip_regex(&mut self) -> Option<()> {
        self.col += 1;
        let mut in_class = false;
        let bytes = self.lines[self.line].as_bytes();
        while self.col < bytes.len() {
            self.count_step();
            match bytes[self.col] {
                b'\\' => {
                    self.col += 2;
                    if self.col > bytes.len() {
                        return None;
                    }
                }
                b'[' if !in_class => {
                    in_class = true;
                    self.col += 1;
                }
                b']' if in_class => {
                    in_class = false;
                    self.col += 1;
                }
                b'/' if !in_class => {
                    self.col += 1;
                    while self.col < bytes.len() && bytes[self.col].is_ascii_alphabetic() {
                        self.col += 1;
                    }
                    return Some(());
                }
                _ => self.col += 1,
            }
        }
        None
    }

    fn skip_raw_quoted(&mut self, quote: u8) -> Option<()> {
        loop {
            if self.line >= self.lines.len() {
                return None;
            }
            let rest = &self.lines[self.line].as_bytes()[self.col..];
            if let Some(offset) = rest.iter().position(|&byte| byte == quote) {
                self.count_bytes(offset + 1);
                self.col += offset + 1;
                return Some(());
            }
            self.count_bytes(rest.len().max(1));
            self.line += 1;
            self.col = 0;
        }
    }

    fn skip_quoted(&mut self, quote: u8) -> Option<()> {
        loop {
            if self.line >= self.lines.len() {
                return None;
            }
            let bytes = self.lines[self.line].as_bytes();
            let mut continued = false;
            while self.col < bytes.len() {
                self.count_step();
                match bytes[self.col] {
                    b'\\' => {
                        if self.col + 1 == bytes.len() {
                            self.line += 1;
                            self.col = 0;
                            continued = true;
                            break;
                        }
                        self.col += 2;
                    }
                    byte if byte == quote => {
                        self.col += 1;
                        return Some(());
                    }
                    _ => self.col += 1,
                }
            }
            if !continued {
                return None;
            }
        }
    }

    fn skip_block_comment(&mut self) -> Option<()> {
        self.col += 2;
        loop {
            if self.line >= self.lines.len() {
                return None;
            }
            let bytes = self.lines[self.line].as_bytes();
            if self.col >= bytes.len() {
                self.line += 1;
                self.col = 0;
                continue;
            }
            self.count_step();
            if bytes[self.col] == b'*' && bytes.get(self.col + 1) == Some(&b'/') {
                self.col += 2;
                return Some(());
            }
            self.col += 1;
        }
    }
}

pub(crate) fn highlight_snippet(path: &str, source: &str, start: u32) -> Vec<Vec<SyntaxSpan>> {
    let limits = HighlightLimits::default();
    if source.len() > limits.max_source_bytes {
        return Vec::new();
    }
    let lines: Vec<_> = source
        .split('\n')
        .enumerate()
        .map(|(line, text)| SideLine {
            hunk: 0,
            line,
            number: start.checked_add(line as u32),
            text,
        })
        .collect();
    let mut result = vec![Vec::new(); lines.len()];
    let language = language_for_path(path);
    for run in highlight_runs(&lines, language) {
        let clipped = starts_in_jsx_props(run, language);
        let mut fragment = String::new();
        if clipped {
            fragment.push_str("<x\n");
        }
        for line in run {
            fragment.push_str(line.text);
            fragment.push('\n');
        }
        if let Some(document) = highlight_source(path, &fragment, limits) {
            for (line, spans) in run
                .iter()
                .zip(document.lines.iter().skip(usize::from(clipped)))
            {
                result[line.line] = convert_spans(line.text, spans);
            }
        }
    }
    result
}

fn highlight_source(
    path: &str,
    source: &str,
    limits: HighlightLimits,
) -> Option<zeron_syntax::HighlightedDocument> {
    highlight_with_limits(
        HighlightRequest {
            source,
            path: Some(path),
            fence_tag: None,
        },
        limits,
        None,
    )
    .ok()
}

fn convert_spans(original: &str, spans: &[zeron_syntax::HighlightSpan]) -> Vec<SyntaxSpan> {
    let offsets = display_offsets(original);
    let display_len = offsets.last().copied().unwrap_or(0);
    let mut out: Vec<SyntaxSpan> = Vec::new();
    let mut cursor = 0usize;
    for span in spans {
        let Some(token) = SyntaxToken::from_kind(span.kind) else {
            continue;
        };
        let Some(&start) = offsets.get(span.range.start) else {
            continue;
        };
        let Some(&end) = offsets.get(span.range.end) else {
            continue;
        };
        if start == usize::MAX
            || end == usize::MAX
            || start >= end
            || start < cursor
            || end > display_len
        {
            continue;
        }
        if let Some(last) = out.last_mut()
            && last.token == token
            && last.end == start
        {
            last.end = end;
        } else {
            out.push(SyntaxSpan { start, end, token });
        }
        cursor = end;
    }
    out
}

fn display_offsets(original: &str) -> Vec<usize> {
    let mut offsets = vec![usize::MAX; original.len() + 1];
    offsets[0] = 0;
    let mut display = 0usize;
    let mut column = 0usize;
    for (index, ch) in original.char_indices() {
        if ch == '\t' {
            let spaces = TAB_WIDTH - column % TAB_WIDTH;
            display += spaces;
            column += spaces;
        } else {
            display += ch.len_utf8();
            column += 1;
        }
        offsets[index + ch.len_utf8()] = display;
    }
    offsets
}

#[cfg(test)]
mod tests {
    use super::*;
    use reviu_core::domain::diff::{FileDiff, FileStatus, Hunk, Line, LineKind, parse_git_patch};
    use reviu_core::domain::workspace::RepoPath;

    fn file(patch: &str) -> FileDiff {
        parse_git_patch(patch)
            .expect("fixture patch parses")
            .into_iter()
            .next()
            .expect("fixture has a file")
    }

    fn highlighted(file: &FileDiff) -> Arc<FileHighlight> {
        match highlight_file(file) {
            HighlightedFile::Highlighted(highlight) => highlight,
            other => panic!("expected highlighted file, got {other:?}"),
        }
    }

    fn display(text: &str) -> String {
        if !text.contains('\t') {
            return text.to_string();
        }
        let mut out = String::new();
        let mut column = 0usize;
        for ch in text.chars() {
            if ch == '\t' {
                let spaces = TAB_WIDTH - column % TAB_WIDTH;
                out.extend(std::iter::repeat_n(' ', spaces));
                column += spaces;
            } else {
                out.push(ch);
                column += 1;
            }
        }
        out
    }

    fn fragments(text: &str, spans: &[SyntaxSpan]) -> Vec<(String, SyntaxToken)> {
        let shown = display(text);
        spans
            .iter()
            .map(|span| {
                assert!(span.start < span.end, "span {span:?} in {text:?}");
                assert!(span.end <= shown.len(), "span {span:?} out of bounds");
                assert!(shown.is_char_boundary(span.start), "start not a boundary");
                assert!(shown.is_char_boundary(span.end), "end not a boundary");
                (shown[span.start..span.end].to_string(), span.token)
            })
            .collect()
    }

    fn has_fragment(fragments: &[(String, SyntaxToken)], text: &str, token: SyntaxToken) -> bool {
        fragments
            .iter()
            .any(|(fragment, kind)| fragment == text && *kind == token)
    }

    #[test]
    fn unified_lines_use_the_old_side_for_removed_and_the_new_side_for_added() {
        let file = file(
            "\
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,4 @@
 fn first() {
-    let old = 1;
+    let new = \"hi\";
+    // note
 }
",
        );
        let highlight = highlighted(&file);
        let hunk = &file.hunks[0];

        let old_context = fragments(&hunk.lines[0].text, highlight.old_spans(0, 0));
        let new_context = fragments(&hunk.lines[0].text, highlight.new_spans(0, 0));
        assert!(has_fragment(&old_context, "fn", SyntaxToken::Keyword));
        assert!(has_fragment(&old_context, "first", SyntaxToken::Function));
        assert!(has_fragment(&new_context, "fn", SyntaxToken::Keyword));

        assert!(highlight.new_spans(0, 1).is_empty());
        let removed = fragments(&hunk.lines[1].text, highlight.old_spans(0, 1));
        assert!(has_fragment(&removed, "let", SyntaxToken::Keyword));
        assert!(has_fragment(&removed, "1", SyntaxToken::Number));

        assert!(highlight.old_spans(0, 2).is_empty());
        let added = fragments(&hunk.lines[2].text, highlight.new_spans(0, 2));
        assert!(has_fragment(&added, "let", SyntaxToken::Keyword));
        assert!(has_fragment(&added, "\"hi\"", SyntaxToken::String));

        let comment = fragments(&hunk.lines[3].text, highlight.new_spans(0, 3));
        assert!(has_fragment(&comment, "// note", SyntaxToken::Comment));
    }

    #[test]
    fn split_sides_map_tabs_and_unicode_to_displayed_byte_offsets() {
        let patch = "\
diff --git a/src/unicode.ts b/src/unicode.ts
--- a/src/unicode.ts
+++ b/src/unicode.ts
@@ -1,3 +1,3 @@
 \tconst café = \"ñ\";
-\tconst value = 1;
+\tconst value = \"日本\";
 \t// fin
";
        let file = file(patch);
        let highlight = highlighted(&file);
        let hunk = &file.hunks[0];
        let context = &hunk.lines[0];
        assert_eq!(context.text, "\tconst café = \"ñ\";");

        let old_context = fragments(&context.text, highlight.old_spans(0, 0));
        let new_context = fragments(&context.text, highlight.new_spans(0, 0));
        assert!(has_fragment(&old_context, "const", SyntaxToken::Keyword));
        assert!(has_fragment(&old_context, "\"ñ\"", SyntaxToken::String));
        assert!(has_fragment(&new_context, "const", SyntaxToken::Keyword));

        let removed = fragments(&hunk.lines[1].text, highlight.old_spans(0, 1));
        assert!(has_fragment(&removed, "const", SyntaxToken::Keyword));
        assert!(has_fragment(&removed, "1", SyntaxToken::Number));
        assert!(highlight.new_spans(0, 1).is_empty());

        let added = fragments(&hunk.lines[2].text, highlight.new_spans(0, 2));
        assert!(has_fragment(&added, "const", SyntaxToken::Keyword));
        assert!(has_fragment(&added, "\"日本\"", SyntaxToken::String));
        assert!(highlight.old_spans(0, 2).is_empty());

        let first_keyword = highlight
            .old_spans(0, 0)
            .iter()
            .find(|span| span.token == SyntaxToken::Keyword)
            .expect("context keyword span");
        assert_eq!(first_keyword.start, 2, "the tab expands to two spaces");
    }

    #[test]
    fn multiple_hunks_keep_each_lines_own_offsets() {
        let file = file(
            "\
diff --git a/src/two.rs b/src/two.rs
--- a/src/two.rs
+++ b/src/two.rs
@@ -1,2 +1,2 @@
 fn first() {
-    let old = 1;
+    let old = 2;
@@ -20,2 +20,2 @@
 fn second() {
-    let other = \"a\";
+    let other = \"b\";
",
        );
        let highlight = highlighted(&file);
        let second_hunk = &file.hunks[1];
        let added = fragments(&second_hunk.lines[2].text, highlight.new_spans(1, 2));
        assert!(has_fragment(&added, "\"b\"", SyntaxToken::String));
        let removed = fragments(&second_hunk.lines[1].text, highlight.old_spans(1, 1));
        assert!(has_fragment(&removed, "\"a\"", SyntaxToken::String));
    }

    #[test]
    fn contiguous_hunks_keep_same_side_highlight_state() {
        let file = file(
            "\
diff --git a/src/comment.rs b/src/comment.rs
--- a/src/comment.rs
+++ b/src/comment.rs
@@ -1,2 +1,2 @@
-let before = 1;
+let before = 2;
 /* open comment
@@ -3,2 +3,2 @@
 still comment */
-let after = 1;
+let after = 2;
",
        );
        let highlight = highlighted(&file);
        let old_context = fragments(&file.hunks[1].lines[0].text, highlight.old_spans(1, 0));
        assert!(has_fragment(
            &old_context,
            "still comment */",
            SyntaxToken::Comment
        ));
        let old_removed = fragments(&file.hunks[1].lines[1].text, highlight.old_spans(1, 1));
        assert!(has_fragment(&old_removed, "let", SyntaxToken::Keyword));
    }

    #[test]
    fn clipped_jsx_preserves_export_keywords_on_both_sides() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -30,3 +30,3 @@
   </Sheet>);
\x20
-export const Previous = () => <Sheet />
+export const SettingsUnavailable = () => <Sheet />
"
            ));
            let highlight = highlighted(&file);
            for (index, spans) in [
                (2, highlight.old_spans(0, 2)),
                (3, highlight.new_spans(0, 3)),
            ] {
                let tokens = fragments(&file.hunks[0].lines[index].text, spans);
                for word in ["export", "const"] {
                    assert!(
                        has_fragment(&tokens, word, SyntaxToken::Keyword),
                        "{extension}: {tokens:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn clipped_jsx_opening_tag_preserves_props_on_both_sides() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -89,6 +89,7 @@
     search={{search}}
     searchedFor={{searchedFor}}
     state={{state}}
+    variant=\"contact\"
   />
   {{form?.kind === 'new'
     ? (
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            for (line, name) in [(0, "search"), (1, "searchedFor"), (2, "state")] {
                for spans in [highlight.old_spans(0, line), highlight.new_spans(0, line)] {
                    let tokens = fragments(&hunk.lines[line].text, spans);
                    assert!(
                        has_fragment(&tokens, name, SyntaxToken::Attribute),
                        "{extension}: {tokens:?}"
                    );
                }
            }
            let variant = fragments(&hunk.lines[3].text, highlight.new_spans(0, 3));
            assert!(
                has_fragment(&variant, "variant", SyntaxToken::Attribute),
                "{extension}: {variant:?}"
            );
            assert!(
                has_fragment(&variant, "\"contact\"", SyntaxToken::String),
                "{extension}: {variant:?}"
            );
            for spans in [highlight.old_spans(0, 5), highlight.new_spans(0, 5)] {
                let expression = fragments(&hunk.lines[5].text, spans);
                assert!(
                    has_fragment(&expression, "'new'", SyntaxToken::String),
                    "{extension}: {expression:?}"
                );
            }
        }
    }

    #[test]
    fn clipped_tsx_assignments_before_comparisons_are_not_props() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -40,3 +40,3 @@
     search={{search}}
     state={{state}}
-    > limit
+    >= limit
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            let old_search = fragments(&hunk.lines[0].text, highlight.old_spans(0, 0));
            let new_search = fragments(&hunk.lines[0].text, highlight.new_spans(0, 0));
            let old_state = fragments(&hunk.lines[1].text, highlight.old_spans(0, 1));
            let new_state = fragments(&hunk.lines[1].text, highlight.new_spans(0, 1));
            for tokens in [&old_search, &new_search, &old_state, &new_state] {
                assert!(
                    !tokens
                        .iter()
                        .any(|(_, token)| *token == SyntaxToken::Attribute),
                    "{extension}: {tokens:?}"
                );
            }
        }
    }

    #[test]
    fn clipped_jsx_boolean_props_are_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,4 +20,4 @@
     value={{x}}
-    hidden
+    disabled
   />
   <span>done</span>
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            let value = fragments(&hunk.lines[0].text, highlight.new_spans(0, 0));
            assert!(
                has_fragment(&value, "value", SyntaxToken::Attribute),
                "{extension}: {value:?}"
            );
            let hidden = fragments(&hunk.lines[1].text, highlight.old_spans(0, 1));
            assert!(
                has_fragment(&hidden, "hidden", SyntaxToken::Attribute),
                "{extension}: {hidden:?}"
            );
            let disabled = fragments(&hunk.lines[2].text, highlight.new_spans(0, 2));
            assert!(
                has_fragment(&disabled, "disabled", SyntaxToken::Attribute),
                "{extension}: {disabled:?}"
            );
        }
    }

    #[test]
    fn clipped_jsx_multiline_prop_values_are_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,10 +20,10 @@
     onClick={{() => {{
       handle();
     }}}}
     style={{{{
       color: 'red'
     }}}}
     className={{`flex
       items`}}
-    label={{`old`}}
+    label={{`new`}}
   />
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            for (line, name) in [(0, "onClick"), (3, "style"), (6, "className")] {
                let tokens = fragments(&hunk.lines[line].text, highlight.new_spans(0, line));
                assert!(
                    has_fragment(&tokens, name, SyntaxToken::Attribute),
                    "{extension}: {tokens:?}"
                );
            }
            let old_label = fragments(&hunk.lines[8].text, highlight.old_spans(0, 8));
            let new_label = fragments(&hunk.lines[9].text, highlight.new_spans(0, 9));
            for tokens in [&old_label, &new_label] {
                assert!(
                    has_fragment(tokens, "label", SyntaxToken::Attribute),
                    "{extension}: {tokens:?}"
                );
            }
        }
    }

    #[test]
    fn clipped_jsx_props_without_terminator_are_not_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -40,5 +40,6 @@
     alpha={{1}}
     beta={{2}}
     gamma={{3}}
+    delta={{4}}
     epsilon={{5}}
     zeta={{6}}
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            for (index, line) in hunk.lines.iter().enumerate() {
                for spans in [highlight.old_spans(0, index), highlight.new_spans(0, index)] {
                    let tokens = fragments(&line.text, spans);
                    assert!(
                        !tokens
                            .iter()
                            .any(|(_, token)| *token == SyntaxToken::Attribute),
                        "{extension} line {index}: {tokens:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn clipped_jsx_props_before_non_self_closing_opener_are_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -40,4 +40,4 @@
     alpha={{1}}
-    old
+    delta={{4}}
   >
   children
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            let delta = fragments(&hunk.lines[2].text, highlight.new_spans(0, 2));
            assert!(
                has_fragment(&delta, "delta", SyntaxToken::Attribute),
                "{extension}: {delta:?}"
            );
        }
    }

    #[test]
    fn clipped_tsx_plain_constructs_are_not_props() {
        for extension in ["tsx", "jsx"] {
            let cases = [
                ("a: 1,", "a: 2,"),
                ("x = \"y\";", "x = \"z\";"),
                ("let count: number;", "let count: string;"),
                ("old text", "new text"),
            ];
            for (old, new) in cases {
                let file = file(&format!(
                    "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -40,2 +40,2 @@
     value={{x}}
-    {old}
+    {new}
"
                ));
                let highlight = highlighted(&file);
                let hunk = &file.hunks[0];
                let old_value = fragments(&hunk.lines[0].text, highlight.old_spans(0, 0));
                let new_value = fragments(&hunk.lines[0].text, highlight.new_spans(0, 0));
                let old_line = fragments(&hunk.lines[1].text, highlight.old_spans(0, 1));
                let new_line = fragments(&hunk.lines[2].text, highlight.new_spans(0, 2));
                for tokens in [&old_value, &new_value, &old_line, &new_line] {
                    assert!(
                        !tokens
                            .iter()
                            .any(|(_, token)| *token == SyntaxToken::Attribute),
                        "{extension} {old:?}/{new:?}: {tokens:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn clipped_tsx_semicolonless_assignments_are_not_props() {
        for extension in ["tsx", "jsx"] {
            let fixtures = [
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -40,2 +40,2 @@
     x = \"new\"
-    y = {{ count: 1 }}
+    y = {{ count: 2 }}
",
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -40,2 +40,2 @@
     x=\"new\"
-    y={{ count: 1 }}
+    y={{ count: 2 }}
",
            ];
            for fixture in fixtures {
                let file = file(&fixture.replace("{extension}", extension));
                let highlight = highlighted(&file);
                let hunk = &file.hunks[0];
                for (index, line) in hunk.lines.iter().enumerate() {
                    for spans in [highlight.old_spans(0, index), highlight.new_spans(0, index)] {
                        let tokens = fragments(&line.text, spans);
                        assert!(
                            !tokens
                                .iter()
                                .any(|(_, token)| *token == SyntaxToken::Attribute),
                            "{extension} line {index}: {tokens:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn clipped_jsx_multiline_braced_value_is_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,3 +20,3 @@
-    options={{{{ defaults: {{}}
+    options={{{{ defaults: {{ x: 1 }}
     }}}}
   />
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            let old_options = fragments(&hunk.lines[0].text, highlight.old_spans(0, 0));
            let new_options = fragments(&hunk.lines[1].text, highlight.new_spans(0, 1));
            for tokens in [&old_options, &new_options] {
                assert!(
                    has_fragment(tokens, "options", SyntaxToken::Attribute),
                    "{extension}: {tokens:?}"
                );
            }
        }
    }

    #[test]
    fn clipped_jsx_unclosed_braced_value_is_not_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,2 +20,2 @@
-    options={{{{ defaults: {{}}
+    options={{{{ defaults: {{ x: 1 }}
   />
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            for (index, line) in hunk.lines.iter().enumerate() {
                for spans in [highlight.old_spans(0, index), highlight.new_spans(0, index)] {
                    let tokens = fragments(&line.text, spans);
                    assert!(
                        !tokens
                            .iter()
                            .any(|(_, token)| *token == SyntaxToken::Attribute),
                        "{extension} line {index}: {tokens:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn clipped_jsx_spread_then_valued_prop_is_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,2 +20,2 @@
-    hidden
+    {{...first}} value={{x}}
   >
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            let props = fragments(&hunk.lines[1].text, highlight.new_spans(0, 1));
            assert!(
                has_fragment(&props, "value", SyntaxToken::Attribute),
                "{extension}: {props:?}"
            );
        }
    }

    #[test]
    fn clipped_jsx_loose_equals_prop_before_self_closing_terminator_is_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,2 +20,2 @@
-    hidden
+    value= {{x}}
   />
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            let prop = fragments(&hunk.lines[1].text, highlight.new_spans(0, 1));
            assert!(
                has_fragment(&prop, "value", SyntaxToken::Attribute),
                "{extension}: {prop:?}"
            );
        }
    }

    #[test]
    fn clipped_jsx_loose_equals_prop_before_opener_terminator_is_not_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,2 +20,2 @@
-    hidden
+    value= {{x}}
   >
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            for (index, line) in hunk.lines.iter().enumerate() {
                for spans in [highlight.old_spans(0, index), highlight.new_spans(0, index)] {
                    let tokens = fragments(&line.text, spans);
                    assert!(
                        !tokens
                            .iter()
                            .any(|(_, token)| *token == SyntaxToken::Attribute),
                        "{extension} line {index}: {tokens:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn clipped_jsx_multiline_raw_string_is_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,2 +20,3 @@
-    hidden
+    label=\"first
+    second\"
   />
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            let label = fragments(&hunk.lines[1].text, highlight.new_spans(0, 1));
            assert!(
                has_fragment(&label, "label", SyntaxToken::Attribute),
                "{extension}: {label:?}"
            );
        }
    }

    #[test]
    fn clipped_tsx_pipe_after_closed_braced_value_is_not_props() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,3 +20,3 @@
     value={{x}}||{{y}}
     >
-    threshold;
+    limit;
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            for (index, line) in hunk.lines.iter().enumerate() {
                for spans in [highlight.old_spans(0, index), highlight.new_spans(0, index)] {
                    let tokens = fragments(&line.text, spans);
                    assert!(
                        !tokens
                            .iter()
                            .any(|(_, token)| *token == SyntaxToken::Attribute),
                        "{extension} line {index}: {tokens:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn clipped_tsx_long_unterminated_braced_scan_is_linear() {
        let mut lines = vec!["p={{ x: {}"; 8000];
        lines.push("!/unterminated");
        lines.push("/>");
        let input_bytes: usize = lines.iter().map(|line| line.len()).sum();
        let (recovered, steps) = jsx_prop_lines_with_steps(&lines);
        assert!(!recovered);
        assert!(
            steps <= input_bytes * 4,
            "{steps} scanner steps for {input_bytes} input bytes"
        );
    }

    #[test]
    fn clipped_tsx_long_raw_string_scan_is_linear() {
        let mut lines = vec!["label=\"start"];
        lines.extend(vec!["text inside a raw attribute string"; 8000]);
        lines.push("end\" hidden");
        lines.push("/>");
        let input_bytes: usize = lines.iter().map(|line| line.len()).sum();
        let (recovered, steps) = jsx_prop_lines_with_steps(&lines);
        assert!(recovered);
        assert!(
            steps <= input_bytes * 4,
            "{steps} scanner steps for {input_bytes} input bytes"
        );
    }

    #[test]
    fn clipped_jsx_inline_terminator_is_not_recovered() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -40,2 +40,2 @@
     isLater=\"2026-02-01\" >
-    cutoff;
+    limit;
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            for (index, line) in hunk.lines.iter().enumerate() {
                for spans in [highlight.old_spans(0, index), highlight.new_spans(0, index)] {
                    let tokens = fragments(&line.text, spans);
                    assert!(
                        !tokens
                            .iter()
                            .any(|(_, token)| *token == SyntaxToken::Attribute),
                        "{extension} line {index}: {tokens:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn clipped_jsx_js_string_line_continuation_is_highlighted() {
        for extension in ["tsx", "jsx"] {
            let continued = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,2 +20,3 @@
-    hidden
+    label={{\"first\\
+    second\"}}
   />
"
            ));
            let highlight = highlighted(&continued);
            let hunk = &continued.hunks[0];
            let label = fragments(&hunk.lines[1].text, highlight.new_spans(0, 1));
            assert!(
                has_fragment(&label, "label", SyntaxToken::Attribute),
                "{extension}: {label:?}"
            );

            let unescaped = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,2 +20,3 @@
-    hidden
+    label={{\"first
+    second\"}}
   />
"
            ));
            let highlight = highlighted(&unescaped);
            let hunk = &unescaped.hunks[0];
            for (index, line) in hunk.lines.iter().enumerate().skip(1) {
                let tokens = fragments(&line.text, highlight.new_spans(0, index));
                assert!(
                    !tokens
                        .iter()
                        .any(|(_, token)| *token == SyntaxToken::Attribute),
                    "{extension} unescaped line {index}: {tokens:?}"
                );
            }
        }
    }

    #[test]
    fn clipped_tsx_semicolon_terminated_props_are_not_props() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -40,1 +40,1 @@
-    value={{x}};
+    other={{y}};
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            for (index, spans) in [
                (0, highlight.old_spans(0, 0)),
                (1, highlight.new_spans(0, 1)),
            ] {
                let tokens = fragments(&hunk.lines[index].text, spans);
                assert!(
                    !tokens
                        .iter()
                        .any(|(_, token)| *token == SyntaxToken::Attribute),
                    "{extension}: {tokens:?}"
                );
            }
        }
    }

    #[test]
    fn clipped_tsx_comparison_split_over_lines_is_not_props() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -40,3 +40,3 @@
     score
     >
-    threshold;
+    limit;
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            for (index, line) in hunk.lines.iter().enumerate() {
                for spans in [highlight.old_spans(0, index), highlight.new_spans(0, index)] {
                    let tokens = fragments(&line.text, spans);
                    assert!(
                        !tokens
                            .iter()
                            .any(|(_, token)| *token == SyntaxToken::Attribute),
                        "{extension} line {index}: {tokens:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn clipped_jsx_raw_attribute_strings_and_regex_are_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,4 +20,4 @@
     match={{/}}/}}
     path=\"C:\\\"
   />
   <span>done</span>
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            for (line, name, value) in [(0, "match", "/}/"), (1, "path", "\"C:\\\"")] {
                let tokens = fragments(&hunk.lines[line].text, highlight.new_spans(0, line));
                for (text, token) in [(name, SyntaxToken::Attribute), (value, SyntaxToken::String)]
                {
                    assert!(
                        has_fragment(&tokens, text, token),
                        "{extension}: {tokens:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn clipped_jsx_multiple_props_per_line_are_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,4 +20,4 @@
     disabled required
-    hidden
+    value={{x}} required
   />
   <span>done</span>
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            let bare = fragments(&hunk.lines[0].text, highlight.new_spans(0, 0));
            for name in ["disabled", "required"] {
                assert!(
                    has_fragment(&bare, name, SyntaxToken::Attribute),
                    "{extension}: {bare:?}"
                );
            }
            let valued = fragments(&hunk.lines[2].text, highlight.new_spans(0, 2));
            for name in ["value", "required"] {
                assert!(
                    has_fragment(&valued, name, SyntaxToken::Attribute),
                    "{extension}: {valued:?}"
                );
            }
        }
    }

    #[test]
    fn clipped_jsx_valued_prop_before_terminator_is_highlighted() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -20,2 +20,2 @@
-    hidden
+    x=\"a\"
   />
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            let prop = fragments(&hunk.lines[1].text, highlight.new_spans(0, 1));
            assert!(
                has_fragment(&prop, "x", SyntaxToken::Attribute),
                "{extension}: {prop:?}"
            );
        }
    }

    #[test]
    fn clipped_jsx_props_at_file_start_are_not_recovered() {
        for extension in ["tsx", "jsx"] {
            let file = file(&format!(
                "diff --git a/app.{extension} b/app.{extension}
--- a/app.{extension}
+++ b/app.{extension}
@@ -1,3 +1,3 @@
     value={{x}}
-    hidden
+    disabled
   />
"
            ));
            let highlight = highlighted(&file);
            let hunk = &file.hunks[0];
            for (index, line) in hunk.lines.iter().enumerate() {
                for spans in [highlight.old_spans(0, index), highlight.new_spans(0, index)] {
                    let tokens = fragments(&line.text, spans);
                    assert!(
                        !tokens
                            .iter()
                            .any(|(_, token)| *token == SyntaxToken::Attribute),
                        "{extension} line {index}: {tokens:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn jsx_sibling_stays_with_its_multiline_body() {
        let file = file(
            "diff --git a/app.tsx b/app.tsx
--- a/app.tsx
+++ b/app.tsx
@@ -30,3 +30,3 @@
   </Old><New>
-    old text
+    new text
   </New>
",
        );
        let lines = side_lines(&file, false);
        let runs = highlight_runs(&lines, Some(LanguageId::Tsx));
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].len(), 3);
    }

    #[test]
    fn omitted_lines_between_hunks_are_not_joined() {
        let file = file(
            "\
diff --git a/src/gap.rs b/src/gap.rs
--- a/src/gap.rs
+++ b/src/gap.rs
@@ -1,2 +1,2 @@
-let before = 1;
+let before = 2;
 /* open comment
@@ -20,2 +20,2 @@
 fn after() {
-    let value = 1;
+    let value = 2;
",
        );
        let highlight = highlighted(&file);
        let old_context = fragments(&file.hunks[1].lines[0].text, highlight.old_spans(1, 0));
        assert!(has_fragment(&old_context, "fn", SyntaxToken::Keyword));
        let old_removed = fragments(&file.hunks[1].lines[1].text, highlight.old_spans(1, 1));
        assert!(has_fragment(&old_removed, "let", SyntaxToken::Keyword));
    }

    #[test]
    fn unknown_binary_and_oversize_files_fall_back_to_plain() {
        let unknown = file(
            "\
diff --git a/notes.unknown b/notes.unknown
--- a/notes.unknown
+++ b/notes.unknown
@@ -1 +1 @@
-old
+new
",
        );
        assert_eq!(highlight_file(&unknown), HighlightedFile::Plain);

        let mut binary = file(
            "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1 +1 @@
-old
+new
",
        );
        binary.binary = true;
        assert_eq!(highlight_file(&binary), HighlightedFile::Plain);

        let oversize = FileDiff {
            path: RepoPath::new("src/huge.rs"),
            old_path: None,
            status: FileStatus::Added,
            binary: false,
            hunks: vec![Hunk {
                old_start: 0,
                old_len: 0,
                new_start: 1,
                new_len: 1,
                heading: String::new(),
                lines: vec![Line {
                    kind: LineKind::Added,
                    old_no: None,
                    new_no: Some(1),
                    text: "x".repeat(1024 * 1024 + 1).into(),
                    no_newline: false,
                }],
            }],
            additions: 1,
            deletions: 0,
            fingerprint: 7,
            content_fingerprint: 7,
            old_mode: None,
            new_mode: None,
        };
        assert_eq!(highlight_file(&oversize), HighlightedFile::Plain);
    }

    #[test]
    fn cache_reuses_recent_entries_and_evicts_by_allocated_bytes() {
        let mut cache = SyntaxCache::with_budget(4096);
        let recent = FileKey::from_text("recent.rs", 1);
        let old = FileKey::from_text("old.rs", 2);
        let next = FileKey::from_text("next.rs", 3);
        let highlighting = |spans| {
            HighlightedFile::Text(Arc::new(TextHighlight::new(vec![vec![
                SyntaxSpan {
                    start: 0,
                    end: 1,
                    token: SyntaxToken::Keyword
                };
                spans
            ]])))
        };
        cache.insert(recent.clone(), highlighting(2));
        cache.insert(old.clone(), highlighting(120));
        assert!(cache.get(&recent).is_some());
        cache.insert(next.clone(), highlighting(120));
        assert_eq!(cache.get(&recent).unwrap().line_spans(0).len(), 2);
        assert!(cache.get(&old).is_none());
        assert_eq!(cache.get(&next).unwrap().line_spans(0).len(), 120);
        cache.insert(old.clone(), highlighting(300));
        assert_eq!(cache.get(&old), Some(HighlightedFile::Plain));
        assert!(cache.get(&next).is_some());
    }

    #[test]
    fn file_keys_carry_path_and_fingerprint() {
        let mut file = file(
            "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1 +1 @@
-old
+new
",
        );
        file.fingerprint = 42;
        let key = FileKey::from_file(&file);
        assert_eq!(key.path, "src/a.rs");
        assert_eq!(key.fingerprint, 42);
    }
}
