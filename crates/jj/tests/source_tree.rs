use std::collections::HashMap;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

use reviu_core::domain::files::MAX_FILE_BYTES;
use reviu_core::domain::workspace::{CommitId, RepoPath, Workspace};
use reviu_core::ports::{ContentId, SourceTree, Vcs};
use reviu_jj::JjCli;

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

fn head_commit(root: &Path, rev: &str) -> String {
    run_jj(root, &["log", "-r", rev, "--no-graph", "-T", "commit_id"])
        .trim()
        .to_string()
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

fn blob_content_id(bytes: &[u8]) -> ContentId {
    let mut child = Command::new("git")
        .args(["hash-object", "-t", "blob", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run git hash-object");
    child
        .stdin
        .take()
        .expect("git stdin")
        .write_all(bytes)
        .expect("write blob");
    let output = child.wait_with_output().expect("git hash-object");
    assert!(output.status.success());
    let oid = String::from_utf8(output.stdout).expect("hex oid");
    ContentId(u128::from_str_radix(&oid.trim()[..32], 16).expect("oid prefix"))
}

#[test]
fn reads_commit_working_copy_old_version_filter_and_order() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    run_jj(temp.path(), &["git", "init", "repo"]);
    let root = temp.path().join("repo");
    write_file(&root, "changed.txt", b"one\n");
    write_file(&root, "keep.txt", b"keep\n");
    write_file(&root, "dir/other.md", b"md\n");
    run_jj(&root, &["commit", "-m", "base"]);
    let base = head_commit(&root, "@-");

    write_file(&root, "changed.txt", b"two\n");
    write_file(&root, "new.txt", b"new\n");
    run_jj(&root, &["status"]);
    let working_copy = head_commit(&root, "@");

    let cli = JjCli::new();
    let ws = workspace(&cli, &root);
    let base_tree = cli
        .source_tree(&ws, &CommitId::new(base.clone()), &|_| true)
        .expect("base tree");
    assert_eq!(
        names(base_tree.as_ref()),
        ["changed.txt", "dir/other.md", "keep.txt"]
    );
    assert_eq!(
        read_tree(base_tree.as_ref()),
        vec![
            ("changed.txt".to_string(), Some(b"one\n".to_vec())),
            ("dir/other.md".to_string(), Some(b"md\n".to_vec())),
            ("keep.txt".to_string(), Some(b"keep\n".to_vec())),
        ]
    );

    let copy_tree = cli
        .source_tree(&ws, &CommitId::new(working_copy.clone()), &|_| true)
        .expect("working copy tree");
    assert_eq!(
        names(copy_tree.as_ref()),
        ["changed.txt", "dir/other.md", "keep.txt", "new.txt"]
    );
    assert_eq!(
        read_tree(copy_tree.as_ref()),
        vec![
            ("changed.txt".to_string(), Some(b"two\n".to_vec())),
            ("dir/other.md".to_string(), Some(b"md\n".to_vec())),
            ("keep.txt".to_string(), Some(b"keep\n".to_vec())),
            ("new.txt".to_string(), Some(b"new\n".to_vec())),
        ]
    );

    let base_files: HashMap<_, _> = base_tree
        .files()
        .iter()
        .map(|file| (file.path.as_str().to_string(), file.content))
        .collect();
    let copy_files: HashMap<_, _> = copy_tree
        .files()
        .iter()
        .map(|file| (file.path.as_str().to_string(), file.content))
        .collect();
    assert_eq!(base_files["keep.txt"], copy_files["keep.txt"]);
    assert_ne!(base_files["changed.txt"], copy_files["changed.txt"]);
    assert_eq!(base_files["changed.txt"], Some(blob_content_id(b"one\n")));
    assert_eq!(copy_files["changed.txt"], Some(blob_content_id(b"two\n")));

    let filtered = cli
        .source_tree(&ws, &CommitId::new(working_copy), &|path| {
            path.ends_with(".md") || path == "new.txt"
        })
        .expect("filtered tree");
    assert_eq!(names(filtered.as_ref()), ["dir/other.md", "new.txt"]);
    assert_eq!(
        read_tree(filtered.as_ref()),
        vec![
            ("dir/other.md".to_string(), Some(b"md\n".to_vec())),
            ("new.txt".to_string(), Some(b"new\n".to_vec())),
        ]
    );

    run_jj(
        &root,
        &[
            "config",
            "set",
            "--repo",
            "snapshot.max-new-file-size",
            "10MiB",
        ],
    );
    write_file(&root, "big.dat", &vec![b'x'; MAX_FILE_BYTES as usize + 1]);
    run_jj(&root, &["status"]);
    let big_commit = head_commit(&root, "@");
    let big_tree = cli
        .source_tree(&ws, &CommitId::new(big_commit), &|path| path == "big.dat")
        .expect("big tree");
    let mut reader = big_tree.reader().expect("reader");
    assert!(reader.read(0).expect("read big").is_none());
}

#[test]
fn reads_the_git_object_store_of_a_non_colocated_secondary_workspace() {
    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    run_jj(temp.path(), &["git", "init", "--no-colocate", "repo"]);
    let root = temp.path().join("repo");
    write_file(&root, "one.txt", b"one\n");
    write_file(&root, "dir/two.txt", b"two\n");
    run_jj(&root, &["commit", "-m", "base"]);
    let base = head_commit(&root, "@-");

    let second = temp.path().join("second");
    run_jj(
        &root,
        &[
            "workspace",
            "add",
            "--name",
            "second",
            "-r",
            &base,
            second.to_str().expect("second path"),
        ],
    );
    write_file(&second, "second-new.txt", b"second\n");
    run_jj(&second, &["status"]);
    let second_head = head_commit(&second, "@");

    let cli = JjCli::new();
    let main_ws = workspace(&cli, &root);
    let second_ws = workspace(&cli, &second);
    let main_tree = cli
        .source_tree(&main_ws, &CommitId::new(base.clone()), &|_| true)
        .expect("main tree");
    assert_eq!(names(main_tree.as_ref()), ["dir/two.txt", "one.txt"]);
    assert_eq!(
        read_tree(main_tree.as_ref()),
        vec![
            ("dir/two.txt".to_string(), Some(b"two\n".to_vec())),
            ("one.txt".to_string(), Some(b"one\n".to_vec())),
        ]
    );

    let second_tree = cli
        .source_tree(&second_ws, &CommitId::new(second_head), &|_| true)
        .expect("second tree");
    assert_eq!(
        names(second_tree.as_ref()),
        ["dir/two.txt", "one.txt", "second-new.txt"]
    );

    let shared = cli
        .source_tree(&second_ws, &CommitId::new(base), &|_| true)
        .expect("shared tree");
    let expected = read_tree(shared.as_ref());
    std::thread::scope(|scope| {
        for _ in 0..2 {
            let tree = Arc::clone(&shared);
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
}

#[cfg(unix)]
#[test]
fn keeps_executables_and_leaves_symlinks_out() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    if !jj_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("temp dir");
    run_jj(temp.path(), &["git", "init", "repo"]);
    let root = temp.path().join("repo");
    write_file(&root, "plain.txt", b"plain\n");
    write_file(&root, "script.sh", b"#!/bin/sh\n");
    fs::set_permissions(root.join("script.sh"), fs::Permissions::from_mode(0o755)).expect("chmod");
    symlink("plain.txt", root.join("link.txt")).expect("symlink");
    run_jj(&root, &["status"]);
    let working_copy = head_commit(&root, "@");

    let cli = JjCli::new();
    let ws = workspace(&cli, &root);
    let tree = cli
        .source_tree(&ws, &CommitId::new(working_copy), &|_| true)
        .expect("tree");
    assert_eq!(names(tree.as_ref()), ["plain.txt", "script.sh"]);
    assert_eq!(
        read_tree(tree.as_ref()),
        vec![
            ("plain.txt".to_string(), Some(b"plain\n".to_vec())),
            ("script.sh".to_string(), Some(b"#!/bin/sh\n".to_vec())),
        ]
    );
    assert_eq!(
        tree.files()[1].content,
        Some(blob_content_id(b"#!/bin/sh\n"))
    );
    assert!(
        tree.files()
            .iter()
            .all(|file| file.path != RepoPath::new("link.txt"))
    );
}
