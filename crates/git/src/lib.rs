//! Driven adapter: the read-only `git` CLI behind the `Vcs` port.

mod source_tree;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::io::{ErrorKind, Read};
#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use reviu_core::domain::diff::{Diff, fnv1a_64, parse_git_patch};
use reviu_core::domain::files::{BlameLine, FileBlame, FileContent, MAX_FILE_BYTES};
use reviu_core::domain::pull_request::Distance;
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, HistoryCommit, RefsVersion, Repo, RepoPath, Revision,
    StackGraph, StackNode, Workspace, WorkspaceLayout, workspace_layout,
};
use reviu_core::ports::{PortError, Snapshot, Vcs};

const GIT_TIMEOUT: Duration = Duration::from_secs(120);
const POLL_INTERVAL: Duration = Duration::from_millis(5);

const DIFF_CONFIG: [&str; 10] = [
    "-c",
    "core.quotepath=true",
    "-c",
    "diff.noprefix=false",
    "-c",
    "diff.mnemonicPrefix=false",
    "-c",
    "diff.suppressBlankEmpty=false",
    "-c",
    "diff.renames=true",
];

const DIFF_FLAGS: [&str; 8] = [
    "--submodule=short",
    "--no-ext-diff",
    "--unified=3",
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
const REVISION_LIMIT: usize = 100;
const STACK_LIMIT: usize = 4096;
const SHA1_HEX_LEN: usize = 40;
const SHA256_HEX_LEN: usize = 64;

const FILE_CACHE_ENTRIES: usize = 64;
const FILE_CACHE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Default)]
struct FileTextCache {
    order: VecDeque<(String, String)>,
    texts: HashMap<(String, String), String>,
    bytes: usize,
}

impl FileTextCache {
    fn get(&self, commit: &str, path: &str) -> Option<String> {
        self.texts
            .get(&(commit.to_string(), path.to_string()))
            .cloned()
    }

    fn remember(&mut self, commit: &str, path: &str, text: &str) {
        let key = (commit.to_string(), path.to_string());
        if self.texts.contains_key(&key) {
            return;
        }
        self.bytes += text.len();
        self.texts.insert(key.clone(), text.to_string());
        self.order.push_back(key);
        while self.order.len() > FILE_CACHE_ENTRIES || self.bytes > FILE_CACHE_BYTES {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(stored) = self.texts.remove(&old) {
                self.bytes = self.bytes.saturating_sub(stored.len());
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct GitCli {
    binary: PathBuf,
    timeout: Duration,
    files: Arc<Mutex<FileTextCache>>,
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
            timeout: GIT_TIMEOUT,
            files: Arc::new(Mutex::new(FileTextCache::default())),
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
        self.run_command(&mut command).map_err(|error| {
            if error.kind() == ErrorKind::TimedOut {
                return PortError::Io(error);
            }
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

    fn run_command(&self, command: &mut Command) -> std::io::Result<Output> {
        let deadline = Instant::now() + self.timeout;
        run_until(command, |_| Instant::now() >= deadline)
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

    fn head_commit(&self, path: &Path) -> Result<Option<String>, PortError> {
        let args = ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"];
        let output = self.output(path, &args)?;
        if output.status.success() {
            let stdout = self.decode(path, &args, output)?;
            let sha = stdout.trim();
            if !is_full_hex_oid(sha) {
                return Err(PortError::InvalidData(format!(
                    "git HEAD reported invalid commit id `{sha}`"
                )));
            }
            return Ok(Some(sha.to_string()));
        }
        let symbolic_args = ["symbolic-ref", "-q", "HEAD"];
        let symbolic = self.output(path, &symbolic_args)?;
        if symbolic.status.success() {
            return Ok(None);
        }
        Err(self.failed(path, &symbolic_args, &symbolic))
    }

    fn blame_snapshot(
        &self,
        head: &str,
        common_dir: &Path,
        path: &RepoPath,
        text: &str,
    ) -> Result<FileBlame, PortError> {
        // Even --contents applies clean filters. A bare repository gives blame
        // access to history without the checkout's attributes, config or index.
        let temp = TempIndex::new(common_dir.join("objects"))?;
        let root = temp.root.path();
        fs::create_dir(root.join("refs"))?;
        fs::write(root.join("HEAD"), format!("{head}\n"))?;
        let format = if head.len() == SHA256_HEX_LEN {
            "repositoryformatversion = 1\n[extensions]\nobjectformat = sha256\n"
        } else {
            ""
        };
        fs::write(
            root.join("config"),
            format!("[core]\nbare = true\nattributesfile = /dev/null\n{format}"),
        )?;
        copy_if_exists(&common_dir.join("shallow"), &root.join("shallow"))?;
        let options = RunOptions {
            temp: Some(&temp),
            ..RunOptions::plain()
        };
        let command = |args: &[&str]| {
            let mut command = self.command(root, args, &options);
            command
                .env("GIT_DIR", root)
                .env("GIT_CONFIG_COUNT", "0")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_ATTR_NOSYSTEM", "1")
                .env("GIT_NO_REPLACE_OBJECTS", "1")
                .env_remove("GIT_ATTR_SOURCE")
                .env_remove("GIT_COMMON_DIR")
                .env_remove("GIT_SHALLOW_FILE")
                .env_remove("GIT_WORK_TREE");
            command
        };
        let args = [
            "--literal-pathspecs",
            "ls-tree",
            "-z",
            "HEAD",
            "--",
            path.as_str(),
        ];
        let listed = self.run_command(&mut command(&args))?;
        if !listed.status.success() {
            return Err(self.failed_opts(root, &args, &listed, &options));
        }
        let exact_blob = listed.stdout.split(|byte| *byte == 0).any(|entry| {
            let Some(tab) = entry.iter().position(|byte| *byte == b'\t') else {
                return false;
            };
            &entry[tab + 1..] == path.as_str().as_bytes()
                && entry[..tab].split(|byte| *byte == b' ').nth(1) == Some(b"blob")
        });
        if !exact_blob {
            return Ok(FileBlame::uncommitted(text));
        }
        let input = root.join("blame-input");
        fs::write(&input, text)?;
        let args = [
            "blame",
            "--no-textconv",
            "--porcelain",
            "--contents",
            "-",
            "--",
            path.as_str(),
        ];
        let output = self.run_command(command(&args).stdin(fs::File::open(input)?))?;
        if !output.status.success() {
            return Err(self.failed_opts(root, &args, &output, &options));
        }
        parse_git_blame(&String::from_utf8_lossy(&output.stdout), text)
    }

    fn require_commit(&self, path: &Path, id: &str) -> Result<(), PortError> {
        let args = [
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{id}^{{commit}}"),
        ];
        let output = self.output(path, &args)?;
        if !output.status.success() {
            return Err(self.failed(path, &args, &output));
        }
        let resolved = self.decode(path, &args, output)?;
        if resolved.trim() != id {
            return Err(PortError::InvalidData(format!(
                "git object {id} is not a commit"
            )));
        }
        Ok(())
    }

    fn commit_patch(
        &self,
        path: &Path,
        base: &str,
        head: &str,
        filters: &[(String, String)],
    ) -> Result<String, PortError> {
        let mut args = Vec::new();
        let source = format!("--attr-source={head}");
        args.push(source.as_str());
        args.extend(DIFF_CONFIG);
        args.push("diff");
        args.extend(DIFF_FLAGS);
        args.extend([base, head, "--"]);
        let options = RunOptions {
            filters,
            temp: None,
            git_dir: None,
        };
        self.run_opts(path, &args, &options)
    }

    fn worktree_context(&self, path: &Path) -> Result<WorktreeContext, PortError> {
        let config = self.filter_config(path)?;
        let (git_dir, common_dir) = self.git_dirs(path)?;
        let temp = TempIndex::new(common_dir.join("objects"))?;
        let ResolvedHistory { head, base, .. } = self.resolved_history(path, temp.root.path())?;
        let paths = {
            let isolated = self.isolated_index_dir(path, &git_dir, &common_dir)?;
            let dir = isolated.as_ref().map(IsolatedIndexDir::git_dir);
            self.worktree_paths(path, &config, dir)?
        };
        let (patch, changed) = self.worktree_patch(path, &base, &paths, &config, &temp)?;
        Ok(WorktreeContext {
            config,
            temp,
            paths,
            head,
            base,
            patch,
            changed,
        })
    }

    fn worktree_head(&self, path: &Path, context: &WorktreeContext) -> Result<CommitId, PortError> {
        let fingerprint = fnv1a_64(context.patch.as_bytes());
        match &context.head {
            Some(sha) => {
                let dirty = if sha == &context.base {
                    context.changed
                } else {
                    self.worktree_differs_from(
                        path,
                        sha,
                        &context.paths,
                        &context.config,
                        &context.temp,
                    )?
                };
                if dirty {
                    Ok(CommitId::new(format!("worktree:{sha}:{fingerprint:016x}")))
                } else {
                    Ok(CommitId::new(sha.clone()))
                }
            }
            None => Ok(CommitId::new(format!("worktree:unborn:{fingerprint:016x}"))),
        }
    }

    fn diff_from_patch(base: CommitId, head: CommitId, patch: &str) -> Result<Diff, PortError> {
        let files = parse_git_patch(patch)
            .map_err(|error| PortError::InvalidData(format!("invalid git patch: {error}")))?;
        Ok(Diff {
            range: DiffRange { base, head },
            files,
        })
    }

    fn canonical_patch_matches_previous(
        base: &CommitId,
        head: &CommitId,
        patch: &str,
        previous: &Diff,
    ) -> bool {
        if base != &previous.range.base || head != &previous.range.head {
            return false;
        }
        // Dirty worktree IDs contain a fingerprint, not proof of equality.
        // Compare in place, falling back to parsing if a file has no source.
        let mut remaining = patch;
        for file in &previous.files {
            let Some(rest) = file
                .source_patch()
                .and_then(|source| remaining.strip_prefix(source))
            else {
                return false;
            };
            remaining = rest;
        }
        remaining.is_empty()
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

    fn isolated_index_dir(
        &self,
        cwd: &Path,
        git_dir: &Path,
        common_dir: &Path,
    ) -> Result<Option<IsolatedIndexDir>, PortError> {
        if !has_shared_index(git_dir)? && (git_dir == common_dir || !has_shared_index(common_dir)?)
        {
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

    /// Every local branch and the commit it names, one `refname\0oid` per line.
    fn local_branch_refs(&self, cwd: &Path) -> Result<String, PortError> {
        self.run(
            cwd,
            &[
                "for-each-ref",
                "--format=%(refname)%00%(objectname)",
                "refs/heads",
            ],
        )
    }

    fn worktree_entries(&self, cwd: &Path) -> Result<Vec<WorktreeEntry>, PortError> {
        let args = ["worktree", "list", "--porcelain", "-z"];
        let stdout = self.run(cwd, &args)?;
        parse_worktrees(&stdout)
    }

    fn git_dirs(&self, path: &Path) -> Result<(PathBuf, PathBuf), PortError> {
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
        Ok((git_dir, common_dir))
    }

    /// Every head's committer time, in one read for the whole listing. It only
    /// orders Home, so failures other than a timeout leave the times unknown.
    /// A missing commit does not cost the other heads their times.
    fn fill_active_at(&self, root: &Path, workspaces: &mut [Workspace]) -> Result<(), PortError> {
        let heads: Vec<&str> = workspaces
            .iter()
            .map(|workspace| workspace.head.commit.as_str())
            .filter(|head| *head != "unborn")
            .collect();
        if heads.is_empty() {
            return Ok(());
        }
        let mut args = vec![
            "log",
            "--no-walk=unsorted",
            "--ignore-missing",
            "--no-show-signature",
            "--format=%H %ct",
        ];
        args.extend(heads);
        args.push("--");
        let stdout = match self.run(root, &args) {
            Ok(stdout) => stdout,
            Err(PortError::Io(error)) if error.kind() == ErrorKind::TimedOut => {
                return Err(error.into());
            }
            Err(_) => return Ok(()),
        };
        let times: BTreeMap<&str, i64> = stdout
            .lines()
            .filter_map(|line| {
                let (commit, time) = line.split_once(' ')?;
                Some((commit, time.parse().ok()?))
            })
            .collect();
        for workspace in workspaces {
            workspace.active_at = times.get(workspace.head.commit.as_str()).copied();
        }
        Ok(())
    }

    fn worktree_name(&self, path: &Path) -> Result<String, PortError> {
        let (git_dir, common_dir) = self.git_dirs(path)?;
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

    fn resolved_history(&self, path: &Path, work_dir: &Path) -> Result<ResolvedHistory, PortError> {
        const HEAD: &str = "HEAD^{commit}";
        let queries = TRUNK_CANDIDATES.map(|name| format!("{name}^{{commit}}"));
        let input = work_dir.join("revisions");
        fs::write(&input, format!("{HEAD}\n{}\n", queries.join("\n")))?;
        let stdout = self.run_opts_with_stdin_file(
            path,
            &["cat-file", "--batch-check=%(objectname)"],
            &RunOptions::plain(),
            &input,
        )?;
        let mut lines = stdout.lines();
        let Some(head) = batch_commit(lines.next(), HEAD)? else {
            self.run(path, &["symbolic-ref", "-q", "HEAD"])?;
            return Ok(ResolvedHistory {
                head: None,
                base: self.empty_tree(path)?,
                trunk_ref: None,
            });
        };
        for (candidate, query) in TRUNK_CANDIDATES.iter().zip(&queries) {
            if let Some(trunk) = batch_commit(lines.next(), query)? {
                let base = self.merge_base(path, head, trunk)?;
                return Ok(ResolvedHistory {
                    head: Some(head.to_string()),
                    base,
                    trunk_ref: Some(*candidate),
                });
            }
        }
        Ok(ResolvedHistory {
            head: Some(head.to_string()),
            base: head.to_string(),
            trunk_ref: None,
        })
    }

    fn trunk_name(&self, path: &Path, candidate: &str) -> Result<String, PortError> {
        match candidate {
            "refs/remotes/origin/HEAD" => self.origin_head_name(path),
            "refs/remotes/origin/main" | "refs/heads/main" => Ok("main".to_string()),
            "refs/remotes/origin/master" | "refs/heads/master" => Ok("master".to_string()),
            other => Ok(other.rsplit('/').next().unwrap_or(other).to_string()),
        }
    }

    fn origin_head_name(&self, path: &Path) -> Result<String, PortError> {
        let args = ["symbolic-ref", "-q", "refs/remotes/origin/HEAD"];
        let output = self.output(path, &args)?;
        if !output.status.success() {
            return Ok("origin/HEAD".to_string());
        }
        let target = self.decode(path, &args, output)?;
        let target = target.trim();
        if let Some(rest) = target.strip_prefix("refs/remotes/")
            && let Some((_, branch)) = rest.split_once('/')
            && !branch.is_empty()
        {
            return Ok(branch.to_string());
        }
        if let Some(branch) = target.strip_prefix("refs/heads/")
            && !branch.is_empty()
        {
            return Ok(branch.to_string());
        }
        Ok("origin/HEAD".to_string())
    }

    fn merge_base(&self, path: &Path, head: &str, trunk: &str) -> Result<String, PortError> {
        if trunk != head {
            let args = ["merge-base", trunk, head];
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

    fn worktree_paths(
        &self,
        path: &Path,
        filters: &[(String, String)],
        git_dir: Option<&Path>,
    ) -> Result<WorktreePaths, PortError> {
        let options = RunOptions {
            filters,
            temp: None,
            git_dir,
        };
        let stdout = self.run_opts(
            path,
            &[
                "ls-files",
                "-t",
                "--stage",
                "--cached",
                "--others",
                "--exclude-standard",
                "-z",
            ],
            &options,
        )?;
        parse_worktree_paths(&stdout)
    }

    fn restore_index_entries(
        &self,
        path: &Path,
        entries: &[IndexEntry],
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
            if entry.skip_worktree {
                paths.extend_from_slice(entry.path.as_bytes());
                paths.push(0);
            }
        }
        if index_info.is_empty() {
            return Ok(());
        }
        let info_path = temp.index_info_path();
        let paths_path = temp.skip_paths_path();
        fs::write(&info_path, index_info)?;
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
        if paths.is_empty() {
            return Ok(());
        }
        fs::write(&paths_path, paths)?;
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
        paths: &WorktreePaths,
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
        self.restore_index_entries(path, &paths.restore, filters, temp)?;
        let index_paths = self.run_opts(path, &["ls-files", "-z"], &options)?;
        let mut tree_paths = BTreeSet::new();
        let mut removals = Vec::new();
        for relative in index_paths.split('\0').filter(|value| !value.is_empty()) {
            if paths.files.contains(relative) {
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
        let mut pathspec = Vec::new();
        for relative in &paths.files {
            if !tree_paths.contains(relative.as_str()) && worktree_has_entry(path, relative)? {
                pathspec.extend_from_slice(relative.as_bytes());
                pathspec.push(0);
            }
        }
        if pathspec.is_empty() {
            return Ok(());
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
        paths: &WorktreePaths,
        filters: &[(String, String)],
        temp: &TempIndex,
    ) -> Result<(String, bool), PortError> {
        self.prepare_index(path, base, paths, filters, temp)?;
        let options = RunOptions {
            filters,
            temp: Some(temp),
            git_dir: None,
        };
        let mut args = Vec::new();
        args.extend(DIFF_CONFIG);
        args.push("diff");
        args.extend(DIFF_FLAGS);
        args.extend(["--exit-code", base, "--"]);
        let output = self.output_opts(path, &args, &options)?;
        let changed = match output.status.code() {
            Some(0) => false,
            Some(1) => true,
            _ => return Err(self.failed_opts(path, &args, &output, &options)),
        };
        Ok((self.decode_opts(path, &args, output, &options)?, changed))
    }

    fn worktree_differs_from(
        &self,
        path: &Path,
        head: &str,
        paths: &WorktreePaths,
        filters: &[(String, String)],
        temp: &TempIndex,
    ) -> Result<bool, PortError> {
        self.prepare_index(path, head, paths, filters, temp)?;
        let options = RunOptions {
            filters,
            temp: Some(temp),
            git_dir: None,
        };
        let mut args = Vec::new();
        args.extend(DIFF_CONFIG);
        args.push("diff");
        args.push("--quiet");
        args.push("--submodule=short");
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
    fn checkout_root(&self, cwd: &Path) -> Result<PathBuf, PortError> {
        let root = self.run(cwd, &["rev-parse", "--show-toplevel"])?;
        Ok(fs::canonicalize(root.trim_end_matches('\n'))?)
    }

    fn repo(&self, cwd: &Path) -> Result<Repo, PortError> {
        let entries = match self.worktree_entries(cwd) {
            Err(error @ PortError::CommandFailed { .. }) => {
                let check = self.output(cwd, &["rev-parse", "--git-dir"])?;
                if !check.status.success() {
                    return Err(PortError::NotARepo(cwd.to_path_buf()));
                }
                return Err(error);
            }
            result => result?,
        };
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
                kind: reviu_core::domain::workspace::WorkspaceKind::Checkout,
                active_at: None,
            });
        }
        self.fill_active_at(&repo.root, &mut workspaces)?;
        Ok(workspaces)
    }

    fn file_at(
        &self,
        ws: &Workspace,
        revision: &CommitId,
        path: &RepoPath,
    ) -> Result<String, PortError> {
        if revision.as_str().starts_with("worktree:") {
            let context = self.worktree_context(&ws.path)?;
            let current = self.worktree_head(&ws.path, &context)?;
            if &current != revision {
                return Err(PortError::InvalidData(format!(
                    "working copy changed since {revision}"
                )));
            }
            return read_worktree_file(&ws.path, path);
        }
        if let Some(text) = self
            .files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(revision.as_str(), path.as_str())
        {
            return Ok(text);
        }
        let object = format!("{revision}:{path}");
        let text = self.run(&ws.path, &["cat-file", "blob", &object])?;
        self.files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remember(revision.as_str(), path.as_str(), &text);
        Ok(text)
    }

    fn list_files(&self, ws: &Workspace, _snapshot: Snapshot) -> Result<Vec<RepoPath>, PortError> {
        let (git_dir, common_dir) = self.git_dirs(&ws.path)?;
        let isolated = self.isolated_index_dir(&ws.path, &git_dir, &common_dir)?;
        let dir = isolated.as_ref().map(IsolatedIndexDir::git_dir);
        let options = RunOptions {
            filters: &[],
            temp: None,
            git_dir: dir,
        };
        let listed = self.run_opts(
            &ws.path,
            &[
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
                "--deduplicate",
            ],
            &options,
        )?;
        let deleted = self.run_opts(&ws.path, &["ls-files", "-z", "--deleted"], &options)?;
        let deleted: BTreeSet<&str> = deleted
            .split('\0')
            .filter(|path| !path.is_empty())
            .collect();
        let mut paths: Vec<RepoPath> = listed
            .split('\0')
            .filter(|path| !path.is_empty() && !deleted.contains(path))
            .map(RepoPath::new)
            .collect();
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    fn read_file(&self, ws: &Workspace, path: &RepoPath) -> Result<FileContent, PortError> {
        read_worktree_content(&ws.path, path)
    }

    fn source_tree(
        &self,
        ws: &Workspace,
        revision: &CommitId,
        wanted: &dyn Fn(&str) -> bool,
    ) -> Result<Arc<dyn reviu_core::ports::SourceTree>, PortError> {
        source_tree::build(self, ws, revision, wanted)
    }

    fn blame(&self, ws: &Workspace, path: &RepoPath, text: &str) -> Result<FileBlame, PortError> {
        resolve_worktree_entry(&ws.path, path)?;
        let Some(head) = self.head_commit(&ws.path)? else {
            return Ok(FileBlame::uncommitted(text));
        };
        if text.is_empty() {
            return Ok(FileBlame::uncommitted(text));
        }
        let (_, common_dir) = self.git_dirs(&ws.path)?;
        self.blame_snapshot(&head, &common_dir, path, text)
    }

    fn diff(&self, _repo: &Repo, ws: &Workspace, _snapshot: Snapshot) -> Result<Diff, PortError> {
        let context = self.worktree_context(&ws.path)?;
        let head = self.worktree_head(&ws.path, &context)?;
        Self::diff_from_patch(CommitId::new(context.base.clone()), head, &context.patch)
    }

    fn diff_if_changed(
        &self,
        _repo: &Repo,
        ws: &Workspace,
        _snapshot: Snapshot,
        previous: &Diff,
    ) -> Result<Option<Diff>, PortError> {
        let context = self.worktree_context(&ws.path)?;
        let head = self.worktree_head(&ws.path, &context)?;
        let base = CommitId::new(context.base.clone());
        if Self::canonical_patch_matches_previous(&base, &head, &context.patch, previous) {
            return Ok(None);
        }
        let diff = Self::diff_from_patch(base, head, &context.patch)?;
        Ok((diff != *previous).then_some(diff))
    }

    fn workspace_layout(&self, repo: &Repo) -> Result<WorkspaceLayout, PortError> {
        // Read before the graph, so a branch that moves during the read leaves a
        // version that the next pass sees change.
        let refs = self.local_branch_refs(&repo.root)?;
        let empty = WorkspaceLayout {
            refs: Some(refs_version(&refs)),
            ..WorkspaceLayout::default()
        };
        let work = tempfile::tempdir()?;
        let Some(trunk_ref) = self.resolved_history(&repo.root, work.path())?.trunk_ref else {
            return Ok(empty);
        };
        let trunk = self.run(
            &repo.root,
            &["rev-parse", &format!("{trunk_ref}^{{commit}}")],
        )?;
        let trunk = trunk.trim();
        let workspaces = self.workspaces(repo)?;
        let input = work.path().join("workspace-tips");
        let tips = workspaces
            .iter()
            .filter_map(|ws| {
                let id = ws.head.commit.as_str();
                (is_full_hex_oid(id) && !is_zero_oid(id)).then_some(id)
            })
            .collect::<Vec<_>>();
        if tips.is_empty() {
            return Ok(empty);
        }
        fs::write(&input, format!("^{trunk}\n{}\n", tips.join("\n")))?;
        let output = self.run_opts_with_stdin_file(
            &repo.root,
            &[
                "log",
                "--boundary",
                "--format=%m%x00%H%x00%P%x00%T",
                "-z",
                "--stdin",
                "--",
            ],
            &RunOptions::plain(),
            &input,
        )?;
        let nodes = parse_workspace_nodes(&output, &parse_local_branches(&refs)?)?;
        let stacking: Vec<_> = workspaces
            .iter()
            .filter(|workspace| !workspace.is_default)
            .cloned()
            .collect();
        Ok(WorkspaceLayout {
            refs: empty.refs,
            ..workspace_layout(&CommitId::new(trunk), &stacking, &workspaces, &nodes)
        })
    }

    fn refs_version(&self, repo: &Repo) -> Result<Option<RefsVersion>, PortError> {
        let refs = self.local_branch_refs(&repo.root)?;
        Ok(Some(refs_version(&refs)))
    }

    fn stack_graph(&self, ws: &Workspace) -> Result<Option<StackGraph>, PortError> {
        let work = tempfile::tempdir()?;
        let ResolvedHistory {
            head,
            base,
            trunk_ref,
        } = self.resolved_history(&ws.path, work.path())?;
        let Some(head) = head else {
            return Ok(None);
        };
        if head == base {
            return Ok(None);
        }
        let Some(trunk_ref) = trunk_ref else {
            return Ok(None);
        };
        let base_name = self.trunk_name(&ws.path, trunk_ref)?;
        let branch_output = self.local_branch_refs(&ws.path)?;
        let branches = parse_local_branches(&branch_output)?;
        let entries = self.worktree_entries(&ws.path)?;
        // A detached worktree can be the only reference to a descendant.
        // Feed exactly the observed tips to Git, including the active HEAD.
        let mut tips = BTreeSet::from([head.as_str()]);
        tips.extend(branches.keys().map(String::as_str));
        for entry in &entries {
            if !entry.bare
                && !entry.prunable
                && let Some(id) = entry.head.as_deref()
                && is_full_hex_oid(id)
                && !is_zero_oid(id)
            {
                tips.insert(id);
            }
        }
        let input = work.path().join("stack-tips");
        fs::write(
            &input,
            format!(
                "^{}\n{}\n",
                base,
                tips.into_iter().collect::<Vec<_>>().join("\n")
            ),
        )?;
        let active_output = self.run(
            &ws.path,
            &[
                "rev-list",
                &format!("--max-count={}", STACK_LIMIT + 1),
                head.as_str(),
                &format!("^{base}"),
            ],
        )?;
        let active: Vec<&str> = active_output
            .lines()
            .filter(|line| !line.is_empty())
            .collect();
        if active.len() > STACK_LIMIT {
            return Ok(None);
        }
        if active.iter().any(|id| !is_full_hex_oid(id)) {
            return Err(PortError::InvalidData(
                "invalid git active path commit".into(),
            ));
        }
        let ancestry: Vec<String> = active
            .iter()
            .map(|id| format!("--ancestry-path={id}"))
            .collect();
        let max_count = format!("--max-count={}", STACK_LIMIT + 1);
        let mut args = vec![
            "log",
            "-z",
            "--no-show-signature",
            "--no-notes",
            "--format=%H%x00%P%x00%B",
        ];
        args.extend(ancestry.iter().map(String::as_str));
        args.push(&max_count);
        args.push("--stdin");
        let output =
            self.run_opts_with_stdin_file(&ws.path, &args, &RunOptions::plain(), &input)?;
        let graph = parse_stack_log(&output)?;
        // A partial graph can make a fork appear to be a single chain.
        if graph.len() > STACK_LIMIT || !graph.contains_key(head.as_str()) {
            return Ok(None);
        }
        let mut workspace_names: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for entry in entries {
            if entry.bare || entry.prunable {
                continue;
            }
            let head_oid = entry.head.ok_or_else(|| {
                PortError::InvalidData("worktree list has an entry without a HEAD".to_string())
            })?;
            if !graph.contains_key(head_oid.as_str()) {
                continue;
            }
            let path = entry.path.ok_or_else(|| {
                PortError::InvalidData("worktree list has an entry without a path".to_string())
            })?;
            let path = fs::canonicalize(path)?;
            let name = self.worktree_name(&path)?;
            workspace_names.entry(head_oid).or_default().push(name);
        }
        for names in workspace_names.values_mut() {
            names.sort();
        }
        let mut nodes = Vec::with_capacity(graph.len());
        for (commit, (parents, description)) in graph {
            nodes.push(StackNode {
                commit: CommitId::new(commit),
                parents: parents.into_iter().map(CommitId::new).collect(),
                description: description.to_owned(),
                refs: branches.get(commit).cloned().unwrap_or_default(),
                workspaces: workspace_names.remove(commit).unwrap_or_default(),
                empty: false,
            });
        }
        Ok(Some(StackGraph {
            base: CommitId::new(&base),
            base_name,
            base_refs: branches.get(&base).cloned().unwrap_or_default(),
            head: CommitId::new(head),
            nodes,
        }))
    }

    fn list_revisions(&self, ws: &Workspace) -> Result<Vec<HistoryCommit>, PortError> {
        let Some(head) = self.head_commit(&ws.path)? else {
            return Ok(Vec::new());
        };
        let max_count = format!("--max-count={REVISION_LIMIT}");
        let args = [
            "log",
            "-z",
            "--no-show-signature",
            max_count.as_str(),
            "--format=%H%x00%P%x00%B",
            head.as_str(),
            "--",
        ];
        let stdout = self.run(&ws.path, &args)?;
        parse_revision_log(&stdout)
    }

    fn branches(&self, ws: &Workspace) -> Result<Vec<String>, PortError> {
        let args = ["symbolic-ref", "-q", "--short", "HEAD"];
        let output = self.output(&ws.path, &args)?;
        if !output.status.success() {
            return Ok(Vec::new());
        }
        let branch = self.decode(&ws.path, &args, output)?.trim().to_string();
        let work = tempfile::tempdir()?;
        if let Some(trunk) = self.resolved_history(&ws.path, work.path())?.trunk_ref
            && self.trunk_name(&ws.path, trunk)? == branch
        {
            return Ok(Vec::new());
        }
        Ok(vec![branch])
    }

    fn distance(&self, ws: &Workspace, published: &CommitId) -> Result<Distance, PortError> {
        let published = validated_oid(published, "published")?;
        let Some(head) = self.head_commit(&ws.path)? else {
            return Ok(Distance::Different);
        };
        let args = ["merge-base", "--is-ancestor", published, &head];
        if !self.output(&ws.path, &args)?.status.success() {
            return Ok(Distance::Different);
        }
        let range = format!("{published}..{head}");
        let count = self.run(&ws.path, &["rev-list", "--count", &range, "--"])?;
        let ahead = count
            .trim()
            .parse()
            .map_err(|_| PortError::InvalidData(format!("git counted `{}`", count.trim())))?;
        if ahead > 0 {
            return Ok(Distance::Ahead(ahead));
        }
        let context = self.worktree_context(&ws.path)?;
        let current = self.worktree_head(&ws.path, &context)?;
        Ok(if current.as_str() == head {
            Distance::Same
        } else {
            Distance::LocalChanges
        })
    }

    fn compare(
        &self,
        _repo: &Repo,
        ws: &Workspace,
        base: &CommitId,
        head: Option<&CommitId>,
        _snapshot: Snapshot,
    ) -> Result<Diff, PortError> {
        let base_oid = validated_oid(base, "base")?;
        match head {
            Some(head) => {
                let head_oid = validated_oid(head, "head")?;
                self.require_commit(&ws.path, base_oid)?;
                self.require_commit(&ws.path, head_oid)?;
                let filters = self.filter_config(&ws.path)?;
                let patch = self.commit_patch(&ws.path, base_oid, head_oid, &filters)?;
                Self::diff_from_patch(base.clone(), head.clone(), &patch)
            }
            None => {
                self.require_commit(&ws.path, base_oid)?;
                let context = self.worktree_context(&ws.path)?;
                let head = self.worktree_head(&ws.path, &context)?;
                let patch = if base_oid == context.base.as_str() {
                    context.patch
                } else if context.head.as_deref() == Some(head.as_str()) {
                    self.commit_patch(&ws.path, base_oid, head.as_str(), &context.config)?
                } else {
                    // A dirty checkout has no object to pin. Check the task
                    // identity on both sides of the alternate diff.
                    let (patch, _) = self.worktree_patch(
                        &ws.path,
                        base_oid,
                        &context.paths,
                        &context.config,
                        &context.temp,
                    )?;
                    let after = self.worktree_context(&ws.path)?;
                    if context.base != after.base
                        || context.head != after.head
                        || context.patch != after.patch
                        || self.worktree_head(&ws.path, &after)? != head
                    {
                        return Err(PortError::InvalidData(
                            "working copy changed during comparison".into(),
                        ));
                    }
                    patch
                };
                Self::diff_from_patch(base.clone(), head, &patch)
            }
        }
    }
}

fn run_until(
    command: &mut Command,
    mut expired: impl FnMut(&Child) -> bool,
) -> std::io::Result<Output> {
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = capture_pipe(child.stdout.take().expect("piped stdout"));
    let stderr = capture_pipe(child.stderr.take().expect("piped stderr"));
    let status = loop {
        // Keep the leader unreaped while a descendant might still own a pipe.
        if stdout.is_finished() && stderr.is_finished() {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(error) => {
                    terminate(&mut child);
                    return Err(error);
                }
            }
        }
        if expired(&child) {
            terminate(&mut child);
            return Err(std::io::Error::new(
                ErrorKind::TimedOut,
                "Git no respondió a tiempo",
            ));
        }
        thread::sleep(POLL_INTERVAL);
    };
    Ok(Output {
        status,
        stdout: collected_output(stdout)?,
        stderr: collected_output(stderr)?,
    })
}

fn capture_pipe(mut pipe: impl Read + Send + 'static) -> JoinHandle<std::io::Result<Vec<u8>>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes)?;
        Ok(bytes)
    })
}

fn collected_output(read: JoinHandle<std::io::Result<Vec<u8>>>) -> std::io::Result<Vec<u8>> {
    read.join()
        .map_err(|_| std::io::Error::other("Git output reader panicked"))?
}

fn terminate(child: &mut Child) {
    #[cfg(unix)]
    if rustix::process::kill_process_group(
        rustix::process::Pid::from_child(child),
        rustix::process::Signal::KILL,
    )
    .is_ok()
    {
        let _ = child.wait();
        return;
    }
    let _ = child.kill();
    let _ = child.wait();
}

enum ResolvedWorktreeEntry {
    Symlink(PathBuf),
    File(PathBuf),
}

fn resolve_worktree_entry(
    worktree: &Path,
    path: &RepoPath,
) -> Result<ResolvedWorktreeEntry, PortError> {
    let relative = safe_worktree_path(path)?;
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

fn read_worktree_file(worktree: &Path, path: &RepoPath) -> Result<String, PortError> {
    match resolve_worktree_entry(worktree, path)? {
        ResolvedWorktreeEntry::Symlink(target) => {
            target.into_os_string().into_string().map_err(|_| {
                PortError::InvalidData(format!("symlink target for `{path}` is not UTF-8"))
            })
        }
        ResolvedWorktreeEntry::File(resolved) => Ok(fs::read_to_string(resolved)?),
    }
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

fn read_worktree_content(worktree: &Path, path: &RepoPath) -> Result<FileContent, PortError> {
    let entry = match resolve_worktree_entry(worktree, path) {
        Ok(entry) => entry,
        Err(PortError::Io(error)) if is_gone(&error) => {
            return Ok(FileContent::Missing);
        }
        Err(error) => return Err(error),
    };
    match entry {
        ResolvedWorktreeEntry::Symlink(target) => {
            let bytes = target.to_string_lossy().into_owned().into_bytes();
            if bytes.len() as u64 > MAX_FILE_BYTES {
                return Ok(FileContent::TooLarge {
                    bytes: bytes.len() as u64,
                });
            }
            Ok(FileContent::from_bytes(bytes))
        }
        ResolvedWorktreeEntry::File(resolved) => {
            let metadata = match fs::metadata(&resolved) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    return Ok(FileContent::Missing);
                }
                Err(error) => return Err(PortError::Io(error)),
            };
            let bytes = metadata.len();
            if bytes > MAX_FILE_BYTES {
                return Ok(FileContent::TooLarge { bytes });
            }
            let data = match read_bounded(&resolved) {
                Ok(data) => data,
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    return Ok(FileContent::Missing);
                }
                Err(error) => return Err(PortError::Io(error)),
            };
            Ok(FileContent::from_bytes(data))
        }
    }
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

#[derive(Default)]
struct BlameMeta {
    author: String,
    time: Option<i64>,
    summary: String,
}

fn parse_git_blame(stdout: &str, text: &str) -> Result<FileBlame, PortError> {
    let mismatch = || PortError::InvalidData("git blame does not match the displayed text".into());
    let mut displayed = text.split_terminator('\n');
    let mut entries: Vec<BlameLine> = Vec::new();
    let mut entry_by_commit: BTreeMap<Option<String>, u32> = BTreeMap::new();
    let mut lines: Vec<u32> = Vec::new();
    let mut header: Option<(String, usize)> = None;
    let mut meta = BlameMeta::default();
    for raw in stdout.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.is_empty() {
            continue;
        }
        if let Some(content) = raw.strip_prefix('\t') {
            if displayed.next() != Some(content) {
                return Err(mismatch());
            }
            let (sha, final_line) = header.take().ok_or_else(|| {
                PortError::InvalidData("git blame line without a header".to_string())
            })?;
            if final_line != lines.len() + 1 {
                return Err(PortError::InvalidData(format!(
                    "git blame reported line {final_line} out of order"
                )));
            }
            let key = if is_zero_oid(&sha) { None } else { Some(sha) };
            let entry = if let Some(&entry) = entry_by_commit.get(&key) {
                entry
            } else {
                let blame_line = match &key {
                    None => BlameLine {
                        commit: None,
                        author: String::new(),
                        time: None,
                        summary: String::new(),
                    },
                    Some(sha) => BlameLine {
                        commit: Some(CommitId::new(sha.as_str())),
                        author: meta.author.clone(),
                        time: meta.time,
                        summary: meta.summary.clone(),
                    },
                };
                let index = u32::try_from(entries.len()).map_err(|_| {
                    PortError::InvalidData("git blame has too many entries".to_string())
                })?;
                entries.push(blame_line);
                entry_by_commit.insert(key, index);
                index
            };
            lines.push(entry);
            continue;
        }
        let tokens: Vec<&str> = line.split_ascii_whitespace().collect();
        if tokens.len() >= 3
            && is_full_hex_oid(tokens[0])
            && tokens[1].parse::<usize>().is_ok()
            && tokens[2].parse::<usize>().is_ok()
        {
            let final_line = tokens[2].parse::<usize>().map_err(|_| {
                PortError::InvalidData("git blame line number is invalid".to_string())
            })?;
            header = Some((tokens[0].to_string(), final_line));
            meta = BlameMeta::default();
            continue;
        }
        let Some((key, value)) = line.split_once(' ') else {
            continue;
        };
        match key {
            "author" => meta.author = value.to_string(),
            "author-time" => {
                meta.time = Some(value.parse::<i64>().map_err(|_| {
                    PortError::InvalidData(format!("invalid git blame author time `{value}`"))
                })?);
            }
            "summary" => meta.summary = value.to_string(),
            _ => {}
        }
    }
    if displayed.next().is_some() {
        return Err(mismatch());
    }
    Ok(FileBlame::new(lines, entries))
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

struct ResolvedHistory {
    head: Option<String>,
    base: String,
    trunk_ref: Option<&'static str>,
}

fn parse_workspace_nodes(
    output: &str,
    branches: &BTreeMap<String, Vec<String>>,
) -> Result<Vec<StackNode>, PortError> {
    let fields = output.split_terminator('\0').collect::<Vec<_>>();
    let (records, remainder) = fields.as_chunks::<4>();
    if !remainder.is_empty() {
        return Err(PortError::InvalidData(
            "incomplete git workspace history".into(),
        ));
    }
    let trees: BTreeMap<_, _> = records
        .iter()
        .map(|[_, id, _, tree]| (*id, *tree))
        .collect();
    Ok(records
        .iter()
        .filter(|[side, ..]| *side != "-")
        .map(|[_, id, parents, tree]| {
            let parents = parents
                .split_whitespace()
                .map(CommitId::new)
                .collect::<Vec<_>>();
            let empty =
                matches!(parents.as_slice(), [parent] if trees.get(parent.as_str()) == Some(tree));
            StackNode {
                commit: CommitId::new(*id),
                parents,
                description: String::new(),
                refs: branches.get(*id).cloned().unwrap_or_default(),
                workspaces: Vec::new(),
                empty,
            }
        })
        .collect())
}

type StackLog<'a> = BTreeMap<&'a str, (Vec<&'a str>, &'a str)>;

fn parse_stack_log(output: &str) -> Result<StackLog<'_>, PortError> {
    let mut graph = BTreeMap::new();
    let mut fields = output.split_terminator('\0');
    while let Some(commit) = fields.next() {
        let (Some(parents), Some(message)) = (fields.next(), fields.next()) else {
            return Err(PortError::InvalidData("incomplete git stack record".into()));
        };
        let parents = parents.split_whitespace().collect::<Vec<_>>();
        let subject = message.lines().next().unwrap_or_default();
        if !is_full_hex_oid(commit)
            || parents.iter().any(|id| !is_full_hex_oid(id))
            || graph.insert(commit, (parents, subject)).is_some()
        {
            return Err(PortError::InvalidData("invalid git stack commit".into()));
        }
    }
    Ok(graph)
}

/// A hash of `local_branch_refs`: it changes when a branch is created,
/// moved, renamed or deleted.
fn refs_version(refs: &str) -> RefsVersion {
    RefsVersion::new(format!("{:016x}", fnv1a_64(refs.as_bytes())))
}

fn parse_local_branches(output: &str) -> Result<BTreeMap<String, Vec<String>>, PortError> {
    let mut branches: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in output.lines() {
        if line.is_empty() {
            continue;
        }
        let (refname, oid) = line.split_once('\0').ok_or_else(|| {
            PortError::InvalidData(format!("malformed for-each-ref entry `{line}`"))
        })?;
        let name = refname
            .strip_prefix("refs/heads/")
            .filter(|name| !name.is_empty())
            .ok_or_else(|| {
                PortError::InvalidData(format!("unexpected local ref name `{refname}`"))
            })?;
        if !is_full_hex_oid(oid) {
            return Err(PortError::InvalidData(format!(
                "local branch `{name}` has invalid object id `{oid}`"
            )));
        }
        branches
            .entry(oid.to_string())
            .or_default()
            .push(name.to_string());
    }
    for names in branches.values_mut() {
        names.sort();
    }
    Ok(branches)
}

fn parse_revision_log(output: &str) -> Result<Vec<HistoryCommit>, PortError> {
    let mut fields: Vec<&str> = output.split('\0').collect();
    if fields.last() != Some(&"") {
        return Err(PortError::InvalidData(
            "git log output is missing its trailing separator".to_string(),
        ));
    }
    fields.pop();
    if !fields.len().is_multiple_of(3) {
        return Err(PortError::InvalidData(format!(
            "git log output has {} fields, expected a multiple of 3",
            fields.len()
        )));
    }
    let mut revisions = Vec::new();
    for [commit, parents, message] in fields.as_chunks::<3>().0 {
        let parents: Vec<&str> = parents.split_whitespace().collect();
        if let Some(commit) = [*commit]
            .iter()
            .chain(&parents)
            .find(|commit| !is_full_hex_oid(commit))
        {
            return Err(PortError::InvalidData(format!(
                "git log returned invalid commit id `{commit}`"
            )));
        }
        let description = message.lines().next().unwrap_or("").to_string();
        revisions.push(HistoryCommit {
            commit: CommitId::new(*commit),
            description,
            parents: parents.into_iter().map(CommitId::new).collect(),
        });
    }
    Ok(revisions)
}

fn batch_commit<'a>(line: Option<&'a str>, query: &str) -> Result<Option<&'a str>, PortError> {
    match line {
        Some(line) if line.strip_suffix(" missing") == Some(query) => Ok(None),
        Some(sha) if !sha.is_empty() && sha.bytes().all(|b| b.is_ascii_hexdigit()) => Ok(Some(sha)),
        _ => Err(PortError::InvalidData(format!(
            "invalid git cat-file result for {query}"
        ))),
    }
}

struct WorktreeContext {
    config: Vec<(String, String)>,
    temp: TempIndex,
    paths: WorktreePaths,
    head: Option<String>,
    base: String,
    patch: String,
    changed: bool,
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
struct IndexEntry {
    skip_worktree: bool,
    mode: String,
    object: String,
    stage: String,
    path: String,
}

#[derive(Default)]
struct WorktreePaths {
    files: BTreeSet<String>,
    restore: Vec<IndexEntry>,
}

fn parse_worktree_paths(output: &str) -> Result<WorktreePaths, PortError> {
    let mut paths = WorktreePaths::default();
    for record in output.split('\0') {
        if record.is_empty() {
            continue;
        }
        if let Some(path) = record.strip_prefix("? ") {
            paths.files.insert(path.to_string());
            continue;
        }
        let (header, path) = record.split_once('\t').ok_or_else(|| {
            PortError::InvalidData(format!("malformed ls-files entry `{record}`"))
        })?;
        paths.files.insert(path.to_string());
        let mut fields = header.split(' ');
        let skip_worktree = fields.next() == Some("S");
        // When an attributes file is missing on disk Git falls back to its
        // index blob. The selected comparison base may have different rules.
        if !skip_worktree && !Path::new(path).ends_with(".gitattributes") {
            continue;
        }
        let (Some(mode), Some(object), Some(stage), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(PortError::InvalidData(format!(
                "malformed skip-worktree entry `{record}`"
            )));
        };
        if !skip_worktree && stage != "0" {
            continue;
        }
        paths.restore.push(IndexEntry {
            skip_worktree,
            mode: mode.to_string(),
            object: object.to_string(),
            stage: stage.to_string(),
            path: path.to_string(),
        });
    }
    Ok(paths)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_stuck_git_is_killed_and_the_read_times_out() {
        use std::{os::fd::OwnedFd, os::unix::net::UnixStream};

        let (mut ready, child_end) = UnixStream::pair().unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "printf ready >&0; read release"])
            .stdin(OwnedFd::from(child_end));
        let mut pid = None;
        let error = run_until(&mut command, |child| {
            let mut message = [0; 5];
            ready.read_exact(&mut message).unwrap();
            assert_eq!(&message, b"ready");
            pid = Some(rustix::process::Pid::from_child(child));
            true
        })
        .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::TimedOut);
        assert_eq!(
            rustix::process::test_kill_process(pid.unwrap()),
            Err(rustix::io::Errno::SRCH)
        );
    }

    #[cfg(unix)]
    #[test]
    fn expiry_kills_other_members_of_the_git_process_group() {
        use std::{os::unix::process::ExitStatusExt, sync::mpsc};

        let (group, receive_group) = mpsc::sync_channel(0);
        let (expire, expired) = mpsc::sync_channel(0);
        let command = thread::spawn(move || {
            run_until(
                Command::new("/bin/sh")
                    .args(["-c", "read release"])
                    .stdin(Stdio::piped()),
                |child| {
                    group.send(i32::try_from(child.id()).unwrap()).unwrap();
                    expired.recv().unwrap();
                    true
                },
            )
        });
        let mut member = Command::new("/bin/sh")
            .args(["-c", "printf 'ready\\n'; read release; exit 0"])
            .process_group(receive_group.recv().unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = [0; 6];
        member
            .stdout
            .take()
            .unwrap()
            .read_exact(&mut ready)
            .unwrap();
        assert_eq!(&ready, b"ready\n");
        expire.send(()).unwrap();
        assert_eq!(
            command.join().unwrap().unwrap_err().kind(),
            ErrorKind::TimedOut
        );
        assert_eq!(
            member.wait().unwrap().signal(),
            Some(rustix::process::Signal::KILL.as_raw())
        );
    }

    #[test]
    fn unchanged_fast_path_requires_the_complete_patch_and_both_endpoints() {
        let first = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-old\n+one\n";
        let second = "diff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1 +1 @@\n-old\n+two\n";
        let patch = format!("{first}{second}");
        let base = CommitId::new("base");
        let head = CommitId::new("head");
        let diff = GitCli::diff_from_patch(base.clone(), head.clone(), &patch).expect("patch");
        let matches = |a: &CommitId, b: &CommitId, p: &str| {
            GitCli::canonical_patch_matches_previous(a, b, p, &diff)
        };
        assert!(matches(&base, &head, &patch));
        assert!(!matches(&head, &head, &patch));
        assert!(!matches(&base, &base, &patch));
        assert!(!matches(&base, &head, first));
        assert!(!matches(&base, &head, &patch.replace("two", "new")));
        assert!(!matches(&base, &head, &format!("{patch}{second}")));
    }
}
