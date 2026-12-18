//! Driven adapter: the `jj` CLI behind the `Vcs` port.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::files::{BlameLine, FileBlame, FileContent, MAX_FILE_BYTES};
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, Repo, RepoPath, Revision, StackGraph, StackNode, Workspace,
    WorkspaceParent, workspace_parents,
};
use reviu_core::ports::{PortError, Snapshot, Vcs};

const GLOBAL_ARGS: [&str; 2] = ["--color=never", "--no-pager"];

const WORKSPACES_TEMPLATE: &str = concat!(
    r#"self.name() ++ "\0""#,
    r#" ++ self.root() ++ "\0""#,
    r#" ++ self.target().commit_id() ++ "\0""#,
    r#" ++ self.target().change_id() ++ "\0""#,
    r#" ++ self.target().description() ++ "\0""#,
    r#" ++ self.target().committer().timestamp().format("%s") ++ "\0""#
);

const FIELD_COUNT: usize = 6;
const REVISION_LIMIT: usize = 100;
const REVISION_FIELD_COUNT: usize = 3;
const SHA1_HEX_LEN: usize = 40;
const SHA256_HEX_LEN: usize = 64;

const REVISIONS_TEMPLATE: &str = concat!(
    r#"self.commit_id() ++ "\0""#,
    r#" ++ self.change_id() ++ "\0""#,
    r#" ++ self.description() ++ "\0""#
);

const STACK_LIMIT: usize = 4096;
const STACK_FRAME_REVSET: &str = "fork_point(trunk() | @) | @ | trunk()";

const STACK_FRAME_TEMPLATE: &str = concat!(
    r#"if(self.current_working_copy(), "head " ++ self.commit_id() ++ "\0", "")"#,
    r#" ++ if(self.contained_in("fork_point(trunk() | @)"), "base " ++ self.commit_id() ++ "\0", "")"#,
    r#" ++ if(self.contained_in("trunk()"), self.local_bookmarks().map(|b| if(b.conflict(), "", "trunk " ++ b.name() ++ "\0")).join("") ++ self.remote_bookmarks().map(|b| if(b.conflict(), "", "trunk " ++ b.name() ++ "\0")).join(""), "")"#
);

#[derive(Debug, Clone)]
struct StackFrame {
    base: CommitId,
    head: CommitId,
    base_name: String,
}

const STACK_NODES_TEMPLATE: &str = concat!(
    r#""node\0" ++ self.commit_id() ++ "\0""#,
    r#" ++ self.description().first_line() ++ "\0""#,
    r#" ++ if(self.empty(), "1", "0") ++ "\0""#,
    r#" ++ self.parents().map(|p| "parent\0" ++ p.commit_id() ++ "\0").join("")"#,
    r#" ++ self.local_bookmarks().map(|b| if(b.conflict(), "", "ref\0" ++ b.name() ++ "\0")).join("")"#,
    r#" ++ "end\0""#
);

const BLAME_TEMPLATE: &str = concat!(
    r#"self.commit().commit_id() ++ "\0""#,
    r#" ++ self.commit().author().name().replace("\0", "␀").replace("\n", " ") ++ "\0""#,
    r#" ++ self.commit().author().timestamp().format("%s") ++ "\0""#,
    r#" ++ self.commit().description().first_line().replace("\0", "␀") ++ "\0""#,
    r#" ++ if(self.commit().current_working_copy(), "1", "0") ++ "\0""#,
    r#" ++ if(self.commit().description().trim() == "", "0", "1") ++ "\0""#,
    r#" ++ self.line_number() ++ "\0" ++ self.content()"#
);
const BLAME_FIELD_COUNT: usize = 8;

#[derive(Debug, Clone)]
pub struct JjCli {
    binary: PathBuf,
}

impl Default for JjCli {
    fn default() -> Self {
        Self::new()
    }
}

impl JjCli {
    pub fn new() -> Self {
        Self {
            binary: PathBuf::from("jj"),
        }
    }

    pub fn with_binary(binary: impl Into<PathBuf>) -> Self {
        Self {
            binary: binary.into(),
        }
    }

    fn command_line(&self, args: &[OsString]) -> String {
        let mut parts = vec![self.binary.display().to_string()];
        parts.extend(GLOBAL_ARGS.iter().map(|arg| (*arg).to_string()));
        parts.extend(args.iter().map(|arg| arg.to_string_lossy().into_owned()));
        parts.join(" ")
    }

    fn output(&self, args: &[OsString], cwd: Option<&Path>) -> Result<Output, PortError> {
        let mut command = Command::new(&self.binary);
        command.args(GLOBAL_ARGS).args(args);
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        command.output().map_err(|error| {
            let command = self.command_line(args);
            let message = if error.kind() == ErrorKind::NotFound {
                format!(
                    "binary `{}` not found ({command}): {error}",
                    self.binary.display()
                )
            } else {
                format!("failed to run `{command}`: {error}")
            };
            PortError::Io(std::io::Error::new(error.kind(), message))
        })
    }

    fn run(&self, args: &[OsString]) -> Result<String, PortError> {
        self.run_in(None, args)
    }

    fn checked_output(&self, cwd: Option<&Path>, args: &[OsString]) -> Result<Output, PortError> {
        let output = self.output(args, cwd)?;
        if !output.status.success() {
            return Err(PortError::CommandFailed {
                command: self.command_line(args),
                stderr: String::from_utf8_lossy(&output.stderr)
                    .trim_end()
                    .to_string(),
            });
        }
        Ok(output)
    }

    fn run_in(&self, cwd: Option<&Path>, args: &[OsString]) -> Result<String, PortError> {
        let output = self.checked_output(cwd, args)?;
        String::from_utf8(output.stdout).map_err(|error| {
            PortError::InvalidData(format!(
                "invalid UTF-8 in output of `{}`: {error}",
                self.command_line(args)
            ))
        })
    }

    fn workspace_root(&self, cwd: &Path) -> Result<PathBuf, PortError> {
        let args = vec![
            OsString::from("--ignore-working-copy"),
            OsString::from("root"),
        ];
        let output = self.output(&args, Some(cwd))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr)
                .trim_end()
                .to_string();
            let lower = stderr.to_ascii_lowercase();
            if lower.contains("no jj repo") || lower.contains("not a jj repo") {
                return Err(PortError::NotARepo(cwd.to_path_buf()));
            }
            return Err(PortError::CommandFailed {
                command: self.command_line(&args),
                stderr,
            });
        }
        let stdout = String::from_utf8(output.stdout).map_err(|error| {
            PortError::InvalidData(format!("invalid UTF-8 in jj root: {error}"))
        })?;
        let root = stdout.trim();
        if root.is_empty() {
            return Err(PortError::InvalidData(
                "jj root returned an empty path".to_string(),
            ));
        }
        Ok(fs::canonicalize(PathBuf::from(root))?)
    }

    fn main_repo_root(workspace_root: &Path) -> Result<PathBuf, PortError> {
        let dot_jj = workspace_root.join(".jj");
        let marker = dot_jj.join("repo");
        let metadata = fs::metadata(&marker)?;
        let repo_dir = if metadata.is_dir() {
            fs::canonicalize(&marker)?
        } else if metadata.is_file() {
            let pointer = fs::read_to_string(&marker)?;
            let pointer = pointer.trim();
            if pointer.is_empty() {
                return Err(PortError::InvalidData(format!(
                    "empty repository pointer in {}",
                    marker.display()
                )));
            }
            let pointed = Path::new(pointer);
            let resolved = if pointed.is_absolute() {
                pointed.to_path_buf()
            } else {
                dot_jj.join(pointed)
            };
            fs::canonicalize(resolved)?
        } else {
            return Err(PortError::InvalidData(format!(
                "{} is neither a directory nor a file",
                marker.display()
            )));
        };
        repo_dir
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .ok_or_else(|| {
                PortError::InvalidData(format!(
                    "repository directory {} has no main workspace root",
                    repo_dir.display()
                ))
            })
    }

    fn exact_commit_revset(id: &str) -> String {
        format!("exactly(commit_id(\"{id}\"), 1)")
    }

    fn ensure_commit(&self, path: &Path, id: &str) -> Result<(), PortError> {
        let args = vec![
            OsString::from("--ignore-working-copy"),
            OsString::from("-R"),
            path.as_os_str().to_os_string(),
            OsString::from("log"),
            OsString::from("-r"),
            OsString::from(Self::exact_commit_revset(id)),
            OsString::from("--no-graph"),
            OsString::from("-T"),
            OsString::from("self.commit_id()"),
        ];
        if self.run(&args)?.trim() != id {
            return Err(PortError::InvalidData("expected a full commit ID".into()));
        }
        Ok(())
    }

    fn working_copy(&self, path: &Path, snapshot: Snapshot) -> Result<CommitId, PortError> {
        let mut args = Vec::new();
        if snapshot == Snapshot::Skip {
            args.push(OsString::from("--ignore-working-copy"));
        }
        args.extend([
            "-R".into(),
            path.as_os_str().to_owned(),
            "log".into(),
            "-r".into(),
            "@".into(),
            "--no-graph".into(),
            "-T".into(),
            "self.commit_id()".into(),
        ]);
        let id = CommitId::new(self.run(&args)?.trim());
        validated_oid(&id, "head")?;
        Ok(id)
    }

    fn revisions_log(&self, path: &Path) -> Result<String, PortError> {
        let args = vec![
            OsString::from("--ignore-working-copy"),
            OsString::from("-R"),
            path.as_os_str().to_os_string(),
            OsString::from("log"),
            OsString::from("-r"),
            OsString::from(format!("ancestors(@, {REVISION_LIMIT})")),
            OsString::from("-n"),
            OsString::from(REVISION_LIMIT.to_string()),
            OsString::from("--no-graph"),
            OsString::from("-T"),
            OsString::from(REVISIONS_TEMPLATE),
        ];
        self.run(&args)
    }

    fn list_workspaces(&self, path: &Path) -> Result<Vec<Workspace>, PortError> {
        let args = vec![
            OsString::from("--ignore-working-copy"),
            OsString::from("-R"),
            path.as_os_str().to_os_string(),
            OsString::from("workspace"),
            OsString::from("list"),
            OsString::from("-T"),
            OsString::from(WORKSPACES_TEMPLATE),
        ];
        let stdout = self.run(&args)?;
        parse_workspaces(&stdout)
    }

    fn stack_frame(&self, path: &Path) -> Result<StackFrame, PortError> {
        let args = vec![
            OsString::from("--ignore-working-copy"),
            OsString::from("-R"),
            path.as_os_str().to_os_string(),
            OsString::from("log"),
            OsString::from("-r"),
            OsString::from(STACK_FRAME_REVSET),
            OsString::from("--no-graph"),
            OsString::from("-T"),
            OsString::from(STACK_FRAME_TEMPLATE),
        ];
        let stdout = self.run(&args)?;
        parse_stack_frame(&stdout)
    }

    fn stack_nodes(
        &self,
        path: &Path,
        frame: &StackFrame,
        workspaces: &[Workspace],
    ) -> Result<Vec<StackNode>, PortError> {
        let base_rev = Self::exact_commit_revset(frame.base.as_str());
        let head_rev = Self::exact_commit_revset(frame.head.as_str());
        let active = format!("({base_rev}..{head_rev})");
        let revset = format!("{active} | ({active}:: & ::(bookmarks() | working_copies()))");
        let args = vec![
            OsString::from("--ignore-working-copy"),
            OsString::from("-R"),
            path.as_os_str().to_os_string(),
            OsString::from("log"),
            OsString::from("-r"),
            OsString::from(revset),
            OsString::from("-n"),
            OsString::from((STACK_LIMIT + 1).to_string()),
            OsString::from("--no-graph"),
            OsString::from("-T"),
            OsString::from(STACK_NODES_TEMPLATE),
        ];
        let stdout = self.run(&args)?;
        parse_stack_nodes(&stdout, workspaces)
    }

    fn diff_patch(
        &self,
        path: &Path,
        base: &CommitId,
        head: &CommitId,
    ) -> Result<String, PortError> {
        let args = vec![
            OsString::from("--ignore-working-copy"),
            OsString::from("-R"),
            path.as_os_str().to_os_string(),
            // The refresh shortcut relies on a stable rendering for fixed endpoints.
            OsString::from("--config=diff.git.show-path-prefix=true"),
            OsString::from(r#"--config=ui.conflict-marker-style="diff""#),
            OsString::from("diff"),
            OsString::from("--git"),
            OsString::from("--context=3"),
            OsString::from("--from"),
            OsString::from(Self::exact_commit_revset(base.as_str())),
            OsString::from("--to"),
            OsString::from(Self::exact_commit_revset(head.as_str())),
        ];
        self.run(&args)
    }

    fn diff_between(&self, path: &Path, base: CommitId, head: CommitId) -> Result<Diff, PortError> {
        let patch = self.diff_patch(path, &base, &head)?;
        let files = parse_git_patch(&patch)
            .map_err(|error| PortError::InvalidData(format!("invalid git patch: {error}")))?;
        Ok(Diff {
            range: DiffRange { base, head },
            files,
        })
    }

    fn diff_range(&self, path: &Path, snapshot: Snapshot) -> Result<DiffRange, PortError> {
        const BASE: &str = "fork_point(trunk() | @)";
        let template = format!(
            r#"if(self.current_working_copy(), "head " ++ self.commit_id() ++ "\n") ++ if(self.contained_in("{BASE}"), "base " ++ self.commit_id() ++ "\n")"#
        );
        let mut args = Vec::new();
        if snapshot == Snapshot::Skip {
            args.push(OsString::from("--ignore-working-copy"));
        }
        args.extend([
            OsString::from("-R"),
            path.as_os_str().to_os_string(),
            OsString::from("log"),
            OsString::from("-r"),
            OsString::from(format!("@ | {BASE}")),
            OsString::from("--no-graph"),
            OsString::from("-T"),
            OsString::from(template),
        ]);
        let stdout = self.run(&args)?;
        let mut head = None;
        let mut base = None;
        for line in stdout.lines() {
            match line.split_once(' ') {
                Some(("head", id)) if head.is_none() && !id.is_empty() => {
                    head = Some(CommitId::new(id));
                }
                Some(("base", id)) if base.is_none() && !id.is_empty() => {
                    base = Some(CommitId::new(id));
                }
                _ => {
                    return Err(PortError::InvalidData(
                        "invalid or ambiguous jj diff range".into(),
                    ));
                }
            }
        }
        Ok(DiffRange {
            head: head.ok_or_else(|| PortError::InvalidData("workspace head is empty".into()))?,
            base: base.ok_or_else(|| PortError::InvalidData("fork point is empty".into()))?,
        })
    }
}

impl Vcs for JjCli {
    fn checkout_root(&self, cwd: &Path) -> Result<PathBuf, PortError> {
        self.workspace_root(cwd)
    }

    fn repo(&self, cwd: &Path) -> Result<Repo, PortError> {
        let workspace_root = self.workspace_root(cwd)?;
        let root = Self::main_repo_root(&workspace_root)?;
        let name = root
            .file_name()
            .and_then(OsStr::to_str)
            .map(str::to_string)
            .ok_or_else(|| {
                PortError::InvalidData(format!("repository root {} has no name", root.display()))
            })?;
        Ok(Repo { root, name })
    }

    fn workspaces(&self, repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        self.list_workspaces(&repo.root)
    }

    fn workspace_parents(
        &self,
        repo: &Repo,
    ) -> Result<BTreeMap<String, WorkspaceParent>, PortError> {
        let workspaces: Vec<_> = self
            .list_workspaces(&repo.root)?
            .into_iter()
            .filter(|workspace| !workspace.is_default)
            .collect();
        let log = |revset: &str, template: &str| {
            self.run(&[
                "--ignore-working-copy".into(),
                "-R".into(),
                repo.root.as_os_str().to_owned(),
                "log".into(),
                "--no-graph".into(),
                "-r".into(),
                revset.into(),
                "-T".into(),
                template.into(),
            ])
        };
        let trunk = parse_commit_id(log("trunk()", "commit_id")?.trim(), "trunk")?;
        let revset = format!(
            "::working_copies() ~ ::{}",
            Self::exact_commit_revset(trunk.as_str())
        );
        let nodes = parse_stack_nodes(&log(&revset, STACK_NODES_TEMPLATE)?, &[])?;
        Ok(workspace_parents(&trunk, &workspaces, &nodes))
    }

    fn stack_graph(&self, ws: &Workspace) -> Result<Option<StackGraph>, PortError> {
        let frame = self.stack_frame(&ws.path)?;
        if frame.head == frame.base {
            return Ok(None);
        }
        let workspaces = self.list_workspaces(&ws.path)?;
        let nodes = self.stack_nodes(&ws.path, &frame, &workspaces)?;
        if nodes.len() > STACK_LIMIT {
            return Ok(None);
        }
        Ok(Some(StackGraph {
            base: frame.base,
            base_name: frame.base_name,
            head: frame.head,
            nodes,
        }))
    }

    fn file_at(
        &self,
        ws: &Workspace,
        revision: &CommitId,
        path: &RepoPath,
    ) -> Result<String, PortError> {
        // Even after "--", jj parses the argument as a fileset expression.
        let literal = path.as_str().replace('\\', "\\\\").replace('"', "\\\"");
        self.run(&[
            "--ignore-working-copy".into(),
            "-R".into(),
            ws.path.as_os_str().to_owned(),
            "file".into(),
            "show".into(),
            "-r".into(),
            revision.as_str().into(),
            "--".into(),
            format!("root-file:\"{literal}\"").into(),
        ])
    }

    fn list_files(&self, ws: &Workspace, snapshot: Snapshot) -> Result<Vec<RepoPath>, PortError> {
        let mut args = Vec::new();
        if snapshot == Snapshot::Skip {
            args.push(OsString::from("--ignore-working-copy"));
        }
        args.extend([
            OsString::from("-R"),
            ws.path.as_os_str().to_os_string(),
            OsString::from("file"),
            OsString::from("list"),
            OsString::from("-r"),
            OsString::from("@"),
            OsString::from("-T"),
            OsString::from(r#"path ++ "\0""#),
        ]);
        let stdout = self.run(&args)?;
        let mut paths = parse_file_list(&stdout)?;
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    fn read_file(&self, ws: &Workspace, path: &RepoPath) -> Result<FileContent, PortError> {
        read_worktree_content(&ws.path, path)
    }

    fn blame(&self, ws: &Workspace, path: &RepoPath, text: &str) -> Result<FileBlame, PortError> {
        resolve_worktree_entry(&ws.path, path)?;
        if text.is_empty() {
            return Ok(FileBlame::uncommitted(text));
        }
        let cwd = Some(ws.path.as_path());
        // Pinning prevents operation merges; op log can still snapshot unless told not to.
        let op_args = [
            "--ignore-working-copy",
            "--at-op=@",
            "op",
            "log",
            "--no-graph",
            "-n",
            "1",
            "-T",
            "id",
        ]
        .map(OsString::from);
        let operation = self.run_in(cwd, &op_args)?;
        let at_op = format!("--at-op={operation}");

        let quoted_path = path.as_str().replace('\\', "\\\\").replace('"', "\\\"");
        let fileset = format!("root-file:\"{quoted_path}\"");
        let list_args = [
            "--ignore-working-copy",
            at_op.as_str(),
            "file",
            "list",
            "-r",
            "@",
            "-T",
            "path",
            "--",
            &fileset,
        ]
        .map(OsString::from);
        if self.run_in(cwd, &list_args)?.is_empty() {
            return Ok(FileBlame::uncommitted(text));
        }

        let args = [
            "--ignore-working-copy",
            at_op.as_str(),
            "file",
            "annotate",
            "-r",
            "@",
            "-T",
            BLAME_TEMPLATE,
            "--",
            path.as_str(),
        ]
        .map(OsString::from);
        let output = self.checked_output(cwd, &args)?;
        parse_jj_blame(&String::from_utf8_lossy(&output.stdout), text)
    }

    fn diff(&self, _repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError> {
        let range = self.diff_range(&ws.path, snapshot)?;
        self.diff_between(&ws.path, range.base, range.head)
    }

    fn diff_if_changed(
        &self,
        _repo: &Repo,
        ws: &Workspace,
        snapshot: Snapshot,
        previous: &Diff,
    ) -> Result<Option<Diff>, PortError> {
        let range = self.diff_range(&ws.path, snapshot)?;
        if range.base == previous.range.base && range.head == previous.range.head {
            return Ok(None);
        }
        self.diff_between(&ws.path, range.base, range.head)
            .map(Some)
    }

    fn list_revisions(&self, ws: &Workspace) -> Result<Vec<Revision>, PortError> {
        let stdout = self.revisions_log(&ws.path)?;
        parse_revisions(&stdout)
    }

    fn compare(
        &self,
        _repo: &Repo,
        ws: &Workspace,
        base: &CommitId,
        head: Option<&CommitId>,
        snapshot: Snapshot,
    ) -> Result<Diff, PortError> {
        let base_oid = validated_oid(base, "base")?;
        match head {
            Some(head) => {
                let head_oid = validated_oid(head, "head")?;
                self.ensure_commit(&ws.path, head_oid)?;
                self.ensure_commit(&ws.path, base_oid)?;
                self.diff_between(&ws.path, base.clone(), head.clone())
            }
            None => {
                self.ensure_commit(&ws.path, base_oid)?;
                let head = self.working_copy(&ws.path, snapshot)?;
                self.diff_between(&ws.path, base.clone(), head)
            }
        }
    }
}

fn parse_file_list(stdout: &str) -> Result<Vec<RepoPath>, PortError> {
    if stdout.is_empty() {
        return Ok(Vec::new());
    }
    let mut fields: Vec<&str> = stdout.split('\0').collect();
    if fields.last() != Some(&"") {
        return Err(PortError::InvalidData(
            "file list output is missing its trailing separator".to_string(),
        ));
    }
    fields.pop();
    Ok(fields.into_iter().map(RepoPath::new).collect())
}

fn read_bounded(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut data)?;
    Ok(data)
}

fn is_gone(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

fn safe_worktree_path(path: &RepoPath) -> Result<PathBuf, PortError> {
    let relative = Path::new(path.as_str());
    if relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
    {
        return Err(PortError::InvalidData(format!(
            "invalid working tree path `{path}`"
        )));
    }
    Ok(relative.to_path_buf())
}

fn parse_jj_blame(stdout: &str, text: &str) -> Result<FileBlame, PortError> {
    let mismatch =
        || PortError::InvalidData("jj annotation does not match the displayed text".into());
    let mut displayed = text.split_inclusive('\n');
    let mut entries: Vec<BlameLine> = Vec::new();
    let mut entry_by_commit: BTreeMap<Option<String>, u32> = BTreeMap::new();
    let mut lines: Vec<u32> = Vec::new();
    for (index, record) in stdout.split_inclusive('\n').enumerate() {
        let fields: Vec<&str> = record.splitn(BLAME_FIELD_COUNT, '\0').collect();
        if fields.len() != BLAME_FIELD_COUNT {
            return Err(PortError::InvalidData(format!(
                "jj blame line has {} fields, expected {BLAME_FIELD_COUNT}",
                fields.len()
            )));
        }
        if displayed.next() != Some(fields[7]) {
            return Err(mismatch());
        }
        let line_number = fields[6].parse::<usize>().map_err(|_| {
            PortError::InvalidData(format!("invalid jj blame line number `{}`", fields[6]))
        })?;
        if line_number != index + 1 {
            return Err(PortError::InvalidData(format!(
                "jj blame reported line {line_number} out of order"
            )));
        }
        let commit = fields[0];
        if !is_full_hex_oid(commit) {
            return Err(PortError::InvalidData(format!(
                "jj blame has invalid commit id `{commit}`"
            )));
        }
        let current_working_copy = parse_bool_field(fields[4], "working copy flag")?;
        let has_description = parse_bool_field(fields[5], "description flag")?;
        let uncommitted = current_working_copy && !has_description;
        let key = if uncommitted {
            None
        } else {
            Some(commit.to_string())
        };
        let entry = if let Some(&entry) = entry_by_commit.get(&key) {
            entry
        } else {
            let blame_line = if uncommitted {
                BlameLine {
                    commit: None,
                    author: String::new(),
                    time: None,
                    summary: String::new(),
                }
            } else {
                let time = if fields[2].is_empty() {
                    None
                } else {
                    Some(fields[2].parse::<i64>().map_err(|_| {
                        PortError::InvalidData(format!(
                            "invalid jj blame author time `{}`",
                            fields[2]
                        ))
                    })?)
                };
                BlameLine {
                    commit: Some(CommitId::new(commit)),
                    author: fields[1].to_string(),
                    time,
                    summary: fields[3].to_string(),
                }
            };
            let index = u32::try_from(entries.len())
                .map_err(|_| PortError::InvalidData("jj blame has too many entries".to_string()))?;
            entries.push(blame_line);
            entry_by_commit.insert(key, index);
            index
        };
        lines.push(entry);
    }
    if displayed.next().is_some() {
        return Err(mismatch());
    }
    Ok(FileBlame::new(lines, entries))
}

fn parse_bool_field(value: &str, label: &str) -> Result<bool, PortError> {
    match value {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(PortError::InvalidData(format!(
            "invalid jj blame {label} `{value}`"
        ))),
    }
}

enum ResolvedWorktreeEntry {
    Symlink(PathBuf),
    File(PathBuf),
}

fn resolve_worktree_entry(
    worktree: &Path,
    path: &RepoPath,
) -> Result<ResolvedWorktreeEntry, PortError> {
    let relative_buf = safe_worktree_path(path)?;
    let relative = relative_buf.as_path();
    let root = fs::canonicalize(worktree)?;
    let outside =
        || PortError::InvalidData(format!("working tree path `{path}` escapes the checkout"));
    let parent = relative.parent().ok_or_else(outside)?;
    let parent = fs::canonicalize(root.join(parent))?;
    if !parent.starts_with(&root) {
        return Err(outside());
    }
    let file = parent.join(relative.file_name().ok_or_else(outside)?);
    let kind = fs::symlink_metadata(&file)?.file_type();
    if kind.is_symlink() {
        return Ok(ResolvedWorktreeEntry::Symlink(fs::read_link(&file)?));
    }
    if !kind.is_file() {
        return Err(PortError::InvalidData(format!(
            "working tree path `{path}` is not a file"
        )));
    }
    let resolved = fs::canonicalize(&file)?;
    if !resolved.starts_with(&root) {
        return Err(outside());
    }
    Ok(ResolvedWorktreeEntry::File(resolved))
}

fn read_worktree_content(worktree: &Path, path: &RepoPath) -> Result<FileContent, PortError> {
    let resolved = match resolve_worktree_entry(worktree, path) {
        Ok(ResolvedWorktreeEntry::File(resolved)) => resolved,
        Ok(ResolvedWorktreeEntry::Symlink(target)) => {
            return Ok(FileContent::from_bytes(
                target.to_string_lossy().into_owned().into_bytes(),
            ));
        }
        Err(PortError::Io(error)) if is_gone(&error) => return Ok(FileContent::Missing),
        Err(error) => return Err(error),
    };
    let metadata = match fs::metadata(&resolved) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(FileContent::Missing),
        Err(error) => return Err(PortError::Io(error)),
    };
    let bytes = metadata.len();
    if bytes > MAX_FILE_BYTES {
        return Ok(FileContent::TooLarge { bytes });
    }
    let data = match read_bounded(&resolved) {
        Ok(data) => data,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(FileContent::Missing),
        Err(error) => return Err(PortError::Io(error)),
    };
    Ok(FileContent::from_bytes(data))
}

fn parse_workspaces(stdout: &str) -> Result<Vec<Workspace>, PortError> {
    let mut fields: Vec<&str> = stdout.split('\0').collect();
    if fields.last() != Some(&"") {
        return Err(PortError::InvalidData(
            "workspace list output is missing its trailing separator".to_string(),
        ));
    }
    fields.pop();
    if !fields.len().is_multiple_of(FIELD_COUNT) {
        return Err(PortError::InvalidData(format!(
            "workspace list output has {} fields, expected a multiple of {FIELD_COUNT}",
            fields.len()
        )));
    }
    let mut workspaces = Vec::new();
    for chunk in fields.as_chunks::<FIELD_COUNT>().0 {
        let name = required_field(chunk[0], "workspace name")?;
        let path = required_field(chunk[1], "workspace path")?;
        let commit = required_field(chunk[2], "workspace commit id")?;
        let change = required_field(chunk[3], "workspace change id")?;
        let description = chunk[4].lines().next().unwrap_or("").to_string();
        // A timestamp jj cannot format only loses the ordering, not the workspace.
        let active_at = chunk[5].parse().ok();
        workspaces.push(Workspace {
            name: name.to_string(),
            path: PathBuf::from(path),
            head: Revision {
                commit: CommitId::new(commit),
                change: ChangeId::new(change),
                description,
            },
            is_default: name == "default",
            active_at,
        });
    }
    Ok(workspaces)
}

fn parse_stack_frame(stdout: &str) -> Result<StackFrame, PortError> {
    let mut tokens: Vec<&str> = stdout.split('\0').collect();
    if tokens.last() != Some(&"") {
        return Err(PortError::InvalidData(
            "stack frame output is missing its trailing separator".to_string(),
        ));
    }
    tokens.pop();
    let mut head = None;
    let mut base = None;
    let mut trunk_refs = Vec::new();
    for token in tokens {
        let Some((kind, value)) = token.split_once(' ') else {
            return Err(PortError::InvalidData(
                "invalid stack frame record".to_string(),
            ));
        };
        match kind {
            "head" => {
                if head.is_some() {
                    return Err(PortError::InvalidData("ambiguous stack head".to_string()));
                }
                head = Some(parse_commit_id(value, "stack head")?);
            }
            "base" => {
                if base.is_some() {
                    return Err(PortError::InvalidData("ambiguous stack base".to_string()));
                }
                base = Some(parse_commit_id(value, "stack base")?);
            }
            "trunk" => trunk_refs.push(value),
            _ => {
                return Err(PortError::InvalidData(format!(
                    "unknown stack frame record `{kind}`"
                )));
            }
        }
    }
    let head = head.ok_or_else(|| PortError::InvalidData("stack head is missing".into()))?;
    let base = base.ok_or_else(|| PortError::InvalidData("stack base is missing".into()))?;
    trunk_refs.sort_unstable();
    trunk_refs.dedup();
    let base_name = if trunk_refs.contains(&"main") {
        "main"
    } else if trunk_refs.contains(&"master") {
        "master"
    } else if let [name] = trunk_refs.as_slice() {
        name
    } else {
        "trunk"
    }
    .to_string();
    Ok(StackFrame {
        base,
        head,
        base_name,
    })
}

fn parse_stack_nodes(stdout: &str, workspaces: &[Workspace]) -> Result<Vec<StackNode>, PortError> {
    let mut tokens: Vec<&str> = stdout.split('\0').collect();
    if tokens.last() != Some(&"") {
        return Err(PortError::InvalidData(
            "stack nodes output is missing its trailing separator".to_string(),
        ));
    }
    tokens.pop();
    let mut nodes = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        if tokens[index] != "node" {
            return Err(PortError::InvalidData(
                "stack nodes output does not start with a node".to_string(),
            ));
        }
        index += 1;
        let commit = take_stack_token(&tokens, &mut index)?;
        let description = take_stack_token(&tokens, &mut index)?;
        let empty = take_stack_token(&tokens, &mut index)?;
        let empty = match empty {
            "1" => true,
            "0" => false,
            _ => {
                return Err(PortError::InvalidData(format!(
                    "invalid stack node empty flag `{empty}`"
                )));
            }
        };
        let commit = parse_commit_id(commit, "stack node commit")?;
        let mut parents = Vec::new();
        let mut refs = Vec::new();
        loop {
            let token = take_stack_token(&tokens, &mut index)?;
            match token {
                "parent" => {
                    let parent = take_stack_token(&tokens, &mut index)?;
                    parents.push(parse_commit_id(parent, "stack node parent")?);
                }
                "ref" => {
                    let name = take_stack_token(&tokens, &mut index)?;
                    refs.push(name.to_string());
                }
                "end" => break,
                _ => {
                    return Err(PortError::InvalidData(format!(
                        "unexpected stack node record `{token}`"
                    )));
                }
            }
        }
        let node_workspaces = workspaces
            .iter()
            .filter(|workspace| workspace.head.commit == commit)
            .map(|workspace| workspace.name.clone())
            .collect();
        nodes.push(StackNode {
            commit,
            parents,
            description: description.to_string(),
            refs,
            workspaces: node_workspaces,
            empty,
        });
    }
    Ok(nodes)
}

fn take_stack_token<'a>(tokens: &[&'a str], index: &mut usize) -> Result<&'a str, PortError> {
    let token = tokens.get(*index).copied().ok_or_else(|| {
        PortError::InvalidData("stack nodes output is missing a field".to_string())
    })?;
    *index += 1;
    Ok(token)
}

fn parse_commit_id(value: &str, label: &str) -> Result<CommitId, PortError> {
    if !is_full_hex_oid(value) {
        return Err(PortError::InvalidData(format!(
            "{label} is not a full hexadecimal commit id: {value}"
        )));
    }
    Ok(CommitId::new(value))
}

fn validated_oid<'a>(id: &'a CommitId, label: &str) -> Result<&'a str, PortError> {
    let value = id.as_str();
    if is_full_hex_oid(value) {
        Ok(value)
    } else {
        Err(PortError::InvalidData(format!(
            "{label} is not a full hexadecimal commit id: {value}"
        )))
    }
}

fn is_full_hex_oid(value: &str) -> bool {
    matches!(value.len(), SHA1_HEX_LEN | SHA256_HEX_LEN)
        && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn parse_revisions(output: &str) -> Result<Vec<Revision>, PortError> {
    let mut fields: Vec<&str> = output.split('\0').collect();
    if fields.last() != Some(&"") {
        return Err(PortError::InvalidData(
            "revision list output is missing its trailing separator".to_string(),
        ));
    }
    fields.pop();
    if !fields.len().is_multiple_of(REVISION_FIELD_COUNT) {
        return Err(PortError::InvalidData(format!(
            "revision list output has {} fields, expected a multiple of {REVISION_FIELD_COUNT}",
            fields.len()
        )));
    }
    let mut revisions = Vec::new();
    for chunk in fields.as_chunks::<REVISION_FIELD_COUNT>().0 {
        let commit = chunk[0];
        let change = chunk[1];
        if commit.is_empty() || change.is_empty() {
            return Err(PortError::InvalidData(
                "revision list has an empty id".to_string(),
            ));
        }
        if !is_full_hex_oid(commit) {
            return Err(PortError::InvalidData(format!(
                "revision list has invalid commit id `{commit}`"
            )));
        }
        let description = chunk[2].lines().next().unwrap_or("").to_string();
        revisions.push(Revision {
            commit: CommitId::new(commit),
            change: ChangeId::new(change),
            description,
        });
    }
    Ok(revisions)
}

fn required_field<'a>(value: &'a str, label: &str) -> Result<&'a str, PortError> {
    if value.is_empty() {
        Err(PortError::InvalidData(format!(
            "workspace list has an empty {label}"
        )))
    } else {
        Ok(value)
    }
}
