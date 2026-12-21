use std::mem::size_of;

use reviu_core::domain::diff::{
    FileDiff, FileStatus, Line, LineKind, LineText, PatchError, fnv1a_64, parse_git_patch,
    parse_git_patch_with_fingerprints,
};

#[test]
fn parses_modified_file_with_two_hunks() {
    let patch = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111111..2222222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,4 @@ heading text
 line one
-old line
+new line
+added line
 line four
@@ -10 +11 @@
-last old
+last new
";
    let files = parse_git_patch(patch).unwrap();
    assert_eq!(files.len(), 1);
    let file = &files[0];
    assert_eq!(file.path.as_str(), "src/lib.rs");
    assert_eq!(file.old_path, None);
    assert_eq!(file.status, FileStatus::Modified);
    assert!(!file.binary);
    assert_eq!(file.additions, 3);
    assert_eq!(file.deletions, 2);
    assert_eq!(file.hunks.len(), 2);

    let first = &file.hunks[0];
    assert_eq!(first.old_start, 1);
    assert_eq!(first.old_len, 3);
    assert_eq!(first.new_start, 1);
    assert_eq!(first.new_len, 4);
    assert_eq!(first.heading, "heading text");
    assert_eq!(first.lines.len(), 5);
    assert_eq!(first.lines[0].kind, LineKind::Context);
    assert_eq!(first.lines[0].old_no, Some(1));
    assert_eq!(first.lines[0].new_no, Some(1));
    assert_eq!(first.lines[0].text, "line one");
    assert_eq!(first.lines[1].kind, LineKind::Removed);
    assert_eq!(first.lines[1].old_no, Some(2));
    assert_eq!(first.lines[1].new_no, None);
    assert_eq!(first.lines[1].text, "old line");
    assert_eq!(first.lines[2].kind, LineKind::Added);
    assert_eq!(first.lines[2].old_no, None);
    assert_eq!(first.lines[2].new_no, Some(2));
    assert_eq!(first.lines[2].text, "new line");
    assert_eq!(first.lines[3].new_no, Some(3));
    assert_eq!(first.lines[4].old_no, Some(3));
    assert_eq!(first.lines[4].new_no, Some(4));

    let second = &file.hunks[1];
    assert_eq!(second.old_start, 10);
    assert_eq!(second.old_len, 1);
    assert_eq!(second.new_start, 11);
    assert_eq!(second.new_len, 1);
    assert_eq!(second.heading, "");
    assert_eq!(second.lines.len(), 2);
    assert_eq!(second.lines[0].old_no, Some(10));
    assert_eq!(second.lines[1].new_no, Some(11));
}

#[test]
fn parses_added_deleted_and_empty_files() {
    let patch = "\
diff --git a/new.txt b/new.txt
new file mode 100644
index 0000000000..1111111111
--- /dev/null
+++ b/new.txt
@@ -0,0 +1,2 @@
+hello
+world
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
index 1111111111..0000000000
--- a/gone.txt
+++ /dev/null
@@ -1,2 +0,0 @@
-hello
-world
diff --git a/empty.txt b/empty.txt
new file mode 100644
index 0000000000..e69de29bb2
";
    let files = parse_git_patch(patch).unwrap();
    assert_eq!(files.len(), 3);

    let added = &files[0];
    assert_eq!(added.path.as_str(), "new.txt");
    assert_eq!(added.old_path, None);
    assert_eq!(added.status, FileStatus::Added);
    assert_eq!(added.additions, 2);
    assert_eq!(added.deletions, 0);
    assert_eq!(added.hunks[0].old_len, 0);
    assert_eq!(added.hunks[0].new_len, 2);
    assert_eq!(added.hunks[0].lines[0].old_no, None);
    assert_eq!(added.hunks[0].lines[0].new_no, Some(1));

    let deleted = &files[1];
    assert_eq!(deleted.path.as_str(), "gone.txt");
    assert_eq!(deleted.old_path, None);
    assert_eq!(deleted.status, FileStatus::Deleted);
    assert_eq!(deleted.additions, 0);
    assert_eq!(deleted.deletions, 2);
    assert_eq!(deleted.hunks[0].lines[0].old_no, Some(1));
    assert_eq!(deleted.hunks[0].lines[0].new_no, None);

    let empty = &files[2];
    assert_eq!(empty.path.as_str(), "empty.txt");
    assert_eq!(empty.status, FileStatus::Added);
    assert!(empty.hunks.is_empty());
    assert_eq!(empty.additions, 0);
    assert_eq!(empty.deletions, 0);
}

#[test]
fn parses_mode_only_change_without_hunks() {
    let patch = "\
diff --git a/script.sh b/script.sh
old mode 100644
new mode 100755
";
    let files = parse_git_patch(patch).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path.as_str(), "script.sh");
    assert_eq!(files[0].status, FileStatus::Modified);
    assert!(files[0].hunks.is_empty());
    assert!(!files[0].binary);
}

#[test]
fn parses_rename_and_copy() {
    let patch = "\
diff --git a/old name.rs b/new name.rs
similarity index 80%
rename from old name.rs
rename to new name.rs
index 1111111111..2222222222 100644
--- a/old name.rs
+++ b/new name.rs
@@ -1 +1 @@
-old
+new
diff --git a/source.rs b/copy.rs
similarity index 100%
copy from source.rs
copy to copy.rs
";
    let files = parse_git_patch(patch).unwrap();
    assert_eq!(files.len(), 2);

    let renamed = &files[0];
    assert_eq!(renamed.path.as_str(), "new name.rs");
    assert_eq!(
        renamed.old_path.as_ref().map(|path| path.as_str()),
        Some("old name.rs")
    );
    assert_eq!(renamed.status, FileStatus::Renamed);
    assert_eq!(renamed.additions, 1);
    assert_eq!(renamed.deletions, 1);

    let copied = &files[1];
    assert_eq!(copied.path.as_str(), "copy.rs");
    assert_eq!(
        copied.old_path.as_ref().map(|path| path.as_str()),
        Some("source.rs")
    );
    assert_eq!(copied.status, FileStatus::Copied);
    assert!(copied.hunks.is_empty());
}

#[test]
fn parses_binary_files_differ_marker() {
    let patch = "\
diff --git a/image.png b/image.png
index 1111111111..2222222222 100644
Binary files a/image.png and b/image.png differ
";
    let files = parse_git_patch(patch).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path.as_str(), "image.png");
    assert!(files[0].binary);
    assert_eq!(files[0].status, FileStatus::Modified);
    assert!(files[0].hunks.is_empty());
}

#[test]
fn skips_git_binary_patch_payload() {
    let patch = "\
diff --git a/blob.bin b/blob.bin
new file mode 100644
index 0000000000..1234567890
GIT binary patch
literal 4
LcmZQzU|?Vb00000
literal 0
HcmV?d00001

diff --git a/after.txt b/after.txt
new file mode 100644
--- /dev/null
+++ b/after.txt
@@ -0,0 +1 @@
+after
";
    let files = parse_git_patch(patch).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path.as_str(), "blob.bin");
    assert!(files[0].binary);
    assert_eq!(files[0].status, FileStatus::Added);
    assert!(files[0].hunks.is_empty());
    assert_eq!(files[1].path.as_str(), "after.txt");
    assert!(!files[1].binary);
    assert_eq!(files[1].additions, 1);
}

#[test]
fn marks_no_newline_on_previous_lines() {
    let patch = "\
diff --git a/nonl.txt b/nonl.txt
index 1111111111..2222222222 100644
--- a/nonl.txt
+++ b/nonl.txt
@@ -1 +1 @@
-old last
\\ No newline at end of file
+new last
\\ No newline at end of file
";
    let files = parse_git_patch(patch).unwrap();
    let lines = &files[0].hunks[0].lines;
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].kind, LineKind::Removed);
    assert!(lines[0].no_newline);
    assert_eq!(lines[1].kind, LineKind::Added);
    assert!(lines[1].no_newline);
}

#[test]
fn keeps_content_lines_resembling_headers_inside_hunks() {
    let patch = "\
diff --git a/doc.txt b/doc.txt
new file mode 100644
--- /dev/null
+++ b/doc.txt
@@ -0,0 +1,2 @@
+diff --git a/fake.txt b/fake.txt
+@@ -1 +1 @@
diff --git a/next.txt b/next.txt
new file mode 100644
--- /dev/null
+++ b/next.txt
@@ -0,0 +1 @@
+next
";
    let files = parse_git_patch(patch).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path.as_str(), "doc.txt");
    assert_eq!(files[0].hunks[0].lines.len(), 2);
    assert_eq!(
        files[0].hunks[0].lines[0].text,
        "diff --git a/fake.txt b/fake.txt"
    );
    assert_eq!(files[0].hunks[0].lines[1].text, "@@ -1 +1 @@");
    assert_eq!(files[1].path.as_str(), "next.txt");
    assert_eq!(files[1].additions, 1);
}

#[test]
fn unquotes_c_quoted_paths() {
    let patch = "\
diff --git \"a/caf\\303\\251.txt\" \"b/caf\\303\\251.txt\"
new file mode 100644
index 0000000000..e69de29bb2
diff --git a/plain.txt \"b/caf\\303\\251.txt\"
new file mode 100644
index 0000000000..e69de29bb2
";
    let files = parse_git_patch(patch).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path.as_str(), "café.txt");
    assert_eq!(files[0].status, FileStatus::Added);
    assert_eq!(files[1].path.as_str(), "café.txt");
}

#[test]
fn unquotes_quoted_rename_and_content_headers() {
    let patch = "\
diff --git \"a/old caf\\303\\251.txt\" \"b/new caf\\303\\251.txt\"
similarity index 80%
rename from \"old caf\\303\\251.txt\"
rename to \"new caf\\303\\251.txt\"
--- \"a/old caf\\303\\251.txt\"
+++ \"b/new caf\\303\\251.txt\"
@@ -1 +1 @@
-old
+new
";
    let files = parse_git_patch(patch).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path.as_str(), "new café.txt");
    assert_eq!(
        files[0].old_path.as_ref().map(|path| path.as_str()),
        Some("old café.txt")
    );
    assert_eq!(files[0].status, FileStatus::Renamed);
}

#[test]
fn parses_paths_with_spaces() {
    let patch = "\
diff --git a/my file.txt b/my file.txt
index 1111111111..2222222222 100644
--- a/my file.txt
+++ b/my file.txt
@@ -1 +1 @@
-a
+b
";
    let files = parse_git_patch(patch).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path.as_str(), "my file.txt");
    assert_eq!(files[0].status, FileStatus::Modified);
    assert_eq!(files[0].additions, 1);
    assert_eq!(files[0].deletions, 1);
}

#[test]
fn strips_git_header_tab_delimiters_around_path_content() {
    let patch = "\
diff --git a/has space b/has space
--- a/has space\t
+++ b/has space\t
@@ -1 +1 @@
-a
+b
diff --git a/trail  b/trail\x20
--- a/trail \t
+++ b/trail \t
@@ -1 +1 @@
-a
+b
diff --git \"a/space and\\ttab\" \"b/space and\\ttab\"
--- \"a/space and\\ttab\"\t
+++ \"b/space and\\ttab\"\t
@@ -1 +1 @@
-a
+b
diff --git \"a/only\\t\" \"b/only\\t\"
--- \"a/only\\t\"
+++ \"b/only\\t\"
@@ -1 +1 @@
-a
+b
diff --git \"a/caf\\303\\251 space\" \"b/caf\\303\\251 space\"
--- \"a/caf\\303\\251 space\"\t
+++ \"b/caf\\303\\251 space\"\t
@@ -1 +1 @@
-a
+b
";
    let files = parse_git_patch(patch).unwrap();
    let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "has space",
            "trail ",
            "space and\ttab",
            "only\t",
            "café space",
        ]
    );
}

#[test]
fn fingerprints_depend_only_on_their_own_section() {
    let first = "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1 +1 @@
-old a
+new a
";
    let second = "\
diff --git a/b.txt b/b.txt
--- a/b.txt
+++ b/b.txt
@@ -1 +1 @@
-old b
+new b
";
    let combined = format!("{first}{second}");
    let files = parse_git_patch(&combined).unwrap();
    assert_eq!(files.len(), 2);

    let changed_second = "\
diff --git a/b.txt b/b.txt
--- a/b.txt
+++ b/b.txt
@@ -1 +1 @@
-old b
+changed b
";
    let changed = parse_git_patch(&format!("{first}{changed_second}")).unwrap();
    assert_eq!(files[0].fingerprint, changed[0].fingerprint);
    assert_ne!(files[1].fingerprint, changed[1].fingerprint);

    let same_again = parse_git_patch(&combined).unwrap();
    assert_eq!(files[0].fingerprint, same_again[0].fingerprint);
    assert_eq!(files[1].fingerprint, same_again[1].fingerprint);
}

#[test]
fn reports_malformed_input() {
    assert!(matches!(
        parse_git_patch("not a patch\n"),
        Err(PatchError::ExpectedDiffHeader { line: 1 })
    ));
    let bad_hunk = "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -x +1 @@
-old
+new
";
    assert!(matches!(
        parse_git_patch(bad_hunk),
        Err(PatchError::MalformedHunkHeader { line: 4, .. })
    ));
    let truncated = "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1,2 +1,2 @@
-old
+new
";
    assert!(matches!(
        parse_git_patch(truncated),
        Err(PatchError::TruncatedHunk { line: 4 })
    ));
}

#[test]
fn lines_share_one_patch_backing_per_file_and_expose_its_source() {
    assert!(size_of::<LineText>() <= size_of::<String>());
    let first =
        "diff --git a/one.txt b/one.txt\n--- a/one.txt\n+++ b/one.txt\n@@ -1 +1 @@\n-old\n+new\n";
    let second = "diff --git a/two.txt b/two.txt\nnew file mode 100644\n--- /dev/null\n+++ b/two.txt\n@@ -0,0 +1 @@\n+two\n";
    let patch = format!("{first}{second}");
    let files = parse_git_patch(&patch).unwrap();
    assert_eq!(files[0].source_patch(), Some(first));
    assert_eq!(files[1].source_patch(), Some(second));
    assert_ne!(
        files[0].source_patch().unwrap().as_ptr(),
        files[1].source_patch().unwrap().as_ptr()
    );
    for file in &files {
        let source = file.source_patch().expect("patch source");
        let base = source.as_ptr() as usize;
        let end = base + source.len();
        for line in file.hunks.iter().flat_map(|hunk| &hunk.lines) {
            let start = line.text.as_str().as_ptr() as usize;
            assert!(start >= base, "line outside backing");
            assert!(start + line.text.len() <= end, "line outside backing");
        }
    }

    let no_lines = parse_git_patch(
        "diff --git a/blob.bin b/blob.bin\nnew file mode 100644\nBinary files /dev/null and b/blob.bin differ\n",
    )
    .unwrap();
    assert_eq!(no_lines[0].source_patch(), None);
}

#[test]
fn known_fingerprints_stand_for_the_first_sections_and_the_rest_are_computed() {
    let first =
        "diff --git a/one.txt b/one.txt\n--- a/one.txt\n+++ b/one.txt\n@@ -1 +1 @@\n-old\n+new\n\n";
    let second =
        "diff --git a/two.txt b/two.txt\n--- a/two.txt\n+++ b/two.txt\n@@ -1 +1 @@\n-two\n+2\n";
    let patch = format!("{first}{second}");
    let fingerprints = |known: &[u64]| -> Vec<u64> {
        parse_git_patch_with_fingerprints(&patch, known)
            .unwrap()
            .iter()
            .map(|file| file.fingerprint)
            .collect()
    };
    let computed = vec![fnv1a_64(first.as_bytes()), fnv1a_64(second.as_bytes())];
    assert_eq!(fingerprints(&[]), computed);
    assert_eq!(fingerprints(&[7]), vec![7, computed[1]]);
    assert_eq!(fingerprints(&[7, 8]), vec![7, 8]);
}

#[test]
fn crlf_source_patch_keeps_exact_bytes_and_line_text() {
    let patch = "diff --git a/crlf.txt b/crlf.txt\n--- a/crlf.txt\n+++ b/crlf.txt\n@@ -1 +1 @@\n-old\r\n+new\r\n";
    let files = parse_git_patch(patch).unwrap();
    assert_eq!(files[0].source_patch(), Some(patch));
    assert_eq!(files[0].fingerprint, fnv1a_64(patch.as_bytes()));
    let lines = &files[0].hunks[0].lines;
    assert_eq!(lines[0].text, "old\r");
    assert_eq!(lines[1].text, "new\r");
}

#[test]
fn line_text_matches_by_visible_text_serializes_as_a_string_and_hides_the_patch_in_debug() {
    let patch =
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-old line\n+new line\n";
    let files = parse_git_patch(patch).unwrap();
    let line = &files[0].hunks[0].lines[0];
    let standalone = LineText::from("old line".to_string());
    assert_eq!(line.text, standalone);
    assert_eq!("old line", line.text);
    assert_eq!(&*line.text, "old line");
    assert_eq!(line.text.as_str(), "old line");
    assert_eq!(line.text.to_string(), "old line");

    let debug = format!("{:?}", line.text);
    assert!(debug.contains("old line"));
    assert!(!debug.contains("diff --git"));

    assert_eq!(serde_json::to_string(&standalone).unwrap(), "\"old line\"");
    let json = serde_json::to_string(line).unwrap();
    assert!(json.contains(r#""text":"old line""#), "{json}");
    let parsed: Line = serde_json::from_str(&json).unwrap();
    assert_eq!(&parsed, line);
    assert_eq!(parsed.text, standalone);

    let mut standalone_file: FileDiff = files[0].clone();
    standalone_file.hunks[0].lines[0].text = LineText::from("standalone");
    assert_eq!(standalone_file.source_patch(), None);
}

#[test]
fn line_numbers_at_the_u32_limit_do_not_overflow() {
    let patch = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -4294967295,2 +1,1 @@\n-old\n-old2\n+new\n";
    assert!(matches!(
        parse_git_patch(patch),
        Err(PatchError::MalformedHunkHeader { .. })
    ));
    let last = patch.replace("4294967295,2", "4294967294,2");
    let files = parse_git_patch(&last).unwrap();
    assert_eq!(files[0].hunks[0].lines[1].old_no, Some(u32::MAX));
}
