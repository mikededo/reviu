use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use reviu_core::domain::files::{FileContent, MAX_FILE_BYTES};
use reviu_core::domain::workspace::{RepoPath, Workspace};
use reviu_core::ports::{Snapshot, Vcs};
use reviu_git::GitCli;
use tempfile::TempDir;

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn run_git(cwd: &Path, args: &[&str]) {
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
}

fn run_git_as(cwd: &Path, name: &str, email: &str, date: &str, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(cwd)
        .env("GIT_AUTHOR_NAME", name)
        .env("GIT_AUTHOR_EMAIL", email)
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_NAME", name)
        .env("GIT_COMMITTER_EMAIL", email)
        .env("GIT_COMMITTER_DATE", date)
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
}

fn init_repo(temp: &TempDir) -> PathBuf {
    run_git(temp.path(), &["init", "-q", "-b", "main", "repo"]);
    let root = temp.path().join("repo");
    fs::write(root.join("tracked.txt"), "tracked\n").expect("write tracked");
    run_git(&root, &["add", "tracked.txt"]);
    run_git(&root, &["commit", "-q", "-m", "base"]);
    root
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

fn string_paths(cli: &GitCli, root: &Path, snapshot: Snapshot) -> Vec<String> {
    let ws = workspace(cli, root);
    cli.list_files(&ws, snapshot)
        .expect("list files")
        .into_iter()
        .map(|path| path.as_str().to_string())
        .collect()
}

#[test]
fn lists_tracked_new_nested_unusual_names_and_leaves_ignored_and_deleted_out() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp);
    write_file(&root, "dir/nested.txt", b"nested\n");
    write_file(&root, "with space.txt", b"space\n");
    write_file(&root, "quote\"name.txt", b"quote\n");
    write_file(&root, "ñandú.txt", "non ascii\n".as_bytes());
    run_git(&root, &["add", "."]);
    run_git(&root, &["commit", "-q", "-m", "more"]);
    write_file(&root, ".gitignore", b"*.log\n");
    write_file(&root, "ignored.log", b"ignored\n");
    write_file(&root, "new/nested/new.txt", b"new\n");
    remove(&root.join("dir/nested.txt"));

    let cli = GitCli::new();
    let listed = string_paths(&cli, &root, Snapshot::Refresh);
    assert_eq!(
        listed,
        vec![
            ".gitignore",
            "new/nested/new.txt",
            "quote\"name.txt",
            "tracked.txt",
            "with space.txt",
            "ñandú.txt",
        ]
    );
    assert!(!listed.contains(&"ignored.log".to_string()));
    assert!(!listed.contains(&"dir/nested.txt".to_string()));
}

fn remove(path: &Path) {
    fs::remove_file(path).expect("remove file");
}

#[test]
fn listing_does_not_write_the_index() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp);
    write_file(&root, "new.txt", b"new\n");
    let index = root.join(".git/index");
    let before_bytes = fs::read(&index).expect("index bytes");
    let before_meta = fs::metadata(&index).expect("index metadata");
    let cli = GitCli::new();
    let ws = workspace(&cli, &root);
    let before_modified = before_meta.modified().expect("index mtime");
    cli.list_files(&ws, Snapshot::Refresh).expect("list");
    let after_bytes = fs::read(&index).expect("index bytes");
    let after_meta = fs::metadata(&index).expect("index metadata");
    assert_eq!(before_bytes, after_bytes);
    assert_eq!(before_modified, after_meta.modified().expect("index mtime"));
}

#[test]
fn reads_text_binary_large_missing_and_links_as_bytes() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp);
    write_file(&root, "text.txt", b"line\n");
    write_file(&root, "bin.dat", b"abc\0def");
    write_file(&root, "big.txt", &vec![b'x'; MAX_FILE_BYTES as usize + 1]);
    write_file(temp.path(), "outside/secret.txt", b"secret\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("text.txt", root.join("inside-link")).expect("inside link");
        symlink("../outside/secret.txt", root.join("outside-link")).expect("outside link");
        symlink("../outside", root.join("outside-dir")).expect("outside dir link");
    }

    let cli = GitCli::new();
    let ws = workspace(&cli, &root);
    assert_eq!(
        cli.read_file(&ws, &RepoPath::new("text.txt"))
            .expect("text"),
        FileContent::Text(reviu_core::domain::files::FileText::new("line\n".into()))
    );
    assert_eq!(
        cli.read_file(&ws, &RepoPath::new("bin.dat"))
            .expect("binary"),
        FileContent::Binary
    );
    assert_eq!(
        cli.read_file(&ws, &RepoPath::new("big.txt")).expect("big"),
        FileContent::TooLarge {
            bytes: MAX_FILE_BYTES + 1
        }
    );
    assert_eq!(
        cli.read_file(&ws, &RepoPath::new("missing.txt"))
            .expect("missing"),
        FileContent::Missing
    );
    assert_eq!(
        cli.read_file(&ws, &RepoPath::new("missing/dir/file.txt"))
            .expect("missing dir"),
        FileContent::Missing
    );
    assert_eq!(
        cli.read_file(&ws, &RepoPath::new("text.txt/inner.txt"))
            .expect("folder replaced by a file"),
        FileContent::Missing
    );
    #[cfg(unix)]
    {
        match cli
            .read_file(&ws, &RepoPath::new("inside-link"))
            .expect("inside link")
        {
            FileContent::Text(text) => assert_eq!(text.as_str(), "text.txt"),
            other => panic!("expected target text, got {other:?}"),
        }
        match cli
            .read_file(&ws, &RepoPath::new("outside-link"))
            .expect("outside link")
        {
            FileContent::Text(text) => assert_eq!(text.as_str(), "../outside/secret.txt"),
            other => panic!("expected target text, got {other:?}"),
        }
        assert!(
            cli.read_file(&ws, &RepoPath::new("outside-dir/secret.txt"))
                .is_err()
        );
    }
    assert!(
        cli.read_file(&ws, &RepoPath::new("../outside/secret.txt"))
            .is_err()
    );
    assert!(cli.read_file(&ws, &RepoPath::new("/etc/passwd")).is_err());
}

#[test]
fn blame_reports_committed_authors_dates_shared_entries_and_uncommitted_lines() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    run_git(temp.path(), &["init", "-q", "-b", "main", "repo"]);
    let root = temp.path().join("repo");
    write_file(&root, "a.txt", b"one\ntwo\n");
    run_git(&root, &["add", "a.txt"]);
    run_git_as(
        &root,
        "Ana",
        "ana@example.test",
        "@1700000000 +0000",
        &["commit", "-q", "-m", "first line"],
    );
    write_file(&root, "a.txt", b"one\nchanged\nthree\n");
    run_git(&root, &["add", "a.txt"]);
    run_git_as(
        &root,
        "Bob",
        "bob@example.test",
        "@1700086400 +0000",
        &["commit", "-q", "-m", "second line"],
    );
    write_file(&root, "a.txt", b"one\nchanged\nthree\nlocal\n");

    let cli = GitCli::new();
    let ws = workspace(&cli, &root);
    let index = root.join(".git/index");
    let before_bytes = fs::read(&index).expect("index bytes");
    let before_meta = fs::metadata(&index).expect("index metadata");
    let blame = cli
        .blame(&ws, &RepoPath::new("a.txt"), "one\nchanged\nthree\nlocal\n")
        .expect("blame");
    let after_bytes = fs::read(&index).expect("index bytes");
    let after_meta = fs::metadata(&index).expect("index metadata");
    assert_eq!(before_bytes, after_bytes, "blame wrote the index");
    assert_eq!(
        before_meta.modified().expect("index mtime"),
        after_meta.modified().expect("index mtime"),
        "blame touched the index"
    );

    assert_eq!(blame.len(), 4);
    let first = blame.line(0).expect("first line");
    assert!(first.commit.is_some());
    assert_eq!(first.author, "Ana");
    assert_eq!(first.time, Some(1_700_000_000));
    assert_eq!(first.summary, "first line");
    let second = blame.line(1).expect("second line");
    let third = blame.line(2).expect("third line");
    assert_eq!(second.author, "Bob");
    assert_eq!(second.time, Some(1_700_086_400));
    assert_eq!(second.summary, "second line");
    assert!(
        std::ptr::eq(second, third),
        "lines of one commit share an entry"
    );
    let local = blame.line(3).expect("local line");
    assert_eq!(local.commit, None);
    assert!(blame.line(4).is_none());

    assert!(
        cli.blame(&ws, &RepoPath::new("../outside/secret.txt"), "text")
            .is_err()
    );
    assert!(
        cli.blame(&ws, &RepoPath::new("/etc/passwd"), "text")
            .is_err()
    );
    assert!(
        cli.blame(&ws, &RepoPath::new("dir/../../secret"), "text")
            .is_err()
    );
}

#[test]
fn blame_marks_every_line_uncommitted_in_a_repository_without_commits() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    run_git(temp.path(), &["init", "-q", "-b", "main", "repo"]);
    let root = temp.path().join("repo");
    write_file(&root, "new.txt", b"hola\nmundo\n");
    let cli = GitCli::new();
    let ws = workspace(&cli, &root);
    let blame = cli
        .blame(&ws, &RepoPath::new("new.txt"), "hola\nmundo\n")
        .expect("unborn blame");
    assert_eq!(blame.len(), 2);
    assert_eq!(blame.line(0).expect("line 1").commit, None);
    assert_eq!(blame.line(1).expect("line 2").commit, None);
    assert!(
        cli.blame(&ws, &RepoPath::new("../outside/secret.txt"), "text")
            .is_err()
    );
}

#[test]
fn blame_uses_viewer_text_without_running_checkout_filters() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp);
    write_file(&root, "dir/a.txt", b"first\nsecond\n");
    write_file(&root, ".gitattributes", b"dir/a.txt filter=probe\n");
    run_git(&root, &["add", "."]);
    run_git(&root, &["commit", "-qm", "history"]);
    let marker = temp.path().join("filter-ran");
    let filter = format!("touch '{}'; cat", marker.display());
    run_git(&root, &["config", "filter.probe.clean", &filter]);
    let cli = GitCli::new();
    let ws = workspace(&cli, &root);
    write_file(&root, "dir/a.txt", b"disk edit\nfirst\nsecond\n");
    let blame = cli
        .blame(
            &ws,
            &RepoPath::new("dir/a.txt"),
            "first\nviewer edit\nsecond\n",
        )
        .expect("blame viewer text");
    assert_eq!(blame.len(), 3);
    assert_eq!(blame.line(0).expect("first").summary, "history");
    assert_eq!(blame.line(1).expect("viewer edit").commit, None);
    assert_eq!(blame.line(2).expect("second").summary, "history");
    assert!(!marker.exists());

    #[cfg(unix)]
    {
        fs::rename(root.join("dir"), temp.path().join("outside")).expect("move directory");
        std::os::unix::fs::symlink(temp.path().join("outside"), root.join("dir")).expect("symlink");
        let err = cli
            .blame(&ws, &RepoPath::new("dir/a.txt"), "first\nsecond\n")
            .unwrap_err();
        assert!(err.to_string().contains("escapes the checkout"), "{err}");
    }
}

#[test]
fn blame_marks_untracked_and_empty_files_uncommitted_and_accepts_lossy_text() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = init_repo(&temp);
    write_file(&root, "latin1.txt", b"caf\xe9\nplain\n");
    write_file(&root, "empty.txt", b"");
    run_git(&root, &["add", "."]);
    run_git(&root, &["commit", "-qm", "text"]);
    write_file(&root, "new.txt", b"new\nmore\n");
    let cli = GitCli::new();
    let ws = workspace(&cli, &root);
    for (path, text, count) in [("new.txt", "new\nmore\n", 2), ("empty.txt", "", 1)] {
        let blame = cli
            .blame(&ws, &RepoPath::new(path), text)
            .expect("uncommitted");
        assert_eq!(blame.len(), count);
        assert!((0..count).all(|line| blame.line(line).expect("line").commit.is_none()));
    }
    let blame = cli
        .blame(&ws, &RepoPath::new("latin1.txt"), "caf�\nplain\n")
        .expect("lossy text");
    assert_eq!(blame.len(), 2);
    assert_eq!(blame.line(1).expect("unchanged line").summary, "text");
}
