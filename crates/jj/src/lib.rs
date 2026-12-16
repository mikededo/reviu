//! Driven adapter: the `jj` CLI behind the `Vcs` port.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, Repo, RepoPath, Revision, Workspace,
};
use reviu_core::ports::{PortError, Snapshot, Vcs};

const GLOBAL_ARGS: [&str; 2] = ["--color=never", "--no-pager"];

const WORKSPACES_TEMPLATE: &str = concat!(
    r#"self.name() ++ "\0""#,
    r#" ++ self.root() ++ "\0""#,
    r#" ++ self.target().commit_id() ++ "\0""#,
    r#" ++ self.target().change_id() ++ "\0""#,
    r#" ++ self.target().description() ++ "\0""#
);

const FIELD_COUNT: usize = 5;
const REVISION_LIMIT: usize = 100;
const REVISION_FIELD_COUNT: usize = 3;
const SHA1_HEX_LEN: usize = 40;
const SHA256_HEX_LEN: usize = 64;

const REVISIONS_TEMPLATE: &str = concat!(
    r#"self.commit_id() ++ "\0""#,
    r#" ++ self.change_id() ++ "\0""#,
    r#" ++ self.description() ++ "\0""#
);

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
        let output = self.output(args, None)?;
        if !output.status.success() {
            return Err(PortError::CommandFailed {
                command: self.command_line(args),
                stderr: String::from_utf8_lossy(&output.stderr)
                    .trim_end()
                    .to_string(),
            });
        }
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
        let args = vec![
            OsString::from("--ignore-working-copy"),
            OsString::from("-R"),
            repo.root.as_os_str().to_os_string(),
            OsString::from("workspace"),
            OsString::from("list"),
            OsString::from("-T"),
            OsString::from(WORKSPACES_TEMPLATE),
        ];
        let stdout = self.run(&args)?;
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
            workspaces.push(Workspace {
                name: name.to_string(),
                path: PathBuf::from(path),
                head: Revision {
                    commit: CommitId::new(commit),
                    change: ChangeId::new(change),
                    description,
                },
                is_default: name == "default",
            });
        }
        Ok(workspaces)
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

    fn diff(&self, _repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError> {
        let range = self.diff_range(&ws.path, snapshot)?;
        self.diff_between(&ws.path, range.base, range.head)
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
