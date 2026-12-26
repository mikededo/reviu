use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use reviu_core::domain::workspace::{CommitId, Workspace};
use reviu_core::ports::{ContentId, SourceFile, SourceTree, Vcs};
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
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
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

fn init_repo(temp: &TempDir, name: &str) -> PathBuf {
    run_git(temp.path(), &["init", "-q", "-b", "main", name]);
    temp.path().join(name)
}

fn write_file(root: &Path, relative: &str, content: &[u8]) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, content).expect("write file");
}

fn workspace(cli: &GitCli, root: &Path) -> Workspace {
    let repo = cli.repo(root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let canonical = fs::canonicalize(root).expect("canonical");
    workspaces
        .into_iter()
        .find(|ws| ws.path == canonical)
        .expect("workspace")
}

fn read_tree(tree: &dyn SourceTree) -> Vec<(String, Option<Vec<u8>>)> {
    let mut reader = tree.reader().expect("reader");
    let mut files = Vec::new();
    for (index, file) in tree.files().iter().enumerate() {
        let bytes = reader.read(index).expect("read").map(<[u8]>::to_vec);
        files.push((file.path.as_str().to_string(), bytes));
    }
    files
}

fn names(tree: &dyn SourceTree) -> Vec<String> {
    tree.files()
        .iter()
        .map(|file| file.path.as_str().to_string())
        .collect()
}

fn content_id_of(oid: &str) -> ContentId {
    let bytes: Vec<u8> = (0..oid.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&oid[index..index + 2], 16).expect("hex digit"))
        .collect();
    let mut first = [0u8; 16];
    let len = bytes.len().min(first.len());
    first[..len].copy_from_slice(&bytes[..len]);
    ContentId(u128::from_be_bytes(first))
}

fn find_file<'a>(tree: &'a dyn SourceTree, path: &str) -> &'a SourceFile {
    tree.files()
        .iter()
        .find(|file| file.path.as_str() == path)
        .unwrap_or_else(|| panic!("missing file {path}"))
}

fn assert_file(tree: &dyn SourceTree, path: &str, content: Option<ContentId>, expected: &[u8]) {
    let file = find_file(tree, path);
    assert_eq!(file.content, content, "content id for {path}");
    let index = tree
        .files()
        .iter()
        .position(|file| file.path.as_str() == path)
        .expect("index");
    let mut reader = tree.reader().expect("reader");
    assert_eq!(reader.read(index).expect("read"), Some(expected));
}

#[cfg(unix)]
#[test]
fn reads_commits_worktree_changes_filters_and_leaves_the_index_alone() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo");
    write_file(&root, ".gitignore", b"*.log\n");
    write_file(&root, "tracked.txt", b"tracked\n");
    write_file(&root, "staged.txt", b"base-staged\n");
    write_file(&root, "unstaged.txt", b"base-unstaged\n");
    write_file(&root, "deleted.txt", b"gone\n");
    write_file(&root, "run.sh", b"#!/bin/sh\n");
    fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o755)).expect("chmod");
    symlink("tracked.txt", root.join("link.txt")).expect("symlink");
    run_git(&root, &["add", "-A"]);
    run_git(&root, &["commit", "-qm", "base"]);
    let head = run_git(&root, &["rev-parse", "HEAD"]).trim().to_string();

    write_file(&root, "staged.txt", b"staged\n");
    run_git(&root, &["add", "staged.txt"]);
    write_file(&root, "unstaged.txt", b"worktree\n");
    write_file(&root, "added.txt", b"added\n");
    run_git(&root, &["add", "added.txt"]);
    write_file(&root, "untracked.txt", b"untracked\n");
    write_file(&root, "ignored.log", b"ignored\n");
    fs::remove_file(root.join("deleted.txt")).expect("remove deleted");

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let ws = workspace(&cli, &root);
    let diff = cli
        .diff(&repo, &ws, reviu_core::ports::Snapshot::Refresh)
        .expect("diff");
    let worktree_rev = diff.range.head;
    assert!(worktree_rev.as_str().starts_with("worktree:"));
    let index = root.join(".git/index");
    let before = fs::read(&index).expect("index bytes");

    let tree = cli
        .source_tree(&ws, &worktree_rev, &|_| true)
        .expect("worktree tree");
    assert_eq!(
        names(tree.as_ref()),
        [
            ".gitignore",
            "added.txt",
            "run.sh",
            "staged.txt",
            "tracked.txt",
            "unstaged.txt",
            "untracked.txt",
        ]
    );
    let staged_oid = run_git(&root, &["rev-parse", ":staged.txt"])
        .trim()
        .to_string();
    assert_file(
        tree.as_ref(),
        "staged.txt",
        Some(content_id_of(&staged_oid)),
        b"staged\n",
    );
    let added_oid = run_git(&root, &["rev-parse", ":added.txt"])
        .trim()
        .to_string();
    assert_file(
        tree.as_ref(),
        "added.txt",
        Some(content_id_of(&added_oid)),
        b"added\n",
    );
    let tracked_oid = run_git(&root, &["rev-parse", &format!("{head}:tracked.txt")])
        .trim()
        .to_string();
    assert_file(
        tree.as_ref(),
        "tracked.txt",
        Some(content_id_of(&tracked_oid)),
        b"tracked\n",
    );
    let run_oid = run_git(&root, &["rev-parse", &format!("{head}:run.sh")])
        .trim()
        .to_string();
    assert_file(
        tree.as_ref(),
        "run.sh",
        Some(content_id_of(&run_oid)),
        b"#!/bin/sh\n",
    );
    assert_file(tree.as_ref(), "unstaged.txt", None, b"worktree\n");
    assert_file(tree.as_ref(), "untracked.txt", None, b"untracked\n");

    let commit_tree = cli
        .source_tree(&ws, &CommitId::new(head.clone()), &|_| true)
        .expect("commit tree");
    assert_eq!(
        names(commit_tree.as_ref()),
        [
            ".gitignore",
            "deleted.txt",
            "run.sh",
            "staged.txt",
            "tracked.txt",
            "unstaged.txt",
        ]
    );
    let deleted_oid = run_git(&root, &["rev-parse", &format!("{head}:deleted.txt")])
        .trim()
        .to_string();
    assert_file(
        commit_tree.as_ref(),
        "deleted.txt",
        Some(content_id_of(&deleted_oid)),
        b"gone\n",
    );
    let base_staged_oid = run_git(&root, &["rev-parse", &format!("{head}:staged.txt")])
        .trim()
        .to_string();
    assert_file(
        commit_tree.as_ref(),
        "staged.txt",
        Some(content_id_of(&base_staged_oid)),
        b"base-staged\n",
    );
    let base_unstaged_oid = run_git(&root, &["rev-parse", &format!("{head}:unstaged.txt")])
        .trim()
        .to_string();
    assert_file(
        commit_tree.as_ref(),
        "unstaged.txt",
        Some(content_id_of(&base_unstaged_oid)),
        b"base-unstaged\n",
    );

    let filtered = cli
        .source_tree(&ws, &CommitId::new(head.clone()), &|path| {
            path.ends_with(".txt")
        })
        .expect("filtered tree");
    assert_eq!(
        names(filtered.as_ref()),
        ["deleted.txt", "staged.txt", "tracked.txt", "unstaged.txt"]
    );

    let expected = read_tree(commit_tree.as_ref());
    std::thread::scope(|scope| {
        for _ in 0..2 {
            let tree = Arc::clone(&commit_tree);
            let expected = &expected;
            scope.spawn(move || {
                let mut reader = tree.reader().expect("reader");
                for index in (0..tree.files().len()).rev() {
                    let bytes = reader.read(index).expect("read").map(<[u8]>::to_vec);
                    assert_eq!(bytes, expected[index].1);
                }
            });
        }
    });

    assert_eq!(before, fs::read(&index).expect("index bytes after"));
}

#[test]
fn reads_a_linked_worktree() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo");
    write_file(&root, "file.txt", b"base\n");
    run_git(&root, &["add", "."]);
    run_git(&root, &["commit", "-qm", "base"]);
    let head = run_git(&root, &["rev-parse", "HEAD"]).trim().to_string();
    let linked = temp.path().join("linked");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            linked.to_str().expect("linked path"),
        ],
    );
    write_file(&linked, "file.txt", b"local edit\n");
    write_file(&linked, "new.txt", b"new\n");

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let ws = workspace(&cli, &linked);
    let diff = cli
        .diff(&repo, &ws, reviu_core::ports::Snapshot::Refresh)
        .expect("diff");
    let index_path = run_git(
        &linked,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    );
    let index = PathBuf::from(index_path.trim());
    let before = fs::read(&index).expect("index bytes");

    let worktree_tree = cli
        .source_tree(&ws, &diff.range.head, &|_| true)
        .expect("worktree tree");
    assert_eq!(names(worktree_tree.as_ref()), ["file.txt", "new.txt"]);
    assert_file(worktree_tree.as_ref(), "file.txt", None, b"local edit\n");
    assert_file(worktree_tree.as_ref(), "new.txt", None, b"new\n");

    let commit_tree = cli
        .source_tree(&ws, &CommitId::new(head.clone()), &|_| true)
        .expect("commit tree");
    assert_eq!(names(commit_tree.as_ref()), ["file.txt"]);
    let oid = run_git(&root, &["rev-parse", &format!("{head}:file.txt")])
        .trim()
        .to_string();
    assert_file(
        commit_tree.as_ref(),
        "file.txt",
        Some(content_id_of(&oid)),
        b"base\n",
    );
    assert_eq!(before, fs::read(&index).expect("index bytes after"));
}

#[test]
fn reads_a_sha256_repository() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let status = Command::new("git")
        .current_dir(temp.path())
        .args(["init", "-q", "--object-format=sha256", "-b", "main", "repo"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .expect("git init");
    if !status.success() {
        return;
    }
    let root = temp.path().join("repo");
    write_file(&root, "file.txt", b"sha256\n");
    run_git(&root, &["add", "file.txt"]);
    run_git(&root, &["commit", "-qm", "base"]);
    let head = run_git(&root, &["rev-parse", "HEAD"]).trim().to_string();
    assert_eq!(head.len(), 64);

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let ws = workspace(&cli, &root);
    let commit_tree = cli
        .source_tree(&ws, &CommitId::new(head.clone()), &|_| true)
        .expect("commit tree");
    let oid = run_git(&root, &["rev-parse", &format!("{head}:file.txt")])
        .trim()
        .to_string();
    assert_file(
        commit_tree.as_ref(),
        "file.txt",
        Some(content_id_of(&oid)),
        b"sha256\n",
    );

    write_file(&root, "file.txt", b"changed\n");
    let diff = cli
        .diff(&repo, &ws, reviu_core::ports::Snapshot::Refresh)
        .expect("diff");
    let worktree_tree = cli
        .source_tree(&ws, &diff.range.head, &|_| true)
        .expect("worktree tree");
    assert_file(worktree_tree.as_ref(), "file.txt", None, b"changed\n");
}

#[test]
fn reads_the_unborn_head_and_its_empty_base_tree() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo");
    write_file(&root, "staged.txt", b"staged\n");
    run_git(&root, &["add", "staged.txt"]);
    write_file(&root, "untracked.txt", b"untracked\n");

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let ws = workspace(&cli, &root);
    let diff = cli
        .diff(&repo, &ws, reviu_core::ports::Snapshot::Refresh)
        .expect("diff");
    assert!(diff.range.head.as_str().starts_with("worktree:unborn:"));
    let index = root.join(".git/index");
    let before = fs::read(&index).expect("index bytes");

    let tree = cli
        .source_tree(&ws, &diff.range.head, &|_| true)
        .expect("unborn tree");
    assert_eq!(names(tree.as_ref()), ["staged.txt", "untracked.txt"]);
    let staged_oid = run_git(&root, &["rev-parse", ":staged.txt"])
        .trim()
        .to_string();
    assert_file(
        tree.as_ref(),
        "staged.txt",
        Some(content_id_of(&staged_oid)),
        b"staged\n",
    );
    assert_file(tree.as_ref(), "untracked.txt", None, b"untracked\n");

    let base_tree = cli
        .source_tree(&ws, &diff.range.base, &|_| true)
        .expect("empty base tree");
    assert!(base_tree.files().is_empty());

    let plain_unborn = cli
        .source_tree(&ws, &CommitId::new("unborn"), &|_| true)
        .expect("plain unborn tree");
    assert_eq!(
        names(plain_unborn.as_ref()),
        ["staged.txt", "untracked.txt"]
    );
    assert_eq!(before, fs::read(&index).expect("index bytes after"));
}

#[test]
fn uses_the_index_blob_under_autocrlf_and_clears_filters_like_the_diff() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo");
    run_git(&root, &["config", "core.autocrlf", "true"]);
    write_file(&root, "crlf.txt", b"line\n");
    write_file(&root, "other.txt", b"other\n");
    run_git(&root, &["add", "."]);
    run_git(&root, &["commit", "-qm", "base"]);
    write_file(&root, "crlf.txt", b"line\r\n");
    write_file(&root, "other.txt", b"changed\n");
    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let ws = workspace(&cli, &root);
    let diff = cli
        .diff(&repo, &ws, reviu_core::ports::Snapshot::Refresh)
        .expect("diff");
    let tree = cli
        .source_tree(&ws, &diff.range.head, &|_| true)
        .expect("worktree tree");
    let oid = run_git(&root, &["rev-parse", "HEAD:crlf.txt"])
        .trim()
        .to_string();
    assert_file(
        tree.as_ref(),
        "crlf.txt",
        Some(content_id_of(&oid)),
        b"line\n",
    );
    assert_file(tree.as_ref(), "other.txt", None, b"changed\n");

    let filtered_temp = tempfile::tempdir().expect("filtered temp dir");
    let filtered_root = init_repo(&filtered_temp, "repo");
    write_file(
        &filtered_root,
        ".gitattributes",
        b"mixed.txt filter=probe\n",
    );
    write_file(&filtered_root, "mixed.txt", b"value\n");
    run_git(
        &filtered_root,
        &["config", "filter.probe.clean", "tr a-z A-Z"],
    );
    run_git(&filtered_root, &["add", "."]);
    run_git(&filtered_root, &["commit", "-qm", "base"]);
    // Git trusts the stat of a file older than its index: a new size makes it look.
    write_file(&filtered_root, "mixed.txt", b"value again\n");
    let cli = GitCli::new();
    let repo = cli.repo(&filtered_root).expect("repo");
    let ws = workspace(&cli, &filtered_root);
    let diff = cli
        .diff(&repo, &ws, reviu_core::ports::Snapshot::Refresh)
        .expect("diff");
    let tree = cli
        .source_tree(&ws, &diff.range.head, &|_| true)
        .expect("filtered worktree tree");
    assert_file(tree.as_ref(), "mixed.txt", None, b"value again\n");
}
