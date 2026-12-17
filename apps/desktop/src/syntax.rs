use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use reviu_core::domain::diff::{FileDiff, LineKind};
use zeron_syntax::{
    HighlightKind, HighlightLimits, HighlightRequest, LanguageId, highlight_with_limits,
    language_for_path,
};

pub(crate) const VERSION_KEY: &str = "app.syntax.version";

const CACHE_CAPACITY: usize = 64;
const TAB_WIDTH: usize = 2;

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
}

impl FileHighlight {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HighlightedFile {
    Plain,
    Highlighted(Arc<FileHighlight>),
}

pub(crate) struct SyntaxCache {
    capacity: usize,
    entries: HashMap<FileKey, HighlightedFile>,
    order: VecDeque<FileKey>,
}

impl Default for SyntaxCache {
    fn default() -> Self {
        Self::with_capacity(CACHE_CAPACITY)
    }
}

impl SyntaxCache {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub(crate) fn get(&mut self, key: &FileKey) -> Option<HighlightedFile> {
        let entry = self.entries.get(key)?.clone();
        if let Some(position) = self.order.iter().position(|known| known == key) {
            self.order.remove(position);
            self.order.push_back(key.clone());
        }
        Some(entry)
    }

    pub(crate) fn insert(&mut self, key: FileKey, value: HighlightedFile) {
        if self.capacity == 0 {
            return;
        }
        if let Some(position) = self.order.iter().position(|known| known == &key) {
            self.order.remove(position);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
        while self.entries.len() > self.capacity {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }
    }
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
    HighlightedFile::Highlighted(Arc::new(FileHighlight { hunks }))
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
        let rest = tail.trim_start_matches([' ', '\t', ')', '}', ']', ',', ';']);
        if rest.is_empty() || rest.starts_with("//") {
            end = index + 1;
        } else {
            break;
        }
    }
    end
}

// Use a stand-alone self-closing terminator to distinguish clipped props
// from ordinary assignments before `>`. Let the highlighter parse values.
fn starts_in_jsx_props(lines: &[SideLine<'_>], language: Option<LanguageId>) -> bool {
    if !matches!(language, Some(LanguageId::Tsx | LanguageId::Jsx))
        || !lines
            .first()
            .and_then(|line| line.number)
            .is_some_and(|n| n > 1)
    {
        return false;
    }
    let mut leading_prop = false;
    for text in lines
        .iter()
        .map(|line| line.text.trim())
        .filter(|text| !text.is_empty())
    {
        if let Some(rest) = text.strip_prefix("/>") {
            let rest = rest.trim_start_matches([' ', '\t', ')', '}', ']', ',', ';']);
            return leading_prop && (rest.is_empty() || rest.starts_with("//"));
        }
        if !is_jsx_prop(text) {
            return false;
        }
        leading_prop = true;
    }
    false
}

fn is_jsx_prop(text: &str) -> bool {
    if text.starts_with("{...") {
        return text.ends_with('}');
    }
    let Some((name, value)) = text.split_once('=') else {
        return false;
    };
    let mut name = name.trim_end().bytes();
    if !name
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || matches!(first, b'_' | b'$'))
        || !name.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'$' | b'-' | b':'))
    {
        return false;
    }
    let value = value.trim_start();
    value.len() >= 2
        && matches!(
            (value.as_bytes().first(), value.as_bytes().last()),
            (Some(b'\''), Some(b'\'')) | (Some(b'"'), Some(b'"')) | (Some(b'{'), Some(b'}'))
        )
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
            HighlightedFile::Plain => panic!("expected highlighted file"),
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
        };
        assert_eq!(highlight_file(&oversize), HighlightedFile::Plain);
    }

    #[test]
    fn cache_reuses_entries_within_its_bound() {
        let mut cache = SyntaxCache::with_capacity(2);
        let one = FileKey {
            path: "src/one.rs".to_string(),
            fingerprint: 1,
        };
        let two = FileKey {
            path: "src/two.rs".to_string(),
            fingerprint: 2,
        };
        let three = FileKey {
            path: "src/three.rs".to_string(),
            fingerprint: 3,
        };
        cache.insert(one.clone(), HighlightedFile::Plain);
        cache.insert(two.clone(), HighlightedFile::Plain);
        assert!(matches!(cache.get(&one), Some(HighlightedFile::Plain)));
        cache.insert(three.clone(), HighlightedFile::Plain);
        assert!(matches!(cache.get(&one), Some(HighlightedFile::Plain)));
        assert!(cache.get(&two).is_none());
        assert!(matches!(cache.get(&three), Some(HighlightedFile::Plain)));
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
