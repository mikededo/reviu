use std::collections::BTreeSet;

use reviu_core::app::file_tree::{TreeKind, TreeRow, file_tree};
use reviu_core::domain::diff::{Diff, FileStatus, parse_git_patch};
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::workspace::{CommitId, DiffRange, RepoPath};

fn added_patch(path: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/{path}\n\
@@ -0,0 +1 @@\n\
+x\n"
    )
}

fn diff_of(paths: &[&str]) -> Diff {
    let patch: String = paths.iter().map(|path| added_patch(path)).collect();
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("head"),
        },
        files: parse_git_patch(&patch).expect("fixture patch parses"),
    }
}

fn tree_with(paths: &[&str], filter: &str, collapsed: &[&str]) -> Vec<TreeRow> {
    let diff = diff_of(paths);
    let review = WorkspaceReview::default();
    let collapsed: BTreeSet<RepoPath> = collapsed
        .iter()
        .map(|path| RepoPath::new(path.to_string()))
        .collect();
    file_tree(&diff, &review, filter, &collapsed)
}

fn shape(rows: &[TreeRow]) -> Vec<(u16, &str, &str)> {
    rows.iter()
        .map(|row| {
            let kind = match row.kind {
                TreeKind::Dir { .. } => "dir",
                TreeKind::File { .. } => "file",
            };
            (row.depth, row.name.as_str(), kind)
        })
        .collect()
}

#[test]
fn sorts_directories_before_files_case_insensitively() {
    let rows = tree_with(
        &[
            "src/b.rs",
            "docs/guide.md",
            "Cargo.toml",
            "src/A.rs",
            "README.md",
        ],
        "",
        &[],
    );
    assert_eq!(
        shape(&rows),
        vec![
            (0, "docs", "dir"),
            (1, "guide.md", "file"),
            (0, "src", "dir"),
            (1, "A.rs", "file"),
            (1, "b.rs", "file"),
            (0, "Cargo.toml", "file"),
            (0, "README.md", "file"),
        ]
    );
    assert_eq!(rows[1].path, RepoPath::new("docs/guide.md"));
}

#[test]
fn compacts_directory_chains() {
    let rows = tree_with(
        &["src/app/views/mod.rs", "src/app/views/detail.rs"],
        "",
        &[],
    );
    assert_eq!(
        shape(&rows),
        vec![
            (0, "src/app/views", "dir"),
            (1, "detail.rs", "file"),
            (1, "mod.rs", "file"),
        ]
    );
    assert_eq!(rows[0].path, RepoPath::new("src/app/views"));
    assert_eq!(rows[0].kind, TreeKind::Dir { collapsed: false });
    assert_eq!(rows[1].path, RepoPath::new("src/app/views/detail.rs"));
    assert_eq!(
        rows[1].kind,
        TreeKind::File {
            file: 1,
            status: FileStatus::Added,
            seen: false,
        }
    );
}

#[test]
fn does_not_compact_directory_with_two_children() {
    let rows = tree_with(&["src/a/x.rs", "src/b/y.rs"], "", &[]);
    assert_eq!(
        shape(&rows),
        vec![
            (0, "src", "dir"),
            (1, "a", "dir"),
            (2, "x.rs", "file"),
            (1, "b", "dir"),
            (2, "y.rs", "file"),
        ]
    );
    assert_eq!(rows[1].path, RepoPath::new("src/a"));
    assert_eq!(rows[4].path, RepoPath::new("src/b/y.rs"));
}

#[test]
fn collapsed_directory_hides_its_rows() {
    let rows = tree_with(
        &["src/app/views/mod.rs", "src/app/views/detail.rs"],
        "",
        &["src/app/views"],
    );
    assert_eq!(shape(&rows), vec![(0, "src/app/views", "dir")]);
    assert_eq!(rows[0].path, RepoPath::new("src/app/views"));
    assert_eq!(rows[0].kind, TreeKind::Dir { collapsed: true });
}

#[test]
fn filter_matches_path_as_subsequence_and_ignores_collapsed_dirs() {
    let rows = tree_with(
        &["src/app/mod.rs", "src/app/views/x.rs", "other/file.rs"],
        "srcmod",
        &["src/app", "src/app/views"],
    );
    assert_eq!(
        shape(&rows),
        vec![(0, "src/app", "dir"), (1, "mod.rs", "file")]
    );
    assert_eq!(rows[0].kind, TreeKind::Dir { collapsed: false });
    assert_eq!(rows[1].path, RepoPath::new("src/app/mod.rs"));
}

#[test]
fn filter_with_no_match_returns_no_rows() {
    let rows = tree_with(
        &["src/app/mod.rs", "src/app/views/x.rs", "other/file.rs"],
        "zzz",
        &[],
    );
    assert!(rows.is_empty());
}

#[test]
fn seen_follows_file_fingerprint() {
    let before = diff_of(&["src/lib.rs"]);
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before.files[0]);
    let rows = file_tree(&before, &review, "", &BTreeSet::new());
    assert!(matches!(rows[1].kind, TreeKind::File { seen: true, .. }));

    let after = Diff {
        range: before.range.clone(),
        files: parse_git_patch(
            "\
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1 +1 @@
-old
+newer
",
        )
        .unwrap(),
    };
    assert_ne!(before.files[0].fingerprint, after.files[0].fingerprint);
    let rows = file_tree(&after, &review, "", &BTreeSet::new());
    assert!(matches!(rows[1].kind, TreeKind::File { seen: false, .. }));
}
