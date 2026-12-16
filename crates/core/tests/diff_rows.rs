use std::collections::BTreeSet;
use std::path::PathBuf;

use reviu_core::app::diff_rows::{DiffRows, FileNote, Row};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::settings::DiffLayout;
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

const TWO_FILES: &str = "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1,2 +1,2 @@
 same
-old
+new
diff --git a/b.txt b/b.txt
new file mode 100644
--- /dev/null
+++ b/b.txt
@@ -0,0 +1,2 @@
+one
+two
";

#[test]
fn rows_keep_file_order_and_record_starts() {
    let diff = diff(TWO_FILES);
    let rows = DiffRows::build(&diff, DiffLayout::Unified, &BTreeSet::new());
    assert_eq!(rows.file_starts, vec![0, 5]);
    assert_eq!(
        rows.rows,
        vec![
            Row::FileHeader { file: 0 },
            Row::HunkHeader { file: 0, hunk: 0 },
            Row::Line {
                file: 0,
                hunk: 0,
                line: 0,
            },
            Row::Line {
                file: 0,
                hunk: 0,
                line: 1,
            },
            Row::Line {
                file: 0,
                hunk: 0,
                line: 2,
            },
            Row::FileHeader { file: 1 },
            Row::HunkHeader { file: 1, hunk: 0 },
            Row::Line {
                file: 1,
                hunk: 0,
                line: 0,
            },
            Row::Line {
                file: 1,
                hunk: 0,
                line: 1,
            },
        ]
    );
}

#[test]
fn collapsed_file_contributes_only_its_header() {
    let diff = diff(TWO_FILES);
    let collapsed = BTreeSet::from([RepoPath::new("a.txt")]);
    let rows = DiffRows::build(&diff, DiffLayout::Unified, &collapsed);
    assert_eq!(rows.file_starts, vec![0, 1]);
    assert_eq!(
        rows.rows,
        vec![
            Row::FileHeader { file: 0 },
            Row::FileHeader { file: 1 },
            Row::HunkHeader { file: 1, hunk: 0 },
            Row::Line {
                file: 1,
                hunk: 0,
                line: 0,
            },
            Row::Line {
                file: 1,
                hunk: 0,
                line: 1,
            },
        ]
    );
}

#[test]
fn files_without_hunks_get_one_note() {
    let diff = diff(
        "\
diff --git a/image.png b/image.png
index 1111111..2222222 100644
Binary files a/image.png and b/image.png differ
diff --git a/script.sh b/script.sh
old mode 100644
new mode 100755
diff --git a/old.rs b/new.rs
similarity index 100%
rename from old.rs
rename to new.rs
diff --git a/empty.txt b/empty.txt
new file mode 100644
index 0000000..e69de29
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
index e69de29..0000000
--- a/gone.txt
+++ /dev/null
",
    );
    let rows = DiffRows::build(&diff, DiffLayout::Unified, &BTreeSet::new());
    let notes: Vec<(usize, FileNote)> = rows
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::Note { file, note } => Some((*file, *note)),
            _ => None,
        })
        .collect();
    assert_eq!(
        notes,
        vec![
            (3, FileNote::Empty),
            (4, FileNote::Empty),
            (0, FileNote::Binary),
            (2, FileNote::RenamedOnly),
            (1, FileNote::ModeOnly),
        ]
    );
    assert_eq!(rows.file_starts, vec![0, 2, 4, 6, 8]);
}

fn split_rows(patch: &str) -> Vec<(Option<usize>, Option<usize>)> {
    let diff = diff(patch);
    let rows = DiffRows::build(&diff, DiffLayout::Split, &BTreeSet::new());
    rows.rows
        .iter()
        .filter_map(|row| match row {
            Row::SplitLine { left, right, .. } => Some((*left, *right)),
            _ => None,
        })
        .collect()
}

#[test]
fn split_pairs_removed_and_added_runs() {
    assert_eq!(
        split_rows(
            "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1,3 +1,1 @@
-a
-b
-c
+d
"
        ),
        vec![(Some(0), Some(3)), (Some(1), None), (Some(2), None)]
    );
    assert_eq!(
        split_rows(
            "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1,1 +1,3 @@
-a
+b
+c
+d
"
        ),
        vec![(Some(0), Some(1)), (None, Some(2)), (None, Some(3))]
    );
    assert_eq!(
        split_rows(
            "\
diff --git a/a.txt b/a.txt
new file mode 100644
--- /dev/null
+++ b/a.txt
@@ -0,0 +1,2 @@
+x
+y
"
        ),
        vec![(None, Some(0)), (None, Some(1))]
    );
    assert_eq!(
        split_rows(
            "\
diff --git a/a.txt b/a.txt
deleted file mode 100644
--- a/a.txt
+++ /dev/null
@@ -1,2 +0,0 @@
-x
-y
"
        ),
        vec![(Some(0), None), (Some(1), None)]
    );
}

#[test]
fn split_resets_pairing_across_context_and_counts_as_change() {
    let patch = "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1,5 +1,5 @@
 ctx
-rm1
+add1
 ctx2
-rm2
+add2
 ctx3
";
    assert_eq!(
        split_rows(patch),
        vec![
            (Some(0), Some(0)),
            (Some(1), Some(2)),
            (Some(3), Some(3)),
            (Some(4), Some(5)),
            (Some(6), Some(6)),
        ]
    );
    let diff = diff(patch);
    let rows = DiffRows::build(&diff, DiffLayout::Split, &BTreeSet::new());
    assert_eq!(rows.next_change(&diff, 0), Some(3));
    assert_eq!(rows.prev_change(&diff, 4), Some(3));
}

#[test]
fn file_at_maps_rows_to_files() {
    let diff = diff(TWO_FILES);
    let rows = DiffRows::build(&diff, DiffLayout::Unified, &BTreeSet::new());
    assert_eq!(rows.file_at(0), Some(0));
    assert_eq!(rows.file_at(3), Some(0));
    assert_eq!(rows.file_at(5), Some(1));
    assert_eq!(rows.file_at(8), Some(1));
    assert_eq!(rows.file_at(9), None);
    assert_eq!(rows.file_at(100), None);
    assert_eq!(rows.row_of_file(0), Some(0));
    assert_eq!(rows.row_of_file(1), Some(5));
    assert_eq!(rows.row_of_file(2), None);
}

const CHANGES: &str = "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1,3 +1,5 @@
 ctx
-old
+new
+new2
 ctx2
+added
diff --git a/b.txt b/b.txt
new file mode 100644
--- /dev/null
+++ b/b.txt
@@ -0,0 +1 @@
+only
";

#[test]
fn next_and_prev_change_jump_between_runs_across_files() {
    let diff = diff(CHANGES);
    let rows = DiffRows::build(&diff, DiffLayout::Unified, &BTreeSet::new());
    assert_eq!(rows.rows.len(), 11);

    assert_eq!(rows.next_change(&diff, 0), Some(3));
    assert_eq!(rows.next_change(&diff, 2), Some(3));
    assert_eq!(rows.next_change(&diff, 3), Some(7));
    assert_eq!(rows.next_change(&diff, 4), Some(7));
    assert_eq!(rows.next_change(&diff, 6), Some(7));
    assert_eq!(rows.next_change(&diff, 7), Some(10));
    assert_eq!(rows.next_change(&diff, 8), Some(10));
    assert_eq!(rows.next_change(&diff, 10), None);
    assert_eq!(rows.next_change(&diff, 11), None);

    assert_eq!(rows.prev_change(&diff, 0), None);
    assert_eq!(rows.prev_change(&diff, 3), None);
    assert_eq!(rows.prev_change(&diff, 4), Some(3));
    assert_eq!(rows.prev_change(&diff, 7), Some(3));
    assert_eq!(rows.prev_change(&diff, 8), Some(7));
    assert_eq!(rows.prev_change(&diff, 10), Some(7));
    assert_eq!(rows.prev_change(&diff, 11), Some(10));
}

#[test]
fn large_patch_rows_match_parsed_diff() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.refs/patches/large.patch");
    if !path.exists() {
        return;
    }
    let patch = std::fs::read_to_string(&path).unwrap();
    let files = parse_git_patch(&patch).unwrap();
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("head"),
        },
        files,
    };
    let rows = DiffRows::build(&diff, DiffLayout::Unified, &BTreeSet::new());
    let hunks: usize = diff.files.iter().map(|file| file.hunks.len()).sum();
    let lines: usize = diff
        .files
        .iter()
        .flat_map(|file| &file.hunks)
        .map(|hunk| hunk.lines.len())
        .sum();
    let notes: usize = diff
        .files
        .iter()
        .filter(|file| file.hunks.is_empty())
        .count();
    let tails = rows
        .rows
        .iter()
        .filter(|row| matches!(row, Row::Tail { .. }))
        .count();
    assert_eq!(tails, 31);
    let expected = diff.files.len() + hunks + lines + notes + tails;
    assert_eq!(rows.rows.len(), expected);
    assert_eq!(rows.file_starts.len(), diff.files.len());
    assert_eq!(diff.files.len(), 72);
}

#[test]
fn refresh_tracks_the_file_when_earlier_files_disappear_and_clamps_to_its_end() {
    let old = diff(TWO_FILES);
    let mut new = old.clone();
    new.files.reverse();
    let before = DiffRows::build(&old, DiffLayout::Unified, &BTreeSet::new());
    let after = DiffRows::build(&new, DiffLayout::Unified, &BTreeSet::new());
    assert_eq!(after.row_after_refresh(&before, &old, &new, 8), Some(8));
    let folded = DiffRows::build(
        &new,
        DiffLayout::Unified,
        &BTreeSet::from([new.files[0].path.clone()]),
    );
    assert_eq!(folded.row_after_refresh(&before, &old, &new, 8), Some(5));
    new.files.remove(0);
    let after = DiffRows::build(&new, DiffLayout::Unified, &BTreeSet::new());
    assert_eq!(after.row_after_refresh(&before, &old, &new, 8), None);
}

#[test]
fn diff_rows_follow_the_tree_order_rather_than_the_patch() {
    let patch = "\
diff --git a/z/b.rs b/z/b.rs
--- a/z/b.rs
+++ b/z/b.rs
@@ -1 +1 @@
-old
+new
diff --git a/a/c.rs b/a/c.rs
--- a/a/c.rs
+++ b/a/c.rs
@@ -1 +1 @@
-old
+new
diff --git a/m.rs b/m.rs
--- a/m.rs
+++ b/m.rs
@@ -1 +1 @@
-old
+new
";
    let diff = diff(patch);
    let rows = DiffRows::build(&diff, DiffLayout::Unified, &BTreeSet::new());
    let headers: Vec<usize> = rows
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::FileHeader { file } => Some(*file),
            _ => None,
        })
        .collect();
    assert_eq!(
        headers
            .iter()
            .map(|index| diff.files[*index].path.as_str())
            .collect::<Vec<_>>(),
        vec!["a/c.rs", "z/b.rs", "m.rs"]
    );
    assert_eq!(rows.row_of_file(headers[0]), Some(0));
    assert_eq!(rows.next_file(headers[0]), Some(headers[1]));
    assert_eq!(rows.prev_file(headers[2]), Some(headers[1]));
}
