use std::path::PathBuf;

use reviu_core::domain::diff::parse_git_patch;

#[test]
#[expect(clippy::disallowed_methods, reason = "reads local patch fixtures")]
fn parses_real_jj_patches() {
    let cases = [
        ("workspace.patch", 7u32, 685u32),
        ("stats.patch", 17, 2903),
        ("large.patch", 72, 13757),
    ];
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.refs/patches");
    for (name, expected_files, expected_changed_lines) in cases {
        let path = base.join(name);
        if !path.exists() {
            continue;
        }
        let patch = std::fs::read_to_string(&path).unwrap();
        let files = parse_git_patch(&patch).unwrap();
        assert_eq!(
            files.len(),
            expected_files as usize,
            "unexpected file count for {name}"
        );
        let changed: u32 = files
            .iter()
            .map(|file| file.additions + file.deletions)
            .sum();
        assert_eq!(
            changed, expected_changed_lines,
            "unexpected changed line count for {name}"
        );
    }
}
