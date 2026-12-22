use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use reviu_core::domain::files::{FileContent, FileText, MAX_FILE_BYTES};
use reviu_core::domain::workspace::{RepoPath, Workspace};
use reviu_core::ports::{PortError, Snapshot, Vcs};
use reviu_jj::JjCli;
use tempfile::TempDir;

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

fn setup(temp: &TempDir) -> PathBuf {
    run_jj(temp.path(), &["git", "init", "repo"]);
    let root = temp.path().join("repo");
    fs::write(root.join("base.txt"), "base\n").expect("write base");
    run_jj(&root, &["commit", "-m", "base"]);
    root
}

fn write_file(root: &Path, relative: &str, content: &[u8]) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, content).expect("write file");
}

fn workspace(cli: &JjCli, root: &Path) -> Workspace {
    let repo = cli.repo(root).expect("repo");
    let workspaces = cli.workspaces(&repo).expect("workspaces");
    let canonical = fs::canonicalize(root).expect("canonical");
    workspaces
        .into_iter()
        .find(|ws| ws.path == canonical)
        .expect("workspace")
}

fn string_paths(cli: &JjCli, root: &Path, snapshot: Snapshot) -> Vec<String> {
    let ws = workspace(cli, root);
    cli.list_files(&ws, snapshot)
        .expect("list files")
        .into_iter()
        .map(|path| path.as_str().to_string())
        .collect()
}

fn operation_count(root: &Path) -> usize {
    run_jj(
        root,
        &[
            "--ignore-working-copy",
            "op",
            "log",
            "--no-graph",
            "-T",
            "id.short() ++ \"\\n\"",
        ],
    )
    .lines()
    .count()
}

#[test]
fn lists_tracked_new_nested_unusual_names_and_leaves_ignored_and_deleted_out() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = setup(&temp);
    write_file(&root, ".gitignore", b"*.log\n");
    write_file(&root, "dir/nested.txt", b"nested\n");
    write_file(&root, "with space.txt", b"space\n");
    write_file(&root, "quote\"name.txt", b"quote\n");
    write_file(&root, "ñandú.txt", "non ascii\n".as_bytes());
    run_jj(&root, &["commit", "-m", "more"]);
    write_file(&root, "ignored.log", b"ignored\n");
    write_file(&root, "new/nested/new.txt", b"new\n");
    fs::remove_file(root.join("dir/nested.txt")).expect("remove tracked");

    let cli = JjCli::new();
    let listed = string_paths(&cli, &root, Snapshot::Refresh);
    assert_eq!(
        listed,
        vec![
            ".gitignore",
            "base.txt",
            "new/nested/new.txt",
            "quote\"name.txt",
            "with space.txt",
            "ñandú.txt",
        ]
    );
    assert!(!listed.contains(&"ignored.log".to_string()));
    assert!(!listed.contains(&"dir/nested.txt".to_string()));
}

#[test]
fn skip_does_not_snapshot_or_create_an_operation_and_refresh_includes_new_files() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = setup(&temp);
    let cli = JjCli::new();
    write_file(&root, "unsnapped.txt", b"new\n");
    let before = operation_count(&root);
    let skipped = string_paths(&cli, &root, Snapshot::Skip);
    assert_eq!(skipped, vec!["base.txt"]);
    assert_eq!(operation_count(&root), before);
    let refreshed = string_paths(&cli, &root, Snapshot::Refresh);
    assert_eq!(refreshed, vec!["base.txt", "unsnapped.txt"]);
    assert!(operation_count(&root) > before);
}

#[test]
fn reads_text_binary_large_missing_and_links_as_bytes() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = setup(&temp);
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

    let cli = JjCli::new();
    let ws = workspace(&cli, &root);
    assert_eq!(
        cli.read_file(&ws, &RepoPath::new("text.txt"))
            .expect("text"),
        FileContent::Text(FileText::new("line\n".into()))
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
fn blame_reports_committed_authors_dates_uncommitted_lines_and_leaves_the_repo_alone() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    run_jj(temp.path(), &["git", "init", "repo"]);
    let root = temp.path().join("repo");
    write_file(&root, "a.txt", b"one\ntwo\n");
    run_jj(&root, &["commit", "-m", "first line"]);
    run_jj(
        &root,
        &[
            "metaedit",
            "-r",
            "@-",
            "--author",
            "Ana <ana@example.test>",
            "--author-timestamp",
            "2023-11-14T22:13:20+00:00",
        ],
    );
    write_file(&root, "a.txt", b"one\nchanged\nthree\n");
    run_jj(&root, &["commit", "-m", "second line"]);
    run_jj(
        &root,
        &[
            "metaedit",
            "-r",
            "@-",
            "--author",
            "Bob <bob@example.test>",
            "--author-timestamp",
            "2023-11-15T22:13:20+00:00",
        ],
    );
    write_file(&root, "a.txt", b"one\nchanged\nthree\nlocal\n");
    run_jj(&root, &["status"]);

    let cli = JjCli::new();
    let ws = workspace(&cli, &root);
    let before = operation_count(&root);
    let blame = cli
        .blame(&ws, &RepoPath::new("a.txt"), "one\nchanged\nthree\nlocal\n")
        .expect("blame");
    assert_eq!(operation_count(&root), before, "blame created an operation");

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
fn listing_files_reopens_a_repository_recreated_at_the_same_path() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = setup(&temp);
    let cli = JjCli::new();
    assert_eq!(string_paths(&cli, &root, Snapshot::Skip), ["base.txt"]);

    fs::remove_dir_all(&root).unwrap();
    run_jj(temp.path(), &["git", "init", "repo"]);
    run_jj(&root, &["workspace", "rename", "replacement"]);
    write_file(&root, "new.txt", b"new\n");
    run_jj(&root, &["status"]);

    assert_eq!(string_paths(&cli, &root, Snapshot::Skip), ["new.txt"]);
}

#[test]
fn blame_marks_every_line_uncommitted_in_a_repository_without_commits() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    run_jj(temp.path(), &["git", "init", "repo"]);
    let root = temp.path().join("repo");
    write_file(&root, "new.txt", b"hola\nmundo\n");
    run_jj(&root, &["status"]);
    let cli = JjCli::new();
    let ws = workspace(&cli, &root);
    let before = operation_count(&root);
    let blame = cli
        .blame(&ws, &RepoPath::new("new.txt"), "hola\nmundo\n")
        .expect("uncommitted blame");
    assert_eq!(operation_count(&root), before);
    assert_eq!(blame.len(), 2);
    assert_eq!(blame.line(0).expect("line 1").commit, None);
    assert_eq!(blame.line(1).expect("line 2").commit, None);
}

#[test]
fn opening_blame_and_refresh_leave_divergent_operations_for_jj() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = setup(&temp);
    let cli = JjCli::new();
    let ws = workspace(&cli, &root);
    let operation = run_jj(&root, &["op", "log", "--no-graph", "-n", "1", "-T", "id"]);
    let pin = format!("--at-op={operation}");
    run_jj(&root, &[&pin, "describe", "-m", "one head"]);
    run_jj(&root, &[&pin, "describe", "-m", "other head"]);

    let entries = |directory: &str| {
        let mut entries: Vec<_> = fs::read_dir(root.join(".jj/repo").join(directory))
            .expect("operation files")
            .map(|entry| entry.expect("operation entry").file_name())
            .collect();
        entries.sort();
        entries
    };
    let heads = entries("op_heads/heads");
    let operations = entries("op_store/operations");
    assert_eq!(heads.len(), 2);

    let err = cli
        .blame(&ws, &RepoPath::new("base.txt"), "base\n")
        .unwrap_err();
    assert!(matches!(err, PortError::JjDivergentOperations));

    write_file(&root, "later.txt", b"later\n");
    let repo = cli.repo(&root).unwrap();
    assert!(matches!(
        JjCli::new().workspaces(&repo),
        Err(PortError::JjDivergentOperations)
    ));
    assert!(matches!(
        cli.list_files(&ws, Snapshot::Refresh),
        Err(PortError::JjDivergentOperations)
    ));
    assert_eq!(heads, entries("op_heads/heads"));
    assert_eq!(operations, entries("op_store/operations"));

    run_jj(&root, &["status"]);
    let files = cli.list_files(&ws, Snapshot::Refresh).unwrap();
    assert!(files.contains(&RepoPath::new("later.txt")));
}

#[test]
fn blame_checks_displayed_bytes_and_handles_lossy_content_and_nul_names() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = setup(&temp);
    write_file(&root, "dir/quoted\"a.txt", b"caf\xe9\r\nlast");
    write_file(&root, "empty.txt", b"");
    run_jj(
        &root,
        &[
            "--config",
            r#"user.name="Ana\u0000Test""#,
            "metaedit",
            "--update-author",
            "-m",
            "text",
        ],
    );
    let cli = JjCli::new();
    let ws = workspace(&cli, &root);
    let path = RepoPath::new("dir/quoted\"a.txt");
    let text = "caf�\r\nlast";
    let blame = cli.blame(&ws, &path, text).expect("lossy text");
    assert_eq!(blame.len(), 2);
    assert_eq!(blame.line(0).expect("line").author, "Ana␀Test");

    let count = operation_count(&root);
    write_file(&root, path.as_str(), b"inserted\ncaf\xe9\r\nlast");
    let err = cli.blame(&ws, &path, "inserted\ncaf�\r\nlast").unwrap_err();
    assert!(err.to_string().contains("does not match"), "{err}");
    assert!(cli.blame(&ws, &path, "different\r\nlast").is_err());
    assert!(cli.blame(&ws, &path, "caf�\r\nlast\n").is_err());
    assert_eq!(count, operation_count(&root));

    write_file(&root, "new.txt", b"new\nmore\n");
    for (path, text, count) in [("new.txt", "new\nmore\n", 2), ("empty.txt", "", 1)] {
        let blame = cli
            .blame(&ws, &RepoPath::new(path), text)
            .expect("uncommitted");
        assert_eq!(blame.len(), count);
        assert!((0..count).all(|line| blame.line(line).expect("line").commit.is_none()));
    }

    #[cfg(unix)]
    {
        fs::rename(root.join("dir"), temp.path().join("outside")).expect("move directory");
        std::os::unix::fs::symlink(temp.path().join("outside"), root.join("dir")).expect("symlink");
        let err = cli.blame(&ws, &path, text).unwrap_err();
        assert!(err.to_string().contains("escapes the checkout"), "{err}");
    }
}
