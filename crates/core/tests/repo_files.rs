use std::collections::BTreeSet;

use reviu_core::app::repo_tree::{RepoFiles, RepoRow, RepoRowKind};
use reviu_core::domain::files::{FileContent, FileText, MAX_FILE_BYTES};
use reviu_core::domain::workspace::RepoPath;

fn path(value: &str) -> RepoPath {
    RepoPath::new(value)
}

fn files(paths: &[&str]) -> RepoFiles {
    RepoFiles::new(paths.iter().map(|value| path(value)).collect())
}

fn names(rows: &[RepoRow]) -> Vec<&str> {
    rows.iter().map(|row| row.name.as_str()).collect()
}

#[test]
fn file_content_classifies_binary_too_large_and_lossy_text() {
    assert_eq!(
        FileContent::from_bytes(b"hello\n".to_vec()),
        FileContent::Text(FileText::new("hello\n".to_string()))
    );
    let mut with_nul = vec![b'a'; 7999];
    with_nul.push(0);
    assert_eq!(FileContent::from_bytes(with_nul), FileContent::Binary);
    let mut late_nul = vec![b'a'; 8000];
    late_nul.push(0);
    assert!(matches!(
        FileContent::from_bytes(late_nul),
        FileContent::Text(_)
    ));
    let invalid = FileContent::from_bytes(vec![0xff, b'a']);
    match invalid {
        FileContent::Text(text) => assert_eq!(text.as_str(), "\u{fffd}a"),
        other => panic!("expected text, got {other:?}"),
    }
    assert_eq!(
        FileContent::from_bytes(vec![b'x'; MAX_FILE_BYTES as usize + 1]),
        FileContent::TooLarge {
            bytes: MAX_FILE_BYTES + 1
        }
    );
}

#[test]
fn file_text_lines_columns_and_fingerprint_follow_the_contract() {
    let text = FileText::new("a\r\n\tb\n\n".to_string());
    assert_eq!(text.line_count(), 3);
    assert_eq!(text.line(0), Some("a"));
    assert_eq!(text.line(1), Some("\tb"));
    assert_eq!(text.line(2), Some(""));
    assert_eq!(text.line(3), None);
    assert_eq!(text.columns(), 3);
    assert_eq!(FileText::new("a".to_string()).line_count(), 1);
    assert_eq!(FileText::new(String::new()).line_count(), 1);
    assert_eq!(FileText::new(String::new()).line(0), Some(""));
    let first = FileText::new("same".to_string());
    let second = FileText::new("same".to_string());
    let changed = FileText::new("other".to_string());
    assert_eq!(first.fingerprint(), second.fingerprint());
    assert_ne!(first.fingerprint(), changed.fingerprint());
}

#[test]
fn repo_tree_starts_closed_merges_chains_and_shows_opened_files() {
    let tree = files(&[
        "src/app/views.rs",
        "src/app/model.rs",
        "src/main.rs",
        "README.md",
        "docs/guide/intro.md",
    ]);
    assert_eq!(tree.len(), 5);
    assert!(tree.contains(&path("src/main.rs")));
    assert!(!tree.contains(&path("src/missing.rs")));

    let top = tree.rows(&BTreeSet::new());
    assert_eq!(names(&top), vec!["docs/guide", "src", "README.md"]);
    assert!(top.iter().all(|row| row.folder.is_empty()));
    assert_eq!(top[0].depth, 0);
    assert_eq!(top[0].path, path("docs/guide"));
    assert!(matches!(top[0].kind, RepoRowKind::Dir { collapsed: true }));
    assert!(matches!(top[1].kind, RepoRowKind::Dir { collapsed: true }));
    assert!(matches!(top[2].kind, RepoRowKind::File));

    let mut expanded = BTreeSet::new();
    expanded.insert(path("docs/guide"));
    expanded.insert(path("src"));
    expanded.insert(path("src/app"));
    let opened = tree.rows(&expanded);
    assert_eq!(
        names(&opened),
        vec![
            "docs/guide",
            "intro.md",
            "src",
            "app",
            "model.rs",
            "views.rs",
            "main.rs",
            "README.md"
        ]
    );
    assert_eq!(opened[1].depth, 1);
    assert_eq!(opened[1].folder, "");
    assert_eq!(opened[1].path, path("docs/guide/intro.md"));
    assert_eq!(opened[7].depth, 0);
}

#[test]
fn repo_tree_follows_shortest_parent_chain_and_case_insensitive_order() {
    let tree = files(&["B/x.rs", "a/y.rs", "a/z.rs", "a/x.rs"]);
    let rows = tree.rows(&BTreeSet::new());
    assert_eq!(names(&rows), vec!["a", "B"]);
    let mut expanded = BTreeSet::new();
    expanded.insert(path("B"));
    expanded.insert(path("a"));
    let rows = tree.rows(&expanded);
    assert_eq!(names(&rows), vec!["a", "x.rs", "y.rs", "z.rs", "B", "x.rs"]);
}

#[test]
fn search_ranks_name_better_than_path_only_and_handles_slashes() {
    let tree = files(&[
        "crates/core/src/host.rs",
        "host/path/rs.txt",
        "core/state.rs",
        "crates/core/state/mod.rs",
        "src/other.rs",
    ]);
    let results = tree.search("host.rs");
    assert_eq!(results[0].path, path("crates/core/src/host.rs"));
    assert_eq!(results[0].name, "host.rs");
    assert_eq!(results[0].folder, "crates/core/src");

    let slashed = tree.search("core/state");
    assert_eq!(slashed[0].path, path("core/state.rs"));
    assert_eq!(slashed[1].path, path("crates/core/state/mod.rs"));
    assert_eq!(slashed.len(), 2);
    assert!(slashed.iter().all(|row| row.kind == RepoRowKind::File));

    let only_path = tree.search("hp");
    assert_eq!(only_path.len(), 1);
    assert_eq!(only_path[0].path, path("host/path/rs.txt"));
}

#[test]
fn search_prefers_short_span_earliest_start_shorter_path_and_caps_results() {
    let tree = files(&["a/abc.rs", "b/bc.rs", "bc.rs"]);
    let results = tree.search("bc");
    assert_eq!(results[0].path, path("bc.rs"));
    assert!(results[0].folder.is_empty());
    assert_eq!(results[1].path, path("b/bc.rs"));
    assert_eq!(results[2].path, path("a/abc.rs"));

    let mut many: Vec<String> = (0..300)
        .map(|index| format!("dir/file{index:03}.rs"))
        .collect();
    many.sort();
    let tree = RepoFiles::new(many.into_iter().map(RepoPath::new).collect());
    let results = tree.search("file");
    assert_eq!(results.len(), 200);

    let first_level = tree.search("  ");
    assert_eq!(first_level, tree.rows(&BTreeSet::new()));
}

#[test]
fn search_is_case_insensitive_for_non_ascii_text() {
    let tree = files(&["src/Ñandú.rs", "SRC/café.txt"]);
    assert_eq!(tree.search("ñandú")[0].path, path("src/Ñandú.rs"));
    assert_eq!(tree.search("CAFÉ")[0].path, path("SRC/café.txt"));
}
