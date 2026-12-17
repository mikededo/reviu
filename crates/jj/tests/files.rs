use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use reviu_core::domain::files::{FileContent, FileText, MAX_FILE_BYTES};
use reviu_core::domain::workspace::{RepoPath, Workspace};
use reviu_core::ports::{Snapshot, Vcs};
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
