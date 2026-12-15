//! Driven adapter: the `jj` CLI behind the `Vcs` port.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::workspace::{ChangeId, CommitId, DiffRange, Repo, Revision, Workspace};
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

    fn log_commits(
        &self,
        workspace_path: &Path,
        revset: &str,
        ignore_working_copy: bool,
    ) -> Result<Vec<CommitId>, PortError> {
        let mut args = Vec::new();
        if ignore_working_copy {
            args.push(OsString::from("--ignore-working-copy"));
        }
        args.push(OsString::from("-R"));
        args.push(workspace_path.as_os_str().to_os_string());
        args.push(OsString::from("log"));
        args.push(OsString::from("-r"));
        args.push(OsString::from(revset));
        args.push(OsString::from("--no-graph"));
        args.push(OsString::from("-T"));
        args.push(OsString::from("commit_id"));
        let stdout = self.run(&args)?;
        Ok(stdout
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(CommitId::new)
            .collect())
    }

    fn single_commit(
        &self,
        workspace_path: &Path,
        revset: &str,
        ignore_working_copy: bool,
        label: &str,
    ) -> Result<CommitId, PortError> {
        let commits = self.log_commits(workspace_path, revset, ignore_working_copy)?;
        match commits.as_slice() {
            [] => Err(PortError::InvalidData(format!("{label} is empty"))),
            [commit] => Ok(commit.clone()),
            commits => Err(PortError::InvalidData(format!(
                "{label} resolved to {} commits",
                commits.len()
            ))),
        }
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

    fn diff(&self, _repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError> {
        let head =
            self.single_commit(&ws.path, "@", snapshot == Snapshot::Skip, "workspace head")?;
        let base = self.single_commit(&ws.path, "fork_point(trunk() | @)", true, "fork point")?;
        let args = vec![
            OsString::from("--ignore-working-copy"),
            OsString::from("-R"),
            ws.path.as_os_str().to_os_string(),
            OsString::from("diff"),
            OsString::from("--git"),
            OsString::from("--from"),
            OsString::from(base.as_str()),
            OsString::from("--to"),
            OsString::from(head.as_str()),
        ];
        let patch = self.run(&args)?;
        let files = parse_git_patch(&patch)
            .map_err(|error| PortError::InvalidData(format!("invalid git patch: {error}")))?;
        Ok(Diff {
            range: DiffRange { base, head },
            files,
        })
    }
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
