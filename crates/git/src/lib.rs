//! Driven adapter: the read-only `git` CLI behind the `Vcs` port.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use reviu_core::domain::diff::{Diff, fnv1a_64, parse_git_patch};
use reviu_core::domain::workspace::{ChangeId, CommitId, DiffRange, Repo, Revision, Workspace};
use reviu_core::ports::{PortError, Snapshot, Vcs};

const DIFF_CONFIG: [&str; 8] = [
    "-c",
    "core.quotepath=true",
    "-c",
    "diff.noprefix=false",
    "-c",
    "diff.mnemonicPrefix=false",
    "-c",
    "diff.renames=true",
];

const DIFF_FLAGS: [&str; 6] = [
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--find-renames",
];

const READ_ONLY_CONFIG: [&str; 6] = [
    "core.fsmonitor=false",
    "core.hooksPath=/dev/null",
    "core.splitIndex=false",
    "core.sparseCheckout=false",
    "core.sparseCheckoutCone=false",
    "index.sparse=false",
];

const TRUNK_CANDIDATES: [&str; 5] = [
    "refs/remotes/origin/HEAD",
    "refs/remotes/origin/main",
    "refs/heads/main",
    "refs/remotes/origin/master",
    "refs/heads/master",
];

const DEFAULT_WORKSPACE_NAME: &str = "default";
const ESCAPED_DEFAULT_PREFIX: &str = "worktree/";

#[derive(Debug, Clone)]
pub struct GitCli {
    binary: PathBuf,
}

impl Default for GitCli {
    fn default() -> Self {
        Self::new()
    }
}

impl GitCli {
    pub fn new() -> Self {
        Self {
            binary: PathBuf::from("git"),
        }
    }

    fn command(&self, cwd: &Path, args: &[&str], options: &RunOptions<'_>) -> Command {
        let mut command = Command::new(&self.binary);
        command
            .env_remove("GIT_CONFIG_PARAMETERS")
            .arg("--no-optional-locks")
            .arg("--no-pager")
            .arg("--no-lazy-fetch")
            .arg("-C")
            .arg(cwd);
        for config in READ_ONLY_CONFIG {
            command.arg("-c").arg(config);
        }
        if let Some(git_dir) = options.git_dir {
            command
                .env("GIT_DIR", git_dir)
                .env("GIT_WORK_TREE", cwd)
                .env_remove("GIT_COMMON_DIR")
                .env_remove("GIT_INDEX_FILE");
        }
        if let Some(temp) = options.temp {
            command
                .env("GIT_INDEX_FILE", temp.index_path())
                .env("GIT_OBJECT_DIRECTORY", temp.objects_dir())
                .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &temp.repo_objects);
        }
        apply_env_config(&mut command, options.filters);
        command
            .args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env_remove("GIT_EXTERNAL_DIFF")
            .stdin(Stdio::null());
        command
    }

    fn command_line(&self, cwd: &Path, args: &[&str], _options: &RunOptions<'_>) -> String {
        let mut parts = vec![
            self.binary.display().to_string(),
            "--no-optional-locks".to_string(),
            "--no-pager".to_string(),
            "--no-lazy-fetch".to_string(),
            "-C".to_string(),
            cwd.display().to_string(),
        ];
        for config in READ_ONLY_CONFIG {
            parts.push("-c".to_string());
            parts.push(config.to_string());
        }
        parts.extend(args.iter().map(|arg| (*arg).to_string()));
        parts.join(" ")
    }

    fn output_opts(
        &self,
        cwd: &Path,
        args: &[&str],
        options: &RunOptions<'_>,
    ) -> Result<Output, PortError> {
        self.output_opts_with_stdin(cwd, args, options, None)
    }

    fn output_opts_with_stdin(
        &self,
        cwd: &Path,
        args: &[&str],
        options: &RunOptions<'_>,
        stdin: Option<Stdio>,
    ) -> Result<Output, PortError> {
        let mut command = self.command(cwd, args, options);
        if let Some(stdin) = stdin {
            command.stdin(stdin);
        }
        command.output().map_err(|error| {
            let command = self.command_line(cwd, args, options);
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

    fn output(&self, cwd: &Path, args: &[&str]) -> Result<Output, PortError> {
        self.output_opts(cwd, args, &RunOptions::plain())
    }

    fn failed_opts(
        &self,
        cwd: &Path,
        args: &[&str],
        output: &Output,
        options: &RunOptions<'_>,
    ) -> PortError {
        PortError::CommandFailed {
            command: self.command_line(cwd, args, options),
            stderr: String::from_utf8_lossy(&output.stderr)
                .trim_end()
                .to_string(),
        }
    }

    fn failed(&self, cwd: &Path, args: &[&str], output: &Output) -> PortError {
        self.failed_opts(cwd, args, output, &RunOptions::plain())
    }

    fn decode_opts(
        &self,
        cwd: &Path,
        args: &[&str],
        output: Output,
        options: &RunOptions<'_>,
    ) -> Result<String, PortError> {
        let command = self.command_line(cwd, args, options);
        String::from_utf8(output.stdout).map_err(|error| {
            PortError::InvalidData(format!("invalid UTF-8 in output of `{command}`: {error}"))
        })
    }

    fn decode(&self, cwd: &Path, args: &[&str], output: Output) -> Result<String, PortError> {
        self.decode_opts(cwd, args, output, &RunOptions::plain())
    }

    fn run_opts(
        &self,
        cwd: &Path,
        args: &[&str],
        options: &RunOptions<'_>,
    ) -> Result<String, PortError> {
        let output = self.output_opts(cwd, args, options)?;
        if !output.status.success() {
            return Err(self.failed_opts(cwd, args, &output, options));
        }
        self.decode_opts(cwd, args, output, options)
    }

    fn run_opts_with_stdin_file(
        &self,
        cwd: &Path,
        args: &[&str],
        options: &RunOptions<'_>,
        input: &Path,
    ) -> Result<String, PortError> {
        let file = fs::File::open(input)?;
        let output = self.output_opts_with_stdin(cwd, args, options, Some(Stdio::from(file)))?;
        if !output.status.success() {
            return Err(self.failed_opts(cwd, args, &output, options));
        }
        self.decode_opts(cwd, args, output, options)
    }

    fn run(&self, cwd: &Path, args: &[&str]) -> Result<String, PortError> {
        self.run_opts(cwd, args, &RunOptions::plain())
    }

    fn filter_config(&self, cwd: &Path) -> Result<Vec<(String, String)>, PortError> {
        let args = ["config", "--name-only", "-z", "--list"];
        let stdout = self.run(cwd, &args)?;
        let mut drivers = BTreeSet::new();
        for key in stdout.split('\0').filter(|key| !key.is_empty()) {
            let Some(rest) = key.strip_prefix("filter.") else {
                continue;
            };
            let Some((driver, _variable)) = rest.rsplit_once('.') else {
                continue;
            };
            drivers.insert(driver.to_string());
        }
        let mut config = Vec::new();
        for driver in drivers {
            config.push((format!("filter.{driver}.clean"), String::new()));
            config.push((format!("filter.{driver}.process"), String::new()));
            config.push((format!("filter.{driver}.smudge"), String::new()));
            config.push((format!("filter.{driver}.required"), "false".to_string()));
        }
        Ok(config)
    }

    fn common_objects_dir(&self, cwd: &Path) -> Result<PathBuf, PortError> {
        let args = ["rev-parse", "--git-common-dir"];
        let stdout = self.run(cwd, &args)?;
        let common_dir = fs::canonicalize(absolute_from(cwd, stdout.trim()))?;
        Ok(common_dir.join("objects"))
    }

    fn isolated_index_dir(&self, cwd: &Path) -> Result<Option<IsolatedIndexDir>, PortError> {
        let stdout = self.run(
            cwd,
            &["rev-parse", "--absolute-git-dir", "--git-common-dir"],
        )?;
        let mut lines = stdout.lines();
        let git_dir = lines.next().ok_or_else(|| {
            PortError::InvalidData(format!("no git directory reported for {}", cwd.display()))
        })?;
        let common_dir = lines.next().ok_or_else(|| {
            PortError::InvalidData(format!(
                "no common git directory reported for {}",
                cwd.display()
            ))
        })?;
        let git_dir = fs::canonicalize(absolute_from(cwd, git_dir))?;
        let common_dir = fs::canonicalize(absolute_from(cwd, common_dir))?;
        if !has_shared_index(&git_dir)? && !has_shared_index(&common_dir)? {
            return Ok(None);
        }
        let root = tempfile::tempdir()?;
        let isolated = root.path().join("git");
        fs::create_dir(&isolated)?;
        fs::create_dir(isolated.join("objects"))?;
        fs::create_dir(isolated.join("refs"))?;
        copy_if_exists(&git_dir.join("index"), &isolated.join("index"))?;
        copy_if_exists(&git_dir.join("HEAD"), &isolated.join("HEAD"))?;
        let mut config_sources = Vec::new();
        for dir in [&common_dir, &git_dir] {
            let source = dir.join("config");
            if source.try_exists()? && !config_sources.contains(&source) {
                config_sources.push(source);
            }
        }
        if !config_sources.is_empty() {
            self.include_config(cwd, &isolated.join("config"), &config_sources)?;
        }
        let worktree_config = git_dir.join("config.worktree");
        if worktree_config.try_exists()? {
            self.include_config(cwd, &isolated.join("config.worktree"), &[worktree_config])?;
        }
        fs::create_dir_all(isolated.join("info"))?;
        for name in ["exclude", "attributes"] {
            copy_if_exists(
                &common_dir.join("info").join(name),
                &isolated.join("info").join(name),
            )?;
            copy_if_exists(
                &git_dir.join("info").join(name),
                &isolated.join("info").join(name),
            )?;
        }
        for dir in [&git_dir, &common_dir] {
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };
                if name.starts_with("sharedindex.") && entry.path().is_file() {
                    fs::copy(entry.path(), isolated.join(name))?;
                }
            }
        }
        Ok(Some(IsolatedIndexDir {
            _root: root,
            git_dir: isolated,
        }))
    }

    fn include_config(
        &self,
        cwd: &Path,
        target: &Path,
        sources: &[PathBuf],
    ) -> Result<(), PortError> {
        let target = target.to_str().ok_or_else(|| {
            PortError::InvalidData(format!(
                "temporary git config path {} is not UTF-8",
                target.display()
            ))
        })?;
        for source in sources {
            let source = source.to_str().ok_or_else(|| {
                PortError::InvalidData(format!("git config path {} is not UTF-8", source.display()))
            })?;
            self.run(
                cwd,
                &["config", "--file", target, "--add", "include.path", source],
            )?;
        }
        Ok(())
    }

    fn worktree_entries(&self, cwd: &Path) -> Result<Vec<WorktreeEntry>, PortError> {
        let args = ["worktree", "list", "--porcelain", "-z"];
        let stdout = self.run(cwd, &args)?;
        parse_worktrees(&stdout)
    }

    fn worktree_name(&self, path: &Path) -> Result<String, PortError> {
        let args = ["rev-parse", "--absolute-git-dir", "--git-common-dir"];
        let stdout = self.run(path, &args)?;
        let mut lines = stdout.lines();
        let git_dir = lines.next().ok_or_else(|| {
            PortError::InvalidData(format!("no git directory reported for {}", path.display()))
        })?;
        let common_dir = lines.next().ok_or_else(|| {
            PortError::InvalidData(format!(
                "no common git directory reported for {}",
                path.display()
            ))
        })?;
        let git_dir = fs::canonicalize(absolute_from(path, git_dir))?;
        let common_dir = fs::canonicalize(absolute_from(path, common_dir))?;
        if git_dir == common_dir {
            return Ok(DEFAULT_WORKSPACE_NAME.to_string());
        }
        let name = git_dir.file_name().and_then(OsStr::to_str).ok_or_else(|| {
            PortError::InvalidData(format!(
                "worktree git directory {} has no name",
                git_dir.display()
            ))
        })?;
        if name == DEFAULT_WORKSPACE_NAME {
            Ok(format!("{ESCAPED_DEFAULT_PREFIX}{name}"))
        } else {
            Ok(name.to_string())
        }
    }

    fn head_commit(&self, path: &Path) -> Result<Option<String>, PortError> {
        let args = ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"];
        let output = self.output(path, &args)?;
        if output.status.success() {
            let stdout = self.decode(path, &args, output)?;
            let sha = stdout.trim();
            if sha.is_empty() {
                return Err(PortError::InvalidData(
                    "git rev-parse returned an empty HEAD".to_string(),
                ));
            }
            return Ok(Some(sha.to_string()));
        }
        let symbolic = self.output(path, &["symbolic-ref", "-q", "HEAD"])?;
        if symbolic.status.success() {
            return Ok(None);
        }
        Err(self.failed(path, &args, &output))
    }

    fn empty_tree(&self, path: &Path) -> Result<String, PortError> {
        let args = ["hash-object", "-t", "tree", "--stdin"];
        let stdout = self.run(path, &args)?;
        let hash = stdout.trim();
        if hash.is_empty() {
            return Err(PortError::InvalidData(
                "git hash-object returned an empty tree id".to_string(),
            ));
        }
        Ok(hash.to_string())
    }

    fn resolve_trunk(&self, path: &Path) -> Result<Option<String>, PortError> {
        for candidate in TRUNK_CANDIDATES {
            let spec = format!("{candidate}^{{commit}}");
            let args = ["rev-parse", "--verify", "--quiet", spec.as_str()];
            let output = self.output(path, &args)?;
            if output.status.success() {
                let stdout = self.decode(path, &args, output)?;
                let sha = stdout.trim();
                if !sha.is_empty() {
                    return Ok(Some(sha.to_string()));
                }
                continue;
            }
            if output.status.code() != Some(1) {
                return Err(self.failed(path, &args, &output));
            }
        }
        Ok(None)
    }

    fn resolve_base(&self, path: &Path, head: Option<&str>) -> Result<String, PortError> {
        let Some(head) = head else {
            return self.empty_tree(path);
        };
        if let Some(trunk) = self.resolve_trunk(path)? {
            let args = ["merge-base", trunk.as_str(), head];
            let output = self.output(path, &args)?;
            if output.status.success() {
                let stdout = self.decode(path, &args, output)?;
                let base = stdout.trim();
                if base.is_empty() {
                    return Err(PortError::InvalidData(
                        "git merge-base returned an empty commit".to_string(),
                    ));
                }
                return Ok(base.to_string());
            }
            if output.status.code() != Some(1) {
                return Err(self.failed(path, &args, &output));
            }
        }
        Ok(head.to_string())
    }

    fn final_paths(
        &self,
        path: &Path,
        filters: &[(String, String)],
        git_dir: Option<&Path>,
    ) -> Result<Vec<String>, PortError> {
        let options = RunOptions {
            filters,
            temp: None,
            git_dir,
        };
        let tracked = self.run_opts(path, &["ls-files", "-z"], &options)?;
        let untracked = self.run_opts(
            path,
            &["ls-files", "--others", "--exclude-standard", "-z"],
            &options,
        )?;
        let mut paths: Vec<String> = tracked
            .split('\0')
            .chain(untracked.split('\0'))
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect();
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    fn skip_worktree_entries(
        &self,
        path: &Path,
        filters: &[(String, String)],
        git_dir: Option<&Path>,
    ) -> Result<Vec<SkipWorktreeEntry>, PortError> {
        let options = RunOptions {
            filters,
            temp: None,
            git_dir,
        };
        let stdout = self.run_opts(path, &["ls-files", "-t", "--stage", "-z"], &options)?;
        parse_skip_worktree_entries(&stdout)
    }

    fn restore_skip_worktree_entries(
        &self,
        path: &Path,
        entries: &[SkipWorktreeEntry],
        filters: &[(String, String)],
        temp: &TempIndex,
    ) -> Result<(), PortError> {
        let mut index_info = Vec::new();
        let mut paths = Vec::new();
        for entry in entries {
            if worktree_has_entry(path, &entry.path)? {
                continue;
            }
            index_info.extend_from_slice(entry.mode.as_bytes());
            index_info.push(b' ');
            index_info.extend_from_slice(entry.object.as_bytes());
            index_info.push(b' ');
            index_info.extend_from_slice(entry.stage.as_bytes());
            index_info.push(b'\t');
            index_info.extend_from_slice(entry.path.as_bytes());
            index_info.push(0);
            paths.extend_from_slice(entry.path.as_bytes());
            paths.push(0);
        }
        if index_info.is_empty() {
            return Ok(());
        }
        let info_path = temp.index_info_path();
        let paths_path = temp.skip_paths_path();
        fs::write(&info_path, index_info)?;
        fs::write(&paths_path, paths)?;
        let options = RunOptions {
            filters,
            temp: Some(temp),
            git_dir: None,
        };
        self.run_opts_with_stdin_file(
            path,
            &["update-index", "-z", "--index-info"],
            &options,
            &info_path,
        )?;
        self.run_opts_with_stdin_file(
            path,
            &["update-index", "-z", "--skip-worktree", "--stdin"],
            &options,
            &paths_path,
        )?;
        Ok(())
    }

    fn prepare_index(
        &self,
        path: &Path,
        tree: &str,
        final_paths: &[String],
        skip_entries: &[SkipWorktreeEntry],
        filters: &[(String, String)],
        temp: &TempIndex,
    ) -> Result<(), PortError> {
        let index_path = temp.index_path();
        match fs::remove_file(&index_path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(PortError::Io(error)),
        }
        let options = RunOptions {
            filters,
            temp: Some(temp),
            git_dir: None,
        };
        self.run_opts(path, &["read-tree", tree], &options)?;
        self.restore_skip_worktree_entries(path, skip_entries, filters, temp)?;
        let index_paths = self.run_opts(path, &["ls-files", "-z"], &options)?;
        let final_set: BTreeSet<&str> = final_paths.iter().map(String::as_str).collect();
        let mut tree_paths = BTreeSet::new();
        let mut removals = Vec::new();
        for relative in index_paths.split('\0').filter(|value| !value.is_empty()) {
            if final_set.contains(relative) {
                tree_paths.insert(relative);
            } else {
                removals.extend_from_slice(relative.as_bytes());
                removals.push(0);
            }
        }
        if !removals.is_empty() {
            let removals_path = temp.removals_path();
            fs::write(&removals_path, removals)?;
            self.run_opts_with_stdin_file(
                path,
                &["update-index", "-z", "--force-remove", "--stdin"],
                &options,
                &removals_path,
            )?;
        }
        let mut additions = Vec::new();
        for relative in final_paths {
            if tree_paths.contains(relative.as_str()) {
                continue;
            }
            if worktree_has_entry(path, relative)? {
                additions.push(relative.as_str());
            }
        }
        if additions.is_empty() {
            return Ok(());
        }
        let mut pathspec = Vec::new();
        for relative in additions {
            pathspec.extend_from_slice(relative.as_bytes());
            pathspec.push(0);
        }
        let pathspec_path = temp.pathspec_path();
        fs::write(&pathspec_path, pathspec)?;
        let pathspec_arg = format!("--pathspec-from-file={}", pathspec_path.display());
        let args = [
            "--literal-pathspecs",
            "add",
            "--force",
            "--intent-to-add",
            "--pathspec-file-nul",
            pathspec_arg.as_str(),
        ];
        self.run_opts(path, &args, &options)?;
        Ok(())
    }

    fn worktree_patch(
        &self,
        path: &Path,
        base: &str,
        final_paths: &[String],
        skip_entries: &[SkipWorktreeEntry],
        filters: &[(String, String)],
        temp: &TempIndex,
    ) -> Result<String, PortError> {
        self.prepare_index(path, base, final_paths, skip_entries, filters, temp)?;
        let options = RunOptions {
            filters,
            temp: Some(temp),
            git_dir: None,
        };
        let mut args = Vec::new();
        args.extend(DIFF_CONFIG);
        args.push("diff");
        args.extend(DIFF_FLAGS);
        args.push(base);
        args.push("--");
        self.run_opts(path, &args, &options)
    }

    fn worktree_differs_from(
        &self,
        path: &Path,
        head: &str,
        final_paths: &[String],
        skip_entries: &[SkipWorktreeEntry],
        filters: &[(String, String)],
        temp: &TempIndex,
    ) -> Result<bool, PortError> {
        self.prepare_index(path, head, final_paths, skip_entries, filters, temp)?;
        let options = RunOptions {
            filters,
            temp: Some(temp),
            git_dir: None,
        };
        let mut args = Vec::new();
        args.extend(DIFF_CONFIG);
        args.push("diff");
        args.push("--quiet");
        args.push("--no-ext-diff");
        args.push("--no-textconv");
        args.push("--no-color");
        args.push(head);
        args.push("--");
        let output = self.output_opts(path, &args, &options)?;
        match output.status.code() {
            Some(0) => Ok(false),
            Some(1) => Ok(true),
            _ => Err(self.failed_opts(path, &args, &output, &options)),
        }
    }
}

impl Vcs for GitCli {
    fn repo(&self, cwd: &Path) -> Result<Repo, PortError> {
        let args = ["rev-parse", "--git-dir"];
        let output = self.output(cwd, &args)?;
        if !output.status.success() {
            return Err(PortError::NotARepo(cwd.to_path_buf()));
        }
        let entries = self.worktree_entries(cwd)?;
        let has_workspace = entries
            .iter()
            .any(|entry| !entry.bare && !entry.prunable && entry.path.is_some());
        if !has_workspace {
            return Err(PortError::NotARepo(cwd.to_path_buf()));
        }
        let root_path = entries
            .first()
            .filter(|entry| entry.bare && !entry.prunable)
            .and_then(|entry| entry.path.clone())
            .or_else(|| {
                entries
                    .iter()
                    .find(|entry| !entry.bare && !entry.prunable)
                    .and_then(|entry| entry.path.clone())
            })
            .ok_or_else(|| PortError::NotARepo(cwd.to_path_buf()))?;
        let root = fs::canonicalize(root_path)?;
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
        let entries = self.worktree_entries(&repo.root)?;
        let mut workspaces = Vec::new();
        for entry in entries {
            if entry.bare || entry.prunable {
                continue;
            }
            let path = entry.path.ok_or_else(|| {
                PortError::InvalidData("worktree list has an entry without a path".to_string())
            })?;
            let path = fs::canonicalize(path)?;
            let name = self.worktree_name(&path)?;
            let head = entry.head.ok_or_else(|| {
                PortError::InvalidData(format!("worktree {} has no HEAD", path.display()))
            })?;
            let description = if entry.detached {
                "detached".to_string()
            } else if let Some(branch) = entry.branch {
                branch
                    .strip_prefix("refs/heads/")
                    .unwrap_or(&branch)
                    .to_string()
            } else {
                return Err(PortError::InvalidData(format!(
                    "worktree {} is neither on a branch nor detached",
                    path.display()
                )));
            };
            let (commit, change) = if is_zero_oid(&head) {
                ("unborn".to_string(), "unborn".to_string())
            } else {
                (head.clone(), head)
            };
            let is_default = name == DEFAULT_WORKSPACE_NAME;
            workspaces.push(Workspace {
                name,
                path,
                head: Revision {
                    commit: CommitId::new(commit),
                    change: ChangeId::new(change),
                    description,
                },
                is_default,
            });
        }
        Ok(workspaces)
    }

    fn diff(&self, _repo: &Repo, ws: &Workspace, _snapshot: Snapshot) -> Result<Diff, PortError> {
        let config = self.filter_config(&ws.path)?;
        let head = self.head_commit(&ws.path)?;
        let base = self.resolve_base(&ws.path, head.as_deref())?;
        let (final_paths, skip_entries) = {
            let isolated = self.isolated_index_dir(&ws.path)?;
            let git_dir = isolated.as_ref().map(IsolatedIndexDir::git_dir);
            let final_paths = self.final_paths(&ws.path, &config, git_dir)?;
            let skip_entries = self.skip_worktree_entries(&ws.path, &config, git_dir)?;
            (final_paths, skip_entries)
        };
        let repo_objects = self.common_objects_dir(&ws.path)?;
        let temp = TempIndex::new(repo_objects)?;
        let patch =
            self.worktree_patch(&ws.path, &base, &final_paths, &skip_entries, &config, &temp)?;
        let files = parse_git_patch(&patch)
            .map_err(|error| PortError::InvalidData(format!("invalid git patch: {error}")))?;
        let fingerprint = fnv1a_64(patch.as_bytes());
        let local_changed = match &head {
            Some(sha) => self.worktree_differs_from(
                &ws.path,
                sha,
                &final_paths,
                &skip_entries,
                &config,
                &temp,
            )?,
            None => false,
        };
        let head = match &head {
            Some(sha) if !local_changed => CommitId::new(sha.clone()),
            Some(sha) => CommitId::new(format!("worktree:{sha}:{fingerprint:016x}")),
            None => CommitId::new(format!("worktree:unborn:{fingerprint:016x}")),
        };
        Ok(Diff {
            range: DiffRange {
                base: CommitId::new(base),
                head,
            },
            files,
        })
    }
}

struct RunOptions<'a> {
    filters: &'a [(String, String)],
    temp: Option<&'a TempIndex>,
    git_dir: Option<&'a Path>,
}

impl RunOptions<'_> {
    fn plain() -> Self {
        Self {
            filters: &[],
            temp: None,
            git_dir: None,
        }
    }
}

fn apply_env_config(command: &mut Command, filters: &[(String, String)]) {
    if filters.is_empty() {
        return;
    }
    let existing = std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    command.env(
        "GIT_CONFIG_COUNT",
        existing.saturating_add(filters.len()).to_string(),
    );
    for (index, (key, value)) in filters.iter().enumerate() {
        command.env(format!("GIT_CONFIG_KEY_{}", existing + index), key);
        command.env(format!("GIT_CONFIG_VALUE_{}", existing + index), value);
    }
}

struct IsolatedIndexDir {
    _root: tempfile::TempDir,
    git_dir: PathBuf,
}

impl IsolatedIndexDir {
    fn git_dir(&self) -> &Path {
        &self.git_dir
    }
}

fn has_shared_index(dir: &Path) -> Result<bool, PortError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(name) = name.to_str()
            && name.starts_with("sharedindex.")
            && entry.path().is_file()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn copy_if_exists(from: &Path, to: &Path) -> Result<(), PortError> {
    match fs::copy(from, to) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(PortError::Io(error)),
    }
}

struct TempIndex {
    root: tempfile::TempDir,
    repo_objects: PathBuf,
}

impl TempIndex {
    fn new(repo_objects: PathBuf) -> Result<Self, PortError> {
        let root = tempfile::tempdir()?;
        fs::create_dir(root.path().join("objects"))?;
        Ok(Self { root, repo_objects })
    }

    fn index_path(&self) -> PathBuf {
        self.root.path().join("index")
    }

    fn objects_dir(&self) -> PathBuf {
        self.root.path().join("objects")
    }

    fn pathspec_path(&self) -> PathBuf {
        self.root.path().join("pathspec")
    }

    fn index_info_path(&self) -> PathBuf {
        self.root.path().join("index-info")
    }

    fn skip_paths_path(&self) -> PathBuf {
        self.root.path().join("skip-paths")
    }

    fn removals_path(&self) -> PathBuf {
        self.root.path().join("removals")
    }
}

#[derive(Debug)]
struct SkipWorktreeEntry {
    mode: String,
    object: String,
    stage: String,
    path: String,
}

fn parse_skip_worktree_entries(output: &str) -> Result<Vec<SkipWorktreeEntry>, PortError> {
    let mut entries = Vec::new();
    for record in output.split('\0') {
        if record.is_empty() {
            continue;
        }
        let (header, path) = record.split_once('\t').ok_or_else(|| {
            PortError::InvalidData(format!("malformed ls-files entry `{record}`"))
        })?;
        let mut fields = header.split(' ');
        let tag = fields.next();
        if tag != Some("S") {
            continue;
        }
        let (Some(mode), Some(object), Some(stage), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(PortError::InvalidData(format!(
                "malformed skip-worktree entry `{record}`"
            )));
        };
        entries.push(SkipWorktreeEntry {
            mode: mode.to_string(),
            object: object.to_string(),
            stage: stage.to_string(),
            path: path.to_string(),
        });
    }
    Ok(entries)
}

#[derive(Debug, Default)]
struct WorktreeEntry {
    path: Option<PathBuf>,
    head: Option<String>,
    branch: Option<String>,
    detached: bool,
    bare: bool,
    prunable: bool,
}

fn parse_worktrees(output: &str) -> Result<Vec<WorktreeEntry>, PortError> {
    let mut entries = Vec::new();
    let mut current = WorktreeEntry::default();
    let mut has_fields = false;
    for token in output.split('\0') {
        if token.is_empty() {
            if has_fields {
                entries.push(std::mem::take(&mut current));
                has_fields = false;
            }
            continue;
        }
        has_fields = true;
        let (key, value) = token.split_once(' ').unwrap_or((token, ""));
        match key {
            "worktree" => {
                if value.is_empty() {
                    return Err(PortError::InvalidData(
                        "worktree list has an empty path".to_string(),
                    ));
                }
                current.path = Some(PathBuf::from(value));
            }
            "HEAD" => {
                if value.is_empty() {
                    return Err(PortError::InvalidData(
                        "worktree list has an empty HEAD".to_string(),
                    ));
                }
                current.head = Some(value.to_string());
            }
            "branch" => {
                if value.is_empty() {
                    return Err(PortError::InvalidData(
                        "worktree list has an empty branch".to_string(),
                    ));
                }
                current.branch = Some(value.to_string());
            }
            "detached" => current.detached = true,
            "bare" => current.bare = true,
            "prunable" => current.prunable = true,
            _ => {}
        }
    }
    if has_fields {
        entries.push(current);
    }
    Ok(entries)
}

fn absolute_from(base: &Path, value: &str) -> PathBuf {
    let path = PathBuf::from(value);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

fn is_zero_oid(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte == b'0')
}

fn worktree_has_entry(path: &Path, relative: &str) -> Result<bool, PortError> {
    match fs::symlink_metadata(path.join(relative)) {
        Ok(metadata) => {
            let file_type = metadata.file_type();
            Ok(file_type.is_file() || file_type.is_symlink())
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(PortError::Io(error)),
    }
}
