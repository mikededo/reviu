use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use reviu_core::{
    app::{state::Tab, updates::UpdateCommits},
    domain::workspace::CommitId,
};
use std::cell::Cell;
use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Seek, Write};
use std::os::unix::{fs::PermissionsExt, process::CommandExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAIN: &str = "refs/heads/main";
const TRACKED_MAIN: &str = "refs/remotes/origin/main";
pub(crate) const FOCUS_CHECK_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// Opening the details asks for the version they are about to offer. Its answer
/// can change the target, which asks again: that one must not reach the network.
pub(crate) const DETAILS_CHECK_INTERVAL: Duration = Duration::from_secs(15);
pub(crate) const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
const CHECK_POLL_INTERVAL: Duration = Duration::from_millis(50);
const CHECK_OUTPUT_LIMIT: u64 = 1024;
const CHANGELOG_OUTPUT_LIMIT: u64 = 4 * 1024 * 1024;
static CHANGELOG_FETCH: Mutex<()> = Mutex::new(());
const BUILD_SUCCEEDED: &[u8] = b"installed\n";
const LOG_LIMIT: u64 = 1024 * 1024;
const LOG: &str = "build.log";

#[derive(Clone, Copy)]
pub(crate) struct Stamp<'a> {
    pub baseline: &'a str,
    pub origin: &'a str,
}

impl Stamp<'static> {
    pub(crate) fn embedded() -> Option<Self> {
        let baseline = option_env!("REVIU_MAIN_COMMIT").filter(|id| is_commit(id))?;
        let origin = option_env!("REVIU_UPDATE_ORIGIN").filter(|url| !url.is_empty())?;
        Some(Self { baseline, origin })
    }
}

pub(crate) fn installed_revision() -> Option<&'static str> {
    option_env!("REVIU_INSTALLED_COMMIT").filter(|id| is_commit(id))
}

pub(crate) fn is_commit(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Default)]
pub(crate) struct CheckSchedule {
    last: Cell<Option<Instant>>,
    running: Arc<AtomicBool>,
}

pub(crate) struct CheckInFlight(Arc<AtomicBool>);

impl Drop for CheckInFlight {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

impl CheckSchedule {
    pub(crate) fn start(&self, now: Instant, interval: Duration) -> Option<CheckInFlight> {
        if self.running.load(Ordering::Relaxed)
            || self
                .last
                .get()
                .is_some_and(|last| now.duration_since(last) < interval)
        {
            return None;
        }
        self.running.store(true, Ordering::Relaxed);
        self.last.set(Some(now));
        Some(CheckInFlight(self.running.clone()))
    }
}

pub(crate) fn check_remote(
    origin: &str,
    run: impl FnOnce(&mut Command) -> io::Result<Output>,
) -> Option<CommitId> {
    let output = run(git(Path::new("/")).args(["ls-remote", "--", origin, MAIN])).ok()?;
    if !output.status.success() {
        return None;
    }
    let (commit, branch) = str::from_utf8(&output.stdout)
        .ok()?
        .trim_end()
        .split_once('\t')?;
    (branch == MAIN && is_commit(commit)).then(|| CommitId::new(commit))
}

pub(crate) fn check_output(command: &mut Command, timeout: Duration) -> io::Result<Output> {
    deadline_output(command, timeout, CHECK_OUTPUT_LIMIT)
}

fn deadline_output(command: &mut Command, timeout: Duration, limit: u64) -> io::Result<Output> {
    let mut stdout = tempfile::tempfile()?;
    let deadline = Instant::now() + timeout;
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(Stdio::null())
        .spawn()?;
    let status = match wait_for_check(&mut child, deadline) {
        Ok(status) => status,
        Err(error) => {
            let group = Pid::from_raw(i32::try_from(child.id()).expect("Unix process ID"));
            let _ = killpg(group, Signal::SIGKILL);
            let _ = child.wait();
            return Err(error);
        }
    };
    let mut bytes = Vec::new();
    stdout.rewind()?;
    stdout.take(limit).read_to_end(&mut bytes)?;
    Ok(Output {
        status,
        stdout: bytes,
        stderr: Vec::new(),
    })
}

fn wait_for_check(child: &mut Child, deadline: Instant) -> io::Result<ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(remaining.min(CHECK_POLL_INTERVAL));
    }
}

fn clear_git_environment(command: &mut Command) {
    for (key, _) in
        std::env::vars_os().filter(|(key, _)| key.as_encoded_bytes().starts_with(b"GIT_"))
    {
        command.env_remove(key);
    }
}

fn git(dir: &Path) -> Command {
    let mut command = Command::new("git");
    clear_git_environment(&mut command);
    command
        .current_dir(dir)
        .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=5 -o ServerAliveCountMax=1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "/usr/bin/false")
        .args(["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=5"]);
    command
}

fn build_root() -> io::Result<PathBuf> {
    reviu_store::default_cache_location()
        .map(|dir| dir.join("updates"))
        .map_err(io::Error::other)
}

pub(crate) fn read_changelog(stamp: Stamp<'_>, target: &CommitId) -> io::Result<UpdateCommits> {
    let _fetch = CHANGELOG_FETCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    changelog(&build_root()?.join("changelog.git"), stamp, target.as_str())
}

fn changelog(repo: &Path, stamp: Stamp<'_>, target: &str) -> io::Result<UpdateCommits> {
    let Stamp { baseline, origin } = stamp;
    if !is_commit(baseline) || !is_commit(target) {
        return Err(io::Error::other("invalid changelog range"));
    }
    fs::create_dir_all(repo)?;
    let deadline = Instant::now() + CHECK_TIMEOUT;
    let run =
        |cmd: &mut Command| changelog_git(cmd, deadline.saturating_duration_since(Instant::now()));
    run(git(repo).args(["init", "--bare"]))?;
    run(git(repo).args([
        "--git-dir=.",
        "fetch",
        "--filter=tree:0",
        "--no-tags",
        "--",
        origin,
        &format!("+{MAIN}:{TRACKED_MAIN}"),
    ]))?;
    // The displayed target may have fallen off main before we fetched it.
    if run(git(repo).args(["--git-dir=.", "cat-file", "-e", target])).is_err() {
        run(git(repo).args([
            "--git-dir=.",
            "fetch",
            "--filter=tree:0",
            "--no-tags",
            "--",
            origin,
            target,
        ]))?;
    }
    run(git(repo).args([
        "--git-dir=.",
        "merge-base",
        "--is-ancestor",
        baseline,
        target,
    ]))?;
    let log = run(git(repo).args([
        "--git-dir=.",
        "log",
        "--format=%H%x00%ct%x00%s",
        &format!("{baseline}..{target}"),
        "--",
    ]))?;
    let mut target_time = None;
    let mut subjects = Vec::new();
    for line in log.split_terminator('\n') {
        let mut fields = line.splitn(3, '\0');
        let (Some(id), Some(time), Some(subject)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err(io::Error::other("invalid changelog record"));
        };
        if id == target {
            target_time = time.parse().ok();
        }
        subjects.push(subject.to_owned());
    }
    let target_time = match target_time {
        Some(time) => time,
        None => run(git(repo).args(["--git-dir=.", "show", "-s", "--format=%ct", target, "--"]))?
            .trim()
            .parse()
            .map_err(io::Error::other)?,
    };
    Ok(UpdateCommits {
        target_time,
        subjects,
    })
}

fn changelog_git(command: &mut Command, timeout: Duration) -> io::Result<String> {
    if timeout.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let output = deadline_output(command, timeout, CHANGELOG_OUTPUT_LIMIT + 1)?;
    if !output.status.success() || output.stdout.len() as u64 > CHANGELOG_OUTPUT_LIMIT {
        return Err(io::Error::other("could not read changelog"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn state_root() -> io::Result<PathBuf> {
    reviu_store::FsStore::default_location()
        .map(|store| store.base().join("updates"))
        .map_err(io::Error::other)
}

pub(crate) struct BuildLock(File);

impl BuildLock {
    fn open(state: &Path) -> io::Result<Self> {
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(state.join("build.lock"))
            .map(Self)
    }

    pub(crate) fn running() -> io::Result<Option<Self>> {
        Self::running_in(&state_root()?)
    }

    fn running_in(state: &Path) -> io::Result<Option<Self>> {
        let lock = match Self::open(state) {
            Ok(lock) => lock,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        match lock.0.try_lock() {
            Ok(()) => lock.0.unlock().map(|()| None),
            Err(TryLockError::WouldBlock) => Ok(Some(lock)),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    fn run(mut self, build: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        match self.0.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return self.wait_for_build(),
            Err(TryLockError::Error(error)) => return Err(error),
        }
        let result = self
            .0
            .set_len(0)
            .and_then(|()| build())
            .and_then(|()| self.0.write_all(BUILD_SUCCEEDED));
        result.and(self.0.unlock())
    }

    pub(crate) fn wait_for_build(mut self) -> io::Result<()> {
        self.0.lock()?;
        let mut outcome = [0; BUILD_SUCCEEDED.len()];
        let result = self.0.read_exact(&mut outcome);
        result.and(self.0.unlock())?;
        if outcome == BUILD_SUCCEEDED {
            Ok(())
        } else {
            Err(io::Error::other("update build did not complete"))
        }
    }
}

pub(crate) fn open_log() -> io::Result<()> {
    Command::new("/usr/bin/open")
        .arg("-t")
        .arg(state_root()?.join(LOG))
        .spawn()?
        .wait()
        .map(drop)
}

pub(crate) fn launch_build() -> io::Result<bool> {
    let executable = std::env::current_exe()?;
    Command::new(executable)
        .arg("__build-update")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .status()
        .map(|status| status.success())
}

pub(crate) fn build_update() -> io::Result<()> {
    let stamp = Stamp::embedded().ok_or_else(|| io::Error::other("missing source stamp"))?;
    let executable = std::env::current_exe()?;
    let app_dir = app_bundle(&executable)
        .and_then(Path::parent)
        .ok_or_else(|| io::Error::other("not running from an app bundle"))?;
    let state = state_root()?;
    fs::create_dir_all(&state)?;
    BuildLock::open(&state)?.run(|| build_latest(stamp.origin, app_dir, &state.join(LOG)))
}

fn build_latest(origin: &str, app_dir: &Path, log: &Path) -> io::Result<()> {
    let mut log = File::create(log)?;
    let mut remaining = LOG_LIMIT - 1024;
    let heavy_slot = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".local/state/heavy-slot.lock"))
        .filter(|path| path.is_file());
    let result = build_root().and_then(|root| {
        fs::create_dir_all(&root)?;
        build(&root, origin, app_dir, heavy_slot.as_deref(), |command| {
            run_logged(command, &mut log, &mut remaining)
        })
    });
    if remaining == 0 {
        writeln!(log, "\nBuild output truncated.")?;
    }
    if let Err(error) = &result {
        writeln!(log, "\n{error}")?;
    }
    result
}

fn build(
    root: &Path,
    origin: &str,
    app_dir: &Path,
    heavy_slot: Option<&Path>,
    mut run: impl FnMut(&mut Command) -> io::Result<()>,
) -> io::Result<()> {
    let checkout = root.join("source");
    match checkout.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            run(git(root).args([
                "clone",
                "--no-checkout",
                "--origin",
                "origin",
                "--",
                origin,
                "source",
            ]))?;
        }
        Ok(info) if info.is_dir() && checkout.join(".git").symlink_metadata()?.is_dir() => {
            run(git(&checkout).args(["remote", "set-url", "--", "origin", origin]))?;
        }
        _ => {
            return Err(io::Error::other(
                "the update checkout is not a standalone clone",
            ));
        }
    }
    run(git(&checkout).args(["fetch", "--", "origin", &format!("+{MAIN}:{TRACKED_MAIN}")]))?;
    run(git(&checkout).args(["checkout", "--detach", "--force", TRACKED_MAIN]))?;
    let mut install = match heavy_slot {
        Some(path) => {
            let mut command = Command::new("/usr/bin/lockf");
            command.arg("-k").arg(path).arg("/usr/bin/nice");
            command
        }
        None => Command::new("/usr/bin/nice"),
    };
    clear_git_environment(&mut install);
    let artifacts = checkout.join("target");
    run(install
        .arg("./scripts/install-app.sh")
        .current_dir(&checkout)
        .env("CARGO_TARGET_DIR", &artifacts)
        .env("REVIU_APP_DIR", app_dir))?;
    let _logged = run(Command::new("/bin/rm").arg("-rf").arg(&artifacts));
    Ok(())
}

fn run_logged(command: &mut Command, log: &mut File, remaining: &mut u64) -> io::Result<()> {
    let (mut output, writer) = io::pipe()?;
    let mut child = command.stdout(writer.try_clone()?).stderr(writer).spawn()?;
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let written = io::copy(&mut output.by_ref().take(*remaining), log);
    let drained = io::copy(&mut output, &mut io::sink());
    let status = child.wait()?;
    *remaining -= written?;
    drained?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{:?} exited with {status}",
            command.get_program()
        )))
    }
}

fn app_bundle(executable: &Path) -> Option<&Path> {
    if !executable.is_absolute()
        || executable.file_name()? != "reviu"
        || executable
            .components()
            .any(|part| part == Component::ParentDir)
    {
        return None;
    }
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.ends_with("MacOS")
        && contents.ends_with("Contents")
        && bundle.extension().is_some_and(|ext| ext == "app"))
    .then_some(bundle)
}

pub(crate) fn installed_bundle(executable: &Path) -> Option<PathBuf> {
    app_bundle(executable)?;
    let executable = executable.canonicalize().ok()?;
    let bundle = app_bundle(&executable)?;
    let metadata = executable.metadata().ok()?;
    (metadata.is_file()
        && metadata.permissions().mode() & 0o111 != 0
        && bundle.join("Contents/Info.plist").is_file())
    .then(|| bundle.to_path_buf())
}

pub(crate) fn relaunch_after_exit(
    bundle: &Path,
    reopen: Option<&(PathBuf, Tab)>,
) -> io::Result<()> {
    relaunch_command(bundle, reopen).spawn().map(drop)
}

fn relaunch_command(bundle: &Path, reopen: Option<&(PathBuf, Tab)>) -> Command {
    let mut helper = Command::new("/bin/sh");
    helper.args([
        "-c",
        "while kill -0 \"$1\" 2>/dev/null; do /bin/sleep 0.1; done; shift; exec \"$@\"",
        "reviu-relaunch",
        &std::process::id().to_string(),
    ]);
    match reopen {
        Some((checkout, tab)) => {
            helper
                .arg(bundle.join("Contents/MacOS/reviu"))
                .args(["open", "--workspace"])
                .arg(checkout);
            if *tab == Tab::Guide {
                helper.arg("--guide");
            }
        }
        None => {
            helper.arg("/usr/bin/open").arg(bundle);
        }
    }
    helper
        .env_remove("T3CODE_THREAD_ID")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    helper
}

#[cfg(test)]
mod tests {
    use super::*;

    const REMOTE: &str = "git@example.test:owner/reviu.git";
    const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn checks_are_throttled_even_after_a_failed_lookup_and_sooner_for_open_details() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::{ExitStatus, Output};

        let schedule = CheckSchedule::default();
        let launch = Instant::now();
        let _launch = schedule.start(launch, FOCUS_CHECK_INTERVAL).unwrap();
        assert_eq!(
            check_remote(REMOTE, |_| Err(io::Error::other("offline"))),
            None
        );
        drop(_launch);

        let focus = |at| schedule.start(at, FOCUS_CHECK_INTERVAL);
        let details = |at| schedule.start(at, DETAILS_CHECK_INTERVAL);
        assert!(focus(launch).is_none());
        assert!(focus(launch + Duration::from_secs(599)).is_none());
        assert!(details(launch + Duration::from_secs(14)).is_none());
        let opened = launch + Duration::from_secs(15);
        drop(details(opened).unwrap());
        let next = opened + Duration::from_secs(600);
        let _focus = focus(next).unwrap();
        assert!(focus(next + Duration::from_secs(600)).is_none());
        assert!(details(next + Duration::from_secs(600)).is_none());
        assert_eq!(
            check_remote(REMOTE, |command| {
                assert!(command.get_args().eq([
                    "-c",
                    "http.lowSpeedLimit=1",
                    "-c",
                    "http.lowSpeedTime=5",
                    "ls-remote",
                    "--",
                    REMOTE,
                    MAIN
                ]));
                Ok(Output {
                    status: ExitStatus::from_raw(0),
                    stdout: format!("{COMMIT}\t{MAIN}\n").into_bytes(),
                    stderr: Vec::new(),
                })
            }),
            Some(CommitId::new(COMMIT))
        );
    }

    #[test]
    fn hung_check_kills_the_process_group_and_frees_the_schedule() {
        let fixture = tempfile::tempdir().unwrap();
        let pid_file = fixture.path().join("child.pid");
        let schedule = CheckSchedule::default();
        let now = Instant::now();
        {
            let _check = schedule.start(now, FOCUS_CHECK_INTERVAL).unwrap();
            assert_eq!(
                check_remote(REMOTE, |_| {
                    let mut fake = Command::new("/bin/sh");
                    fake.args(["-c", "sleep 10 & echo $! > \"$1\"; wait", "fake-git"])
                        .arg(&pid_file);
                    let result = check_output(&mut fake, Duration::from_secs(1));
                    assert_eq!(result.as_ref().unwrap_err().kind(), io::ErrorKind::TimedOut);
                    result
                }),
                None
            );
        }
        let pid = Pid::from_raw(
            fs::read_to_string(pid_file)
                .unwrap()
                .trim()
                .parse()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        while nix::sys::signal::kill(pid, None).is_ok() {
            assert!(Instant::now() < deadline, "the check's subprocess survived");
            std::thread::sleep(CHECK_POLL_INTERVAL);
        }
        assert!(
            schedule
                .start(now + FOCUS_CHECK_INTERVAL, FOCUS_CHECK_INTERVAL)
                .is_some()
        );
    }

    fn git_ok(dir: &Path, args: &[&str]) -> String {
        let output = git(dir).args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim_end().into()
    }

    #[test]
    fn changelog_reads_the_upstream_range_even_after_a_local_install() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        git_ok(root, &["init", "-b", "main", "origin"]);
        let origin = root.join("origin");
        git_ok(&origin, &["config", "uploadpack.allowFilter", "true"]);
        let commit = |dir: &Path, subject: &str| {
            fs::write(dir.join("example"), subject).unwrap();
            git_ok(dir, &["add", "example"]);
            git_ok(
                dir,
                &[
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.test",
                    "-c",
                    "core.hooksPath=/dev/null",
                    "commit",
                    "--allow-empty",
                    "--no-gpg-sign",
                    "-m",
                    subject,
                ],
            );
            git_ok(dir, &["rev-parse", "HEAD"])
        };
        let base = commit(&origin, "common base");
        let upstream = commit(&origin, "upstream baseline");
        git_ok(root, &["clone", "origin", "manual"]);
        let manual = root.join("manual");
        let installed = commit(&manual, "feat: unpushed local change");
        let baseline = git_ok(&manual, &["merge-base", "HEAD", "refs/remotes/origin/main"]);
        assert_eq!(baseline, upstream);

        commit(&origin, "feat: first");
        let target = commit(&origin, "fix: second");
        let latest = commit(&origin, "not announced yet");

        let repo = root.join("changelog.git");
        let url = format!("file://{}", origin.display());
        let read = |repo: &Path, baseline: &str, target: &str| {
            changelog(
                repo,
                Stamp {
                    baseline,
                    origin: &url,
                },
                target,
            )
        };
        let commits = read(&repo, &baseline, &target).unwrap();
        assert_eq!(commits.subjects, ["fix: second", "feat: first"]);
        let time = git_ok(&origin, &["show", "-s", "--format=%ct", &target]);
        assert_eq!(commits.target_time.to_string(), time);
        assert!(
            git_ok(
                &repo,
                &[
                    "cat-file",
                    "--batch-all-objects",
                    "--batch-check=%(objecttype)"
                ]
            )
            .lines()
            .all(|kind| kind == "commit")
        );
        assert!(read(&repo, &installed, &target).is_err());

        git_ok(&origin, &["checkout", "--detach", &base]);
        let divergent = commit(&origin, "feat: other branch");
        git_ok(&origin, &["branch", "--force", "main", &divergent]);
        read(&repo, &base, &divergent).unwrap();

        git_ok(&origin, &["branch", "--force", "main", &base]);
        assert_eq!(read(&repo, &baseline, &target).unwrap(), commits);
        let cold_cache = root.join("cold.git");
        assert_eq!(read(&cold_cache, &baseline, &target).unwrap(), commits);

        git_ok(&origin, &["branch", "--force", "main", &latest]);
        assert!(read(&repo, &baseline, &divergent).is_err());
    }

    #[test]
    fn installs_the_fetched_main_tip_from_a_reused_clone_and_discards_the_build() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        git_ok(root, &["init", "-b", "main", "old"]);
        let commit = |dir: &Path| {
            git_ok(
                dir,
                &[
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.test",
                    "-c",
                    "core.hooksPath=/dev/null",
                    "commit",
                    "--allow-empty",
                    "--no-gpg-sign",
                    "-m",
                    "test",
                ],
            );
            git_ok(dir, &["rev-parse", "HEAD"])
        };
        let earlier = commit(&root.join("old"));
        git_ok(root, &["clone", "old", "new"]);
        let origin = root.join("new");
        let url = origin.to_str().unwrap();
        assert_eq!(
            check_remote(url, |cmd| cmd.output()),
            Some(CommitId::new(earlier))
        );
        let latest = commit(&origin);
        git_ok(root, &["clone", "old", "source"]);
        let source = root.join("source");
        let artifacts = source.join("target");
        build(
            root,
            url,
            Path::new("/test-apps"),
            Some(Path::new("/heavy.lock")),
            |cmd| {
                if cmd.get_program() == "git" {
                    let output = cmd.output()?;
                    assert!(
                        output.status.success(),
                        "{cmd:?}: {}",
                        String::from_utf8_lossy(&output.stderr)
                    );
                } else if cmd.get_program() == "/bin/rm" {
                    assert!(cmd.status()?.success());
                    return Err(io::Error::other("cleanup failed"));
                } else {
                    assert_eq!(cmd.get_program(), "/usr/bin/lockf");
                    assert_eq!(cmd.get_current_dir(), Some(source.as_path()));
                    assert!(cmd.get_args().eq([
                        "-k",
                        "/heavy.lock",
                        "/usr/bin/nice",
                        "./scripts/install-app.sh"
                    ]));
                    fs::create_dir_all(artifacts.join("release"))?;
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(git_ok(&source, &["rev-parse", "HEAD"]), latest);
        assert_eq!(git_ok(&source, &["remote", "get-url", "origin"]), url);
        assert!(!artifacts.exists());
    }

    #[test]
    fn a_failed_install_keeps_the_build_for_the_retry() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        fs::create_dir_all(root.join("source/.git")).unwrap();
        let artifacts = root.join("source/target");
        let error = build(root, REMOTE, Path::new("/test-apps"), None, |cmd| {
            if cmd.get_program() == "/usr/bin/nice" {
                fs::create_dir(&artifacts)?;
                return Err(io::Error::other("install failed"));
            }
            assert_eq!(cmd.get_program(), "git");
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "install failed");
        assert!(artifacts.exists());
    }

    #[test]
    fn a_relaunch_follows_the_held_build_lock_even_after_a_cache_purge() {
        let fixture = tempfile::tempdir().unwrap();
        let state = fixture.path().join("state");
        let cache = fixture.path().join("cache");
        fs::create_dir(&state).unwrap();
        for succeeds in [true, false] {
            fs::create_dir(&cache).unwrap();
            let mut observer = None;
            let original = BuildLock::open(&state).unwrap().run(|| {
                fs::remove_dir_all(&cache)?;
                let resumed = BuildLock::running_in(&state)?.expect("build still holds the lock");
                observer = Some(std::thread::spawn(move || resumed.wait_for_build()));
                if succeeds {
                    Ok(())
                } else {
                    Err(io::Error::other("build failed"))
                }
            });
            assert_eq!(original.is_ok(), succeeds);
            assert_eq!(observer.unwrap().join().unwrap().is_ok(), succeeds);
            assert!(BuildLock::running_in(&state).unwrap().is_none());
        }
    }

    #[test]
    fn build_logging_drains_both_streams_past_the_limit() {
        let path = std::env::temp_dir().join(format!("reviu-build-log-{}", std::process::id()));
        let mut log = File::create(&path).unwrap();
        let mut remaining = 8;
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "printf 1234; printf 5678 >&2; head -c 262144 /dev/zero",
        ]);
        run_logged(&mut command, &mut log, &mut remaining).unwrap();
        let saved = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(saved, b"12345678");
        assert_eq!(remaining, 0);
    }

    #[test]
    fn a_relaunch_goes_back_to_the_open_checkout_and_otherwise_opens_the_app() {
        let bundle = Path::new("/Applications/Reviu.app");
        let target = |reopen: Option<(&str, Tab)>| {
            let reopen = reopen.map(|(path, tab)| (PathBuf::from(path), tab));
            relaunch_command(bundle, reopen.as_ref())
                .get_args()
                .skip(4)
                .map(|arg| arg.to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let binary = "/Applications/Reviu.app/Contents/MacOS/reviu";
        assert_eq!(target(None), ["/usr/bin/open", "/Applications/Reviu.app"]);
        for tab in [Tab::Code, Tab::Files] {
            assert_eq!(
                target(Some(("/work/a b", tab))),
                [binary, "open", "--workspace", "/work/a b"]
            );
        }
        assert_eq!(
            target(Some(("/work/a", Tab::Guide))),
            [binary, "open", "--workspace", "/work/a", "--guide"]
        );
    }

    #[test]
    fn relaunch_targets_the_bundle_not_the_binary_only_inside_its_macos_directory() {
        assert_eq!(
            app_bundle(Path::new(
                "/Applications/Reviu Test.app/Contents/MacOS/reviu"
            )),
            Some(Path::new("/Applications/Reviu Test.app"))
        );
        for path in [
            "/bin/reviu",
            "/tmp/Test.app/bin/reviu",
            "/tmp/Test/Contents/MacOS/reviu",
            "Reviu.app/Contents/MacOS/reviu",
            "/tmp/Reviu.app/Contents/MacOS/other",
            "/tmp/../Reviu.app/Contents/MacOS/reviu",
        ] {
            assert_eq!(app_bundle(Path::new(path)), None);
        }
    }
}
