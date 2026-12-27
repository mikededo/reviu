use std::collections::BTreeMap;
use std::sync::Arc;

use crate::app::context::ExpandedFile;
use crate::domain::diff::{Diff, FileDiff, Hunk, Line, LineKind};
use crate::domain::review::{Anchor, Comment, Side, Target};
use crate::domain::settings::{FileKind, file_kind};
use crate::domain::workspace::{RepoPath, Workspace, WorkspaceKey};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum TestSort {
    #[default]
    Title,
    Status,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Status {
    Added,
    Modified,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    suites: Vec<String>,
    template: String,
    occurrence: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Test {
    pub key: Option<Key>,
    pub title: String,
    pub status: Status,
    pub extra: usize,
    pub additions: usize,
    pub deletions: usize,
    pub old_indent: Box<str>,
    pub new_indent: Box<str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outline {
    pub(crate) source: Arc<FileDiff>,
    old: Arc<[usize]>,
    new: Arc<[usize]>,
    pub(crate) verified: ExpandedFile,
    pub(crate) tests: Vec<Test>,
    owned: Arc<[bool]>,
}

struct Declaration {
    template: String,
    title: String,
    extra: usize,
    suite: bool,
    last: usize,
}

fn quoted(text: &str) -> Option<&str> {
    let text = text.trim_start();
    let quote = text
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"' | '`'))?;
    let mut escaped = false;
    for (i, c) in text.char_indices().skip(1) {
        if !escaped && c == quote {
            return Some(&text[1..i]);
        }
        escaped = !escaped && c == '\\';
    }
    None
}

/// An array's entries with its holes, `[1,,3]`, as empty ones; a trailing comma
/// adds none.
fn slots(text: &str) -> Option<(Vec<&str>, &str)> {
    let (entries, rest) = items(text)?;
    Some((entries, rest.trim_start().strip_prefix(')')?))
}

/// An array literal's entries, as `slots`, and what follows its `]`.
fn items(text: &str) -> Option<(Vec<&str>, &str)> {
    let text = text.trim_start().strip_prefix('[')?;
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    let mut start = 0;
    let mut entries = vec![];
    for (i, c) in text.char_indices() {
        if let Some(q) = quote {
            if c == q && !escaped {
                quote = None;
            }
            escaped = c == '\\' && !escaped;
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '{' | '[' | '(' => depth += 1,
            ',' | ']' if depth == 0 => {
                let entry = text[start..i].trim();
                if c == ',' || !entry.is_empty() {
                    entries.push(entry);
                }
                if c == ']' {
                    return Some((entries, &text[i + 1..]));
                }
                start = i + 1;
            }
            '}' | ']' | ')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    None
}

// Bound speculative lookahead on broken arrays, attributes and tagged tables.
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_HEADER_LINES: usize = 512;

/// The first case's title, where certain. `$field` names in object tables
/// stay: Jest prints a string bare and Vitest quotes it, Vitest prints zero as
/// `+0`, and braces do not prove a case is an object.
fn example(template: &str, first: &str, table: &[&str]) -> String {
    if first.starts_with('{') {
        return template.to_owned();
    }
    fill(template, table).unwrap_or_else(|| template.to_owned())
}

/// A case value both Jest and Vitest print the same with `%s`: a plain string,
/// a decimal number, `true`, `false` or `null`. A variable or an expression
/// has a value only the runner knows.
fn shown_value(entry: &str) -> Option<&str> {
    let entry = entry.trim();
    if let Some(text) = quoted(entry) {
        let whole = text.len() + 2 == entry.len();
        let plain = !text.contains(['\\', '$', '"', '\'', '`', '@', '%'])
            && !text.chars().any(char::is_control);
        return (whole && plain).then_some(text);
    }
    (matches!(entry, "true" | "false" | "null") || plain_number(entry)).then_some(entry)
}

/// A decimal written as JavaScript prints it back: no exponent, no leading or
/// trailing zeros, no negative zero, few enough digits that every reading agrees.
fn plain_number(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    !whole.is_empty()
        && whole.bytes().all(|b| b.is_ascii_digit())
        && fraction.bytes().all(|b| b.is_ascii_digit())
        && (whole == "0" || !whole.starts_with('0'))
        && !fraction.ends_with('0')
        && digits.contains('.') == !fraction.is_empty()
        && whole.len() + fraction.len() <= 15
        // Past six places JavaScript turns to an exponent: 1e-7.
        && fraction.len() <= 6
        && (digits != "0" || text == "0")
}

/// The first case's title, where the runners agree on it: a template with
/// only `%s` placeholders, a table of literal rows of one kind (arrays of
/// literals, or single literals), a value for each placeholder (both runners
/// drop the extras). Anything
/// else (other placeholders, `%%`, escapes, holes, spreads, comments,
/// expressions, a mixed table) reads differently in Jest and Vitest, or only
/// the runner knows its value, and a guess would pass for the real title. So
/// do a template with `$` (Vitest reads `$1` from the case), `@` (Jest's
/// escape marker) or a control character (JavaScript reads a raw `\r` as `\n`).
fn fill(template: &str, table: &[&str]) -> Option<String> {
    if template.contains(['\\', '$', '@']) || template.chars().any(char::is_control) {
        return None;
    }
    let mut pieces = template.split('%');
    let head = pieces.next()?;
    let tails: Vec<&str> = pieces
        .map(|piece| piece.strip_prefix('s'))
        .collect::<Option<_>>()?;
    let rows: Vec<(bool, Vec<&str>)> = table.iter().map(|case| row(case)).collect::<Option<_>>()?;
    let (spread, values) = rows.first()?;
    if rows.iter().any(|(kind, _)| kind != spread) || values.len() < tails.len() {
        return None;
    }
    let mut title = head.to_owned();
    for (value, tail) in values.iter().zip(tails) {
        title.push_str(value);
        title.push_str(tail);
    }
    (title.len() <= MAX_HEADER_BYTES).then_some(title)
}

/// A case's printed values, and whether it spreads them: an array that is
/// nothing but literals, or one literal on its own.
fn row(case: &str) -> Option<(bool, Vec<&str>)> {
    if !case.starts_with('[') {
        return Some((false, vec![shown_value(case)?]));
    }
    let (entries, rest) = items(case)?;
    if !rest.trim().is_empty() {
        return None;
    }
    let values = entries
        .into_iter()
        .map(shown_value)
        .collect::<Option<_>>()?;
    Some((true, values))
}

/// A tagged table's case count. Its `$field` names stay, as in object tables.
fn tagged(table: &str) -> Option<usize> {
    let mut rows = table.lines().map(str::trim).filter(|line| !line.is_empty());
    rows.next()?;
    rows.next()?;
    Some(rows.count())
}

fn rust_attribute<'a>(
    mut rest: &'a str,
    next: &mut impl FnMut() -> Option<&'a str>,
) -> Option<&'a str> {
    let mut depth = 0usize;
    let mut comment = 0usize;
    loop {
        if rest.is_empty() || (comment == 0 && rest.starts_with("//")) {
            rest = next()?;
            continue;
        }
        if let Some(tail) = rest.strip_prefix("/*") {
            comment += 1;
            rest = tail;
            continue;
        }
        let c = rest.chars().next()?;
        if comment > 0 {
            if let Some(tail) = rest.strip_prefix("*/") {
                comment -= 1;
                rest = tail;
            } else {
                rest = &rest[c.len_utf8()..];
            }
            continue;
        }
        let literal = rest.strip_prefix('b').unwrap_or(rest);
        if let Some(raw) = literal.strip_prefix('r') {
            let body = raw.trim_start_matches('#');
            if let Some(content) = body.strip_prefix('"') {
                let hashes = &raw[..raw.len() - body.len()];
                rest = content;
                loop {
                    if let Some((_, tail)) = rest.split_once('"') {
                        if let Some(end) = tail.strip_prefix(hashes) {
                            rest = end;
                            break;
                        }
                        rest = tail;
                    } else {
                        rest = next()?;
                    }
                }
                continue;
            }
        }
        if literal.starts_with('"') {
            rest = &literal[quoted(literal)?.len() + 2..];
            continue;
        }
        match c {
            '\'' => {
                if let Some(len) = char_literal(rest) {
                    rest = &rest[len..];
                    continue;
                }
            }
            '[' => depth += 1,
            ']' if depth == 0 => return Some(&rest[1..]),
            ']' => depth -= 1,
            _ => {}
        }
        rest = &rest[c.len_utf8()..];
    }
}

fn char_literal(text: &str) -> Option<usize> {
    let body = &text[1..];
    if body.starts_with('\\') {
        return quoted(text).map(|inner| inner.len() + 2);
    }
    let c = body.chars().next()?;
    body[c.len_utf8()..]
        .starts_with('\'')
        .then_some(c.len_utf8() + 2)
}

fn declaration(lines: &[&str], i: usize) -> Option<Declaration> {
    let line = lines[i].trim_start();
    if line.len() > MAX_HEADER_BYTES {
        return None;
    }
    let named = |name: &str, suite, last| Declaration {
        template: name.to_owned(),
        title: name.to_owned(),
        extra: 0,
        suite,
        last,
    };
    if let Some(name) = line
        .strip_prefix("async ")
        .unwrap_or(line)
        .strip_prefix("def test_")
    {
        return Some(named(
            &format!("test_{}", name.split_once('(')?.0),
            false,
            i,
        ));
    }
    if let Some(name) = line.strip_prefix("class Test") {
        return Some(named(
            &format!("Test{}", name.split(['(', ':', ' ']).next()?),
            true,
            i,
        ));
    }
    if let Some(name) = line.strip_prefix("func Test") {
        return Some(named(&format!("Test{}", name.split_once('(')?.0), false, i));
    }
    if let Some(title) = line.strip_prefix("t.Run(") {
        return Some(named(quoted(title)?, false, i));
    }
    if line.starts_with("#[") {
        let mut last = i;
        let mut test = false;
        let mut function = line;
        let mut bytes = line.len();
        let mut next = || {
            last += 1;
            let line = *lines.get(last)?;
            bytes += line.len();
            (last - i < MAX_HEADER_LINES && bytes <= MAX_HEADER_BYTES).then_some(line)
        };
        while let Some(attr) = function.strip_prefix("#[") {
            let name = attr.split(['(', ']']).next()?;
            test |= matches!(name, "test" | "rstest") || name.ends_with("::test");
            function = rust_attribute(attr, &mut next)?.trim_start();
            if function.is_empty() {
                function = next()?.trim_start();
            }
        }
        if !test {
            return None;
        }
        let function = if let Some(scope) = function.strip_prefix("pub(") {
            scope.split_once(')')?.1.trim_start()
        } else {
            function.strip_prefix("pub ").unwrap_or(function)
        };
        let name = function
            .strip_prefix("async ")
            .unwrap_or(function)
            .strip_prefix("fn ")?
            .split_once('(')?
            .0;
        return Some(named(name, false, last));
    }
    let at = line.find(['.', '('])?;
    let suite = match &line[..at] {
        "describe" | "context" | "suite" => true,
        "it" | "test" | "bench" => false,
        _ => return None,
    };
    let mut last = i;
    let mut rest = &line[at..];
    let mut entries = vec![];
    // Jest runs a hole in the table as a case and Vitest skips it.
    let mut holes = false;
    let mut table = None;
    let joined;
    if let Some((_, tail)) = rest.split_once(".each")
        && (tail.trim() == "([" || tail.trim() == "`")
    {
        let tagged = tail.trim() == "`";
        let mut header = rest.to_owned();
        loop {
            last += 1;
            let next = lines.get(last)?.trim();
            if last - i >= MAX_HEADER_LINES || header.len() + next.len() > MAX_HEADER_BYTES {
                return None;
            }
            header.push('\n');
            header.push_str(next);
            if (tagged && next.contains('`')) || (!tagged && next.starts_with("])")) {
                break;
            }
            if next.starts_with("it.") || next.starts_with("test.") {
                return None;
            }
        }
        joined = header;
        rest = &joined;
    }
    while let Some(chain) = rest.strip_prefix('.') {
        if let Some(args) = chain.strip_prefix("each`") {
            let (body, next) = args.split_once('`')?;
            table = Some(body);
            rest = next.trim_start();
            continue;
        }
        if let Some(args) = chain.strip_prefix("each(") {
            if args.trim_start().starts_with('[') {
                let all;
                (all, rest) = slots(args)?;
                holes = all.iter().any(|entry| entry.is_empty());
                entries = all.into_iter().filter(|entry| !entry.is_empty()).collect();
            } else {
                rest = args.split_once(')')?.1;
            }
            continue;
        }
        let end = chain.find(['.', '('])?;
        if !matches!(&chain[..end], "only" | "skip" | "todo" | "concurrent") {
            return None;
        }
        rest = &chain[end..];
    }
    let mut args = rest.strip_prefix('(')?.trim_start();
    if args.is_empty() {
        last += 1;
        args = lines.get(last)?;
    }
    let template = quoted(args)?;
    // `'%s' + ' ms'` is more than the string: what the runner fills is unknown.
    let after = args.trim_start().get(template.len() + 2..).unwrap_or("");
    let after = match after.trim_start() {
        "" => lines.get(last + 1).map_or("", |line| line.trim_start()),
        after => after,
    };
    let whole = after.starts_with([',', ')']);
    let mut result = named(template, suite, last);
    if let Some(table) = table {
        result.extra = tagged(table)?;
    } else if let Some(first) = entries.first() {
        result.extra = entries.len() - 1;
        if whole && !holes {
            result.title = example(template, first, &entries);
        }
    }
    Some(result)
}

struct Span<'a> {
    title: String,
    extra: usize,
    range: std::ops::Range<usize>,
    indent: &'a str,
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn declarations<'a>(lines: &[&'a str]) -> BTreeMap<Key, Span<'a>> {
    // Find each declaration once. Even a malformed body ends before the next
    // declaration; only Go's nested subtests turn a test into a suite.
    let mut headers = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if let Some(decl) = declaration(lines, i) {
            let next = decl.last + 1;
            headers.push((i, decl));
            i = next;
        } else {
            i += 1;
        }
    }
    let mut found = BTreeMap::new();
    let mut occurrences = std::collections::HashMap::new();
    let mut suites = Vec::<(usize, String)>::new();
    let mut previous = 0;
    let mut owned_until = 0;
    let mut iter = headers.into_iter().peekable();
    while let Some((start, decl)) = iter.next() {
        for line in &lines[previous..=start] {
            if !line.trim().is_empty() {
                while suites
                    .last()
                    .is_some_and(|(level, _)| *level >= indent(line))
                {
                    suites.pop();
                }
            }
        }
        previous = decl.last + 1;
        let line = lines[start].trim_start();
        let depth = indent(lines[start]);
        let limit = iter.peek().map_or(lines.len(), |(at, _)| *at);
        let go = line.starts_with("func Test") || line.starts_with("t.Run(");
        let nested =
            go && lines.get(limit).is_some_and(|next| {
                indent(next) > depth && next.trim_start().starts_with("t.Run(")
            }) && lines[previous..limit]
                .iter()
                .all(|l| l.trim().is_empty() || indent(l) > depth);
        if decl.suite || nested {
            if suites.len() < 64 {
                suites.push((depth, decl.template));
            }
            continue;
        }
        let python = line.starts_with("def ") || line.starts_with("async def ");
        let mut end = previous;
        while end < limit {
            let next = lines[end];
            if next.trim().is_empty() || indent(next) > depth {
                end += 1;
                continue;
            }
            let closer = if python {
                false
            } else if line.starts_with("#[") || line.starts_with("func Test") {
                next.trim() == "}"
            } else {
                next.trim_start().starts_with(['}', ')', ']'])
            };
            if indent(next) == depth && closer {
                end += 1;
            }
            break;
        }
        while end < limit && lines[end].trim().is_empty() {
            end += 1;
        }
        let mut first = start;
        while first > owned_until && lines[first - 1].trim().is_empty() {
            first -= 1;
        }
        owned_until = end;
        let path: Vec<_> = suites.iter().map(|(_, name)| name.clone()).collect();
        let occurrence = occurrences
            .entry((path.clone(), decl.template.clone()))
            .or_insert(0);
        let key = Key {
            suites: path,
            template: decl.template,
            occurrence: *occurrence,
        };
        *occurrence += 1;
        let declaration_line = lines[if line.starts_with("#[") {
            decl.last
        } else {
            start
        }];
        found.insert(
            key,
            Span {
                title: decl.title,
                extra: decl.extra,
                range: first..end,
                indent: &declaration_line[..indent(declaration_line)],
            },
        );
    }
    found
}

fn hunk(lines: Vec<Line>) -> Hunk {
    Hunk {
        old_start: lines.iter().find_map(|l| l.old_no).unwrap_or_default(),
        new_start: lines.iter().find_map(|l| l.new_no).unwrap_or_default(),
        old_len: lines.iter().filter(|l| l.old_no.is_some()).count() as u32,
        new_len: lines.iter().filter(|l| l.new_no.is_some()).count() as u32,
        heading: String::new(),
        lines,
    }
}

fn outside_test(runs: &[Hunk]) -> Test {
    let lines = runs.iter().flat_map(|h| &h.lines);
    Test {
        key: None,
        title: "Fuera de los tests".into(),
        status: Status::Modified,
        extra: 0,
        additions: lines.clone().filter(|l| l.kind == LineKind::Added).count(),
        deletions: lines.filter(|l| l.kind == LineKind::Removed).count(),
        old_indent: Box::default(),
        new_indent: Box::default(),
    }
}

fn outside_runs(lines: &[Line], owned: &[bool], context: &[bool]) -> Vec<Hunk> {
    let mut runs = Vec::new();
    let mut run = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if !owned[i] && (line.kind != LineKind::Context || context.get(i) == Some(&true)) {
            run.push(line.clone());
        } else if !run.is_empty() {
            runs.push(hunk(std::mem::take(&mut run)));
        }
    }
    if !run.is_empty() {
        runs.push(hunk(run));
    }
    runs
}

impl Outline {
    pub fn from_patch(file: &FileDiff) -> Option<Arc<Self>> {
        Self::parse(Arc::new(file.clone()), file.fingerprint).map(Arc::new)
    }

    pub fn from_context(context: ExpandedFile) -> Option<Arc<Self>> {
        Self::parse(context.file, context.syntax_key).map(Arc::new)
    }

    fn parse(verified: Arc<FileDiff>, syntax_key: u64) -> Option<Self> {
        let file = verified.as_ref();
        let [whole] = file.hunks.as_slice() else {
            return None;
        };
        let lines = &whole.lines;
        let side = |skip| {
            let indices: Vec<_> = lines
                .iter()
                .enumerate()
                .filter_map(|(i, l)| (l.kind != skip).then_some(i))
                .collect();
            let text: Vec<_> = indices.iter().map(|&i| lines[i].text.as_str()).collect();
            (indices, declarations(&text))
        };
        let (old, mut removed) = side(LineKind::Added);
        let (new, added) = side(LineKind::Removed);
        for (indices, side) in [(&old, Side::Old), (&new, Side::New)] {
            if indices.iter().enumerate().any(|(i, &index)| {
                let line = &lines[index];
                let number = match side {
                    Side::Old => line.old_no,
                    Side::New => line.new_no,
                };
                number != Some(i as u32 + 1)
            }) {
                return None;
            }
        }
        let mut new_owned_blanks = vec![false; lines.len()];
        for span in added.values() {
            for &i in &new[span.range.clone()] {
                let line = &lines[i];
                new_owned_blanks[i] =
                    line.kind == LineKind::Context && line.text.as_str().trim().is_empty();
            }
        }
        let mut tests = vec![];
        let mut hunks = vec![];
        let mut owned = vec![false; lines.len()];
        let pairs: Vec<_> = added
            .into_iter()
            .map(|(key, new)| {
                let old = removed.remove(&key);
                (key, old, Some(new))
            })
            .collect();
        for (key, before, after) in pairs
            .into_iter()
            .chain(removed.into_iter().map(|(k, v)| (k, Some(v), None)))
        {
            let status = match (&before, &after) {
                (None, _) => Status::Added,
                (_, None) => Status::Removed,
                _ => Status::Modified,
            };
            let span = after.as_ref().or(before.as_ref())?;
            let mut indices = vec![];
            if let Some(s) = before.as_ref() {
                indices.extend(
                    old[s.range.clone()]
                        .iter()
                        .copied()
                        .filter(|&i| !new_owned_blanks[i]),
                );
            }
            if let Some(s) = after.as_ref() {
                indices.extend_from_slice(&new[s.range.clone()]);
            }
            indices.sort_unstable();
            indices.dedup();
            let body: Vec<_> = indices
                .into_iter()
                .map(|i| {
                    owned[i] = true;
                    lines[i].clone()
                })
                .collect();
            tests.push(Test {
                key: Some(key),
                title: span.title.clone(),
                status,
                extra: span.extra,
                additions: body.iter().filter(|l| l.kind == LineKind::Added).count(),
                deletions: body.iter().filter(|l| l.kind == LineKind::Removed).count(),
                old_indent: before.as_ref().unwrap_or(span).indent.into(),
                new_indent: after.as_ref().unwrap_or(span).indent.into(),
            });
            hunks.push(hunk(body));
        }
        let outside = outside_runs(lines, &owned, &[]);
        if !outside.is_empty() {
            tests.push(outside_test(&outside));
            hunks.extend(outside);
        }
        if tests.is_empty() {
            return None;
        }
        let source = Arc::new(FileDiff {
            hunks,
            ..file.clone()
        });
        Some(Self {
            verified: ExpandedFile {
                file: verified,
                total: old.len() as u32,
                syntax_key,
            },
            source,
            tests,
            owned: owned.into(),
            old: old.into(),
            new: new.into(),
        })
    }

    fn mark_context(&self, anchor: &Anchor, context: &mut [bool], targeted: &mut [bool]) {
        const PADDING: usize = 2;
        let side = match anchor.side {
            Side::Old => &self.old,
            Side::New => &self.new,
        };
        let Some(first) = anchor.start.checked_sub(1).map(|n| n as usize) else {
            return;
        };
        let end = anchor.end as usize;
        if let Some(selected) = side.get(first..end.min(side.len())) {
            for &i in selected {
                targeted[i] = true;
            }
        }
        let lines = &self.verified.file.hunks[0].lines;
        let Some(span) = side.get(first..end).filter(|s| !s.is_empty()) else {
            return;
        };
        if lines[span[0]].text.as_str() != anchor.excerpt || span.iter().any(|&i| self.owned[i]) {
            return;
        }
        let outside = |&&i: &&usize| !self.owned[i];
        for &i in side[..first]
            .iter()
            .rev()
            .take(PADDING)
            .take_while(outside)
            .chain(span)
            .chain(side[end..].iter().take(PADDING).take_while(outside))
        {
            context[i] = true;
        }
    }

    pub(crate) fn source_offset(&self, side: Side, number: u32) -> Option<usize> {
        let numbers = match side {
            Side::Old => &self.old,
            Side::New => &self.new,
        };
        numbers.get(number.checked_sub(1)? as usize).copied()
    }

    pub(crate) fn source_index(&self, hunk: usize, line: usize) -> usize {
        self.line_source_index(&self.source.hunks[hunk].lines[line])
    }

    pub(crate) fn line_source_index(&self, line: &Line) -> usize {
        match (line.old_no, line.new_no) {
            (Some(n), _) => self.old[n as usize - 1],
            (_, Some(n)) => self.new[n as usize - 1],
            _ => unreachable!("a verified line has a side"),
        }
    }

    pub(crate) fn with_targets(
        self: &Arc<Self>,
        drafts: &[Comment],
        reveal: Option<(Side, u32)>,
    ) -> (Arc<Self>, Vec<bool>, Vec<bool>) {
        let file = self.verified.file.as_ref();
        let mut anchors = drafts
            .iter()
            .filter_map(|draft| match &draft.target {
                Target::Lines(anchor) if anchor.path == file.path => Some(anchor),
                _ => None,
            })
            .peekable();
        if anchors.peek().is_none() && reveal.is_none() {
            return (self.clone(), vec![false; self.tests.len()], Vec::new());
        }
        let lines = &file.hunks[0].lines;
        let mut context = vec![false; lines.len()];
        let mut targeted = vec![false; lines.len()];
        for anchor in anchors {
            self.mark_context(anchor, &mut context, &mut targeted);
        }
        if let Some(index) = reveal.and_then(|(side, number)| self.source_offset(side, number)) {
            targeted[index] = true;
            context[index] |= !self.owned[index];
        }
        let outline = if context.contains(&true) {
            let mut outline = self.as_ref().clone();
            let hunks = &mut Arc::make_mut(&mut outline.source).hunks;
            outline.tests.retain(|test| test.key.is_some());
            hunks.truncate(outline.tests.len());
            let runs = outside_runs(lines, &self.owned, &context);
            outline.tests.push(outside_test(&runs));
            hunks.extend(runs);
            Arc::new(outline)
        } else {
            self.clone()
        };
        let drafts = (0..outline.tests.len())
            .map(|index| {
                outline.hunks(index).any(|hunk| {
                    (0..outline.source.hunks[hunk].lines.len())
                        .any(|line| targeted[outline.source_index(hunk, line)])
                })
            })
            .collect();
        (outline, drafts, targeted)
    }

    pub(crate) fn order(&self, sort: TestSort, drafts: &[bool]) -> Vec<usize> {
        let mut indices: Vec<_> = (0..self.tests.len())
            .filter(|&i| {
                let test = &self.tests[i];
                test.additions + test.deletions > 0 || drafts.get(i) == Some(&true)
            })
            .collect();
        indices.sort_by_key(|&i| {
            let test = &self.tests[i];
            (
                test.key.is_none(),
                (sort == TestSort::Status).then_some(test.status),
                &test.title,
                test.key.as_ref().map(|key| (&key.suites, key.occurrence)),
            )
        });
        indices
    }

    pub(crate) fn hunks(&self, index: usize) -> std::ops::Range<usize> {
        index..if self.tests[index].key.is_none() {
            self.source.hunks.len()
        } else {
            index + 1
        }
    }

    pub(crate) fn identity(
        &self,
        workspace: &Workspace,
        index: usize,
    ) -> (WorkspaceKey, RepoPath, Option<Key>) {
        (
            WorkspaceKey::from(workspace),
            self.source.path.clone(),
            self.tests[index].key.clone(),
        )
    }

    pub(crate) fn covers(
        &self,
        index: usize,
        side: Side,
        range: std::ops::RangeInclusive<u32>,
    ) -> bool {
        self.source.hunks[self.hunks(index)]
            .iter()
            .flat_map(|h| &h.lines)
            .any(|line| {
                let number = match side {
                    Side::Old => line.old_no,
                    Side::New => line.new_no,
                };
                number.is_some_and(|n| range.contains(&n))
            })
    }
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub(crate) struct Session {
    pub sort: TestSort,
    pub open: BTreeMap<(WorkspaceKey, RepoPath, Option<Key>), bool>,
}

pub(crate) type RevealedTestGaps = BTreeMap<(usize, usize), Vec<std::ops::Range<usize>>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingReveal {
    Comment(String),
    Find(u64),
    Move {
        path: RepoPath,
        side: Side,
        line: u32,
        destination: (RepoPath, Side, u32),
    },
    Line {
        path: RepoPath,
        side: Side,
        line: u32,
    },
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outlines {
    pub pending_reveal: Option<(usize, PendingReveal, u64)>,
    pub pending: BTreeMap<usize, u64>,
    pub needed: Vec<usize>,
    pub loaded: BTreeMap<usize, Option<Arc<Outline>>>,
    pub revealed: RevealedTestGaps,
    pub line_reveal: Option<(usize, Side, u32)>,
}

pub(crate) enum Body {
    Normal,
    Waiting,
    Tests(Arc<Outline>),
}

impl Outlines {
    pub fn refresh(&mut self, previous: &Diff, current: &Diff) {
        self.needed.clear();
        self.pending.clear();
        self.pending_reveal = None;
        self.line_reveal = None;
        // An identical patch on a different base doesn't verify the same context.
        if previous.range.base != current.range.base {
            self.loaded.clear();
            self.revealed.clear();
            return;
        }
        let indices: BTreeMap<_, _> = current
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| ((&file.path, file.fingerprint), index))
            .collect();
        let same_file = |index: usize| {
            let file = previous.files.get(index)?;
            indices.get(&(&file.path, file.fingerprint)).copied()
        };
        self.revealed = std::mem::take(&mut self.revealed)
            .into_iter()
            .filter_map(|((index, hunk), spans)| Some(((same_file(index)?, hunk), spans)))
            .collect();
        self.loaded = std::mem::take(&mut self.loaded)
            .into_iter()
            .filter_map(|(index, outline)| Some((same_file(index)?, Some(outline?))))
            .collect();
    }

    pub fn body(&mut self, index: usize, file: &FileDiff) -> Body {
        if file.binary || file_kind(file.path.as_str()) != Some(FileKind::Test) {
            return Body::Normal;
        }
        match self.loaded.get(&index) {
            Some(Some(outline)) => Body::Tests(outline.clone()),
            Some(None) => Body::Normal,
            None => {
                if !self.pending.contains_key(&index) {
                    self.needed.push(index);
                }
                Body::Waiting
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::diff::parse_git_patch;

    #[test]
    fn finds_titles_suites_and_case_counts() {
        for (text, title, suites, extra) in [
            (
                "describe('outer', () => {\n  context('inner', () => {\n    it.only.skip('works', fn)\n  })\n})",
                "works",
                "outer/inner",
                0,
            ),
            ("test(\n  'next line', fn\n)", "next line", "", 0),
            (
                "test.each([\n  { name: 'no conversion target', id: 1 },\n  {name:'B'},\n  {name:'C'},\n  {name:'D'},\n  {name:'E'},\n])('$name stays inert', fn)",
                "$name stays inert",
                "",
                4,
            ),
            (
                "it.concurrent.each(['a,b','c'])('%s works', fn)",
                "a,b works",
                "",
                1,
            ),
            ("#[test]\nfn a() {\n    ok();\n}", "a", "", 0),
            ("#[tokio::test]\n#[ignore]\nasync fn b() {}", "b", "", 0),
            (
                "class TestSuite:\n    def test_a(self):\n        pass",
                "test_a",
                "TestSuite",
                0,
            ),
            (
                "func TestRead(t *testing.T) {\n  t.Run(\"empty\", fn)\n}",
                "empty",
                "TestRead",
                0,
            ),
            ("func TestWrite(t *testing.T) {}", "TestWrite", "", 0),
            (
                "async def test_login():\n    await login()",
                "test_login",
                "",
                0,
            ),
            ("#[rstest]\n#[case([1, 2])]\nfn array() {}", "array", "", 0),
            (
                "#[rstest]\n#[case(core::mem::size_of::<&'static str>())]\nfn lifetime() {}",
                "lifetime",
                "",
                0,
            ),
            (
                "#[rstest]\n#[case(']')]\nfn bracket_char() {}",
                "bracket_char",
                "",
                0,
            ),
            (
                "#[test]\n#[should_panic(expected = \"bad ]\")]\nfn bad() {}",
                "bad",
                "",
                0,
            ),
            (
                "#[rstest]\n#[case(1 /* don't ] we're */)]\nfn block() {}",
                "block",
                "",
                0,
            ),
            (
                "#[rstest]\n#[case(1 // don't ]\n)]\nfn comment() {}",
                "comment",
                "",
                0,
            ),
            (
                "#[rstest]\n#[case('a', '\\n', '\\u{1F600}')]\nfn chars() {}",
                "chars",
                "",
                0,
            ),
            ("#[rstest]\n#[case(r#\"\" ]\"#)]\nfn raw() {}", "raw", "", 0),
            (
                "#[rstest]\n#[case(r\"]\", b\"]\", br###\"\"## ]\"###)]\nfn bytes() {}",
                "bytes",
                "",
                0,
            ),
            ("#[test] pub fn login() {}", "login", "", 0),
            (
                "#[tokio::test]\npub(crate) async fn login() {}",
                "login",
                "",
                0,
            ),
            ("test.each([['A', 1], ['B', 2]])('%s', fn)", "A", "", 1),
            (
                "test.each([\n  [600.02, true],\n  [600, false]\n])('a signed €%s net base (warns: %s)', fn)",
                "a signed €600.02 net base (warns: true)",
                "",
                1,
            ),
            (
                "test.each([[true, 'a b', null, -1.5, 0.000001]])('%s|%s|%s|%s|%s', fn)",
                "true|a b|null|-1.5|0.000001",
                "",
                0,
            ),
            ("test.each(['a', 'b'])('is %s', fn)", "is a", "", 1),
            ("test.each([[0, -2]])('%s and %s', fn)", "0 and -2", "", 0),
            ("test.each([[1, 2,]])('%s %s', fn)", "1 2", "", 0),
            // Where runners differ, or only they know a value, the template
            // stays whole rather than half filled.
            ("test.each([[1, 2]])('%s %s %s', fn)", "%s %s %s", "", 0),
            (
                "test.each([['a', 'b']])('%% then %s', fn)",
                "%% then %s",
                "",
                0,
            ),
            ("test.each([[1.5, 2]])('%i %s', fn)", "%i %s", "", 0),
            ("test.each([[1, 9]])('\\x25s %s', fn)", "\\x25s %s", "", 0),
            ("test.each([[amount, 'ok']])('%s %s', fn)", "%s %s", "", 0),
            ("test.each([['x' + y, 'ok']])('%s %s', fn)", "%s %s", "", 0),
            ("test.each([[undefined, 1]])('%s %s', fn)", "%s %s", "", 0),
            ("test.each([[-0, 1.5]])('%s %s', fn)", "%s %s", "", 0),
            ("test.each([[1e3, 1e-7]])('%s %s', fn)", "%s %s", "", 0),
            ("test.each([[0.0000001]])('%s', fn)", "%s", "", 0),
            ("test.each([['50%', 1]])('%s %s', fn)", "%s %s", "", 0),
            ("test.each([['@@x@@']])('%s', fn)", "%s", "", 0),
            ("test.each([[/a, 42, b/, 9]])('%s %s', fn)", "%s %s", "", 0),
            ("test.each([[1, 2], [3][0]])('%s %s', fn)", "%s %s", "", 1),
            ("test.each([[1,,3]])('%s %s %s', fn)", "%s %s %s", "", 0),
            ("test.each([[1, ...xs]])('%s %s', fn)", "%s %s", "", 0),
            ("test.each([[1, /* a */ 2]])('%s %s', fn)", "%s %s", "", 0),
            ("test.each([[1, 2], 3])('%s %s', fn)", "%s %s", "", 1),
            ("test.each([[`${a}`]])('%s', fn)", "%s", "", 0),
            ("test.each([[42, 9]])('$1 / %s', fn)", "$1 / %s", "", 0),
            ("test.each([[42]])('@@x@@ / %s', fn)", "@@x@@ / %s", "", 0),
            ("test.each([[42]])('%s' + ' ms', fn)", "%s", "", 0),
            ("test.each([, [42]])('%s', fn)", "%s", "", 0),
            (
                "test.each`\n count\n ${42}\n`('$count' + ' ms', fn)",
                "$count",
                "",
                0,
            ),
            ("test.each([[42]])(`a\r%s`, fn)", "a\r%s", "", 0),
            // `$field` names stay: Jest prints a string bare and Vitest quotes
            // it, and Vitest prints zero as `+0`.
            (
                "test.each([{count: 0, on: true}, {count: 1}])('$count is $on', fn)",
                "$count is $on",
                "",
                1,
            ),
            (
                "test.each`\n name | age\n ${'A'} | ${1}\n ${'B'} | ${2}\n`('$name $age', fn)",
                "$name $age",
                "",
                1,
            ),
            ("test.each([[42]])(\n  '%s'\n  , fn)", "42", "", 0),
            (
                "func TestRead(t *testing.T) {\n  t.Run(\"outer\", func(t *testing.T) {\n    t.Run(\"inner\", fn)\n  })\n}",
                "inner",
                "TestRead/outer",
                0,
            ),
        ] {
            let lines = text.lines().collect::<Vec<_>>();
            let found = declarations(&lines);
            assert_eq!(found.len(), 1, "{text}");
            let (key, span) = found.first_key_value().unwrap();
            assert_eq!(
                (
                    span.title.as_str(),
                    key.suites.join("/").as_str(),
                    span.extra
                ),
                (title, suites, extra)
            );
            if suites.is_empty() {
                assert_eq!(span.range, 0..lines.len());
            }
        }
    }

    #[test]
    fn broken_bodies_and_tables_recover_at_the_next_declaration() {
        for first in ["it('broken', () => {", "test.each([", "test.each([[[[[[[["] {
            let found = declarations(&[first, "    it('next', fn)"]);
            assert!(
                found
                    .values()
                    .any(|span| span.title == "next" && span.range == (1..2))
            );
            assert!(found.values().all(|span| span.range.len() == 1));
        }
        let long = "[".repeat(MAX_HEADER_BYTES + 1);
        assert_eq!(declarations(&[&long, "test('next', fn)"]).len(), 1);
        let same = vec!["it('same', fn)"; 2000];
        assert_eq!(
            declarations(&same).last_key_value().unwrap().0.occurrence,
            1999
        );
    }

    #[test]
    fn title_precedes_suite_when_sorting() {
        let patch = "diff --git a/a.test.ts b/a.test.ts\n--- a/a.test.ts\n+++ b/a.test.ts\n@@ -0,0 +1,6 @@\n+describe('a', () => {\n+  it('z', fn)\n+})\n+describe('b', () => {\n+  it('a', fn)\n+})\n";
        let file = parse_git_patch(patch).unwrap().remove(0);
        let outline = Outline::parse(Arc::new(file), 0).unwrap();
        assert_eq!(
            outline.tests[outline.order(TestSort::Title, &[])[0]].title,
            "a"
        );
    }

    #[test]
    fn pairs_by_template_and_keeps_unowned_changes_last() {
        let patch = "diff --git a/a.test.ts b/a.test.ts\n--- a/a.test.ts\n+++ b/a.test.ts\n@@ -1,5 +1,6 @@\n+import 'x'\n-it('a', fn)\n+it('z', fn)\n it('b', () => {\n-  old()\n+  new()\n })\n it('same', fn)\n";
        let file = parse_git_patch(patch).unwrap().remove(0);
        let outline = Outline::parse(Arc::new(file), 0).unwrap();
        let ordered = |sort| {
            outline
                .order(sort, &[])
                .into_iter()
                .map(|i| outline.tests[i].title.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ordered(TestSort::Title),
            ["a", "b", "z", "Fuera de los tests"]
        );
        assert_eq!(
            ordered(TestSort::Status),
            ["z", "b", "a", "Fuera de los tests"]
        );
        let modified = outline.order(TestSort::Title, &[])[1];
        assert_eq!(outline.tests[modified].status, Status::Modified);
        assert_eq!(
            (
                outline.tests[modified].additions,
                outline.tests[modified].deletions
            ),
            (1, 1)
        );
        let body = &outline.source.hunks[modified];
        assert_eq!(
            (body.old_start, body.new_start, body.old_len, body.new_len),
            (2, 3, 3, 3)
        );
    }
}
