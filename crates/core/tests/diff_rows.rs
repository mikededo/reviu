use std::collections::BTreeSet;
use std::path::Path;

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
fn reading_the_deleted_side_of_a_rename_follows_the_old_line_or_destination_header() {
    let partial = diff(
        "diff --git a/old b/old\ndeleted file mode 100644\n--- a/old\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n",
    );
    let full = diff(&format!(
        "{TWO_FILES}diff --git a/old b/new\nsimilarity index 100%\nrename from old\nrename to new\n"
    ));
    let before = DiffRows::build(&partial, DiffLayout::Unified, &BTreeSet::new());
    let after = DiffRows::build(&full, DiffLayout::Unified, &BTreeSet::new());
    let restored = after
        .restore_reading(&before, &partial, &full, 2, &mut None)
        .unwrap();
    assert_eq!(Some(restored.row), after.row_of_file(2));

    let edited = diff(
        "diff --git a/old b/new\nsimilarity index 90%\nrename from old\nrename to new\n--- a/old\n+++ b/new\n@@ -1 +1 @@\n-x\n+y\n",
    );
    let after = DiffRows::build(&edited, DiffLayout::Unified, &BTreeSet::new());
    let restored = after
        .restore_reading(&before, &partial, &edited, 2, &mut None)
        .unwrap();
    assert_eq!(restored.row, 2);
}

#[test]
fn rows_keep_file_order_and_record_starts() {
    let diff = diff(TWO_FILES);
    let rows = DiffRows::build(&diff, DiffLayout::Unified, &BTreeSet::new());
    assert_eq!(rows.file_starts, vec![0, 5]);
    assert_eq!(
        rows.rows.iter().collect::<Vec<_>>(),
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
        rows.rows.iter().collect::<Vec<_>>(),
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
            Row::Note { file, note } => Some((file, note)),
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
            Row::SplitLine { left, right, .. } => Some((left, right)),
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

const UNEVEN_BLOCKS: &str = "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1,5 +1,7 @@
 ctx
-rm1
-rm2
+add1
 ctx2
 ctx3
+add2
+add3
+add4
@@ -10,1 +12,3 @@
-rm3
+add5
+add6
+add7
";

#[test]
fn random_access_matches_iteration_in_both_layouts_with_uneven_blocks() {
    let diff = diff(UNEVEN_BLOCKS);
    let unified = vec![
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
        Row::Line {
            file: 0,
            hunk: 0,
            line: 3,
        },
        Row::Line {
            file: 0,
            hunk: 0,
            line: 4,
        },
        Row::Line {
            file: 0,
            hunk: 0,
            line: 5,
        },
        Row::Line {
            file: 0,
            hunk: 0,
            line: 6,
        },
        Row::Line {
            file: 0,
            hunk: 0,
            line: 7,
        },
        Row::Line {
            file: 0,
            hunk: 0,
            line: 8,
        },
        Row::HunkHeader { file: 0, hunk: 1 },
        Row::Line {
            file: 0,
            hunk: 1,
            line: 0,
        },
        Row::Line {
            file: 0,
            hunk: 1,
            line: 1,
        },
        Row::Line {
            file: 0,
            hunk: 1,
            line: 2,
        },
        Row::Line {
            file: 0,
            hunk: 1,
            line: 3,
        },
    ];
    let split = vec![
        Row::FileHeader { file: 0 },
        Row::HunkHeader { file: 0, hunk: 0 },
        Row::SplitLine {
            file: 0,
            hunk: 0,
            left: Some(0),
            right: Some(0),
        },
        Row::SplitLine {
            file: 0,
            hunk: 0,
            left: Some(1),
            right: Some(3),
        },
        Row::SplitLine {
            file: 0,
            hunk: 0,
            left: Some(2),
            right: None,
        },
        Row::SplitLine {
            file: 0,
            hunk: 0,
            left: Some(4),
            right: Some(4),
        },
        Row::SplitLine {
            file: 0,
            hunk: 0,
            left: Some(5),
            right: Some(5),
        },
        Row::SplitLine {
            file: 0,
            hunk: 0,
            left: None,
            right: Some(6),
        },
        Row::SplitLine {
            file: 0,
            hunk: 0,
            left: None,
            right: Some(7),
        },
        Row::SplitLine {
            file: 0,
            hunk: 0,
            left: None,
            right: Some(8),
        },
        Row::HunkHeader { file: 0, hunk: 1 },
        Row::SplitLine {
            file: 0,
            hunk: 1,
            left: Some(0),
            right: Some(1),
        },
        Row::SplitLine {
            file: 0,
            hunk: 1,
            left: None,
            right: Some(2),
        },
        Row::SplitLine {
            file: 0,
            hunk: 1,
            left: None,
            right: Some(3),
        },
    ];
    for (layout, expected) in [(DiffLayout::Unified, unified), (DiffLayout::Split, split)] {
        let rows = DiffRows::build(&diff, layout, &BTreeSet::new());
        assert_eq!(rows.rows.len(), expected.len());
        assert_eq!(rows.rows.iter().collect::<Vec<_>>(), expected);
        assert_eq!((&rows.rows).into_iter().collect::<Vec<_>>(), expected);
        for (index, expected_row) in expected.iter().enumerate() {
            assert_eq!(rows.rows.get(index), Some(*expected_row));
        }
        assert_eq!(rows.rows.get(expected.len()), None);
        assert_eq!(rows.rows.get(usize::MAX), None);
    }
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
#[ignore = "check.sh runs it where .refs/patches is"]
#[expect(clippy::disallowed_methods, reason = "reads a local patch fixture")]
fn large_patch_rows_match_parsed_diff() {
    let base = std::env::var("REVIU_PATCHES").expect("the folder with the real patches");
    let path = Path::new(&base).join("large.patch");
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
            Row::FileHeader { file } => Some(file),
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

#[test]
fn restoring_a_rebuilt_projection_keeps_the_row_or_collapses_to_its_header() {
    use reviu_core::app::diff_rows::RowRestore;

    let diff = diff(TWO_FILES);
    let before = DiffRows::build(&diff, DiffLayout::Unified, &BTreeSet::new());
    let collapsed = DiffRows::build(
        &diff,
        DiffLayout::Unified,
        &BTreeSet::from([RepoPath::new("a.txt")]),
    );
    let line = before
        .rows
        .iter()
        .position(|row| matches!(row, Row::Line { file: 1, .. }))
        .expect("second file line");
    let restored = collapsed
        .restore_after_rebuild(&before, &diff, line)
        .expect("second file line stays");
    assert_eq!(
        restored,
        RowRestore {
            row: collapsed
                .rows
                .iter()
                .position(|row| matches!(row, Row::Line { file: 1, .. }))
                .expect("same line"),
            keep_inset: true,
        }
    );

    let inside = before
        .rows
        .iter()
        .position(|row| matches!(row, Row::Line { file: 0, .. }))
        .expect("first file line");
    assert_eq!(
        collapsed.restore_after_rebuild(&before, &diff, inside),
        Some(RowRestore {
            row: collapsed.row_of_file(0).expect("header"),
            keep_inset: false,
        })
    );

    let header = before.row_of_file(0).expect("header");
    assert_eq!(
        collapsed.restore_after_rebuild(&before, &diff, header),
        Some(RowRestore {
            row: collapsed.row_of_file(0).expect("header"),
            keep_inset: false,
        })
    );
    assert_eq!(
        collapsed.restore_after_rebuild(&before, &diff, before.row_of_file(1).expect("header")),
        Some(RowRestore {
            row: collapsed.row_of_file(1).expect("header"),
            keep_inset: true,
        })
    );
    assert_eq!(
        before.restore_after_rebuild(&collapsed, &diff, collapsed.row_of_file(1).expect("header")),
        Some(RowRestore {
            row: before.row_of_file(1).expect("header"),
            keep_inset: true,
        })
    );
}

#[test]
fn switching_layouts_keeps_the_reader_inside_the_same_line() {
    use reviu_core::app::diff_rows::RowRestore;

    let diff = diff(UNEVEN_BLOCKS);
    let unified = DiffRows::build(&diff, DiffLayout::Unified, &BTreeSet::new());
    let split = DiffRows::build(&diff, DiffLayout::Split, &BTreeSet::new());
    for (row, old) in unified.rows.iter().enumerate() {
        let Row::Line { hunk, line, .. } = old else {
            continue;
        };
        let restored = split
            .restore_after_rebuild(&unified, &diff, row)
            .expect("line survives the switch");
        assert!(restored.keep_inset, "inset kept for unified row {row}");
        assert!(
            matches!(
                split.rows.get(restored.row),
                Some(Row::SplitLine { hunk: h, left, right, .. })
                    if h == hunk && (left == Some(line) || right == Some(line))
            ),
            "unified row {row} maps to the split row showing line {line}"
        );
    }
    for (row, old) in split.rows.iter().enumerate() {
        let Row::SplitLine {
            hunk, left, right, ..
        } = old
        else {
            continue;
        };
        let restored = unified.restore_after_rebuild(&split, &diff, row);
        assert!(
            matches!(
                restored.and_then(|RowRestore { row, keep_inset }| keep_inset.then(|| unified.rows.get(row)).flatten()),
                Some(Row::Line { hunk: h, line, .. })
                    if h == hunk && (left == Some(line) || right == Some(line))
            ),
            "split row {row} maps to a unified row of one of its lines"
        );
    }
}
