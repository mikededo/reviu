use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use reviu_core::domain::diff::{Diff, FileStatus, LineKind, fnv1a_64};
use reviu_core::domain::pull_request::Distance;
use reviu_core::domain::workspace::{BookmarkLevel, CommitId, Workspace, WorkspaceBookmarks};
use reviu_core::ports::{PortError, Snapshot, Vcs};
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

fn run_git_like_cli(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(cwd)
        .arg("--no-optional-locks")
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env_remove("GIT_EXTERNAL_DIFF")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .stdin(Stdio::null())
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
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, content).expect("write file");
}

fn commit_all(root: &Path, message: &str) -> String {
    run_git(root, &["add", "-A"]);
    run_git(root, &["commit", "-q", "-m", message]);
    run_git(root, &["rev-parse", "HEAD"]).trim().to_string()
}

fn find_workspace<'a>(workspaces: &'a [Workspace], path: &Path) -> &'a Workspace {
    let canonical = fs::canonicalize(path).expect("canonical path");
    workspaces
        .iter()
        .find(|workspace| workspace.path == canonical)
        .unwrap_or_else(|| panic!("missing workspace at {}", canonical.display()))
}

fn paths(diff: &Diff) -> Vec<&str> {
    diff.files.iter().map(|file| file.path.as_str()).collect()
}

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(base: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).expect("read snapshot dir") {
            let entry = entry.expect("snapshot entry");
            let path = entry.path();
            let file_type = entry.file_type().expect("snapshot file type");
            if file_type.is_dir() {
                visit(base, &path, files);
            } else {
                let relative = path
                    .strip_prefix(base)
                    .expect("relative path")
                    .to_path_buf();
                files.insert(relative, fs::read(&path).expect("read snapshot file"));
            }
        }
    }
    let mut files = BTreeMap::new();
    visit(root, root, &mut files);
    files
}

fn snapshot_mtimes(root: &Path) -> BTreeMap<PathBuf, SystemTime> {
    fn visit(base: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, SystemTime>) {
        for entry in fs::read_dir(dir).expect("read mtime dir") {
            let entry = entry.expect("mtime entry");
            let path = entry.path();
            let file_type = entry.file_type().expect("mtime file type");
            if file_type.is_dir() {
                visit(base, &path, files);
            } else {
                let relative = path
                    .strip_prefix(base)
                    .expect("relative path")
                    .to_path_buf();
                let modified = fs::metadata(&path)
                    .expect("mtime metadata")
                    .modified()
                    .expect("mtime modified");
                files.insert(relative, modified);
            }
        }
    }
    let mut files = BTreeMap::new();
    visit(root, root, &mut files);
    files
}

fn is_worktree_key(value: &str, head: &str) -> bool {
    let Some(rest) = value.strip_prefix(&format!("worktree:{head}:")) else {
        return false;
    };
    rest.len() == 16 && rest.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_unborn_worktree_key(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("worktree:unborn:") else {
        return false;
    };
    rest.len() == 16 && rest.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[test]
fn plain_directory_is_not_a_repo() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let cli = GitCli::new();
    let error = cli.repo(temp.path()).expect_err("directory is not a repo");
    match error {
        PortError::NotARepo(path) => assert_eq!(path, temp.path()),
        other => panic!("expected NotARepo, got {other:?}"),
    }
}

#[test]
fn linked_worktrees_share_repo_identity_and_have_stable_names() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "base\n");
    let base_sha = commit_all(&root, "base");

    let a_dir = temp.path().join("a");
    let b_dir = temp.path().join("b");
    fs::create_dir_all(&a_dir).expect("create a");
    fs::create_dir_all(&b_dir).expect("create b");
    let first = a_dir.join("same");
    let second = b_dir.join("same");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "one",
            first.to_str().expect("path"),
        ],
    );
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "two",
            second.to_str().expect("path"),
        ],
    );
    let detached = temp.path().join("detached");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            detached.to_str().expect("path"),
        ],
    );
    let pruned = temp.path().join("pruned");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "pruned-branch",
            pruned.to_str().expect("path"),
        ],
    );
    run_git(&root, &["worktree", "lock", first.to_str().expect("path")]);
    fs::remove_dir_all(&pruned).expect("remove pruned worktree");

    let nested = first.join("nested").join("deeper");
    fs::create_dir_all(&nested).expect("create nested");

    let cli = GitCli::new();
    let from_main = cli.repo(&root).expect("repo from main");
    let from_linked = cli.repo(&first).expect("repo from linked");
    let from_nested = cli.repo(&nested).expect("repo from linked subdir");
    let from_detached = cli.repo(&detached).expect("repo from detached");

    assert_eq!(from_main, from_linked);
    assert_eq!(from_main, from_nested);
    assert_eq!(from_main, from_detached);
    assert_eq!(
        from_main.root,
        fs::canonicalize(&root).expect("canonical root")
    );
    assert_eq!(from_main.name, "repo");

    let workspaces = cli.workspaces(&from_main).expect("workspaces");
    assert_eq!(workspaces.len(), 4);
    assert_eq!(
        workspaces,
        cli.workspaces(&from_main).expect("workspaces again")
    );

    let default = find_workspace(&workspaces, &root);
    assert_eq!(default.name, "default");
    assert!(default.is_default);
    assert_eq!(default.head.commit.as_str(), base_sha);
    assert_eq!(default.head.change.as_str(), base_sha);
    assert_eq!(default.head.description, "main");

    let first_ws = find_workspace(&workspaces, &first);
    let second_ws = find_workspace(&workspaces, &second);
    let detached_ws = find_workspace(&workspaces, &detached);
    assert!(!first_ws.is_default);
    assert!(!second_ws.is_default);
    assert!(!detached_ws.is_default);
    assert_ne!(first_ws.name, second_ws.name);
    assert_ne!(first_ws.name, "default");
    assert_ne!(second_ws.name, "default");
    assert_ne!(detached_ws.name, "default");
    assert!(root.join(".git/worktrees").join(&first_ws.name).is_dir());
    assert!(root.join(".git/worktrees").join(&second_ws.name).is_dir());
    assert!(root.join(".git/worktrees").join(&detached_ws.name).is_dir());
    assert_eq!(first_ws.head.description, "one");
    assert_eq!(second_ws.head.description, "two");
    assert_eq!(detached_ws.head.description, "detached");
    assert_eq!(detached_ws.head.commit.as_str(), base_sha);
    assert_eq!(detached_ws.head.change.as_str(), base_sha);
    assert!(default.active_at.is_some());
    assert_eq!(
        detached_ws.active_at, default.active_at,
        "two worktrees on one commit share its time"
    );

    let canonical_pruned = fs::canonicalize(temp.path())
        .expect("canonical temp")
        .join("pruned");
    assert!(workspaces.iter().all(|ws| ws.path != canonical_pruned));

    write_file(&detached, "detached.txt", "later\n");
    let detached_diff = cli
        .diff(&from_main, detached_ws, Snapshot::Skip)
        .expect("diff detached");
    assert_eq!(detached_diff.range.base.as_str(), base_sha);
    assert!(is_worktree_key(
        detached_diff.range.head.as_str(),
        &base_sha
    ));
    assert_eq!(paths(&detached_diff), vec!["detached.txt"]);
}

#[test]
fn workspaces_skip_bare_entries() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "base\n");
    commit_all(&root, "base");

    run_git(
        temp.path(),
        &[
            "clone",
            "-q",
            "--bare",
            root.to_str().expect("root"),
            "bare.git",
        ],
    );
    let bare = temp.path().join("bare.git");
    let cli = GitCli::new();
    let error = cli
        .repo(&bare)
        .expect_err("bare repository without linked worktrees is not a checkout");
    match error {
        PortError::NotARepo(path) => assert_eq!(path, bare),
        other => panic!("expected NotARepo, got {other:?}"),
    }

    let linked = temp.path().join("linked");
    run_git(
        temp.path(),
        &[
            "--git-dir",
            "bare.git",
            "worktree",
            "add",
            "-q",
            linked.to_str().expect("linked"),
            "main",
        ],
    );
    let bare_root = fs::canonicalize(&bare).expect("canonical bare");
    let repo = cli
        .repo(&bare)
        .expect("repo from bare root with linked worktree");
    let from_linked = cli.repo(&linked).expect("repo from linked worktree");
    assert_eq!(repo, from_linked);
    assert_eq!(repo.root, bare_root);
    assert_eq!(repo.name, "bare.git");
    assert_eq!(
        cli.repo(&repo.root).expect("repo reload from stored root"),
        repo
    );

    let workspaces = cli.workspaces(&repo).expect("workspaces");
    assert_eq!(workspaces.len(), 1);
    assert_eq!(
        workspaces[0].path,
        fs::canonicalize(&linked).expect("canonical linked")
    );
    assert!(workspaces.iter().all(|ws| ws.path != bare_root));
}

#[test]
fn linked_worktree_named_default_does_not_collide_with_primary() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "base\n");
    commit_all(&root, "base");

    let parent = temp.path().join("nested");
    fs::create_dir_all(&parent).expect("create parent");
    let linked = parent.join("default");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            linked.to_str().expect("path"),
        ],
    );
    assert!(root.join(".git/worktrees/default").is_dir());

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    assert_eq!(workspaces.len(), 2);
    let primary = find_workspace(&workspaces, &root);
    assert_eq!(primary.name, "default");
    assert!(primary.is_default);
    let default_named = find_workspace(&workspaces, &linked);
    assert_eq!(default_named.name, "worktree/default");
    assert!(!default_named.is_default);
    assert_ne!(default_named.name, primary.name);
    assert_eq!(
        workspaces,
        cli.workspaces(&repo).expect("stable workspaces")
    );
}

#[test]
fn diff_combines_committed_staged_unstaged_and_untracked_without_writes() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, ".gitignore", "ignored.log\n");
    write_file(&root, "base.txt", "base\n");
    let base_sha = commit_all(&root, "base");

    run_git(&root, &["switch", "-q", "-c", "feature"]);
    write_file(&root, "committed.txt", "committed\n");
    let head_sha = commit_all(&root, "task");

    write_file(&root, "base.txt", "staged\n");
    run_git(&root, &["add", "base.txt"]);
    write_file(&root, "base.txt", "staged\nunstaged\n");
    write_file(&root, "staged.txt", "staged new\n");
    run_git(&root, &["add", "staged.txt"]);
    write_file(&root, "nested/new.txt", "untracked\n");
    write_file(&root, "untracked.txt", "untracked\n");
    write_file(&root, "ignored.log", "ignored\n");

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    assert_eq!(workspaces.len(), 1);
    let ws = find_workspace(&workspaces, &root);
    assert_eq!(ws.head.commit.as_str(), head_sha);
    assert_eq!(ws.head.change.as_str(), head_sha);
    assert_eq!(ws.head.description, "feature");

    let index_path = root.join(".git/index");
    let index_before = fs::read(&index_path).expect("read index");
    let index_mtime_before = fs::metadata(&index_path)
        .expect("index metadata")
        .modified()
        .expect("index mtime");
    let base_content_before = fs::read(root.join("base.txt")).expect("read base");
    let head_before = fs::read(root.join(".git/HEAD")).expect("read HEAD");

    let refresh = cli.diff(&repo, ws, Snapshot::Refresh).expect("refresh");
    let skip = cli.diff(&repo, ws, Snapshot::Skip).expect("skip");
    assert_eq!(refresh, skip);

    assert_eq!(
        fs::read(&index_path).expect("read index after"),
        index_before
    );
    assert_eq!(
        fs::metadata(&index_path)
            .expect("index metadata after")
            .modified()
            .expect("index mtime after"),
        index_mtime_before
    );
    assert_eq!(
        fs::read(root.join("base.txt")).expect("read base after"),
        base_content_before
    );
    assert_eq!(
        fs::read(root.join(".git/HEAD")).expect("read HEAD after"),
        head_before
    );

    assert_eq!(refresh.range.base.as_str(), base_sha);
    assert!(
        is_worktree_key(refresh.range.head.as_str(), &head_sha),
        "unexpected head identity {}",
        refresh.range.head
    );
    assert_ne!(refresh.range.head.as_str(), head_sha);

    let mut actual = paths(&refresh);
    actual.sort_unstable();
    let expected = vec![
        "base.txt",
        "committed.txt",
        "nested/new.txt",
        "staged.txt",
        "untracked.txt",
    ];
    assert_eq!(actual, expected);
    assert!(!actual.contains(&"ignored.log"));

    let base_file = refresh
        .files
        .iter()
        .find(|file| file.path.as_str() == "base.txt")
        .expect("base diff");
    let changed: Vec<&str> = base_file
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Added)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(changed, vec!["staged", "unstaged"]);
    let removed: Vec<&str> = base_file
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Removed)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(removed, vec!["base"]);

    run_git(&root, &["add", "-A"]);
    run_git(&root, &["commit", "-q", "-m", "all"]);
    let clean_sha = run_git(&root, &["rev-parse", "HEAD"]).trim().to_string();
    let clean = cli.diff(&repo, ws, Snapshot::Refresh).expect("clean diff");
    assert_eq!(clean.range.base.as_str(), base_sha);
    assert_eq!(clean.range.head.as_str(), clean_sha);
    assert!(
        clean
            .files
            .iter()
            .all(|file| file.path.as_str() != "ignored.log")
    );
}

#[test]
fn diff_if_changed_skips_proven_equal_and_detects_fresh_worktree_edits() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "base\n");
    let base_sha = commit_all(&root, "base");
    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);

    let initial = cli.diff(&repo, ws, Snapshot::Skip).expect("clean diff");
    assert!(initial.files.is_empty());
    assert_eq!(initial.range.base.as_str(), base_sha);
    assert_eq!(initial.range.head.as_str(), base_sha);
    assert!(
        cli.diff_if_changed(&repo, ws, Snapshot::Refresh, &initial)
            .expect("unchanged clean diff")
            .is_none()
    );

    write_file(&root, "base.txt", "dirty one\n");
    let first = cli
        .diff_if_changed(&repo, ws, Snapshot::Refresh, &initial)
        .expect("dirty diff")
        .expect("changed worktree");
    assert_eq!(paths(&first), vec!["base.txt"]);
    assert!(is_worktree_key(first.range.head.as_str(), &base_sha));
    assert!(
        cli.diff_if_changed(&repo, ws, Snapshot::Skip, &first)
            .expect("unchanged dirty diff")
            .is_none()
    );

    write_file(&root, "base.txt", "dirty two\n");
    let second = cli
        .diff_if_changed(&repo, ws, Snapshot::Skip, &first)
        .expect("fresh dirty diff")
        .expect("changed uncommitted content");
    assert_ne!(second, first);
    let added: Vec<&str> = second.files[0]
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Added)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(added, vec!["dirty two"]);

    let mut stale = second.clone();
    stale.files[0]
        .hunks
        .iter_mut()
        .flat_map(|hunk| &mut hunk.lines)
        .find(|line| line.kind == LineKind::Added)
        .expect("added line")
        .text = "stale".into();
    let actual = cli
        .diff_if_changed(&repo, ws, Snapshot::Refresh, &stale)
        .expect("stale previous")
        .expect("matching endpoints are not proof");
    assert_eq!(actual, second);
}

#[test]
fn configured_filters_and_fsmonitor_are_disabled_and_do_not_write() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(
        &root,
        ".gitattributes",
        "*.clean filter=cleantrap\n*.proc filter=proctrap\n*.eq filter=a=b\n",
    );
    write_file(&root, "base.clean", "base\n");
    write_file(&root, "base.proc", "base\n");
    write_file(&root, "base.eq", "base\n");
    commit_all(&root, "base");

    let clean_marker = temp.path().join("clean-marker");
    let process_marker = temp.path().join("process-marker");
    let eq_marker = temp.path().join("eq-marker");
    let fsmonitor_marker = temp.path().join("fsmonitor-marker");
    let hook = temp.path().join("fsmonitor-hook");
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\ntouch '{}'\nexit 0\n",
            fsmonitor_marker.display()
        ),
    )
    .expect("write hook");
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("chmod hook");
    let clean_command = format!("touch '{}'; cat", clean_marker.display());
    let process_command = format!("touch '{}'; cat", process_marker.display());
    run_git(
        &root,
        &["config", "filter.cleantrap.clean", clean_command.as_str()],
    );
    run_git(&root, &["config", "filter.cleantrap.required", "true"]);
    run_git(
        &root,
        &[
            "config",
            "filter.proctrap.process",
            process_command.as_str(),
        ],
    );
    run_git(&root, &["config", "filter.proctrap.required", "true"]);
    let eq_command = format!("touch '{}'; cat", eq_marker.display());
    run_git(&root, &["config", "filter.a=b.clean", eq_command.as_str()]);
    run_git(&root, &["config", "filter.a=b.required", "true"]);
    run_git(
        &root,
        &[
            "config",
            "core.fsmonitor",
            hook.to_str().expect("hook path"),
        ],
    );

    write_file(&root, "base.clean", "modified\n");
    write_file(&root, "base.proc", "modified\n");
    write_file(&root, "base.eq", "modified\n");
    write_file(&root, "new.clean", "new\n");
    write_file(&root, "new.proc", "new\n");
    write_file(&root, "new.eq", "new\n");
    let git_snapshot = snapshot_tree(&root.join(".git"));

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let refresh = cli.diff(&repo, ws, Snapshot::Refresh).expect("refresh");
    let skip = cli.diff(&repo, ws, Snapshot::Skip).expect("skip");
    assert_eq!(refresh, skip);

    assert!(!clean_marker.exists());
    assert!(!process_marker.exists());
    assert!(!eq_marker.exists());
    assert!(!fsmonitor_marker.exists());
    assert_eq!(snapshot_tree(&root.join(".git")), git_snapshot);

    let mut actual = paths(&refresh);
    actual.sort_unstable();
    assert_eq!(
        actual,
        vec![
            "base.clean",
            "base.eq",
            "base.proc",
            "new.clean",
            "new.eq",
            "new.proc",
        ]
    );
}

fn config_parameters(entries: &[(&str, &str)]) -> String {
    fn quote(value: &str) -> String {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
    entries
        .iter()
        .map(|(key, value)| format!("{}={}", quote(key), quote(value)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn assert_inherited_config_parameters_do_not_run_filters() {
    let marker =
        PathBuf::from(std::env::var_os("REVIU_GIT_FILTER_MARKER").expect("filter marker env"));
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, ".gitattributes", "*.eq filter=a=b\n");
    write_file(&root, "base.eq", "base\n");
    commit_all(&root, "base");

    let command = format!("touch '{}'; cat", marker.display());
    run_git(&root, &["config", "filter.a=b.clean", command.as_str()]);
    run_git(&root, &["config", "filter.a=b.process", command.as_str()]);
    run_git(&root, &["config", "filter.a=b.required", "true"]);
    write_file(&root, "base.eq", "modified\n");

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let diff = cli.diff(&repo, ws, Snapshot::Skip).expect("diff");

    assert!(
        !marker.exists(),
        "inherited GIT_CONFIG_PARAMETERS ran configured filters"
    );
    assert_eq!(paths(&diff), vec!["base.eq"]);
    let added: Vec<&str> = diff.files[0]
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Added)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(added, vec!["modified"]);
}

#[test]
fn inherited_config_parameters_do_not_run_filters() {
    if !git_available() {
        return;
    }
    if std::env::var_os("REVIU_GIT_CONFIG_PARAMETERS_CHILD").is_some() {
        assert_inherited_config_parameters_do_not_run_filters();
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let marker = temp.path().join("filter-marker");
    let command = format!("touch '{}'; cat", marker.display());
    let parameters = config_parameters(&[
        ("filter.a=b.clean", command.as_str()),
        ("filter.a=b.process", command.as_str()),
        ("filter.a=b.required", "true"),
    ]);
    let exe = std::env::current_exe().expect("current test binary");
    let output = Command::new(exe)
        .args([
            "--exact",
            "inherited_config_parameters_do_not_run_filters",
            "--nocapture",
        ])
        .env("REVIU_GIT_CONFIG_PARAMETERS_CHILD", "1")
        .env("REVIU_GIT_FILTER_MARKER", &marker)
        .env("GIT_CONFIG_PARAMETERS", &parameters)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG")
        .env_remove("GIT_CONFIG_COUNT")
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
    assert!(!marker.exists());
}

#[test]
fn hooks_split_index_and_sparse_checkout_settings_are_disabled() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "base\n");
    write_file(&root, "keep/inside.txt", "inside\n");
    let base_sha = commit_all(&root, "base");

    run_git(&root, &["switch", "-q", "-c", "feature"]);
    write_file(&root, "base.txt", "base\nfeature\n");
    let head_sha = commit_all(&root, "feature");

    run_git(&root, &["sparse-checkout", "init", "--cone"]);
    run_git(&root, &["sparse-checkout", "set", "keep"]);
    write_file(&root, "base.txt", "worktree\n");
    write_file(&root, "keep/inside.txt", "worktree\n");
    write_file(&root, "keep/untracked.txt", "untracked\n");
    write_file(&root, "outside/new.txt", "outside\n");

    run_git(&root, &["config", "core.splitIndex", "true"]);
    run_git(&root, &["update-index", "--split-index"]);

    let hook_marker = temp.path().join("hook-marker");
    let hooks_dir = temp.path().join("hooks");
    fs::create_dir_all(&hooks_dir).expect("create hooks dir");
    let hook = hooks_dir.join("post-index-change");
    fs::write(
        &hook,
        format!("#!/bin/sh\ntouch '{}'\nexit 0\n", hook_marker.display()),
    )
    .expect("write hook");
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("chmod hook");
    run_git(
        &root,
        &[
            "config",
            "core.hooksPath",
            hooks_dir.to_str().expect("hooks path"),
        ],
    );

    let git_snapshot = snapshot_tree(&root.join(".git"));
    let git_mtimes = snapshot_mtimes(&root.join(".git"));
    let index_before = fs::read(root.join(".git/index")).expect("read index");
    std::thread::sleep(Duration::from_millis(20));

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let refresh = cli.diff(&repo, ws, Snapshot::Refresh).expect("refresh");
    let skip = cli.diff(&repo, ws, Snapshot::Skip).expect("skip");
    assert_eq!(refresh, skip);

    assert!(!hook_marker.exists());
    assert_eq!(snapshot_tree(&root.join(".git")), git_snapshot);
    assert_eq!(snapshot_mtimes(&root.join(".git")), git_mtimes);
    assert_eq!(
        fs::read(root.join(".git/index")).expect("read index after"),
        index_before
    );
    assert_eq!(refresh.range.base.as_str(), base_sha);
    assert!(is_worktree_key(refresh.range.head.as_str(), &head_sha));

    let mut actual = paths(&refresh);
    actual.sort_unstable();
    assert_eq!(
        actual,
        vec![
            "base.txt",
            "keep/inside.txt",
            "keep/untracked.txt",
            "outside/new.txt",
        ]
    );
}

#[test]
fn sparse_checkout_outside_cone_tracked_files_are_not_deleted() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "keep/inside.txt", "inside\n");
    write_file(&root, "outside/unchanged.txt", "unchanged\n");
    write_file(&root, "outside/changed.txt", "base\n");
    let base_sha = commit_all(&root, "base");

    run_git(&root, &["switch", "-q", "-c", "feature"]);
    write_file(&root, "outside/changed.txt", "feature\n");
    let head_sha = commit_all(&root, "feature");

    run_git(&root, &["sparse-checkout", "init", "--cone"]);
    run_git(&root, &["sparse-checkout", "set", "keep"]);
    let git_snapshot = snapshot_tree(&root.join(".git"));

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let clean = cli.diff(&repo, ws, Snapshot::Skip).expect("clean diff");

    assert_eq!(snapshot_tree(&root.join(".git")), git_snapshot);
    assert_eq!(clean.range.base.as_str(), base_sha);
    assert_eq!(clean.range.head.as_str(), head_sha);
    assert_eq!(paths(&clean), vec!["outside/changed.txt"]);
    let changed = &clean.files[0];
    assert_eq!(changed.status, FileStatus::Modified);
    let added: Vec<&str> = changed
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Added)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(added, vec!["feature"]);
    let removed: Vec<&str> = changed
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Removed)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(removed, vec!["base"]);

    write_file(&root, "outside/unchanged.txt", "local\n");
    let materialized = cli
        .diff(&repo, ws, Snapshot::Refresh)
        .expect("materialized diff");
    assert_eq!(snapshot_tree(&root.join(".git")), git_snapshot);
    assert!(is_worktree_key(materialized.range.head.as_str(), &head_sha));
    let mut actual = paths(&materialized);
    actual.sort_unstable();
    assert_eq!(actual, vec!["outside/changed.txt", "outside/unchanged.txt"]);
    let local = materialized
        .files
        .iter()
        .find(|file| file.path.as_str() == "outside/unchanged.txt")
        .expect("materialized file");
    let local_added: Vec<&str> = local
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Added)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(local_added, vec!["local"]);
}

#[test]
fn file_removed_from_index_is_compared_once_against_base() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "base\n");
    let base_sha = commit_all(&root, "base");

    run_git(&root, &["rm", "--cached", "-q", "base.txt"]);
    write_file(&root, "base.txt", "modified\n");
    let git_snapshot = snapshot_tree(&root.join(".git"));
    let file_before = fs::read(root.join("base.txt")).expect("read file");

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let refresh = cli.diff(&repo, ws, Snapshot::Refresh).expect("refresh");
    let skip = cli.diff(&repo, ws, Snapshot::Skip).expect("skip");
    assert_eq!(refresh, skip);

    assert_eq!(snapshot_tree(&root.join(".git")), git_snapshot);
    assert_eq!(
        fs::read(root.join("base.txt")).expect("read file"),
        file_before
    );
    assert_eq!(paths(&refresh), vec!["base.txt"]);
    let file = &refresh.files[0];
    assert_eq!(file.status, FileStatus::Modified);
    assert_eq!(file.old_path, None);
    let added: Vec<&str> = file
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Added)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(added, vec!["modified"]);
    let removed: Vec<&str> = file
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Removed)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(removed, vec!["base"]);

    write_file(&root, "base.txt", "base\n");
    let clean = cli.diff(&repo, ws, Snapshot::Refresh).expect("clean diff");
    assert!(clean.files.is_empty());
    assert_eq!(clean.range.base.as_str(), base_sha);
    assert_eq!(clean.range.head.as_str(), base_sha);
}

#[test]
fn tracked_ignored_file_removed_from_index_is_reported_as_deleted_once() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.log", "base\n");
    write_file(&root, "keep.txt", "keep\n");
    commit_all(&root, "base");
    write_file(&root, ".gitignore", "*.log\n");
    run_git(&root, &["add", ".gitignore"]);
    run_git(&root, &["commit", "-q", "-m", "ignore"]);
    let head_sha = run_git(&root, &["rev-parse", "HEAD"]).trim().to_string();

    run_git(&root, &["rm", "--cached", "-q", "base.log"]);
    write_file(&root, "base.log", "ignored local\n");
    let git_snapshot = snapshot_tree(&root.join(".git"));
    let file_before = fs::read(root.join("base.log")).expect("read ignored file");

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let refresh = cli.diff(&repo, ws, Snapshot::Refresh).expect("refresh");
    let skip = cli.diff(&repo, ws, Snapshot::Skip).expect("skip");
    assert_eq!(refresh, skip);

    assert_eq!(snapshot_tree(&root.join(".git")), git_snapshot);
    assert_eq!(
        fs::read(root.join("base.log")).expect("read ignored file after"),
        file_before
    );
    assert_eq!(refresh.range.base.as_str(), head_sha);
    assert!(is_worktree_key(refresh.range.head.as_str(), &head_sha));
    assert_eq!(paths(&refresh), vec!["base.log"]);
    let file = &refresh.files[0];
    assert_eq!(file.status, FileStatus::Deleted);
    let lines: Vec<_> = file.hunks.iter().flat_map(|hunk| &hunk.lines).collect();
    let removed: Vec<&str> = lines
        .iter()
        .filter(|line| line.kind == LineKind::Removed)
        .map(|line| line.text.as_str())
        .collect();
    let added: Vec<&str> = lines
        .iter()
        .filter(|line| line.kind == LineKind::Added)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(removed, vec!["base"]);
    assert!(added.is_empty());
}

#[test]
fn split_index_keeps_relative_include_excludes_file_after_ignored_removal() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    let ignored_name = "tracked.quarantine-ignore-fixture";
    write_file(&root, ignored_name, "base\n");
    write_file(&root, "keep.txt", "keep\n");
    let base_sha = commit_all(&root, "base");

    let excludes = temp.path().join("excludes");
    fs::write(&excludes, "*.quarantine-ignore-fixture\n").expect("write excludes");
    let include_file = root.join(".git").join("extra-config");
    run_git(
        &root,
        &[
            "config",
            "--file",
            include_file.to_str().expect("include path"),
            "core.excludesFile",
            excludes.to_str().expect("excludes path"),
        ],
    );
    run_git(
        &root,
        &["config", "--local", "include.path", "extra-config"],
    );
    run_git(&root, &["rm", "--cached", "-q", ignored_name]);
    write_file(&root, ignored_name, "ignored local\n");
    run_git(&root, &["config", "core.splitIndex", "true"]);
    run_git(&root, &["update-index", "--split-index"]);
    assert!(
        fs::read_dir(root.join(".git"))
            .expect("read git dir")
            .filter_map(Result::ok)
            .any(|entry| entry
                .file_name()
                .to_string_lossy()
                .starts_with("sharedindex.")),
        "split index did not create a shared index"
    );

    let git_snapshot = snapshot_tree(&root.join(".git"));
    let git_mtimes = snapshot_mtimes(&root.join(".git"));
    let config_before = fs::read(root.join(".git/config")).expect("read config");
    let file_before = fs::read(root.join(ignored_name)).expect("read ignored file");
    std::thread::sleep(Duration::from_millis(20));

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let refresh = cli.diff(&repo, ws, Snapshot::Refresh).expect("refresh");
    let skip = cli.diff(&repo, ws, Snapshot::Skip).expect("skip");
    assert_eq!(refresh, skip);

    assert_eq!(snapshot_tree(&root.join(".git")), git_snapshot);
    assert_eq!(snapshot_mtimes(&root.join(".git")), git_mtimes);
    assert_eq!(
        fs::read(root.join(".git/config")).expect("read config after"),
        config_before
    );
    assert_eq!(
        fs::read(root.join(ignored_name)).expect("read ignored file after"),
        file_before
    );
    assert_eq!(refresh.range.base.as_str(), base_sha);
    assert!(is_worktree_key(refresh.range.head.as_str(), &base_sha));
    assert_eq!(paths(&refresh), vec![ignored_name]);
    let file = &refresh.files[0];
    assert_eq!(file.status, FileStatus::Deleted);
    let lines: Vec<_> = file.hunks.iter().flat_map(|hunk| &hunk.lines).collect();
    let removed: Vec<&str> = lines
        .iter()
        .filter(|line| line.kind == LineKind::Removed)
        .map(|line| line.text.as_str())
        .collect();
    let added: Vec<&str> = lines
        .iter()
        .filter(|line| line.kind == LineKind::Added)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(removed, vec!["base"]);
    assert!(added.is_empty());
}

#[test]
fn untracked_file_named_dash_is_reported_by_exact_path() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "base\n");
    commit_all(&root, "base");
    write_file(&root, "-", "dash\n");

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let diff = cli.diff(&repo, ws, Snapshot::Skip).expect("diff");

    assert_eq!(paths(&diff), vec!["-"]);
    let file = &diff.files[0];
    assert_eq!(file.status, FileStatus::Added);
    let added: Vec<&str> = file
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Added)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(added, vec!["dash"]);
}

#[test]
fn dirty_identity_hashes_the_patch_and_returns_to_head_when_clean() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "base\n");
    let base_sha = commit_all(&root, "base");

    run_git(&root, &["switch", "-q", "-c", "feature"]);
    write_file(&root, "feature.txt", "feature\n");
    let head_sha = commit_all(&root, "feature");
    write_file(&root, "base.txt", "changed\n");

    let raw_patch = run_git_like_cli(
        &root,
        &[
            "-c",
            "core.quotepath=true",
            "-c",
            "diff.noprefix=false",
            "-c",
            "diff.mnemonicPrefix=false",
            "-c",
            "diff.renames=true",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--find-renames",
            base_sha.as_str(),
            "--",
        ],
    );
    let expected_key = format!(
        "worktree:{head_sha}:{:016x}",
        fnv1a_64(raw_patch.as_bytes())
    );

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);

    let dirty = cli.diff(&repo, ws, Snapshot::Skip).expect("dirty diff");
    assert_eq!(dirty.range.base.as_str(), base_sha);
    assert_eq!(dirty.range.head.as_str(), expected_key);

    write_file(&root, "base.txt", "changed again\n");
    let changed = cli
        .diff(&repo, ws, Snapshot::Refresh)
        .expect("changed diff");
    assert!(is_worktree_key(changed.range.head.as_str(), &head_sha));
    assert_ne!(changed.range.head.as_str(), expected_key);

    write_file(&root, "base.txt", "base\n");
    let clean = cli.diff(&repo, ws, Snapshot::Refresh).expect("clean diff");
    assert_eq!(clean.range.base.as_str(), base_sha);
    assert_eq!(clean.range.head.as_str(), head_sha);
}

#[test]
fn unborn_branch_uses_empty_tree_and_synthetic_identity() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "staged.txt", "staged\n");
    run_git(&root, &["add", "staged.txt"]);
    write_file(&root, "untracked.txt", "untracked\n");

    let empty_tree = run_git(&root, &["hash-object", "-t", "tree", "--stdin"])
        .trim()
        .to_string();

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    assert_eq!(workspaces.len(), 1);
    let ws = &workspaces[0];
    assert_eq!(ws.name, "default");
    assert!(ws.is_default);
    assert_eq!(ws.head.commit.as_str(), "unborn");
    assert_eq!(ws.head.change.as_str(), "unborn");
    assert_eq!(ws.head.description, "main");

    let refresh = cli.diff(&repo, ws, Snapshot::Refresh).expect("refresh");
    let skip = cli.diff(&repo, ws, Snapshot::Skip).expect("skip");
    assert_eq!(refresh, skip);
    assert_eq!(refresh.range.base.as_str(), empty_tree);
    assert!(
        is_unborn_worktree_key(refresh.range.head.as_str()),
        "unexpected head identity {}",
        refresh.range.head
    );
    let actual: BTreeSet<&str> = paths(&refresh).into_iter().collect();
    assert_eq!(actual, BTreeSet::from(["staged.txt", "untracked.txt"]));
    assert_eq!(refresh.files.len(), 2);
}

#[test]
fn trunk_follows_remote_head_then_main_then_master_then_head() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "c0\n");
    let c0 = commit_all(&root, "c0");
    write_file(&root, "c1.txt", "c1\n");
    let c1 = commit_all(&root, "c1");

    run_git(&root, &["switch", "-q", "-c", "feature"]);
    write_file(&root, "feature.txt", "feature\n");
    let feature_sha = commit_all(&root, "feature");
    run_git(&root, &["switch", "-q", "main"]);
    let feature_path = temp.path().join("feature");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            feature_path.to_str().expect("path"),
            "feature",
        ],
    );

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &feature_path);

    run_git(
        &root,
        &["update-ref", "refs/remotes/origin/main", c0.as_str()],
    );
    run_git(
        &root,
        &["update-ref", "refs/remotes/origin/other", c1.as_str()],
    );
    run_git(&root, &["update-ref", "refs/heads/master", c0.as_str()]);

    let from_origin_main = cli.diff(&repo, ws, Snapshot::Skip).expect("origin main");
    assert_eq!(from_origin_main.range.base.as_str(), c0);

    run_git(
        &root,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/other",
        ],
    );
    let from_origin_head = cli.diff(&repo, ws, Snapshot::Skip).expect("origin head");
    assert_eq!(from_origin_head.range.base.as_str(), c1);

    run_git(&root, &["symbolic-ref", "-d", "refs/remotes/origin/HEAD"]);
    run_git(&root, &["update-ref", "-d", "refs/remotes/origin/main"]);
    let from_local_main = cli.diff(&repo, ws, Snapshot::Skip).expect("local main");
    assert_eq!(from_local_main.range.base.as_str(), c1);

    run_git(&root, &["checkout", "-q", "--detach", c1.as_str()]);
    run_git(&root, &["update-ref", "-d", "refs/heads/main"]);
    let from_local_master = cli.diff(&repo, ws, Snapshot::Skip).expect("local master");
    assert_eq!(from_local_master.range.base.as_str(), c0);

    run_git(
        &root,
        &["update-ref", "refs/remotes/origin/master", c1.as_str()],
    );
    let from_origin_master = cli.diff(&repo, ws, Snapshot::Skip).expect("origin master");
    assert_eq!(from_origin_master.range.base.as_str(), c1);

    run_git(&root, &["update-ref", "-d", "refs/remotes/origin/master"]);
    run_git(&root, &["update-ref", "-d", "refs/heads/master"]);
    let without_trunk = cli.diff(&repo, ws, Snapshot::Skip).expect("no trunk");
    assert_eq!(without_trunk.range.base.as_str(), feature_sha);
    assert!(without_trunk.files.is_empty());
}

#[test]
fn context_reads_the_original_blob_after_a_worktree_edit() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    let root = init_repo(&temp, "context", "main");
    let name = "src/literal [1].rs";
    write_file(&root, name, "original\n");
    commit_all(&root, "base");
    write_file(&root, name, "reviewed\n");
    let git = GitCli::new();
    let repo = git.repo(&root).expect("repo");
    let workspaces = git.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let diff = git.diff(&repo, ws, Snapshot::Skip).expect("diff");
    write_file(&root, name, "later\n");
    let before = snapshot_tree(&root);
    assert_eq!(
        git.file_at(ws, &diff.range.base, &diff.files[0].path)
            .expect("base"),
        "original\n"
    );
    assert_eq!(snapshot_tree(&root), before);
}

#[test]
fn historical_and_worktree_ranges_are_read_only_and_keep_snapshot_identity() {
    use reviu_core::domain::workspace::CommitId;
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    write_file(&root, "base.txt", "original\n");
    let base = CommitId::new(commit_all(&root, "base"));
    run_git(&root, &["checkout", "-q", "-b", "feature"]);
    write_file(&root, "task.txt", "first\n");
    let reviewed = CommitId::new(commit_all(&root, "first · «review»"));
    write_file(&root, "task.txt", "second\n");
    let latest = CommitId::new(commit_all(&root, "second"));
    write_file(&root, "local.txt", "untracked\n");
    write_file(&root, "staged.txt", "staged\n");
    run_git(&root, &["add", "staged.txt"]);
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let before = snapshot_tree(&root);
    let history = cli.list_revisions(ws).expect("revision list");
    assert_eq!(history.len(), 3);
    assert_eq!(history[0].commit, latest);
    assert_eq!(history[1].commit, reviewed);
    assert_eq!(history[1].description, "first · «review»");
    assert_eq!(history[2].commit, base);
    assert_eq!(history[0].parents, std::slice::from_ref(&reviewed));
    assert_eq!(history[1].parents, std::slice::from_ref(&base));
    assert!(history[2].parents.is_empty());
    let fixed = cli
        .compare(&repo, ws, &reviewed, Some(&latest), Snapshot::Refresh)
        .expect("fixed range");
    assert_eq!(paths(&fixed), ["task.txt"]);
    assert_eq!(fixed.range.base, reviewed);
    assert_eq!(fixed.range.head, latest);
    assert_eq!(
        cli.file_at(ws, &fixed.range.base, &fixed.files[0].path)
            .expect("base blob"),
        "first\n"
    );
    let task = cli.diff(&repo, ws, Snapshot::Refresh).expect("task");
    let local = cli
        .compare(&repo, ws, &latest, None, Snapshot::Refresh)
        .expect("working copy");
    assert_eq!(paths(&local), ["local.txt", "staged.txt"]);
    assert_eq!(local.range.base, latest);
    assert!(local.range.head.as_str().starts_with("worktree:"));
    assert_eq!(local.range.head, task.range.head);
    for unavailable in ["--stat", "HEAD", task.range.head.as_str()] {
        let missing = CommitId::new(unavailable);
        assert!(
            cli.compare(&repo, ws, &missing, None, Snapshot::Skip)
                .is_err()
        );
        assert!(
            cli.compare(&repo, ws, &base, Some(&missing), Snapshot::Skip)
                .is_err()
        );
    }
    assert_eq!(before, snapshot_tree(&root));
}

#[test]
fn patch_reads_preserve_blank_context_with_suppression_configured() {
    use reviu_core::domain::workspace::CommitId;
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "task.txt", "before\n\nunchanged\n");
    let base = CommitId::new(commit_all(&root, "base"));
    run_git(&root, &["switch", "-q", "-c", "feature"]);
    write_file(&root, "task.txt", "after\n\nunchanged\n");
    let head = CommitId::new(commit_all(&root, "change"));
    run_git(&root, &["config", "diff.suppressBlankEmpty", "true"]);

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let workspace = find_workspace(&workspaces, &root);
    let task = cli.diff(&repo, workspace, Snapshot::Skip).expect("task");
    let fixed = cli
        .compare(&repo, workspace, &base, Some(&head), Snapshot::Skip)
        .expect("fixed comparison");
    assert_eq!(task, fixed);
    assert!(matches!(task.files.as_slice(), [file]
        if file.hunks[0].lines.iter().any(|line| line.kind == LineKind::Context
            && line.text.as_str().is_empty() && line.old_no == Some(2) && line.new_no == Some(2))));
}

#[test]
fn historical_ranges_ignore_worktree_attributes_and_disambiguate_head_paths() {
    use reviu_core::domain::workspace::CommitId;
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    write_file(&root, "task.txt", "original\n");
    let base = CommitId::new(commit_all(&root, "base"));
    write_file(&root, "task.txt", "changed\n");
    let latest = CommitId::new(commit_all(&root, "change"));
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let read = || {
        cli.compare(&repo, ws, &base, Some(&latest), Snapshot::Skip)
            .expect("range")
    };
    let before = read();
    write_file(&root, ".gitattributes", "task.txt -diff\n");
    write_file(&root, latest.as_str(), "untracked\n");
    assert_eq!(cli.list_revisions(ws).expect("list")[0].commit, latest);
    assert_eq!(read(), before);
}

#[test]
fn worktree_range_reads_crlf_and_dirty_gitlinks_without_staging_them() {
    use reviu_core::domain::workspace::CommitId;
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    let sub = init_repo(&temp, "sub", "main");
    write_file(&sub, "inside.txt", "original\n");
    commit_all(&sub, "first");
    run_git(
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            "../sub",
            "nested",
        ],
    );
    write_file(&root, ".gitattributes", "task.txt text eol=lf\n");
    write_file(&root, "task.txt", "before\n");
    commit_all(&root, "base");
    run_git(&root, &["checkout", "-q", "-b", "feature"]);
    write_file(&root, "other.txt", "feature\n");
    let latest = CommitId::new(commit_all(&root, "change"));
    run_git(&root, &["config", "core.safecrlf", "true"]);
    run_git(&root, &["config", "diff.submodule", "diff"]);
    run_git(&root, &["config", "diff.ignoreSubmodules", "none"]);
    write_file(&root, "nested/inside.txt", "edited\n");
    write_file(&root, "task.txt", "after\r\n");
    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let before = snapshot_tree(&root);
    let diff = cli
        .compare(&repo, ws, &latest, None, Snapshot::Skip)
        .expect("range");
    assert_eq!(paths(&diff), ["nested", "task.txt"]);
    let texts: Vec<_> = diff.files[1].hunks[0]
        .lines
        .iter()
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(
        texts,
        ["before", "after"],
        "eol=lf reads the line without its CR"
    );
    assert!(diff.range.head.as_str().starts_with("worktree:"));
    assert_eq!(before, snapshot_tree(&root));
}

#[test]
fn dirty_range_falls_back_to_index_attributes_when_deleted_on_disk() {
    use reviu_core::domain::workspace::CommitId;
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, ".gitattributes", "*.txt -diff\n");
    write_file(&root, "task.txt", "before\n");
    let old = CommitId::new(commit_all(&root, "binary"));
    write_file(&root, ".gitattributes", "*.txt diff\n");
    commit_all(&root, "text");
    fs::remove_file(root.join(".gitattributes")).expect("remove attributes");
    write_file(&root, "task.txt", "after\n");
    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let diff = cli
        .compare(&repo, ws, &old, None, Snapshot::Skip)
        .expect("range");
    assert_eq!(paths(&diff), [".gitattributes", "task.txt"]);
    assert!(!diff.files[1].hunks.is_empty());
}

#[test]
fn stack_graph_includes_middle_and_descendants_without_unrelated_or_remote() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "base\n");
    let base_sha = commit_all(&root, "base");

    run_git(&root, &["switch", "-q", "-c", "middle"]);
    write_file(&root, "middle.txt", "middle\n");
    let middle_sha = commit_all(&root, "middle commit");

    run_git(&root, &["switch", "-q", "-c", "next"]);
    write_file(&root, "next.txt", "next\n");
    let next_sha = commit_all(&root, "next commit");

    run_git(&root, &["switch", "-q", "-c", "temp-remote"]);
    write_file(&root, "remote.txt", "remote\n");
    let remote_sha = commit_all(&root, "remote only");
    run_git(&root, &["switch", "-q", "middle"]);
    run_git(&root, &["branch", "-D", "temp-remote"]);
    run_git(
        &root,
        &[
            "update-ref",
            "refs/remotes/origin/temp-remote",
            remote_sha.as_str(),
        ],
    );
    run_git(
        &root,
        &["update-ref", "refs/remotes/origin/next", next_sha.as_str()],
    );

    run_git(&root, &["switch", "-q", "-c", "unrelated", "main"]);
    write_file(&root, "unrelated.txt", "unrelated\n");
    let unrelated_sha = commit_all(&root, "unrelated commit");
    run_git(&root, &["switch", "-q", "middle"]);

    let later = temp.path().join("later");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            later.to_str().expect("later path"),
            "next",
        ],
    );
    let side = temp.path().join("side");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            side.to_str().expect("side path"),
            "unrelated",
        ],
    );

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let graph = cli
        .stack_graph(ws)
        .expect("stack graph")
        .expect("stack graph result");

    assert_eq!(graph.base.as_str(), base_sha);
    assert_eq!(graph.base_name, "main");
    assert_eq!(graph.head.as_str(), middle_sha);
    let commits: BTreeSet<&str> = graph
        .nodes
        .iter()
        .map(|node| node.commit.as_str())
        .collect();
    assert_eq!(
        commits,
        BTreeSet::from([middle_sha.as_str(), next_sha.as_str()])
    );
    assert!(
        graph
            .nodes
            .iter()
            .all(|node| node.commit.as_str() != unrelated_sha.as_str())
    );
    assert!(
        graph
            .nodes
            .iter()
            .all(|node| node.commit.as_str() != remote_sha.as_str())
    );

    let middle = graph
        .nodes
        .iter()
        .find(|node| node.commit.as_str() == middle_sha)
        .expect("middle node");
    assert_eq!(
        middle
            .parents
            .iter()
            .map(|parent| parent.as_str())
            .collect::<Vec<_>>(),
        vec![base_sha.as_str()]
    );
    assert_eq!(middle.description, "middle commit");
    assert_eq!(middle.refs, vec!["middle"]);
    assert_eq!(middle.workspaces, vec!["default"]);
    assert!(!middle.empty);

    let next = graph
        .nodes
        .iter()
        .find(|node| node.commit.as_str() == next_sha)
        .expect("next node");
    assert_eq!(
        next.parents
            .iter()
            .map(|parent| parent.as_str())
            .collect::<Vec<_>>(),
        vec![middle_sha.as_str()]
    );
    assert_eq!(next.description, "next commit");
    assert_eq!(next.refs, vec!["next"]);
    assert_eq!(next.workspaces, vec!["later"]);
    assert!(!next.empty);
}

#[test]
fn stack_graph_uses_real_head_and_leaves_repository_untouched() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "base\n");
    let base_sha = commit_all(&root, "base");

    run_git(&root, &["switch", "-q", "-c", "feature"]);
    write_file(&root, "feature.txt", "feature\n");
    let feature_sha = commit_all(&root, "feature commit");
    write_file(&root, "base.txt", "dirty\n");
    write_file(&root, "untracked.txt", "untracked\n");

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let git_snapshot = snapshot_tree(&root.join(".git"));
    let git_mtimes = snapshot_mtimes(&root.join(".git"));
    std::thread::sleep(Duration::from_millis(20));

    let graph = cli
        .stack_graph(ws)
        .expect("stack graph")
        .expect("stack graph result");
    assert_eq!(graph.base.as_str(), base_sha);
    assert_eq!(graph.base_name, "main");
    assert_eq!(graph.head.as_str(), feature_sha);
    assert!(!graph.head.as_str().starts_with("worktree:"));
    assert_eq!(graph.nodes.len(), 1);
    assert_eq!(graph.nodes[0].commit.as_str(), feature_sha);
    assert_eq!(graph.nodes[0].description, "feature commit");
    assert_eq!(graph.nodes[0].refs, vec!["feature"]);
    assert_eq!(graph.nodes[0].workspaces, vec!["default"]);
    assert_eq!(snapshot_tree(&root.join(".git")), git_snapshot);
    assert_eq!(snapshot_mtimes(&root.join(".git")), git_mtimes);
}

#[test]
fn stack_graph_is_none_for_trunk_and_unborn_workspace() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "base\n");
    let base_sha = commit_all(&root, "base");

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    assert!(cli.stack_graph(ws).expect("trunk stack").is_none());
    run_git(&root, &["switch", "-q", "--detach", base_sha.as_str()]);
    let workspaces = cli.workspaces(&repo).expect("detached workspaces");
    let detached = find_workspace(&workspaces, &root);
    assert!(cli.stack_graph(detached).expect("detached stack").is_none());

    let unborn_temp = tempfile::tempdir().expect("unborn temp dir");
    let unborn_root = init_repo(&unborn_temp, "unborn", "main");
    let repo = cli.repo(&unborn_root).expect("unborn repo");
    let workspaces = cli.workspaces(&repo).expect("unborn workspaces");
    let ws = &workspaces[0];
    assert!(cli.stack_graph(ws).expect("unborn stack").is_none());
}

#[test]
fn detached_worktree_tip_is_available_above_the_current_branch() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base", "base");
    commit_all(&root, "base");
    run_git(&root, &["switch", "-c", "first"]);
    write_file(&root, "one", "first");
    let first = commit_all(&root, "first");
    let later = temp.path().join("later");
    run_git(
        &root,
        &["worktree", "add", "--detach", later.to_str().expect("path")],
    );
    write_file(&later, "two", "second");
    let second = commit_all(&later, "second");
    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let graph = cli
        .stack_graph(find_workspace(&workspaces, &root))
        .expect("graph")
        .expect("history");
    let stack = reviu_core::app::stack::Stack::from_graph(graph).expect("stack");
    assert_eq!(stack.current, 1);
    assert_eq!(stack.levels[2].label, "later");
    let (from, to) = stack.suggested_range(2);
    assert_eq!(from.as_str(), first);
    assert_eq!(to.expect("fixed tip").as_str(), second);
}

#[test]
fn unrelated_history_does_not_spend_the_stack_budget() {
    use std::io::Write;
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base", "base");
    let base = commit_all(&root, "base");
    run_git(&root, &["switch", "-c", "first"]);
    write_file(&root, "one", "first");
    commit_all(&root, "first");
    run_git(&root, &["switch", "-c", "second"]);
    write_file(&root, "two", "second");
    commit_all(&root, "second");
    let mut import = Command::new("git")
        .current_dir(&root)
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("start fast-import");
    let mut stream = import.stdin.take().expect("import stdin");
    for i in 0..4100 {
        writeln!(
            stream,
            "commit refs/heads/other\ncommitter Test <test@example.test> {} +0000\ndata 2\nok",
            1_700_000_000 + i
        )
        .expect("commit");
        if i == 0 {
            writeln!(stream, "from {base}").expect("parent");
        }
        writeln!(stream).expect("separator");
    }
    drop(stream);
    assert!(import.wait().expect("import").success());
    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let graph = cli
        .stack_graph(find_workspace(&workspaces, &root))
        .expect("graph")
        .expect("stack");
    assert_eq!(graph.nodes.len(), 2);
}

#[cfg(unix)]
#[test]
fn worktree_references_read_link_text_without_reading_outside_files() {
    use reviu_core::domain::workspace::RepoPath;
    use std::os::unix::fs::symlink;
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "note.txt", "base\n");
    commit_all(&root, "base");
    write_file(
        temp.path(),
        "outside/private.txt",
        "not part of the checkout\n",
    );
    symlink("../outside/private.txt", root.join("link.txt")).unwrap();
    symlink("../outside", root.join("linked-dir")).unwrap();
    let cli = GitCli::new();
    let repo = cli.repo(&root).unwrap();
    let workspaces = cli.workspaces(&repo).unwrap();
    let ws = find_workspace(&workspaces, &root);
    let head = cli.diff(&repo, ws, Snapshot::Skip).unwrap().range.head;

    assert_eq!(
        cli.file_at(ws, &head, &RepoPath::new("link.txt")).unwrap(),
        "../outside/private.txt"
    );
    assert!(
        cli.file_at(ws, &head, &RepoPath::new("linked-dir/private.txt"))
            .is_err()
    );
}

#[test]
fn file_at_reads_dirty_worktree_head_while_identity_matches() {
    use reviu_core::domain::workspace::RepoPath;
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "src/note.txt", "base\n");
    commit_all(&root, "base");
    write_file(&root, "src/note.txt", "local edit\n");
    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, &root);
    let dirty = cli.diff(&repo, ws, Snapshot::Skip).expect("dirty diff");
    assert!(dirty.range.head.as_str().starts_with("worktree:"));
    let path = RepoPath::new("src/note.txt");
    assert_eq!(
        cli.file_at(ws, &dirty.range.head, &path)
            .expect("working file"),
        "local edit\n"
    );

    write_file(&root, "src/note.txt", "changed again\n");
    assert!(
        cli.file_at(ws, &dirty.range.head, &path).is_err(),
        "stale worktree identity must not read the working file"
    );
    let after = cli.diff(&repo, ws, Snapshot::Skip).expect("later diff");
    assert_ne!(after.range.head, dirty.range.head);
    assert_eq!(
        cli.file_at(ws, &after.range.head, &path)
            .expect("updated working file"),
        "changed again\n"
    );
    assert!(
        cli.file_at(ws, &after.range.head, &RepoPath::new("../outside"))
            .is_err()
    );
}

#[test]
fn workspace_parents_follow_worktree_heads_through_forks_and_chains() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "trunk.txt", "trunk\n");
    commit_all(&root, "trunk");
    let add = |name: &str, from: &str| {
        let path = temp.path().join(name);
        run_git(
            &root,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                name,
                path.to_str().unwrap(),
                from,
            ],
        );
        write_file(&path, &format!("{name}.txt"), name);
        let oid = commit_all(&path, name);
        (path, oid)
    };
    let (_, base) = add("base", "main");
    let (_, middle) = add("middle", "base");
    add("fork-one", "base");
    add("fork-two", "base");
    let (_, child) = add("child", "middle");
    let (top, _) = add("top", "child");
    let (merge, _) = add("merge", "child");
    run_git(
        &merge,
        &["merge", "--no-ff", "-m", "merge fork", "fork-one"],
    );

    let cli = GitCli::new();
    let repo = cli.repo(&root).unwrap();
    let parents = cli.workspace_layout(&repo).unwrap().parents;
    let edges: Vec<_> = parents
        .iter()
        .map(|(name, parent)| (name.as_str(), parent.name.as_str(), parent.tip.as_str()))
        .collect();
    assert_eq!(
        edges,
        [
            ("child", "middle", middle.as_str()),
            ("fork-one", "base", base.as_str()),
            ("fork-two", "base", base.as_str()),
            ("middle", "base", base.as_str()),
            ("top", "child", child.as_str()),
        ]
    );
    let workspaces = cli.workspaces(&repo).unwrap();
    let top = find_workspace(&workspaces, &top);
    let own = cli
        .compare(&repo, top, &parents["top"].tip, None, Snapshot::Skip)
        .unwrap();
    assert_eq!(own.files.len(), 1);
    assert_eq!(own.files[0].path.as_str(), "top.txt");

    std::fs::remove_file(top.path.join("top.txt")).unwrap();
    let workspaces = cli.workspaces(&repo).unwrap();
    assert_eq!(
        find_workspace(&workspaces, &top.path).head.commit,
        top.head.commit
    );
    let dirty = cli
        .compare(&repo, top, &parents["top"].tip, None, Snapshot::Skip)
        .unwrap();
    assert!(
        dirty.files.is_empty(),
        "the dirty checkout matches its parent"
    );

    let same_tip = temp.path().join("same-tip");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            same_tip.to_str().unwrap(),
            "child",
        ],
    );
    let parents = cli.workspace_layout(&repo).unwrap().parents;
    assert!(
        !parents.contains_key("top"),
        "an ambiguous nearest ancestor must not fall through to middle"
    );
}

#[test]
fn stack_graph_includes_fork_siblings_from_the_base_and_a_child() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "base.txt", "base\n");
    let base_sha = commit_all(&root, "base");

    run_git(&root, &["switch", "-q", "-c", "contact-import-layers"]);
    write_file(&root, "layers.txt", "layers\n");
    let layers_sha = commit_all(&root, "contact-import-layers");

    let mut children = Vec::new();
    for (branch, file) in [
        ("contact-dialog-layers", "contact.txt"),
        ("product-dialog-layers", "product.txt"),
        ("first-details-layers", "details.txt"),
    ] {
        run_git(
            &root,
            &["switch", "-q", "-c", branch, "contact-import-layers"],
        );
        write_file(&root, file, branch);
        let commit = commit_all(&root, branch);
        children.push((branch, commit));
        run_git(&root, &["switch", "-q", "contact-import-layers"]);
    }
    let child_path = temp.path().join("child");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            child_path.to_str().expect("child path"),
            "contact-dialog-layers",
        ],
    );

    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let base_ws = find_workspace(&workspaces, &root);
    let child_ws = find_workspace(&workspaces, &child_path);

    for (workspace, head, current, children_order) in [
        (
            base_ws,
            layers_sha.as_str(),
            1,
            [
                "contact-dialog-layers",
                "first-details-layers",
                "product-dialog-layers",
            ],
        ),
        (
            child_ws,
            children[0].1.as_str(),
            4,
            [
                "first-details-layers",
                "product-dialog-layers",
                "contact-dialog-layers",
            ],
        ),
    ] {
        let graph = cli
            .stack_graph(workspace)
            .expect("stack graph")
            .expect("fork graph");
        assert_eq!(graph.base.as_str(), base_sha);
        assert_eq!(graph.base_name, "main");
        assert_eq!(graph.head.as_str(), head);
        let commits: BTreeSet<&str> = graph
            .nodes
            .iter()
            .map(|node| node.commit.as_str())
            .collect();
        assert_eq!(
            commits,
            BTreeSet::from([
                layers_sha.as_str(),
                children[0].1.as_str(),
                children[1].1.as_str(),
                children[2].1.as_str(),
            ])
        );
        let stack = reviu_core::app::stack::Stack::from_graph(graph).expect("fork stack");
        assert_eq!(stack.current, current);
        let labels: Vec<_> = stack
            .levels
            .iter()
            .map(|level| level.label.as_str())
            .collect();
        assert_eq!(
            labels,
            [&["main", "contact-import-layers"], &children_order[..]].concat()
        );
        assert_eq!(stack.levels[1].parent, Some(0));
        for level in &stack.levels[2..] {
            assert_eq!(level.parent, Some(1));
        }
    }
}

#[test]
fn workspace_activity_is_the_heads_committer_time_and_a_missing_head_costs_only_its_own() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "a.txt", "a\n");
    run_git(&root, &["add", "-A"]);
    let commit = Command::new("git")
        .current_dir(&root)
        .env("GIT_AUTHOR_NAME", "Reviu Test")
        .env("GIT_AUTHOR_EMAIL", "reviu@example.test")
        .env("GIT_COMMITTER_NAME", "Reviu Test")
        .env("GIT_COMMITTER_EMAIL", "reviu@example.test")
        .env("GIT_AUTHOR_DATE", "@1600000000 +0000")
        .env("GIT_COMMITTER_DATE", "@1700000000 +0000")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .args(["commit", "-q", "-m", "a"])
        .status()
        .expect("run git");
    assert!(commit.success(), "git commit failed");
    let broken = temp.path().join("broken");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            broken.to_str().expect("path"),
        ],
    );
    // A worktree whose HEAD names a commit the repository no longer has, as wide as the
    // repository's own ids (SHA-1 or SHA-256).
    let width = run_git(&root, &["rev-parse", "HEAD"]).trim().len();
    let missing = "1".repeat(width);
    let admin = run_git(&broken, &["rev-parse", "--absolute-git-dir"]);
    fs::write(
        PathBuf::from(admin.trim()).join("HEAD"),
        format!("{missing}\n"),
    )
    .expect("write HEAD");
    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");

    let workspaces = cli.workspaces(&repo).expect("workspaces");

    assert_eq!(
        find_workspace(&workspaces, &root).active_at,
        Some(1_700_000_000)
    );
    let broken = find_workspace(&workspaces, &broken);
    assert_eq!(broken.head.commit.as_str(), missing.as_str());
    assert_eq!(broken.active_at, None);
}

#[test]
fn workspace_levels_name_the_branches_between_each_workspace_and_its_parent() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "trunk.txt", "trunk\n");
    let trunk = commit_all(&root, "trunk");
    let add = |name: &str, from: &str| {
        let path = temp.path().join(name);
        run_git(
            &root,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                name,
                path.to_str().unwrap(),
                from,
            ],
        );
        write_file(&path, &format!("{name}.txt"), name);
        commit_all(&path, name)
    };
    let a = add("a", "main");
    // Branch `a` stays a bookmark; without its worktree it is no workspace to
    // stack on, just as the jj case has no workspace on `a`.
    run_git(
        &root,
        &[
            "worktree",
            "remove",
            temp.path().join("a").to_str().unwrap(),
        ],
    );
    let b = add("b", "a");
    let c = add("c", "b");

    let cli = GitCli::new();
    let repo = cli.repo(&root).unwrap();
    let layout = cli.workspace_layout(&repo).unwrap();
    let edges: Vec<_> = layout
        .parents
        .iter()
        .map(|(name, parent)| (name.as_str(), parent.name.as_str(), parent.tip.as_str()))
        .collect();
    assert_eq!(edges, [("c", "b", b.as_str())]);
    assert_eq!(
        layout.bookmarks["b"],
        WorkspaceBookmarks {
            base: CommitId::new(&trunk),
            tip: CommitId::new(&b),
            levels: vec![
                BookmarkLevel {
                    commit: CommitId::new(&a),
                    refs: vec!["a".into()],
                },
                BookmarkLevel {
                    commit: CommitId::new(&b),
                    refs: vec!["b".into()],
                },
            ],
        }
    );
    assert_eq!(
        layout.bookmarks["c"],
        WorkspaceBookmarks {
            base: CommitId::new(&b),
            tip: CommitId::new(&c),
            levels: vec![BookmarkLevel {
                commit: CommitId::new(&c),
                refs: vec!["c".into()],
            }],
        }
    );

    run_git(&root, &["switch", "a"]);
    let on_main_checkout = cli.workspace_layout(&repo).unwrap();
    assert_eq!(on_main_checkout.parents, layout.parents);
    assert_eq!(on_main_checkout.bookmarks["b"], layout.bookmarks["b"]);
    assert_eq!(on_main_checkout.bookmarks["default"].tip, CommitId::new(&a));
}

#[test]
fn the_refs_version_moves_with_a_branch_and_not_with_a_read() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = init_repo(&temp, "repo", "main");
    write_file(&root, "trunk.txt", "trunk\n");
    commit_all(&root, "trunk");
    let path = temp.path().join("feature");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            path.to_str().unwrap(),
            "main",
        ],
    );
    write_file(&path, "a.txt", "a\n");
    let a = commit_all(&path, "a");
    write_file(&path, "b.txt", "b\n");
    commit_all(&path, "b");

    let cli = GitCli::new();
    let repo = cli.repo(&root).unwrap();
    let version = || cli.refs_version(&repo).unwrap().expect("git can tell");
    let first = version();
    assert_eq!(version(), first, "reading changes nothing");
    assert_eq!(
        cli.workspace_layout(&repo).unwrap().refs,
        Some(first.clone()),
        "the layout carries the version it was read at"
    );

    // No head moves in any of these.
    run_git(&root, &["branch", "level", &a]);
    let created = version();
    assert_ne!(created, first, "a new branch");
    run_git(&root, &["branch", "-f", "level", "main"]);
    let moved = version();
    assert_ne!(moved, created, "a moved branch");
    run_git(&root, &["branch", "-D", "level"]);
    assert_eq!(version(), first, "deleting it restores the old refs");
}

#[test]
fn branches_and_distance_follow_the_checked_out_branch() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp, "repo", "main");
    let cli = GitCli::new();
    let repo = cli.repo(&root).expect("repo");
    let commit = |text: &str| {
        write_file(&root, "file.txt", text);
        CommitId::new(commit_all(&root, text))
    };
    commit("base");
    let read = |published: &CommitId| {
        let workspaces = cli.workspaces(&repo).expect("workspaces");
        let ws = find_workspace(&workspaces, &root);
        (
            cli.branches(ws).expect("branches"),
            cli.distance(ws, published).expect("distance"),
        )
    };
    let unknown = CommitId::new("1".repeat(40));
    assert_eq!(
        read(&unknown),
        (vec![], Distance::Different),
        "on the trunk"
    );

    run_git(&root, &["checkout", "-q", "-b", "feature"]);
    let published = commit("published");
    run_git(&root, &["branch", "archive"]);
    let feature = vec!["feature".to_string()];
    assert_eq!(read(&published), (feature.clone(), Distance::Same));
    write_file(&root, "file.txt", "local");
    assert_eq!(read(&published), (feature.clone(), Distance::LocalChanges));
    let rewritten = commit("second");
    assert_eq!(read(&published), (feature.clone(), Distance::Ahead(1)));

    run_git(&root, &["checkout", "-q", "main"]);
    write_file(&root, "other.txt", "other");
    commit_all(&root, "on main");
    run_git(&root, &["checkout", "-q", "feature"]);
    run_git(&root, &["merge", "-q", "--no-edit", "main"]);
    assert_eq!(read(&published), (feature.clone(), Distance::Ahead(3)));
    run_git(&root, &["reset", "-q", "--hard", published.as_str()]);
    assert_eq!(read(&rewritten), (feature, Distance::Different));
    run_git(&root, &["checkout", "-q", "--detach"]);
    assert_eq!(read(&published), (vec![], Distance::Same));
}
