use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use reviu_core::domain::diff::{Diff, LineKind};
use reviu_core::domain::workspace::Workspace;
use reviu_core::ports::{PortError, Snapshot, Vcs};
use reviu_jj::JjCli;
use tempfile::TempDir;

struct Fixture {
    _temp: TempDir,
    root: PathBuf,
    second: PathBuf,
    main_commit: String,
}

fn jj_available() -> bool {
    Command::new("jj")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn run_jj(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("jj")
        .current_dir(cwd)
        .args(args)
        .output()
        .expect("run jj");
    assert!(
        output.status.success(),
        "jj {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("jj stdout is utf-8")
}

/// Publishes `main` to a local bare remote, so `trunk()` resolves the way it does in a real
/// repository. A repo-level `jj config set` would write under the user's `~/.config/jj`.
fn publish_main(temp: &Path, root: &Path) {
    let remote = temp.join("origin.git");
    let status = Command::new("git")
        .args(["init", "--bare", "-q"])
        .arg(&remote)
        .status()
        .expect("run git");
    assert!(status.success(), "git init --bare failed");
    run_jj(
        root,
        &[
            "git",
            "remote",
            "add",
            "origin",
            remote.to_str().expect("utf-8 temp path"),
        ],
    );
    run_jj(root, &["git", "push", "--bookmark", "main"]);
}

fn setup() -> Fixture {
    let temp = tempfile::tempdir().expect("temp dir");
    run_jj(temp.path(), &["git", "init", "repo"]);
    let root = temp.path().join("repo");

    fs::write(root.join("base.txt"), "base\n").expect("write base");
    run_jj(&root, &["commit", "-m", "base"]);
    run_jj(&root, &["bookmark", "create", "main", "-r", "@-"]);
    publish_main(temp.path(), &root);
    run_jj(&root, &["new", "main"]);
    fs::write(root.join("task.txt"), "task\n").expect("write task");
    run_jj(
        &root,
        &["describe", "-m", r#"task with "quotes" and spaces"#],
    );
    let main_commit = run_jj(
        &root,
        &["log", "-r", "main", "--no-graph", "-T", "commit_id"],
    )
    .trim()
    .to_string();

    let second = temp.path().join("second");
    run_jj(
        &root,
        &[
            "workspace",
            "add",
            "--name",
            "second",
            second.to_str().expect("second path"),
        ],
    );

    Fixture {
        _temp: temp,
        root,
        second,
        main_commit,
    }
}

fn find_workspace<'a>(workspaces: &'a [Workspace], name: &str) -> &'a Workspace {
    workspaces
        .iter()
        .find(|workspace| workspace.name == name)
        .unwrap_or_else(|| panic!("missing workspace {name}"))
}

fn paths(diff: &Diff) -> Vec<&str> {
    diff.files.iter().map(|file| file.path.as_str()).collect()
}

#[test]
fn repo_identity_is_shared_by_workspaces_and_subdirectories() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let cli = JjCli::new();

    let from_main = cli.repo(&fixture.root).expect("repo from main");
    let from_second = cli.repo(&fixture.second).expect("repo from second");
    let nested = fixture.root.join("nested").join("deeper");
    fs::create_dir_all(&nested).expect("create nested");
    let from_subdir = cli.repo(&nested).expect("repo from subdirectory");

    assert_eq!(from_main, from_second);
    assert_eq!(from_main, from_subdir);
    assert_eq!(
        from_main.root,
        fs::canonicalize(&fixture.root).expect("canonical main")
    );
    assert_eq!(from_main.name, "repo");
}

#[test]
fn plain_directory_is_not_a_repo() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let cli = JjCli::new();

    let error = cli.repo(temp.path()).expect_err("directory is not a repo");
    match error {
        PortError::NotARepo(path) => assert_eq!(path, temp.path()),
        other => panic!("expected NotARepo, got {other:?}"),
    }
}

#[test]
fn workspaces_lists_both_with_paths_and_heads_without_snapshotting() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).expect("repo");

    let workspaces = cli.workspaces(&repo).expect("workspaces");
    assert_eq!(workspaces.len(), 2);

    let default = find_workspace(&workspaces, "default");
    assert!(default.is_default);
    assert_eq!(
        default.path,
        fs::canonicalize(&fixture.root).expect("canonical main")
    );
    assert_eq!(default.head.description, r#"task with "quotes" and spaces"#);
    assert_eq!(default.head.commit.as_str().len(), 40);
    assert!(!default.head.change.as_str().is_empty());

    let second = find_workspace(&workspaces, "second");
    assert!(!second.is_default);
    assert_eq!(
        second.path,
        fs::canonicalize(&fixture.second).expect("canonical second")
    );
    assert_eq!(second.head.description, "");
    assert_eq!(second.head.commit.as_str().len(), 40);
    assert!(!second.head.change.as_str().is_empty());
    assert_ne!(default.head.commit, second.head.commit);

    let before = default.head.commit.clone();
    fs::write(fixture.root.join("unrecorded.txt"), "later\n").expect("write unrecorded");
    let after = cli.workspaces(&repo).expect("workspaces again");
    let default_after = find_workspace(&after, "default");
    assert_eq!(default_after.head.commit, before);
}

#[test]
fn diff_refresh_snapshots_unrecorded_changes() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let default = find_workspace(&workspaces, "default").clone();

    fs::write(fixture.root.join("task.txt"), "task changed on disk\n").expect("edit task");
    fs::write(fixture.root.join("unrecorded.txt"), "new file\n").expect("write unrecorded");

    let diff = cli
        .diff(&repo, &default, Snapshot::Refresh)
        .expect("refresh diff");
    let paths = paths(&diff);
    assert!(paths.contains(&"task.txt"));
    assert!(paths.contains(&"unrecorded.txt"));
    assert!(!paths.contains(&"base.txt"));
    assert_eq!(diff.range.base.as_str(), fixture.main_commit);
    assert_ne!(diff.range.head, default.head.commit);

    let task = diff
        .files
        .iter()
        .find(|file| file.path.as_str() == "task.txt")
        .expect("task diff");
    assert!(
        task.hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .any(|line| { line.kind == LineKind::Added && line.text == "task changed on disk" })
    );
}

#[test]
fn diff_skip_does_not_snapshot_unrecorded_changes() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let default = find_workspace(&workspaces, "default").clone();

    fs::write(fixture.root.join("unrecorded.txt"), "new file\n").expect("write unrecorded");
    let _ = cli.workspaces(&repo).expect("list should not snapshot");

    let diff = cli
        .diff(&repo, &default, Snapshot::Skip)
        .expect("skip diff");
    let paths = paths(&diff);
    assert!(!paths.contains(&"unrecorded.txt"));
    assert!(paths.contains(&"task.txt"));
    assert!(!paths.contains(&"base.txt"));
    assert_eq!(diff.range.head, default.head.commit);
    assert_eq!(diff.range.base.as_str(), fixture.main_commit);
}

#[test]
fn diff_is_empty_for_a_workspace_on_main() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let second = find_workspace(&workspaces, "second");

    let diff = cli
        .diff(&repo, second, Snapshot::Skip)
        .expect("diff on main");
    assert!(diff.files.is_empty());
    assert_eq!(diff.range.base.as_str(), fixture.main_commit);
}

#[test]
fn context_reads_the_original_file_without_snapshotting() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let jj = JjCli::new();
    let repo = jj.repo(&fixture.root).expect("repo");
    let workspaces = jj.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, "default");
    let diff = jj.diff(&repo, ws, Snapshot::Skip).expect("diff");
    fs::write(fixture.root.join("base.txt"), "later\n").expect("write later version");
    let path = reviu_core::domain::workspace::RepoPath::new("base.txt");
    assert_eq!(
        jj.file_at(ws, &diff.range.base, &path).expect("base"),
        "base\n"
    );
    assert_eq!(jj.diff(&repo, ws, Snapshot::Skip).expect("unchanged"), diff);
}

#[test]
fn context_treats_fileset_operators_and_quotes_as_literal_path_characters() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let names = ["config(dev).rs", "task.txt | base.txt", r#"a"b\c.txt"#];
    for name in names {
        fs::write(fixture.root.join(name), name).expect("write fixture");
    }
    run_jj(&fixture.root, &["commit", "-m", "literal paths"]);
    let jj = JjCli::new();
    let repo = jj.repo(&fixture.root).expect("repo");
    let workspaces = jj.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, "default");
    for name in names {
        let path = reviu_core::domain::workspace::RepoPath::new(name);
        assert_eq!(jj.file_at(ws, &ws.head.commit, &path).expect("file"), name);
    }
}

#[test]
fn historical_range_uses_only_listed_commits_and_skip_does_not_snapshot() {
    use reviu_core::domain::workspace::CommitId;
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, "default");
    let base = CommitId::new(fixture.main_commit);
    fs::write(fixture.root.join("local.txt"), "unsnapped\n").expect("write local");
    let history = cli.list_revisions(ws).expect("revision list");
    assert_eq!(history[0].commit, ws.head.commit);
    assert_eq!(history[0].description, r#"task with "quotes" and spaces"#);
    assert!(history.iter().any(|rev| rev.commit == base));
    let fixed = cli
        .compare(&repo, ws, &base, Some(&ws.head.commit), Snapshot::Refresh)
        .expect("immutable");
    assert_eq!(paths(&fixed), ["task.txt"]);
    assert_eq!(fixed.range.base, base);
    assert_eq!(fixed.range.head, ws.head.commit);
    let skipped = cli
        .compare(&repo, ws, &base, None, Snapshot::Skip)
        .expect("no snapshot");
    assert_eq!(skipped, fixed);
    let refreshed = cli
        .compare(&repo, ws, &base, None, Snapshot::Refresh)
        .expect("updated range");
    assert_eq!(paths(&refreshed), ["local.txt", "task.txt"]);
    assert_ne!(refreshed.range.head, fixed.range.head);
    for expression in ["@", "all()", "--help"] {
        let bad = CommitId::new(expression);
        assert!(cli.compare(&repo, ws, &bad, None, Snapshot::Skip).is_err());
        assert!(
            cli.compare(&repo, ws, &base, Some(&bad), Snapshot::Skip)
                .is_err()
        );
    }
}
