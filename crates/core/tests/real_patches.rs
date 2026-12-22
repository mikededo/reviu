use std::path::Path;

use reviu_core::domain::diff::parse_git_patch;

#[test]
#[ignore = "check.sh runs it where .refs/patches is"]
#[expect(clippy::disallowed_methods, reason = "reads local patch fixtures")]
fn parses_real_jj_patches() {
    let cases = [
        ("workspace.patch", 7u32, 685u32),
        ("stats.patch", 17, 2903),
        ("large.patch", 72, 13757),
    ];
    let base = std::env::var("REVIU_PATCHES").expect("the folder with the real patches");
    for (name, expected_files, expected_changed_lines) in cases {
        let path = Path::new(&base).join(name);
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
