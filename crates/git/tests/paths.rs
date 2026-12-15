use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use reviu_core::domain::diff::{FileDiff, LineKind};
use reviu_core::ports::{Snapshot, Vcs};
use reviu_git::GitCli;
use tempfile::TempDir;

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn run_git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(cwd)
        .env("GIT_AUTHOR_NAME", "Reviu Test")
        .env("GIT_AUTHOR_EMAIL", "reviu@example.test")
        .env("GIT_COMMITTER_NAME", "Reviu Test")
        .env("GIT_COMMITTER_EMAIL", "reviu@example.test")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null())
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("git stdout is utf-8")
}

fn init_repo(temp: &TempDir, name: &str, branch: &str) -> PathBuf {
    run_git(temp.path(), &["init", "-q", "-b", branch, name]);
    temp.path().join(name)
}

fn write_file(root: &Path, relative: &str, content: &str) {
    fs::write(root.join(relative), content).expect("write file");
}

fn commit_all(root: &Path, message: &str) {
    run_git(root, &["add", "-A"]);
    run_git(root, &["commit", "-q", "-m", message]);
}

fn changed_lines(file: &FileDiff) -> (Vec<&str>, Vec<&str>) {
    let lines: Vec<_> = file.hunks.iter().flat_map(|hunk| &hunk.lines).collect();
    let removed = lines
        .iter()
        .filter(|line| line.kind == LineKind::Removed)
        .map(|line| line.text.as_str())
        .collect();
    let added = lines
        .iter()
        .filter(|line| line.kind == LineKind::Added)
        .map(|line| line.text.as_str())
        .collect();
    (removed, added)
}

fn assert_paths_regression() {
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    let tracked_space = "tracked space.txt";
    let tracked_tab_space = "tracked\ttab space.txt";
    write_file(&root, tracked_space, "one\n");
    write_file(&root, tracked_tab_space, "one\n");
    commit_all(&root, "base");

    write_file(&root, tracked_space, "two\n");
    write_file(&root, tracked_tab_space, "two\n");
    let untracked_space = "untracked space.txt";
    let untracked_tab_space = "untracked\ttab space.txt";
    write_file(&root, untracked_space, "u\n");
    write_file(&root, untracked_tab_space, "u\n");

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let canonical = fs::canonicalize(&root).expect("canonical root");
    let workspace = workspaces
        .iter()
        .find(|workspace| workspace.path == canonical)
        .expect("workspace");
    let diff = cli
        .diff(&repo, workspace, Snapshot::Refresh)
        .expect("diff with spaced and tabbed paths");

    let mut paths: Vec<&str> = diff.files.iter().map(|file| file.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(
        paths,
        vec![
            "tracked\ttab space.txt",
            "tracked space.txt",
            "untracked\ttab space.txt",
            "untracked space.txt",
        ]
    );

    for path in [tracked_space, tracked_tab_space] {
        let file = diff
            .files
            .iter()
            .find(|file| file.path.as_str() == path)
            .expect("tracked file");
        assert_eq!(changed_lines(file), (vec!["one"], vec!["two"]));
    }
    for path in [untracked_space, untracked_tab_space] {
        let file = diff
            .files
            .iter()
            .find(|file| file.path.as_str() == path)
            .expect("untracked file");
        assert_eq!(changed_lines(file), (vec![], vec!["u"]));
    }
}

#[test]
fn diff_reports_paths_with_spaces_and_tabs() {
    if !git_available() {
        return;
    }
    if std::env::var_os("REVIU_GIT_PATHS_CHILD").is_some() {
        assert_paths_regression();
        return;
    }
    let exe = std::env::current_exe().expect("current test binary");
    let output = Command::new(exe)
        .args([
            "--exact",
            "diff_reports_paths_with_spaces_and_tabs",
            "--nocapture",
        ])
        .env("REVIU_GIT_PATHS_CHILD", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_SYSTEM")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_EXTERNAL_DIFF")
        .stdin(Stdio::null())
        .output()
        .expect("run isolated regression");
    assert!(
        output.status.success(),
        "isolated test failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
