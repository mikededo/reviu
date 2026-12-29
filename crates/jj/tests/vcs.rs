use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use reviu_core::domain::diff::{Diff, FileStatus, LineKind, fnv1a_64};
use reviu_core::domain::files::FileContent;
use reviu_core::domain::review::{SeenMark, WorkspaceReview};
use reviu_core::domain::workspace::{
    BookmarkLevel, CommitId, RepoPath, Workspace, WorkspaceBookmarks, WorkspaceKind,
};
use reviu_core::ports::{DiffTarget, PortError, Snapshot, Vcs};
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
        .env("JJ_USER", "Reviu Test")
        .env("JJ_EMAIL", "reviu@example.test")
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

/// Runs jj with its clock fixed, so a commit's author and committer times can differ.
fn run_jj_at(cwd: &Path, timestamp: &str, args: &[&str]) {
    let output = Command::new("jj")
        .current_dir(cwd)
        .env("JJ_USER", "Reviu Test")
        .env("JJ_EMAIL", "reviu@example.test")
        .env("JJ_TIMESTAMP", timestamp)
        .args(args)
        .output()
        .expect("run jj");
    assert!(
        output.status.success(),
        "jj {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn commit_with_file(root: &Path, file: &str, content: &str, description: &str) -> String {
    fs::write(root.join(file), content).expect("write fixture file");
    run_jj(root, &["describe", "-m", description]);
    run_jj(root, &["log", "-r", "@", "--no-graph", "-T", "commit_id"])
        .trim()
        .to_string()
}

fn add_workspace(from: &Path, path: &Path, name: &str, rev: &str) {
    run_jj(
        from,
        &[
            "workspace",
            "add",
            "--name",
            name,
            "-r",
            rev,
            path.to_str().unwrap(),
        ],
    );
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
fn loose_bookmark_listing_selects_local_heads_outside_trunk_and_checkout_history() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let root = &fixture.root;
    run_jj(
        &fixture.second,
        &["bookmark", "create", "in-checkout", "-r", "@"],
    );
    run_jj(&fixture.second, &["new"]);
    run_jj(root, &["bookmark", "create", "in-trunk", "-r", "main"]);
    run_jj(root, &["new", "main"]);
    fs::write(root.join("trunk.txt"), "trunk advanced\n").unwrap();
    run_jj(root, &["commit", "-m", "advance trunk"]);
    run_jj(root, &["bookmark", "set", "main", "-r", "@-"]);
    run_jj(root, &["git", "push", "--bookmark", "main"]);
    run_jj(root, &["new", "main"]);
    commit_with_file(root, "first.txt", "first\n", "first level");
    run_jj(root, &["bookmark", "create", "first"]);
    run_jj(root, &["new"]);
    let head = commit_with_file(root, "next.txt", "next\n", "next level");
    run_jj(root, &["bookmark", "create", "team/head", "z-alias"]);
    run_jj(root, &["new", "main"]);
    commit_with_file(root, "collision.txt", "collision\n", "colliding name");
    run_jj(root, &["bookmark", "create", "second"]);
    run_jj(root, &["new", "main"]);
    commit_with_file(root, "sibling.txt", "sibling\n", "sibling");
    run_jj(root, &["bookmark", "create", "sibling"]);
    run_jj(root, &["new", "main"]);

    let cli = JjCli::new();
    let repo = cli.repo(root).expect("repo");
    let listed = cli.workspaces(&repo).expect("list");
    let loose: Vec<_> = listed
        .iter()
        .filter(|ws| ws.kind == WorkspaceKind::Bookmark)
        .collect();
    assert_eq!(
        loose.iter().map(|ws| ws.name.as_str()).collect::<Vec<_>>(),
        ["sibling", "team/head"]
    );
    let chain = loose[1];
    assert_eq!(chain.head.commit.as_str(), head);
    assert_eq!(chain.path, repo.root);
    assert!(!chain.is_default);
    assert!(chain.active_at.is_some());
    assert_eq!(
        find_workspace(&listed, "second").kind,
        WorkspaceKind::Checkout
    );

    let layout = cli.workspace_layout(&repo).expect("layout");
    assert!(layout.parents.is_empty());
    assert_eq!(
        layout.bookmarks["team/head"]
            .levels
            .iter()
            .map(|level| level.refs.as_slice())
            .collect::<Vec<_>>(),
        [
            vec!["first".to_string()],
            vec!["team/head".to_string(), "z-alias".to_string()]
        ],
    );
    let stack = cli
        .stack_with_known(chain, &listed)
        .expect("stack")
        .expect("chain");
    assert_eq!(stack.head, chain.head.commit);
    assert!(stack.nodes.iter().all(|node| node.workspaces.is_empty()));
}

#[test]
fn bookmark_reads_keep_the_commit_range_and_tree_when_the_checkout_changes() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let root = &fixture.root;
    run_jj(root, &["new", "main"]);
    let head = commit_with_file(root, "review.txt", "bookmark content\n", "");
    run_jj(root, &["bookmark", "create", "loose"]);
    run_jj(root, &["new", "main"]);

    let cli = JjCli::new();
    let repo = cli.repo(root).expect("repo");
    let listed = cli.workspaces(&repo).expect("list");
    let bookmark = find_workspace(&listed, "loose");
    let checkout = find_workspace(&listed, "default");
    let initial = cli
        .diff(&repo, bookmark, Snapshot::Skip)
        .expect("task diff");
    assert_eq!(initial.range.base.as_str(), fixture.main_commit);
    assert_eq!(initial.range.head.as_str(), head);
    assert_eq!(paths(&initial), ["review.txt"]);

    fs::write(root.join("review.txt"), "checkout content\n").expect("edit checkout");
    fs::write(root.join("checkout-only.txt"), "checkout only\n").expect("edit checkout");
    assert_eq!(
        cli.diff(&repo, bookmark, Snapshot::Refresh).unwrap(),
        initial
    );
    assert_eq!(
        cli.compare(
            &repo,
            bookmark,
            &initial.range.base,
            None,
            Snapshot::Refresh
        )
        .unwrap(),
        initial,
    );
    let tree = cli.list_files(bookmark, Snapshot::Refresh).unwrap();
    assert_eq!(
        tree,
        [RepoPath::new("base.txt"), RepoPath::new("review.txt")]
    );
    let path = RepoPath::new("review.txt");
    let FileContent::Text(text) = cli.read_file(bookmark, &path).unwrap() else {
        panic!("text file")
    };
    assert_eq!(text.as_str(), "bookmark content\n");
    let blame = cli.blame(bookmark, &path, text.as_str()).unwrap();
    assert_eq!(
        blame.line(0).unwrap().commit.as_ref(),
        Some(&initial.range.head)
    );
    assert_eq!(
        cli.list_revisions(bookmark).unwrap()[0].commit,
        initial.range.head
    );

    let still_listed = cli.workspaces(&repo).unwrap();
    assert_eq!(find_workspace(&still_listed, "default").head, checkout.head);
    let refreshed = cli.diff(&repo, checkout, Snapshot::Refresh).unwrap();
    assert_ne!(refreshed.range.head, checkout.head.commit);
    assert_eq!(
        cli.diff(&repo, bookmark, Snapshot::Refresh).unwrap(),
        initial
    );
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

fn operation_heads(root: &Path) -> Vec<String> {
    let mut heads: Vec<_> = fs::read_dir(root.join(".jj/repo/op_heads/heads"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    heads.sort();
    heads
}

#[test]
fn refresh_snapshots_on_top_of_the_agents_operation() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let root = &fixture.root;
    let cli = JjCli::new();
    let repo = cli.repo(root).unwrap();
    let workspaces = cli.workspaces(&repo).unwrap();
    let default = find_workspace(&workspaces, "default");

    run_jj(root, &["describe", "-m", "agent"]);
    let agent = operation_heads(root).pop().unwrap();
    fs::write(root.join("later.txt"), "later\n").unwrap();
    let diff = cli.diff(&repo, default, Snapshot::Refresh).unwrap();

    assert!(paths(&diff).contains(&"later.txt"));
    assert_eq!(operation_heads(root).len(), 1);
    let parents = run_jj(
        root,
        &[
            "op",
            "log",
            "-n1",
            "--no-graph",
            "-T",
            r#"parents.map(|op| op.id()).join(" ")"#,
        ],
    );
    assert_eq!(parents, agent);
}

#[test]
fn refresh_does_not_snapshot_a_stale_working_copy() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).unwrap();
    let workspaces = cli.workspaces(&repo).unwrap();
    let default = find_workspace(&workspaces, "default");
    run_jj(&fixture.root, &["--ignore-working-copy", "new", "main"]);
    let heads = operation_heads(&fixture.root);
    fs::write(fixture.root.join("task.txt"), "later\n").unwrap();

    let result = cli.diff(&repo, default, Snapshot::Refresh);
    assert!(matches!(result, Err(PortError::JjStaleWorkingCopy)));
    assert_eq!(operation_heads(&fixture.root), heads);
    assert_eq!(
        fs::read_to_string(fixture.root.join("task.txt")).unwrap(),
        "later\n"
    );
}

#[test]
fn diff_shows_a_moved_file_as_one_rename() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let default = find_workspace(&workspaces, "default").clone();

    fs::create_dir(fixture.root.join("moved")).expect("create dir");
    fs::rename(
        fixture.root.join("base.txt"),
        fixture.root.join("moved/base.txt"),
    )
    .expect("move base");

    let diff = cli
        .diff(&repo, &default, Snapshot::Refresh)
        .expect("refresh diff");
    let moved = diff
        .files
        .iter()
        .find(|file| file.path.as_str() == "moved/base.txt")
        .expect("moved file");
    assert_eq!(moved.status, FileStatus::Renamed);
    assert_eq!(
        moved.old_path.as_ref().map(|path| path.as_str()),
        Some("base.txt")
    );
    assert!(moved.hunks.is_empty());
    assert!(!paths(&diff).contains(&"base.txt"));
}

#[test]
fn diff_of_a_conflicted_head_does_not_guess_renames() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let root = &fixture.root;
    let mut sides = Vec::new();
    for side in ["left", "right"] {
        run_jj(root, &["new", "main", "-m", side]);
        fs::write(root.join("conflict.txt"), format!("{side}\n")).expect("write side");
        let change = run_jj(root, &["log", "-r", "@", "--no-graph", "-T", "change_id"]);
        sides.push(change.trim().to_string());
    }
    run_jj(root, &["new", &sides[0], &sides[1]]);
    fs::create_dir(root.join("moved")).expect("create dir");
    fs::rename(root.join("base.txt"), root.join("moved/base.txt")).expect("move base");

    let cli = JjCli::new();
    let repo = cli.repo(root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let default = find_workspace(&workspaces, "default").clone();
    let diff = cli
        .diff(&repo, &default, Snapshot::Refresh)
        .expect("refresh diff");
    assert!(
        diff.files
            .iter()
            .all(|file| file.status != FileStatus::Renamed),
        "{:?}",
        paths(&diff)
    );
    assert!(paths(&diff).contains(&"base.txt"));
    assert!(paths(&diff).contains(&"moved/base.txt"));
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
fn diff_if_changed_skips_patch_for_same_range_and_detects_dirty_edits() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let default = find_workspace(&workspaces, "default");
    let initial = cli
        .diff(&repo, default, Snapshot::Refresh)
        .expect("initial diff");
    assert_eq!(paths(&initial), ["task.txt"]);

    let unchanged = cli
        .diff_if_changed(&repo, default, Snapshot::Refresh, &initial)
        .expect("unchanged");
    assert!(unchanged.is_none());

    fs::write(fixture.root.join("task.txt"), "fresh dirty edit\n").expect("dirty edit");
    let changed = cli
        .diff_if_changed(&repo, default, Snapshot::Refresh, &initial)
        .expect("changed")
        .expect("new diff");
    assert_ne!(changed, initial);
    let task = changed
        .files
        .iter()
        .find(|file| file.path.as_str() == "task.txt")
        .expect("task.txt");
    assert!(
        task.hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .any(|line| { line.kind == LineKind::Added && line.text == "fresh dirty edit" })
    );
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
    assert_eq!(history[0].parents, std::slice::from_ref(&history[1].commit));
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

#[test]
fn branches_and_distance_follow_the_working_copy() {
    use reviu_core::domain::pull_request::Distance;
    use reviu_core::domain::workspace::CommitId;
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).expect("repo");
    let read = |published: &CommitId| {
        run_jj(&fixture.root, &["status"]);
        let workspaces = cli.workspaces(&repo).expect("workspaces");
        let ws = find_workspace(&workspaces, "default");
        (
            cli.branches(ws).expect("branches"),
            cli.distance(ws, published).expect("distance"),
        )
    };
    let main = CommitId::new(fixture.main_commit);
    let unknown = CommitId::new("1".repeat(40));
    assert_eq!(read(&unknown).1, Distance::Different, "never fetched");
    assert_eq!(read(&main).0, Vec::<String>::new(), "no bookmark yet");
    run_jj(&fixture.root, &["bookmark", "create", "feature", "-r", "@"]);
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let published = find_workspace(&workspaces, "default").head.commit.clone();
    let feature = vec!["feature".to_string()];
    assert_eq!(read(&published), (feature.clone(), Distance::Same));

    run_jj(&fixture.root, &["new"]);
    assert_eq!(read(&published), (feature.clone(), Distance::Same));
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let mut bookmark = find_workspace(&workspaces, "default").clone();
    bookmark.kind = WorkspaceKind::Bookmark;
    assert_eq!(
        cli.distance(&bookmark, &published).expect("distance"),
        Distance::Ahead(1),
        "an empty commit someone put a bookmark on counts"
    );
    fs::write(fixture.root.join("draft.txt"), "draft\n").expect("write draft");
    assert_eq!(read(&published), (feature.clone(), Distance::Ahead(1)));
    run_jj(&fixture.root, &["new"]);
    run_jj(&fixture.root, &["new", "-m", "later"]);
    assert_eq!(read(&published), (feature.clone(), Distance::Ahead(3)));

    run_jj(
        &fixture.root,
        &["describe", "-r", "feature", "-m", "rewritten"],
    );
    assert_eq!(read(&published), (feature.clone(), Distance::Different));
    run_jj(&fixture.root, &["new", "@", &format!("{main}")]);
    assert_eq!(read(&main).0, feature, "a merge keeps its branch");
}

#[test]
fn stack_graph_includes_middle_workspace_descendants_and_local_refs() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    run_jj(temp.path(), &["git", "init", "repo"]);
    let root = temp.path().join("repo");

    fs::write(root.join("base.txt"), "base\n").expect("write base");
    run_jj(&root, &["commit", "-m", "base"]);
    run_jj(&root, &["bookmark", "create", "main", "-r", "@-"]);
    publish_main(temp.path(), &root);
    let main_commit = run_jj(
        &root,
        &["log", "-r", "main", "--no-graph", "-T", "commit_id"],
    )
    .trim()
    .to_string();

    run_jj(&root, &["new", "main"]);
    let a = commit_with_file(&root, "a.txt", "a\n", "A first line\nA body");
    run_jj(&root, &["new"]);
    let b = commit_with_file(&root, "b.txt", "b\n", "B first line");
    run_jj(&root, &["bookmark", "create", "middle-bm", "-r", &b]);
    run_jj(&root, &["new"]);
    let c = commit_with_file(&root, "c.txt", "c\n", "C first line");
    run_jj(&root, &["bookmark", "create", "top", "-r", &c]);
    run_jj(&root, &["git", "push", "--bookmark", "top"]);

    run_jj(&root, &["new", "main"]);
    let unrelated = commit_with_file(&root, "unrelated.txt", "u\n", "Unrelated branch");
    run_jj(
        &root,
        &["bookmark", "create", "unrelated", "-r", &unrelated],
    );

    let middle_path = temp.path().join("middle");
    run_jj(
        &root,
        &[
            "workspace",
            "add",
            "--name",
            "middle",
            "-r",
            &b,
            middle_path.to_str().expect("utf-8 path"),
        ],
    );

    let cli = JjCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let middle = find_workspace(&workspaces, "middle").clone();
    let middle_head = middle.head.commit.clone();
    fs::write(middle_path.join("unrecorded.txt"), "later\n").expect("write unrecorded");

    let graph = cli
        .stack_graph(&middle)
        .expect("stack graph")
        .expect("stack graph is available");

    assert_eq!(graph.base.as_str(), main_commit);
    assert_eq!(graph.base_name, "main");
    assert_eq!(graph.head, middle_head);
    assert_ne!(graph.head.as_str(), b);
    assert_eq!(
        run_jj(
            &middle_path,
            &[
                "log",
                "--ignore-working-copy",
                "-r",
                "@",
                "--no-graph",
                "-T",
                "commit_id",
            ],
        )
        .trim(),
        middle_head.as_str()
    );

    let commits: Vec<&str> = graph
        .nodes
        .iter()
        .map(|node| node.commit.as_str())
        .collect();
    assert!(commits.contains(&a.as_str()));
    assert!(commits.contains(&b.as_str()));
    assert!(commits.contains(&c.as_str()));
    assert!(commits.contains(&middle_head.as_str()));
    assert!(!commits.contains(&main_commit.as_str()));
    assert!(!commits.contains(&unrelated.as_str()));
    assert_eq!(graph.nodes.len(), 4);

    let node = |id: &str| {
        graph
            .nodes
            .iter()
            .find(|node| node.commit.as_str() == id)
            .unwrap_or_else(|| panic!("missing stack node {id}"))
    };
    let a_node = node(&a);
    assert_eq!(a_node.parents, vec![CommitId::new(main_commit.clone())]);
    assert_eq!(a_node.description, "A first line");
    assert!(a_node.refs.is_empty());
    assert!(a_node.workspaces.is_empty());
    assert!(!a_node.empty);

    let b_node = node(&b);
    assert_eq!(b_node.parents, vec![CommitId::new(a.clone())]);
    assert_eq!(b_node.description, "B first line");
    assert_eq!(b_node.refs, vec!["middle-bm"]);
    assert!(!b_node.empty);

    let c_node = node(&c);
    assert_eq!(c_node.parents, vec![CommitId::new(b.clone())]);
    assert_eq!(c_node.description, "C first line");
    assert_eq!(c_node.refs, vec!["top"]);

    let head_node = node(middle_head.as_str());
    assert_eq!(head_node.parents, vec![CommitId::new(b.clone())]);
    assert_eq!(head_node.description, "");
    assert!(head_node.refs.is_empty());
    assert_eq!(head_node.workspaces, vec!["middle"]);
    assert!(head_node.empty);

    let stack = reviu_core::app::stack::Stack::from_graph(graph).expect("stack");
    assert_eq!(stack.current, 1);
    assert_eq!(stack.levels.len(), 3);
    assert_eq!(stack.levels[1].label, "middle-bm");
    assert_eq!(stack.levels[2].label, "top");
    let (from, to) = stack.suggested_range(2);
    assert_eq!(from.as_str(), b);
    assert_eq!(to.expect("upper bookmark").as_str(), c);
    let after = cli.workspaces(&repo).expect("workspaces after");
    assert_eq!(find_workspace(&after, "middle").head.commit, middle_head);
}

#[test]
fn stack_graph_uses_fallback_trunk_name_and_active_history_without_bookmarks() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    run_jj(temp.path(), &["git", "init", "repo"]);
    let root = temp.path().join("repo");

    let base = commit_with_file(&root, "base.txt", "base\n", "base");
    run_jj(&root, &["new"]);
    let head = commit_with_file(
        &root,
        "feature.txt",
        "feature\n",
        "Feature first line\nbody",
    );

    let cli = JjCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let default = find_workspace(&workspaces, "default");
    let graph = cli
        .stack_graph(default)
        .expect("stack graph")
        .expect("stack graph is available");

    assert_eq!(graph.base_name, "trunk");
    assert_eq!(graph.head.as_str(), head);
    assert_eq!(graph.base.as_str().len(), 40);
    assert_ne!(graph.base.as_str(), head);
    assert_eq!(graph.nodes.len(), 2);
    let base_node = graph
        .nodes
        .iter()
        .find(|node| node.commit.as_str() == base)
        .expect("base node");
    assert_eq!(base_node.parents, vec![graph.base.clone()]);
    assert_eq!(base_node.description, "base");
    assert!(!base_node.empty);
    let head_node = graph
        .nodes
        .iter()
        .find(|node| node.commit.as_str() == head)
        .expect("head node");
    assert_eq!(head_node.parents, vec![CommitId::new(base.clone())]);
    assert_eq!(head_node.description, "Feature first line");
    assert_eq!(head_node.workspaces, vec!["default"]);
}

#[test]
fn workspace_parents_match_real_working_copies_before_folded_tips() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let root = &fixture.root;
    let dir = fixture._temp.path();
    run_jj(root, &["new", "main"]);
    let base = dir.join("base");
    add_workspace(root, &base, "base", "main");
    let base_commit = commit_with_file(&base, "base-extra.txt", "base\n", "base workspace");

    let middle = dir.join("middle");
    add_workspace(&base, &middle, "middle", "@");
    let middle_commit = commit_with_file(&middle, "middle.txt", "middle\n", "middle workspace");
    run_jj(&middle, &["bookmark", "create", "middle-tip", "-r", "@"]);
    let child = dir.join("child");
    add_workspace(&middle, &child, "child", "@");
    let grandchild = dir.join("grandchild");
    add_workspace(&child, &grandchild, "grandchild", "@");
    commit_with_file(
        &grandchild,
        "grandchild.txt",
        "grandchild\n",
        "grandchild workspace",
    );

    for name in ["fork-one", "fork-two"] {
        let fork = dir.join(name);
        add_workspace(&base, &fork, name, "@");
        commit_with_file(&fork, name, "fork\n", name);
    }

    run_jj(root, &["new", &base_commit]);
    let unattached = commit_with_file(root, "unattached.txt", "unattached\n", "unattached");
    run_jj(
        root,
        &["bookmark", "create", "unattached", "-r", &unattached],
    );
    run_jj(root, &["new", &unattached]);
    let sibling_base = commit_with_file(root, "sibling-base.txt", "siblings\n", "sibling base");
    run_jj(
        root,
        &["bookmark", "create", "sibling-base", "-r", &sibling_base],
    );
    run_jj(root, &["new", "main"]);
    for (name, rev) in [
        ("left", "sibling-base"),
        ("right", "sibling-base"),
        ("single", "unattached"),
    ] {
        add_workspace(root, &dir.join(name), name, rev);
    }
    // Use a non-snapshotted edit to distinguish a read from a refresh.
    fs::write(child.join("unrecorded.txt"), "not snapshotted\n").unwrap();

    let cli = JjCli::new();
    let repo = cli.repo(root).unwrap();
    let before = cli.workspaces(&repo).unwrap();
    let child_ws = find_workspace(&before, "child");
    let parents = cli.workspace_layout(&repo).unwrap().parents;
    let edges: Vec<_> = parents
        .iter()
        .map(|(name, parent)| (name.as_str(), parent.name.as_str(), parent.tip.as_str()))
        .collect();
    assert_eq!(
        edges,
        [
            ("child", "middle", middle_commit.as_str()),
            ("fork-one", "base", base_commit.as_str()),
            ("fork-two", "base", base_commit.as_str()),
            ("grandchild", "child", child_ws.head.commit.as_str()),
            ("middle", "base", base_commit.as_str()),
            ("single", "base", base_commit.as_str()),
        ]
    );
    for workspace in &before {
        let mut current = workspace.name.as_str();
        let mut seen = std::collections::BTreeSet::new();
        while let Some(parent) = parents.get(current) {
            assert!(seen.insert(current), "cycle at {current}");
            current = &parent.name;
        }
    }
    let own = cli
        .compare(&repo, child_ws, &parents["child"].tip, None, Snapshot::Skip)
        .unwrap();
    assert!(own.files.is_empty());
    assert_eq!(cli.workspaces(&repo).unwrap(), before);
}

#[test]
fn stack_graph_includes_siblings_of_a_fork_from_the_base_and_a_child() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    run_jj(temp.path(), &["git", "init", "repo"]);
    let root = temp.path().join("repo");

    fs::write(root.join("base.txt"), "base\n").expect("write base");
    run_jj(&root, &["commit", "-m", "base"]);
    run_jj(&root, &["bookmark", "create", "main", "-r", "@-"]);
    publish_main(temp.path(), &root);
    let main_commit = run_jj(
        &root,
        &["log", "-r", "main", "--no-graph", "-T", "commit_id"],
    )
    .trim()
    .to_string();

    run_jj(&root, &["new", "main"]);
    let layers = commit_with_file(&root, "layers.txt", "layers\n", "Contact import layers");
    run_jj(
        &root,
        &["bookmark", "create", "contact-import-layers", "-r", &layers],
    );
    let mut children = Vec::new();
    for (bookmark, file, description) in [
        ("contact-dialog-layers", "contact.txt", "Contact dialog"),
        ("product-dialog-layers", "product.txt", "Product dialog"),
        ("first-details-layers", "details.txt", "First details"),
    ] {
        run_jj(&root, &["new", &layers]);
        let child = commit_with_file(&root, file, file, description);
        run_jj(&root, &["bookmark", "create", bookmark, "-r", &child]);
        children.push((bookmark, child));
    }

    let base_path = temp.path().join("base");
    run_jj(
        &root,
        &[
            "workspace",
            "add",
            "--name",
            "base",
            "-r",
            &layers,
            base_path.to_str().expect("utf-8 path"),
        ],
    );
    let child_path = temp.path().join("child");
    run_jj(
        &root,
        &[
            "workspace",
            "add",
            "--name",
            "child",
            "-r",
            &children[0].1,
            child_path.to_str().expect("utf-8 path"),
        ],
    );

    let cli = JjCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let base_ws = find_workspace(&workspaces, "base").clone();
    let child_ws = find_workspace(&workspaces, "child").clone();
    for (workspace, current, children_order) in [
        (
            base_ws,
            1,
            [
                "contact-dialog-layers",
                "first-details-layers",
                "product-dialog-layers",
            ],
        ),
        (
            child_ws,
            4,
            [
                "first-details-layers",
                "product-dialog-layers",
                "contact-dialog-layers",
            ],
        ),
    ] {
        let graph = cli
            .stack_graph(&workspace)
            .expect("stack graph")
            .expect("fork graph");
        assert_eq!(graph.base.as_str(), main_commit);
        assert_eq!(graph.base_name, "main");
        let mut commits: Vec<&str> = graph
            .nodes
            .iter()
            .map(|node| node.commit.as_str())
            .collect();
        commits.sort_unstable();
        for child in &children {
            assert!(commits.contains(&child.1.as_str()));
        }
        assert!(commits.contains(&layers.as_str()));
        assert!(!commits.contains(&main_commit.as_str()));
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
fn workspace_activity_is_the_heads_committer_time_not_its_author_time() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    // The first description stamps the author; the later snapshot moves only the committer.
    fs::write(fixture.second.join("one.txt"), "one\n").expect("write one");
    run_jj_at(
        &fixture.second,
        "2020-09-13T12:26:40Z",
        &["describe", "-m", "one"],
    );
    fs::write(fixture.second.join("two.txt"), "two\n").expect("write two");
    run_jj_at(
        &fixture.second,
        "2023-11-14T22:13:20Z",
        &["describe", "-m", "two"],
    );
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).expect("repo");

    let workspaces = cli.workspaces(&repo).expect("workspaces");

    assert_eq!(
        find_workspace(&workspaces, "second").active_at,
        Some(1_700_000_000)
    );
}

#[test]
fn workspace_levels_are_the_bookmarks_between_each_workspace_and_its_parent() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let root = &fixture.root;
    let dir = fixture._temp.path();
    run_jj(root, &["new", "main"]);
    let a = commit_with_file(root, "a.txt", "a\n", "level a");
    run_jj(root, &["bookmark", "create", "a", "-r", &a]);
    run_jj(root, &["new", &a]);
    let b = commit_with_file(root, "b.txt", "b\n", "level b");
    run_jj(root, &["bookmark", "create", "b", "-r", &b]);
    let mid = dir.join("mid");
    add_workspace(root, &mid, "mid", &b);
    run_jj(root, &["new", &b]);
    let c = commit_with_file(root, "c.txt", "c\n", "level c");
    run_jj(root, &["bookmark", "create", "c", "-r", &c]);
    let top = dir.join("top");
    add_workspace(root, &top, "top", &c);
    // Keep the default workspace off the stack, so it gets no levels either.
    run_jj(root, &["new", "main"]);

    let cli = JjCli::new();
    let repo = cli.repo(root).unwrap();
    let layout = cli.workspace_layout(&repo).unwrap();
    let edges: Vec<_> = layout
        .parents
        .iter()
        .map(|(name, parent)| (name.as_str(), parent.name.as_str(), parent.tip.as_str()))
        .collect();
    assert_eq!(edges, [("top", "mid", b.as_str())]);
    assert_eq!(
        layout.bookmarks.keys().collect::<Vec<_>>(),
        [&"mid".to_string(), &"top".to_string()]
    );
    assert_eq!(
        layout.bookmarks["mid"],
        WorkspaceBookmarks {
            base: CommitId::new(&fixture.main_commit),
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
        layout.bookmarks["top"],
        WorkspaceBookmarks {
            base: CommitId::new(&b),
            tip: CommitId::new(&c),
            levels: vec![BookmarkLevel {
                commit: CommitId::new(&c),
                refs: vec!["c".into()],
            }],
        },
        "a single bookmark is the task: no toggle"
    );
}

#[test]
fn long_loose_history_does_not_spend_the_checkout_layout_budget() {
    use std::io::Write;
    use std::process::Stdio;

    if !jj_available() {
        return;
    }
    let fixture = setup();
    let root = &fixture.root;
    run_jj(&fixture.second, &["new", "main"]);
    let parent = commit_with_file(&fixture.second, "stack.txt", "parent\n", "stack parent");
    run_jj(root, &["bookmark", "create", "stack-base", "-r", &parent]);
    let child = fixture._temp.path().join("child");
    add_workspace(root, &child, "child", &parent);
    let tip = commit_with_file(&child, "stack.txt", "child\n", "stack child");
    run_jj(root, &["bookmark", "create", "stack-tip", "-r", &tip]);

    let cli = JjCli::new();
    let repo = cli.repo(root).unwrap();
    let checkout_layout = cli.workspace_layout(&repo).unwrap();
    assert_eq!(checkout_layout.parents["child"].name, "second");
    assert!(checkout_layout.bookmarks.contains_key("child"));

    let mut import = Command::new("git")
        .current_dir(root)
        .arg(format!(
            "--git-dir={}",
            fixture._temp.path().join("origin.git").display()
        ))
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("start fast-import");
    let mut stream = import.stdin.take().expect("import stdin");
    for i in 0..4100 {
        writeln!(
            stream,
            "commit refs/heads/long-topic\ncommitter Test <test@example.test> {} +0000\ndata 2\nok",
            1_700_000_000 + i
        )
        .unwrap();
        if i == 0 {
            writeln!(stream, "from {}", fixture.main_commit).unwrap();
        }
        writeln!(stream).unwrap();
    }
    drop(stream);
    assert!(import.wait().unwrap().success());
    run_jj(root, &["git", "fetch", "--bookmark", "long-topic"]);
    run_jj(
        root,
        &["bookmark", "set", "long-topic", "-r", "long-topic@origin"],
    );
    let listed = cli.workspaces(&repo).unwrap();
    assert_eq!(
        find_workspace(&listed, "long-topic").kind,
        WorkspaceKind::Bookmark
    );

    let with_loose = cli.workspace_layout(&repo).unwrap();
    assert_eq!(with_loose.parents, checkout_layout.parents);
    assert_eq!(with_loose.bookmarks, checkout_layout.bookmarks);
}

#[test]
fn the_refs_version_moves_with_a_bookmark_and_not_with_a_read() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let root = &fixture.root;
    run_jj(root, &["new", "main"]);
    let a = commit_with_file(root, "a.txt", "a\n", "level a");
    run_jj(root, &["new", &a]);
    commit_with_file(root, "b.txt", "b\n", "level b");

    let cli = JjCli::new();
    let repo = cli.repo(root).unwrap();
    let version = || cli.refs_version(&repo).unwrap().expect("jj can tell");
    let first = version();
    assert_eq!(version(), first, "reading records no operation");
    assert_eq!(
        cli.workspace_layout(&repo).unwrap().refs,
        Some(first.clone()),
        "the layout carries the version it was read at"
    );

    // No head moves in any of these.
    run_jj(root, &["bookmark", "create", "level", "-r", &a]);
    let created = version();
    assert_ne!(created, first, "a new bookmark");
    run_jj(
        root,
        &[
            "bookmark",
            "set",
            "level",
            "-r",
            "main",
            "--allow-backwards",
        ],
    );
    let moved = version();
    assert_ne!(moved, created, "a moved bookmark");
    run_jj(root, &["bookmark", "delete", "level"]);
    assert_ne!(version(), moved, "a deleted bookmark");
}

#[test]
fn preview_and_complete_diff_use_the_same_snapshot_even_if_the_working_copy_moves() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, "default");
    let base = CommitId::new(fixture.main_commit);
    let huge = fixture.root.join("base.txt");
    fs::write(&huge, vec![b'x'; 1024 * 1024 + 1]).expect("grow tracked file");
    let mut preview = None;
    let full = cli
        .open_diff(
            &repo,
            ws,
            DiffTarget::Compare {
                base: &base,
                head: None,
            },
            Snapshot::Refresh,
            &mut |diff| {
                preview = Some(diff);
                run_jj(&fixture.root, &["new", "@"]);
                fs::write(&huge, "small again\n").expect("shrink file");
                run_jj(&fixture.root, &["status"]);
            },
        )
        .expect("open bookmark");
    let preview = preview.expect("small files before the large patch");
    assert_eq!(paths(&preview), ["task.txt"]);
    assert_eq!(preview.range, full.range);
    assert_eq!(paths(&full), ["base.txt", "task.txt"]);
    let head = &full.range.head;
    let fixed = cli
        .open_diff(
            &repo,
            ws,
            DiffTarget::Compare {
                base: &base,
                head: Some(head),
            },
            Snapshot::Refresh,
            &mut |diff| assert_eq!(diff, preview),
        )
        .expect("fixed comparison");
    assert_eq!(full, fixed);
    let latest = cli
        .open_diff(&repo, ws, DiffTarget::Task, Snapshot::Refresh, &mut |_| {
            panic!("unexpected preview for small files")
        })
        .expect("updated task");
    assert_ne!(latest.range.head, *head);
}

#[test]
fn many_small_changes_get_a_bounded_preview_without_a_large_file() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    for index in 0..300 {
        fs::write(fixture.root.join(format!("path-{index}")), "small\n").unwrap();
    }
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).unwrap();
    let workspaces = cli.workspaces(&repo).unwrap();
    let ws = find_workspace(&workspaces, "default");
    let mut preview = None;
    let full = cli
        .open_diff(
            &repo,
            ws,
            DiffTarget::Task,
            Snapshot::Refresh,
            &mut |diff| preview = Some(diff),
        )
        .unwrap();
    let preview = preview.unwrap();
    assert_eq!(preview.files.len(), 256);
    assert_eq!(full.files.len(), 301);
    assert_eq!(preview.range, full.range);
}

#[test]
fn the_preview_omits_large_files_but_final_rename_detection_is_unchanged() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let cli = JjCli::new();
    let repo = cli.repo(&fixture.root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, "default");
    fs::write(fixture.root.join("task.txt"), vec![b'x'; 1024 * 1024 + 1])
        .expect("grow tracked file");
    cli.open_diff(&repo, ws, DiffTarget::Task, Snapshot::Refresh, &mut |_| {
        panic!("an empty preview would look like an empty task")
    })
    .expect("large file alone");
    fs::rename(
        fixture.root.join("base.txt"),
        fixture.root.join("moved.txt"),
    )
    .expect("rename");
    let mut preview = None;
    let full = cli
        .open_diff(
            &repo,
            ws,
            DiffTarget::Task,
            Snapshot::Refresh,
            &mut |diff| preview = Some(diff),
        )
        .expect("open task");
    let preview = preview.expect("partial task");
    assert!(!paths(&preview).contains(&"task.txt"));
    assert_eq!(
        full,
        cli.diff(&repo, ws, Snapshot::Skip).expect("ordinary task")
    );
    assert_eq!(paths(&full), ["moved.txt", "task.txt"]);
    assert_eq!(full.files[0].status, FileStatus::Renamed);
}

fn numbered_lines(count: usize, label: &str) -> String {
    (0..count)
        .map(|line| format!("{label} line {line}\n"))
        .collect()
}

fn commit_all(root: &Path, description: &str) -> CommitId {
    run_jj(
        root,
        &[
            "--config",
            "snapshot.max-new-file-size=0",
            "commit",
            "-m",
            description,
        ],
    );
    CommitId::new(
        run_jj(root, &["log", "-r", "@-", "--no-graph", "-T", "commit_id"])
            .trim()
            .to_string(),
    )
}

#[test]
fn renames_and_copies_are_found_beside_a_large_modified_file() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let root = &fixture.root;
    fs::write(root.join("big.txt"), numbered_lines(20_000, "big")).expect("write big");
    fs::write(root.join("notes.txt"), numbered_lines(10, "note")).expect("write notes");
    let base = commit_all(root, "sources");

    let big = numbered_lines(20_000, "big").replace("big line 7\n", "big line seven\n");
    fs::write(root.join("big.txt"), big).expect("edit big");
    let notes = numbered_lines(10, "note").replace("note line 3\n", "note line three\n");
    fs::write(root.join("notes.txt"), &notes).expect("edit notes");
    fs::write(root.join("copy.txt"), format!("{notes}copied\n")).expect("write copy");
    fs::rename(root.join("base.txt"), root.join("moved.txt")).expect("rename");
    let head = commit_all(root, "changes");

    let cli = JjCli::new();
    let repo = cli.repo(root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let ws = find_workspace(&workspaces, "default");
    let diff = cli
        .compare(&repo, ws, &base, Some(&head), Snapshot::Skip)
        .expect("compare");
    let status = |path: &str| {
        let file = diff
            .files
            .iter()
            .find(|file| file.path.as_str() == path)
            .unwrap_or_else(|| panic!("missing {path}"));
        (
            file.status,
            file.old_path.as_ref().map(|path| path.as_str().to_string()),
        )
    };
    assert_eq!(status("big.txt"), (FileStatus::Modified, None));
    assert_eq!(
        status("copy.txt"),
        (FileStatus::Copied, Some("notes.txt".to_string()))
    );
    assert_eq!(
        status("moved.txt"),
        (FileStatus::Renamed, Some("base.txt".to_string()))
    );
    assert!(!paths(&diff).contains(&"base.txt"));
}

#[test]
fn a_cached_patch_reads_back_as_the_rendered_diff_after_a_restart_and_follows_edits() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let root = &fixture.root;
    let cache = fixture._temp.path().join("patches");
    // Over 1 MiB, so the file is read through a store of its own.
    let unchanged = numbered_lines(80_000, "same");
    fs::write(
        root.join("big.txt"),
        numbered_lines(5_000, "old") + &unchanged,
    )
    .expect("write big");
    fs::write(root.join("small.txt"), "small\n").expect("write small");
    let base = commit_all(root, "base");
    fs::write(
        root.join("big.txt"),
        numbered_lines(5_000, "new") + &unchanged,
    )
    .expect("rewrite big");
    let head = commit_all(root, "rewrite");
    fs::write(root.join("small.txt"), "small, edited\n").expect("edit small");
    let edited = commit_all(root, "edit beside the rewrite");

    let compare = |cli: &JjCli, head: &CommitId| {
        let repo = cli.repo(root).expect("repo");
        let workspaces = cli.workspaces(&repo).expect("workspaces");
        let ws = find_workspace(&workspaces, "default");
        cli.compare(&repo, ws, &base, Some(head), Snapshot::Skip)
            .expect("compare")
    };
    let rendered = compare(&JjCli::new(), &head);
    let counts: Vec<_> = rendered
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.additions, file.deletions))
        .collect();
    assert_eq!(counts, vec![("big.txt", 5_000, 5_000)]);
    // Review state keeps these, so a cached section must carry the same value.
    let fingerprinted = |diff: &Diff| {
        diff.files.iter().all(|file| {
            file.source_patch()
                .is_some_and(|section| file.fingerprint == fnv1a_64(section.as_bytes()))
        })
    };
    assert!(fingerprinted(&rendered));
    assert_eq!(
        compare(&JjCli::with_patch_cache(cache.clone()), &head),
        rendered
    );
    assert!(fs::read_dir(&cache).expect("cache dir").next().is_some());

    let restarted = JjCli::with_patch_cache(cache);
    assert_eq!(compare(&restarted, &head), rendered);
    let edited_diff = compare(&restarted, &edited);
    assert!(fingerprinted(&edited_diff));
    assert_eq!(edited_diff, compare(&JjCli::new(), &edited));
}

#[test]
fn a_diff_of_many_files_keeps_each_patch_with_its_file() {
    if !jj_available() {
        return;
    }
    let fixture = setup();
    let root = &fixture.root;
    let base = commit_all(root, "base");
    let names: Vec<String> = (0..150)
        .map(|index| format!("file-{index:03}.txt"))
        .collect();
    for name in &names {
        fs::write(root.join(name), format!("text of {name}\n")).expect("write file");
    }
    let head = commit_all(root, "many files");

    let cli = JjCli::new();
    let repo = cli.repo(root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let diff = cli
        .compare(
            &repo,
            find_workspace(&workspaces, "default"),
            &base,
            Some(&head),
            Snapshot::Skip,
        )
        .expect("compare");

    assert_eq!(paths(&diff), names);
    for file in &diff.files {
        assert!(
            file.source_patch()
                .is_some_and(|patch| patch.contains(&format!("+text of {}\n", file.path))),
            "{}",
            file.path
        );
    }
}

#[test]
fn a_seen_file_stays_seen_after_rebasing_over_main_that_edited_the_same_file() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    run_jj(temp.path(), &["git", "init", "repo"]);
    let root = temp.path().join("repo");
    let base: String = (0..20).map(|index| format!("line {index}\n")).collect();
    fs::write(root.join("file.txt"), &base).expect("write base");
    run_jj(&root, &["commit", "-m", "base"]);
    run_jj(&root, &["bookmark", "create", "main", "-r", "@-"]);
    publish_main(temp.path(), &root);
    run_jj(&root, &["new", "main"]);

    let task_content = base.replace("line 15\n", "line fifteen changed\n");
    fs::write(root.join("file.txt"), &task_content).expect("write task");
    run_jj(&root, &["describe", "-m", "edit lower part"]);
    let task_change = run_jj(&root, &["log", "-r", "@", "--no-graph", "-T", "change_id"])
        .trim()
        .to_string();

    let cli = JjCli::new();
    let repo = cli.repo(&root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let default = find_workspace(&workspaces, "default").clone();
    let before = cli
        .diff(&repo, &default, Snapshot::Refresh)
        .expect("task diff");
    let before_file = before
        .files
        .iter()
        .find(|file| file.path.as_str() == "file.txt")
        .expect("file before");
    let mut review = WorkspaceReview::default();
    review.mark_seen(before_file);
    assert!(review.is_seen(before_file));

    run_jj(&root, &["new", "main"]);
    let main_content = base.replace(
        "line 2\n",
        "line two changed on main\nline inserted on main\n",
    );
    fs::write(root.join("file.txt"), &main_content).expect("write main");
    run_jj(&root, &["commit", "-m", "main edits another part"]);
    run_jj(&root, &["bookmark", "set", "main", "-r", "@-"]);
    run_jj(&root, &["git", "push", "--bookmark", "main"]);
    run_jj(&root, &["rebase", "-r", &task_change, "-d", "main"]);
    run_jj(&root, &["edit", &task_change]);

    let repo = cli.repo(&root).expect("repo after rebase");
    let workspaces = cli.workspaces(&repo).expect("workspaces after rebase");
    let default = find_workspace(&workspaces, "default").clone();
    let after = cli
        .diff(&repo, &default, Snapshot::Refresh)
        .expect("task diff after rebase");
    let after_file = after
        .files
        .iter()
        .find(|file| file.path.as_str() == "file.txt")
        .expect("file after");
    assert_ne!(
        before_file.fingerprint, after_file.fingerprint,
        "the rebase moved the hunk numbers and index line"
    );
    assert_eq!(
        after_file.hunks[0].new_start,
        before_file.hunks[0].new_start + 1,
        "the inserted line moved the hunk"
    );
    assert_eq!(
        before_file.content_fingerprint,
        after_file.content_fingerprint
    );
    assert!(review.is_seen(after_file));

    let mut legacy = WorkspaceReview::default();
    legacy.seen.insert(
        before_file.path.clone(),
        SeenMark::Legacy(before_file.fingerprint),
    );
    assert!(!legacy.is_seen(after_file));
}
