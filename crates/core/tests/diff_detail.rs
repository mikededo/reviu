use reviu_core::domain::diff::{Diff, LineKind, parse_git_patch};
use reviu_core::domain::diff_detail::{DiffDetail, move_comparisons, paired_line, word_marks};
use reviu_core::domain::review::Side;
use reviu_core::domain::workspace::{CommitId, DiffRange, RepoPath};

fn diff(patch: &str) -> Diff {
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("head"),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    }
}

fn analyze_patch(patch: &str) -> DiffDetail {
    DiffDetail::analyze(&diff(patch))
}

fn block_patch(path: &str, removed: &[&str], added: &[&str]) -> String {
    let old_start = if removed.is_empty() { 0 } else { 1 };
    let new_start = if added.is_empty() { 0 } else { 1 };
    let mut patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{old_start},{} +{new_start},{} @@\n",
        removed.len(),
        added.len()
    );
    for line in removed {
        patch.push('-');
        patch.push_str(line);
        patch.push('\n');
    }
    for line in added {
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    patch
}

fn whitespace_only(path: &str, removed: &[&str], added: &[&str]) -> bool {
    let patch = block_patch(path, removed, added);
    let detail = analyze_patch(&patch);
    let file = detail.file(0).expect("file");
    removed
        .iter()
        .enumerate()
        .all(|(index, _)| file.is_whitespace(Side::Old, index as u32 + 1))
        && added
            .iter()
            .enumerate()
            .all(|(index, _)| file.is_whitespace(Side::New, index as u32 + 1))
}

fn marked<'a>(removed: &'a str, added: &'a str) -> (Vec<&'a str>, Vec<&'a str>) {
    let marks = word_marks(removed, added);
    (
        marks
            .removed
            .iter()
            .map(|range| &removed[range.clone()])
            .collect(),
        marks
            .added
            .iter()
            .map(|range| &added[range.clone()])
            .collect(),
    )
}

#[test]
fn word_marks_cover_unicode_tabs_punctuation_and_whole_rewrites() {
    let cases = [
        ("let value = 1;", "let value = 2;", vec!["1"], vec!["2"]),
        ("foo(a, b);", "foo(a, c);", vec!["b"], vec!["c"]),
        ("\tlet x = 1;", "\tlet x = 2;", vec!["1"], vec!["2"]),
        (
            "let café = \"ñ\";",
            "let café = \"ü\";",
            vec!["ñ"],
            vec!["ü"],
        ),
        ("let café = 1;", "let cafe = 1;", vec!["café"], vec!["cafe"]),
        ("aa bb cc dd", "aa bb xx yy", vec!["cc dd"], vec!["xx yy"]),
        ("one two", "three four", vec![], vec![]),
        ("aa bb cc dd ee", "aa bb xx yy", vec![], vec![]),
        (
            "fn format() -> u32 { 1 }",
            "fn format() -> u32 { 2 }",
            vec!["1"],
            vec!["2"],
        ),
        ("if a > b { 1 }", "if a >= b { 1 }", vec![">"], vec![">="]),
    ];
    for (removed, added, want_removed, want_added) in cases {
        assert_eq!(
            marked(removed, added),
            (want_removed, want_added),
            "{removed:?} -> {added:?}"
        );
    }
    assert_eq!(marked("a", "b"), (vec![], vec![]));
    let long_removed = format!("let x = {};", "a".repeat(1001));
    let long_added = format!("let x = {};", "b".repeat(1001));
    assert_eq!(marked(&long_removed, &long_added), (vec![], vec![]));

    let shared = "a".repeat(995);
    let mostly_removed = format!("let value = \"{shared}1\";");
    let mostly_added = format!("let value = \"{shared}2\";");
    assert!(mostly_removed.len() > 1000);
    assert_eq!(marked(&mostly_removed, &mostly_added), (vec![], vec![]));
}

#[test]
fn word_marks_keep_a_long_shared_identifier_and_skip_huge_token_products() {
    let cases = [
        (
            "let very_long_shared_identifier_name_that_must_stay = old_value;",
            "let very_long_shared_identifier_name_that_must_stay = new_value;",
            vec!["old_value"],
            vec!["new_value"],
        ),
        // The one long name outweighs the several short tokens around it.
        (
            "f(a, b, identifier)",
            "f(identifier, a, b)",
            vec!["a, b, "],
            vec![", a, b"],
        ),
        ("x = e\u{301};", "x = a\u{301};", vec!["e"], vec!["a"]),
        ("x = 😀;", "x = 😃;", vec!["😀"], vec!["😃"]),
    ];
    for (removed, added, want_removed, want_added) in cases {
        let marks = word_marks(removed, added);
        assert!(
            !marks.removed.is_empty() && !marks.added.is_empty(),
            "{removed:?} -> {added:?}"
        );
        assert_eq!(
            marks
                .removed
                .iter()
                .map(|range| &removed[range.clone()])
                .collect::<Vec<_>>(),
            want_removed
        );
        assert_eq!(
            marks
                .added
                .iter()
                .map(|range| &added[range.clone()])
                .collect::<Vec<_>>(),
            want_added
        );
        for (line, ranges) in [(&removed, &marks.removed), (&added, &marks.added)] {
            for range in ranges {
                assert!(line.is_char_boundary(range.start));
                assert!(line.is_char_boundary(range.end));
            }
        }
    }
    let many_tokens = (0..300)
        .map(|index| format!("x{index}"))
        .collect::<Vec<_>>()
        .join(" ");
    let other_tokens = (0..300)
        .map(|index| format!("y{index}"))
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(marked(&many_tokens, &other_tokens), (vec![], vec![]));
}

#[test]
fn pairing_follows_blocks_and_skips_context_and_unpaired_lines() {
    let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,5 +1,4 @@\n ctx\n-old1\n-old2\n-old3\n+new1\n+new2\n ctx\n";
    let file = parse_git_patch(patch).unwrap().remove(0);
    let lines = &file.hunks[0].lines;
    assert_eq!(lines[0].kind, LineKind::Context);
    assert_eq!(paired_line(lines, 0), None);
    assert_eq!(paired_line(lines, 1), Some(4));
    assert_eq!(paired_line(lines, 2), Some(5));
    assert_eq!(paired_line(lines, 3), None);
    assert_eq!(paired_line(lines, 4), Some(1));
    assert_eq!(paired_line(lines, 5), Some(2));
}

#[test]
fn whitespace_only_accepts_valid_rewraps_in_each_supported_family() {
    let cases: &[(&str, &[&str], &[&str])] = &[
        (
            "a.rs",
            &["let value = compute(a, b);"],
            &["let value = compute(", "    a,", "    b", ");"],
        ),
        (
            "a.js",
            &["const value = compute(a, b);"],
            &["const value = compute(", "    a,", "    b", ");"],
        ),
        (
            "a.mjs",
            &["export const value = compute(a, b);"],
            &["export const value = compute(", "    a,", "    b", ");"],
        ),
        (
            "a.cjs",
            &["const value = compute(a, b);"],
            &["const value = compute(", "    a,", "    b", ");"],
        ),
        (
            "a.ts",
            &["const value: number = compute(a, b);"],
            &["const value: number = compute(", "    a,", "    b", ");"],
        ),
        (
            "a.mts",
            &["export const value: number = compute(a, b);"],
            &[
                "export const value: number = compute(",
                "    a,",
                "    b",
                ");",
            ],
        ),
        (
            "a.cts",
            &["const value: number = compute(a, b);"],
            &["const value: number = compute(", "    a,", "    b", ");"],
        ),
        (
            "a.go",
            &["func sum(a int, b int) int { return a + b }"],
            &["func sum(a int, b int) int {", "    return a + b", "}"],
        ),
        (
            "a.json",
            &["{\"a\": 1, \"b\": [2, 3]}"],
            &["{", "    \"a\": 1,", "    \"b\": [2, 3]", "}"],
        ),
        (
            "a.c",
            &["int sum(int a, int b) { return a + b; }"],
            &["int sum(int a, int b) {", "    return a + b;", "}"],
        ),
        (
            "a.h",
            &["int sum(int a, int b) { return a + b; }"],
            &["int sum(int a, int b) {", "    return a + b;", "}"],
        ),
        (
            "a.cc",
            &["int sum(int a, int b) { return a + b; }"],
            &["int sum(int a, int b) {", "    return a + b;", "}"],
        ),
        (
            "a.cpp",
            &["int sum(int a, int b) { return a + b; }"],
            &["int sum(int a, int b) {", "    return a + b;", "}"],
        ),
        (
            "a.cxx",
            &["int sum(int a, int b) { return a + b; }"],
            &["int sum(int a, int b) {", "    return a + b;", "}"],
        ),
        (
            "a.hpp",
            &["int sum(int a, int b) { return a + b; }"],
            &["int sum(int a, int b) {", "    return a + b;", "}"],
        ),
        (
            "a.hh",
            &["int sum(int a, int b) { return a + b; }"],
            &["int sum(int a, int b) {", "    return a + b;", "}"],
        ),
        (
            "a.hxx",
            &["int sum(int a, int b) { return a + b; }"],
            &["int sum(int a, int b) {", "    return a + b;", "}"],
        ),
        (
            "a.cs",
            &["public static int Sum(int a, int b) { return a + b; }"],
            &[
                "public static int Sum(int a, int b) {",
                "    return a + b;",
                "}",
            ],
        ),
        (
            "a.java",
            &["public static int sum(int a, int b) { return a + b; }"],
            &[
                "public static int sum(int a, int b) {",
                "    return a + b;",
                "}",
            ],
        ),
        (
            "a.lua",
            &["local function sum(a, b) return a + b end"],
            &["local function sum(a, b)", "    return a + b", "end"],
        ),
        (
            "a.luau",
            &["local function sum(a: number, b: number): number return a + b end"],
            &[
                "local function sum(a: number, b: number): number",
                "    return a + b",
                "end",
            ],
        ),
    ];
    for (path, removed, added) in cases {
        let patch = block_patch(path, removed, added);
        let detail = analyze_patch(&patch);
        let file = detail.file(0).expect("file");
        assert!(
            removed
                .iter()
                .enumerate()
                .all(|(index, _)| file.is_whitespace(Side::Old, index as u32 + 1)),
            "{path} removed"
        );
        assert!(
            added
                .iter()
                .enumerate()
                .all(|(index, _)| file.is_whitespace(Side::New, index as u32 + 1)),
            "{path} added"
        );
    }
}

#[test]
fn whitespace_only_negative_rules() {
    let cases: Vec<(&str, Vec<&str>, Vec<&str>, &str)> = vec![
        (
            "a.rs",
            vec!["let x = 1;"],
            vec!["let x =\u{00a0}1;"],
            "non-ascii whitespace",
        ),
        (
            "a.js",
            vec!["const r = /^a b$/;"],
            vec!["const r = /^a  b$/;"],
            "spaces inside a regex",
        ),
        (
            "a.c",
            vec!["value = - -x;"],
            vec!["value = --x;"],
            "operator run dash",
        ),
        (
            "a.c",
            vec!["value = a > > b;"],
            vec!["value = a >> b;"],
            "operator run angle",
        ),
        (
            "a.c",
            vec!["value = 1 // note"],
            vec!["value = 1// note"],
            "line comment",
        ),
        (
            "a.c",
            vec!["value = 1 /* note */"],
            vec!["value = 1/* note */"],
            "block comment",
        ),
        (
            "a.c",
            vec!["value = a */ b"],
            vec!["value = a*/ b"],
            "comment close",
        ),
        (
            "a.c",
            vec!["value = \\ a;"],
            vec!["value = \\a;"],
            "backslash",
        ),
        (
            "a.js",
            vec!["const x = `a`;"],
            vec!["const x = `a` ;"],
            "backtick",
        ),
        (
            "a.java",
            vec!["String s = \"\"\"hello\"\"\";"],
            vec!["String s = \"\"\"hello\"\"\" ;"],
            "triple quote",
        ),
        (
            "a.lua",
            vec!["local s = [[a b]]"],
            vec!["local s = [[a b ]]"],
            "long string open",
        ),
        (
            "a.lua",
            vec!["local s = [=a b=]"],
            vec!["local s = [=a b =]"],
            "long string equal",
        ),
        (
            "a.c",
            vec!["#define X 1"],
            vec!["# define X 1"],
            "line starts hash",
        ),
        (
            "a.lua",
            vec!["local x = a -- b"],
            vec!["local x = a--b"],
            "lua comment",
        ),
        (
            "a.luau",
            vec!["local x = a -- b"],
            vec!["local x = a--b"],
            "luau comment",
        ),
        (
            "a.js",
            vec!["const x = a / b;"],
            vec!["const x = a/b;"],
            "js lone slash",
        ),
        (
            "a.ts",
            vec!["const x: number = a / b;"],
            vec!["const x: number = a/b;"],
            "ts lone slash",
        ),
        (
            "a.rs",
            vec!["let x = 'a';"],
            vec!["let x ='a';"],
            "rust apostrophe",
        ),
        (
            "a.c",
            vec!["const char *s = \"a b;"],
            vec!["const char *s = \"a  b;"],
            "unclosed double quote",
        ),
        (
            "a.c",
            vec!["char c = 'a;"],
            vec!["char c = ' a;"],
            "unclosed single quote",
        ),
        (
            "a.js",
            vec!["const x = p\"q\";"],
            vec!["const x = p\"q\" ;"],
            "quote after letter",
        ),
        (
            "a.js",
            vec!["const x = 1\"q\";"],
            vec!["const x = 1\"q\" ;"],
            "quote after digit",
        ),
        (
            "a.js",
            vec!["const x = _\"q\";"],
            vec!["const x = _\"q\" ;"],
            "quote after underscore",
        ),
        (
            "a.js",
            vec!["const x = #\"q\";"],
            vec!["const x = #\"q\" ;"],
            "quote after hash",
        ),
        (
            "a.js",
            vec!["const x = @\"q\";"],
            vec!["const x = @\"q\" ;"],
            "quote after at",
        ),
        (
            "a.js",
            vec!["const x = $\"q\";"],
            vec!["const x = $\"q\" ;"],
            "quote after dollar",
        ),
        (
            "a.c",
            vec!["x = p'a';"],
            vec!["x = p'a' ;"],
            "single quote after letter",
        ),
        (
            "a.js",
            vec!["return value;"],
            vec!["return", "value;"],
            "line ends return",
        ),
        (
            "a.js",
            vec!["throw value;"],
            vec!["throw", "value;"],
            "line ends throw",
        ),
        (
            "a.js",
            vec!["break value;"],
            vec!["break", "value;"],
            "line ends break",
        ),
        (
            "a.js",
            vec!["continue value;"],
            vec!["continue", "value;"],
            "line ends continue",
        ),
        (
            "a.js",
            vec!["yield value;"],
            vec!["yield", "value;"],
            "line ends yield",
        ),
        (
            "a.js",
            vec!["async value;"],
            vec!["async", "value;"],
            "line ends async",
        ),
        (
            "a.js",
            vec!["goto value;"],
            vec!["goto", "value;"],
            "line ends goto",
        ),
        (
            "a.c",
            vec!["value = a++ + b;"],
            vec!["value = a", "++ + b;"],
            "line starts plus plus",
        ),
        (
            "a.c",
            vec!["value = a-- + b;"],
            vec!["value = a", "-- + b;"],
            "line starts minus minus",
        ),
    ];
    for (path, removed, added, label) in cases {
        assert!(
            !whitespace_only(path, &removed, &added),
            "{label}: {removed:?} -> {added:?}"
        );
    }

    let no_newline = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,1 +1,1 @@
-let x = 1;
\\ No newline at end of file
+let  x = 1;
";
    assert!(
        !analyze_patch(no_newline)
            .file(0)
            .unwrap()
            .is_whitespace(Side::Old, 1)
    );
}

#[test]
fn whitespace_only_respects_strings_and_identifiers() {
    for (path, removed, added, expected) in [
        ("a.rs", "foo(a, b);", "foo(a,b);", true),
        ("a.js", "let value = 'a b';", "let value = 'a  b';", false),
        (
            "a.js",
            "let value = \"a b\";",
            "let value = \"a  b\";",
            false,
        ),
        ("a.rs", "let value = \"a b\";", "let value = \"a b\";", true),
        ("a.rs", "let value = \"a b;", "let value = \"a b;", false),
        ("a.rs", "ab", "a b", false),
    ] {
        assert_eq!(
            whitespace_only(path, &[removed], &[added]),
            expected,
            "{path}: {removed:?} -> {added:?}"
        );
    }
    let patch = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,1 +1,2 @@
 let value = 1;
+
";
    let detail = analyze_patch(patch);
    assert!(detail.file(0).unwrap().is_whitespace(Side::New, 2));

    let patch = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,1 +0,0 @@
-let value = 1;
";
    assert!(
        !analyze_patch(patch)
            .file(0)
            .unwrap()
            .is_whitespace(Side::Old, 1)
    );
}

#[test]
fn whitespace_only_is_limited_to_the_explicit_extension_list() {
    let extensions = [
        "py", "yaml", "yml", "md", "hs", "pug", "sass", "coffee", "nim", "fs", "rst", "txt",
        "unknown", "scss", "kt", "swift", "jsx", "tsx",
    ];
    for extension in extensions {
        let path = format!("file.{extension}");
        let patch = format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,1 +1,1 @@\n-a + b\n+a+b\n"
        );
        let detail = analyze_patch(&patch);
        assert!(
            !detail.file(0).unwrap().is_whitespace(Side::Old, 1),
            "{path} should not be whitespace-only"
        );
    }
    let patch = "\
diff --git a/Makefile b/Makefile
--- a/Makefile
+++ b/Makefile
@@ -1,1 +1,1 @@
-a + b
+a+b
";
    assert!(
        !analyze_patch(patch)
            .file(0)
            .unwrap()
            .is_whitespace(Side::Old, 1)
    );
    for extension in [
        "rs", "js", "mjs", "cjs", "ts", "mts", "cts", "go", "json", "c", "h", "cc", "cpp", "c++",
        "cxx", "hpp", "hh", "hxx", "cs", "java", "lua", "luau",
    ] {
        let path = format!("file.{extension}");
        let patch = format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,1 +1,1 @@\n-a + b\n+a+b\n"
        );
        assert!(
            analyze_patch(&patch)
                .file(0)
                .unwrap()
                .is_whitespace(Side::Old, 1),
            "{path} should be whitespace-only"
        );
    }
}

fn moved_patch() -> &'static str {
    "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,5 +1,5 @@
-a1
-a2
-a3
 ctx
 ctx
+a1
+a2
+a3
"
}

#[test]
fn moved_blocks_within_one_file_link_both_first_lines() {
    let detail = analyze_patch(moved_patch());
    let file = detail.file(0).unwrap();
    for line in 1..=3 {
        assert!(file.is_moved(Side::Old, line));
        assert!(file.is_moved(Side::New, line + 2));
    }
    let removed = file.move_link(Side::Old, 1).expect("removed label");
    assert_eq!(removed.path, RepoPath::new("a.rs"));
    assert_eq!(removed.side, Side::New);
    assert_eq!(removed.line, 3);
    assert!(file.move_link(Side::Old, 2).is_none());
    let added = file.move_link(Side::New, 3).expect("added label");
    assert_eq!(added.path, RepoPath::new("a.rs"));
    assert_eq!(added.side, Side::Old);
    assert_eq!(added.line, 1);
    assert!(file.move_link(Side::New, 4).is_none());
}

fn cross_file_patch(from: &str, to: &str, old: &[&str], new: &[&str]) -> String {
    let mut patch = format!(
        "diff --git a/{from} b/{from}\n--- a/{from}\n+++ b/{from}\n@@ -1,{} +0,0 @@\n",
        old.len()
    );
    for line in old {
        patch.push('-');
        patch.push_str(line);
        patch.push('\n');
    }
    patch.push_str(&format!(
        "diff --git a/{to} b/{to}\nnew file mode 100644\n--- /dev/null\n+++ b/{to}\n@@ -0,0 +1,{} @@\n",
        new.len()
    ));
    for line in new {
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    patch
}

#[test]
fn moved_blocks_across_files_ignore_indentation_and_reuse_links() {
    let patch = cross_file_patch(
        "a.rs",
        "b.rs",
        &["    one()", "    two()", "    three()"],
        &["one()", "two()", "three()"],
    );
    let detail = analyze_patch(&patch);
    let a = detail.file(0).unwrap();
    let b = detail.file(1).unwrap();
    for line in 1..=3 {
        assert!(a.is_moved(Side::Old, line));
        assert!(b.is_moved(Side::New, line));
    }
    let removed = a.move_link(Side::Old, 1).unwrap();
    assert_eq!(removed.path, RepoPath::new("b.rs"));
    assert_eq!(removed.line, 1);
    let added = b.move_link(Side::New, 1).unwrap();
    assert_eq!(added.path, RepoPath::new("a.rs"));
    assert_eq!(added.line, 1);
}

#[test]
fn moved_blocks_reject_ambiguous_copies_and_reindented_copies() {
    let two_copies = cross_file_patch(
        "a.rs",
        "b.rs",
        &["alpha", "beta", "gamma"],
        &["alpha", "beta", "gamma", "alpha", "beta", "gamma"],
    );
    let detail = analyze_patch(&two_copies);
    assert!(!detail.file(0).unwrap().is_moved(Side::Old, 1));
    assert!(!detail.file(1).unwrap().is_moved(Side::New, 1));

    let mut patch = String::from(
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@\n-alpha\n-beta\n-gamma\n+    alpha\n+    beta\n+    gamma\n",
    );
    patch.push_str(
        "diff --git a/b.rs b/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/b.rs\n@@ -0,0 +1,3 @@\n+alpha\n+beta\n+gamma\n",
    );
    let detail = analyze_patch(&patch);
    assert!(!detail.file(0).unwrap().is_moved(Side::Old, 1));
    assert!(!detail.file(0).unwrap().is_moved(Side::New, 1));
    assert!(!detail.file(1).unwrap().is_moved(Side::New, 1));

    // Removed from `c.rs` too, so the lines in `b.rs` could come from either file.
    patch.push_str(
        "diff --git a/c.rs b/c.rs\ndeleted file mode 100644\n--- a/c.rs\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-alpha\n-beta\n-gamma\n",
    );
    let detail = analyze_patch(&patch);
    assert!(detail.file(0).unwrap().is_whitespace(Side::Old, 1));
    assert!(!detail.file(1).unwrap().is_moved(Side::New, 1));
    assert!(!detail.file(2).unwrap().is_moved(Side::Old, 1));
}

#[test]
fn moved_blocks_follow_the_loose_rule_only_for_supported_files() {
    let rust = cross_file_patch(
        "a.rs",
        "b.rs",
        &["alpha", "beta", "gamma"],
        &["    alpha", "    beta", "    gamma"],
    );
    let detail = analyze_patch(&rust);
    assert!(detail.file(0).unwrap().is_moved(Side::Old, 1));
    assert!(detail.file(1).unwrap().is_moved(Side::New, 1));

    let python = cross_file_patch(
        "a.py",
        "b.py",
        &["alpha", "beta", "gamma"],
        &["    alpha", "    beta", "    gamma"],
    );
    let detail = analyze_patch(&python);
    assert!(!detail.file(0).unwrap().is_moved(Side::Old, 1));
    assert!(!detail.file(1).unwrap().is_moved(Side::New, 1));

    let uneven = cross_file_patch(
        "a.rs",
        "b.rs",
        &["alpha", "beta", "gamma"],
        &["    alpha", "    beta", "        gamma"],
    );
    let detail = analyze_patch(&uneven);
    assert!(!detail.file(0).unwrap().is_moved(Side::Old, 1));
    assert!(!detail.file(1).unwrap().is_moved(Side::New, 1));
}

#[test]
fn moved_blocks_split_at_an_edit_and_keep_only_qualifying_fragments() {
    let patch = cross_file_patch(
        "a.rs",
        "b.rs",
        &["a1", "b1", "c1", "d1", "e1", "f1", "g1"],
        &["a1", "b1", "c1", "changed", "e1", "f1", "g1"],
    );
    let detail = analyze_patch(&patch);
    let old = detail.file(0).unwrap();
    let new = detail.file(1).unwrap();
    for line in [1, 2, 3, 5, 6, 7] {
        assert!(old.is_moved(Side::Old, line), "old {line}");
    }
    assert!(!old.is_moved(Side::Old, 4));
    for line in [1, 2, 3, 5, 6, 7] {
        assert!(new.is_moved(Side::New, line), "new {line}");
    }
    assert!(!new.is_moved(Side::New, 4));

    let patch = cross_file_patch(
        "a.rs",
        "b.rs",
        &["a1", "b1", "c1", "d1", "e1"],
        &["a1", "b1", "c1", "changed", "e1"],
    );
    let detail = analyze_patch(&patch);
    let old = detail.file(0).unwrap();
    let new = detail.file(1).unwrap();
    for line in 1..=3 {
        assert!(old.is_moved(Side::Old, line), "old {line}");
    }
    assert!(!old.is_moved(Side::Old, 4));
    assert!(!old.is_moved(Side::Old, 5));
    assert!(!new.is_moved(Side::New, 5));
}

#[test]
fn moved_blocks_skip_short_runs_punctuation_and_in_place_blocks() {
    let mut patch =
        String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,4 +1,12 @@\n");
    for _ in 0..3 {
        patch.push_str("-same\n");
    }
    patch.push_str(" ctx\n");
    for _ in 0..11 {
        patch.push_str("+same\n");
    }
    let detail = analyze_patch(&patch);
    assert!(!detail.file(0).unwrap().is_moved(Side::Old, 1));

    let patch = cross_file_patch("a.rs", "b.rs", &["one", "two"], &["one", "two"]);
    let detail = analyze_patch(&patch);
    assert!(!detail.file(0).unwrap().is_moved(Side::Old, 1));

    let patch = cross_file_patch(
        "a.rs",
        "b.rs",
        &["---", "+++", "***"],
        &["---", "+++", "***"],
    );
    let detail = analyze_patch(&patch);
    assert!(!detail.file(0).unwrap().is_moved(Side::Old, 1));

    let patch = block_patch(
        "a.rs",
        &["one", "two", "three"],
        &["    one", "    two", "    three"],
    );
    let detail = analyze_patch(&patch);
    assert!(!detail.file(0).unwrap().is_moved(Side::Old, 1));
}

#[test]
fn moved_blocks_take_the_longest_overlapping_run_first() {
    let patch = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,7 +1,10 @@
-alpha
-beta
-gamma
-delta
-epsilon
 ctx
+alpha
+beta
+gamma
 ctx
+alpha
+beta
+gamma
+delta
+epsilon
";
    let detail = analyze_patch(patch);
    let file = detail.file(0).unwrap();
    assert!(file.is_moved(Side::Old, 1));
    assert_eq!(file.move_link(Side::Old, 1).unwrap().line, 6);
    assert!(file.is_moved(Side::Old, 5));
    assert!(file.is_moved(Side::New, 6));
    assert!(file.is_moved(Side::New, 10));
    assert!(!file.is_moved(Side::New, 2));
}

#[test]
fn moved_blocks_ignore_held_skip_binary_and_respect_the_total_line_limit() {
    let patch = cross_file_patch(
        "a.rs",
        "b.rs",
        &["one", "two", "three"],
        &["one", "two", "three"],
    );
    let raw = diff(&patch);
    let mut binary = raw.clone();
    binary.files[1].binary = true;
    let detail = DiffDetail::analyze(&binary);
    assert!(!detail.file(0).unwrap().is_moved(Side::Old, 1));

    let mut large = raw.clone();
    large.files[0].additions = 50_001;
    let detail = DiffDetail::analyze(&large);
    assert!(!detail.file(0).unwrap().is_moved(Side::Old, 1));

    let mut exact = raw;
    exact.files[0].additions = 50_000 - 6;
    let detail = DiffDetail::analyze(&exact);
    assert!(detail.file(0).unwrap().is_moved(Side::Old, 1));
}

#[test]
fn moved_blocks_handle_ten_thousand_lines_with_linear_comparisons() {
    let mut patch =
        String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,10000 +0,0 @@\n");
    for index in 0..10_000 {
        patch.push_str(&format!("-line_{index:05}\n"));
    }
    patch.push_str(
        "diff --git a/b.rs b/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/b.rs\n@@ -0,0 +1,10000 @@\n",
    );
    for index in 0..10_000 {
        patch.push_str(&format!("+line_{index:05}\n"));
    }
    let before = move_comparisons();
    let detail = analyze_patch(&patch);
    let used = move_comparisons() - before;
    let a = detail.file(0).unwrap();
    let b = detail.file(1).unwrap();
    for line in [1, 2, 5_000, 10_000] {
        assert!(a.is_moved(Side::Old, line), "old {line}");
        assert!(b.is_moved(Side::New, line), "new {line}");
    }
    assert_eq!(a.move_link(Side::Old, 1).unwrap().line, 1);
    assert!(
        used < 100_000,
        "10,000-line move took {used} line comparisons"
    );
}

#[test]
fn word_mark_ranges_stay_on_char_boundaries_in_the_line() {
    let alphabet = [
        "a", "Z", "0", "é", "ñ", "你", "😀", "\u{301}", " ", "\t", "(", ")", "_", "\"", "'", "`",
        "=",
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    for _ in 0..300 {
        let mut left = String::new();
        let mut right = String::new();
        for _ in 0..(next() % 24) {
            left.push_str(alphabet[next() % alphabet.len()]);
        }
        for _ in 0..(next() % 24) {
            right.push_str(alphabet[next() % alphabet.len()]);
        }
        let marks = word_marks(&left, &right);
        for (line, ranges) in [(&left, &marks.removed), (&right, &marks.added)] {
            let mut last = 0;
            for range in ranges {
                assert!(range.start < range.end, "{line:?}: {ranges:?}");
                assert!(range.end <= line.len(), "{line:?}: {ranges:?}");
                assert!(line.is_char_boundary(range.start), "{line:?}: {ranges:?}");
                assert!(line.is_char_boundary(range.end), "{line:?}: {ranges:?}");
                assert!(range.start >= last, "{line:?}: {ranges:?}");
                last = range.end;
            }
        }
    }
}
