use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use crate::app::context::ExpandedFile;
use crate::domain::diff::{FileDiff, FileStatus, Hunk, Line, LineKind};
use crate::domain::review::{Comment, Side, Target};
use crate::domain::settings::{FileKind, file_kind};
use crate::domain::workspace::RepoPath;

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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key {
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outline {
    pub source: ExpandedFile,
    pub tests: Vec<Test>,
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

fn cases(text: &str) -> Option<(Vec<&str>, &str)> {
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
                if !entry.is_empty() {
                    entries.push(entry);
                }
                if c == ']' {
                    return Some((entries, text[i + 1..].trim_start().strip_prefix(')')?));
                }
                start = i + 1;
            }
            '}' | ']' | ')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    None
}

fn example(template: &str, first: &str) -> String {
    if let Some(value) = quoted(first) {
        return template.replacen("%s", value, 1);
    }
    let Some(fields) = first.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
        return template.to_owned();
    };
    let mut title = String::new();
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('$') {
        title.push_str(before);
        let end = after
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(after.len());
        let field = &after[..end];
        let value = fields.match_indices(field).find_map(|(i, _)| {
            let prefix = fields[..i].trim_end();
            if !prefix.is_empty() && !prefix.ends_with(',') {
                return None;
            }
            quoted(fields[i + field.len()..].trim_start().strip_prefix(':')?)
        });
        if let Some(value) = value {
            title.push_str(value);
        } else {
            title.push('$');
            title.push_str(field);
        }
        rest = &after[end..];
    }
    title.push_str(rest);
    title
}

fn declaration(lines: &[&str], i: usize) -> Option<Declaration> {
    let line = lines[i].trim_start();
    let named = |name: &str, suite, last| Declaration {
        template: name.to_owned(),
        title: name.to_owned(),
        extra: 0,
        suite,
        last,
    };
    if let Some(name) = line.strip_prefix("def test_") {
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
        while let Some(attr) = lines
            .get(last)
            .map(|s| s.trim())
            .and_then(|s| s.strip_prefix("#["))
        {
            let attr = attr.split(['(', ']']).next()?;
            test |= matches!(attr, "test" | "rstest") || attr.ends_with("::test");
            last += 1;
        }
        if !test {
            return None;
        }
        let function = lines.get(last)?.trim_start();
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
    let joined;
    if rest.starts_with('.') && rest.contains(".each(") {
        let split = rest.find(".each(")?;
        let args = &rest[split + 6..];
        if args.trim() == "[" {
            let mut array = args.to_owned();
            loop {
                last += 1;
                let next = lines.get(last)?.trim();
                array.push('\n');
                array.push_str(next);
                if next.starts_with("])") {
                    break;
                }
                if !next.is_empty() && indent(lines[last]) <= indent(lines[i]) {
                    return None;
                }
            }
            joined = format!("{}.each({array}", &rest[..split]);
            rest = &joined;
        }
    }
    while let Some(chain) = rest.strip_prefix('.') {
        if let Some(args) = chain.strip_prefix("each(") {
            if args.trim_start().starts_with('[') {
                (entries, rest) = cases(args)?;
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
    let mut result = named(template, suite, last);
    if let Some(first) = entries.first() {
        result.extra = entries.len() - 1;
        result.title = example(template, first);
    }
    Some(result)
}

struct Span {
    title: String,
    extra: usize,
    range: std::ops::Range<usize>,
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn declarations(lines: &[&str]) -> BTreeMap<Key, Span> {
    let mut suites = Vec::<(usize, String)>::new();
    let mut found = BTreeMap::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        let depth = indent(line);
        suites.retain(|(level, _)| *level < depth);
        let Some(decl) = declaration(lines, i) else {
            i += 1;
            continue;
        };
        let start = i;
        i = decl.last + 1;
        if decl.suite {
            suites.push((depth, decl.template));
            continue;
        }
        let mut end = i;
        while let Some(next) = lines.get(end) {
            if next.trim().is_empty() || indent(next) > depth {
                end += 1;
                continue;
            }
            if indent(next) == depth
                && !line.trim_start().starts_with("def ")
                && (next.trim_start().starts_with(['}', ')', ']'])
                    || next.trim_start().starts_with("end"))
            {
                end += 1;
            }
            break;
        }
        while end > i && lines[end - 1].trim().is_empty() {
            end -= 1;
        }
        if line.trim_start().starts_with("func Test")
            && lines[i..end]
                .iter()
                .any(|line| line.trim_start().starts_with("t.Run("))
        {
            suites.push((depth, decl.template));
            continue;
        }
        let mut key = Key {
            suites: suites.iter().map(|(_, name)| name.clone()).collect(),
            template: decl.template,
            occurrence: 0,
        };
        while found.contains_key(&key) {
            key.occurrence += 1;
        }
        found.insert(
            key,
            Span {
                title: decl.title,
                extra: decl.extra,
                range: start..end,
            },
        );
        i = end;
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

impl Outline {
    pub fn parse(file: &FileDiff, syntax_key: u64) -> Option<Self> {
        let lines: Vec<_> = file.hunks.iter().flat_map(|h| &h.lines).collect();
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
        let mut tests = vec![];
        let mut hunks = vec![];
        let mut owned = vec![false; lines.len()];
        let mut push = |key, status, title, extra, body: Vec<Line>| {
            let additions = body.iter().filter(|l| l.kind == LineKind::Added).count();
            let deletions = body.iter().filter(|l| l.kind == LineKind::Removed).count();
            if status == Status::Modified && additions + deletions == 0 {
                return;
            }
            tests.push(Test {
                key,
                title,
                status,
                extra,
                additions,
                deletions,
            });
            hunks.push(hunk(body));
        };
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
                indices.extend_from_slice(&old[s.range.clone()]);
            }
            if let Some(s) = after.as_ref() {
                indices.extend_from_slice(&new[s.range.clone()]);
            }
            indices.sort_unstable();
            indices.dedup();
            let body = indices
                .into_iter()
                .map(|i| {
                    owned[i] = true;
                    lines[i].clone()
                })
                .collect();
            push(Some(key), status, span.title.clone(), span.extra, body);
        }
        let others = lines
            .iter()
            .enumerate()
            .filter(|(i, l)| !owned[*i] && l.kind != LineKind::Context)
            .map(|(_, l)| (*l).clone())
            .collect();
        push(None, Status::Modified, "Otros cambios".into(), 0, others);
        if !tests.iter().any(|t| t.key.is_some()) {
            return None;
        }
        let mut hash = DefaultHasher::new();
        ("test-outline", syntax_key).hash(&mut hash);
        let source = ExpandedFile {
            file: Arc::new(FileDiff {
                hunks,
                ..file.clone()
            }),
            total: old.len() as u32,
            syntax_key: hash.finish(),
        };
        Some(Self { source, tests })
    }

    pub fn order(&self, sort: TestSort) -> Vec<usize> {
        let mut indices: Vec<_> = (0..self.tests.len()).collect();
        indices.sort_by_key(|&i| {
            let test = &self.tests[i];
            (
                test.key.is_none(),
                (sort == TestSort::Status).then_some(test.status),
                test.key.as_ref().map(|key| &key.suites),
                &test.title,
            )
        });
        indices
    }

    pub fn has_draft(&self, index: usize, drafts: &[Comment]) -> bool {
        drafts.iter().any(|draft| {
            let Target::Lines(anchor) = &draft.target else {
                return false;
            };
            anchor.path == self.source.file.path
                && self.source.file.hunks[index].lines.iter().any(|line| {
                    let number = match anchor.side {
                        Side::Old => line.old_no,
                        Side::New => line.new_no,
                    };
                    number.is_some_and(|n| (anchor.start..=anchor.end).contains(&n))
                })
        })
    }
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub(crate) struct Session {
    pub sort: TestSort,
    pub open: BTreeMap<(RepoPath, Option<Key>), bool>,
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outlines {
    pub pending: BTreeMap<usize, u64>,
    pub needed: Vec<usize>,
    pub loaded: BTreeMap<usize, Option<Arc<Outline>>>,
}

pub(crate) enum Body {
    Normal,
    Waiting,
    Tests(Arc<Outline>),
}

impl Outlines {
    pub fn body(&mut self, index: usize, file: &FileDiff) -> Body {
        if file.binary || file_kind(file.path.as_str()) != Some(FileKind::Test) {
            return Body::Normal;
        }
        if matches!(file.status, FileStatus::Added | FileStatus::Deleted) {
            self.loaded
                .entry(index)
                .or_insert_with(|| Outline::parse(file, file.fingerprint).map(Arc::new));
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
                "no conversion target stays inert",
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
    fn pairs_by_template_and_keeps_unowned_changes_last() {
        let patch = "diff --git a/a.test.ts b/a.test.ts\n--- a/a.test.ts\n+++ b/a.test.ts\n@@ -1,5 +1,6 @@\n+import 'x'\n-it('a', fn)\n+it('z', fn)\n it('b', () => {\n-  old()\n+  new()\n })\n it('same', fn)\n";
        let file = parse_git_patch(patch).unwrap().remove(0);
        let outline = Outline::parse(&file, 0).unwrap();
        let ordered = |sort| {
            outline
                .order(sort)
                .into_iter()
                .map(|i| outline.tests[i].title.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(ordered(TestSort::Title), ["a", "b", "z", "Otros cambios"]);
        assert_eq!(ordered(TestSort::Status), ["z", "b", "a", "Otros cambios"]);
        let modified = outline.order(TestSort::Title)[1];
        assert_eq!(outline.tests[modified].status, Status::Modified);
        assert_eq!(
            (
                outline.tests[modified].additions,
                outline.tests[modified].deletions
            ),
            (1, 1)
        );
        let body = &outline.source.file.hunks[modified];
        assert_eq!(
            (body.old_start, body.new_start, body.old_len, body.new_len),
            (2, 3, 3, 3)
        );
    }
}
