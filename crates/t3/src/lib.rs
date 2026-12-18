//! Driven adapter: T3 threads and `lim` behind the `Threads` port.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use reviu_core::domain::workspace::Repo;
use reviu_core::ports::{PortError, ThreadCandidates, ThreadInfo, ThreadMessage, Threads};
use serde::Deserialize;
use serde_json::Value;
use tempfile::NamedTempFile;

const LIST_TIMEOUT: Duration = Duration::from_secs(10);
const CANDIDATE_TTL: Duration = Duration::from_secs(5);
const ACTION_TIMEOUT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const T3_MISSING: &str = "No encuentro la terminal de T3";
const T3_CLOSED: &str = "T3 no está abierto";
const EXTRA_BIN_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

/// The thread this process runs in, if an agent started it from one.
pub fn current_thread() -> Option<String> {
    std::env::var("T3CODE_THREAD_ID")
        .ok()
        .filter(|id| !id.is_empty())
}

struct CachedCandidates {
    at: Instant,
    repo: PathBuf,
    workspace: PathBuf,
    value: ThreadCandidates,
}

struct CachedMessages {
    updated_at: String,
    messages: Vec<ThreadMessage>,
}

#[derive(Clone)]
pub struct T3Threads {
    t3: PathBuf,
    lim: Option<PathBuf>,
    list_timeout: Duration,
    action_timeout: Duration,
    candidates: Arc<Mutex<Option<CachedCandidates>>>,
    messages: Arc<Mutex<HashMap<String, CachedMessages>>>,
}

impl Default for T3Threads {
    fn default() -> Self {
        Self::new()
    }
}

impl T3Threads {
    pub fn new() -> Self {
        Self::with_binaries(
            find_program("t3").unwrap_or_else(|| PathBuf::from("t3")),
            find_program("lim"),
        )
    }

    pub fn with_binaries(t3: impl Into<PathBuf>, lim: Option<PathBuf>) -> Self {
        Self {
            t3: t3.into(),
            lim,
            list_timeout: LIST_TIMEOUT,
            action_timeout: ACTION_TIMEOUT,
            candidates: Arc::new(Mutex::new(None)),
            messages: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn fresh_candidates(&self, repo: &Repo, workspace: &Path) -> Option<ThreadCandidates> {
        let cached = self
            .candidates
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let hit = cached.as_ref()?;
        (hit.repo == repo.root && hit.workspace == workspace && hit.at.elapsed() < CANDIDATE_TTL)
            .then(|| hit.value.clone())
    }

    fn store_candidates(&self, repo: &Repo, workspace: &Path, value: ThreadCandidates) {
        *self
            .candidates
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(CachedCandidates {
            at: Instant::now(),
            repo: repo.root.clone(),
            workspace: workspace.to_path_buf(),
            value,
        });
    }

    pub fn with_timeouts(mut self, list_timeout: Duration, action_timeout: Duration) -> Self {
        self.list_timeout = list_timeout;
        self.action_timeout = action_timeout;
        self
    }

    fn run_t3(&self, args: &[OsString], timeout: Duration) -> Result<CommandOutput, PortError> {
        let command = command_line(&self.t3, args);
        match run_command(&self.t3, args, None, timeout) {
            Ok(output) => Ok(output),
            Err(RunError::NotFound) => Err(t3_missing()),
            Err(RunError::Setup(error) | RunError::Io(error)) => {
                Err(PortError::Io(std::io::Error::new(
                    error.kind(),
                    format!("no se pudo ejecutar `{command}`: {error}"),
                )))
            }
            Err(RunError::TimedOut) => Err(PortError::Io(std::io::Error::new(
                ErrorKind::TimedOut,
                format!("`{command}` no respondió a tiempo"),
            ))),
        }
    }

    fn run_delivery(&self, args: &[OsString], message: &str) -> Result<CommandOutput, PortError> {
        match run_command(
            &self.t3,
            args,
            Some(message.as_bytes()),
            self.action_timeout,
        ) {
            Ok(output) if output.status.success() => Ok(output),
            Ok(output) => Err(delivery_failure(&stderr_text(&output))),
            Err(RunError::NotFound) => Err(t3_missing()),
            Err(RunError::Setup(error)) => Err(error.into()),
            Err(RunError::Io(_) | RunError::TimedOut) => Err(PortError::ThreadDeliveryUnknown),
        }
    }

    fn show(&self, thread_id: &str) -> Result<T3ThreadDetail, PortError> {
        let args = ["thread", "show", "--messages", "0", "--json", thread_id].map(OsString::from);
        let output = self.run_t3(&args, self.list_timeout)?;
        if !output.status.success() {
            return Err(t3_failure(
                command_line(&self.t3, &args),
                stderr_text(&output),
            ));
        }
        let shown: T3ThreadStatus = serde_json::from_slice(&output.stdout).map_err(|error| {
            PortError::InvalidData(format!(
                "No se pudo leer la respuesta de `t3 thread show`: {error}"
            ))
        })?;
        if shown.thread.thread_id != thread_id {
            return Err(PortError::InvalidData(
                "`t3 thread show` devolvió otro hilo".into(),
            ));
        }
        Ok(shown.thread)
    }

    fn here_ids(&self, workspace_path: &Path) -> HashSet<String> {
        let Some(lim) = &self.lim else {
            return HashSet::new();
        };
        let args = vec![
            OsString::from("dev"),
            OsString::from("ls"),
            OsString::from("--json"),
        ];
        let Ok(output) = run_command(lim, &args, None, self.list_timeout) else {
            return HashSet::new();
        };
        if !output.status.success() {
            return HashSet::new();
        }
        let Ok(text) = String::from_utf8(output.stdout) else {
            return HashSet::new();
        };
        here_from_lim(&text, workspace_path)
    }
}

impl Threads for T3Threads {
    fn for_workspace(&self, _workspace_path: &Path) -> Result<Vec<ThreadInfo>, PortError> {
        Ok(Vec::new())
    }

    fn candidates(&self, repo: &Repo, workspace_path: &Path) -> Result<Vec<ThreadInfo>, PortError> {
        Ok(self.feedback_candidates(repo, workspace_path)?.available)
    }

    fn feedback_candidates(
        &self,
        repo: &Repo,
        workspace_path: &Path,
    ) -> Result<ThreadCandidates, PortError> {
        if let Some(hit) = self.fresh_candidates(repo, workspace_path) {
            return Ok(hit);
        }
        let args = vec![
            OsString::from("thread"),
            OsString::from("list"),
            OsString::from("--project"),
            repo.root.as_os_str().to_os_string(),
            OsString::from("--json"),
        ];
        let command = command_line(&self.t3, &args);
        // `lim dev ls` does not depend on the thread list. Run them together.
        let listed = thread::scope(|scope| {
            let t3 = scope.spawn(|| self.run_t3(&args, self.list_timeout));
            let here = scope.spawn(|| self.here_ids(workspace_path));
            (t3.join().ok(), here.join().unwrap_or_default())
        });
        let Some(output) = listed.0 else {
            return Err(PortError::InvalidData("`t3 thread list` panicked".into()));
        };
        let output = output?;
        let here = listed.1;
        if !output.status.success() {
            let stderr = stderr_text(&output);
            if is_project_missing(&stderr) {
                return Ok(ThreadCandidates::default());
            }
            return Err(t3_failure(command, stderr));
        }
        let stdout = String::from_utf8(output.stdout).map_err(|error| {
            PortError::InvalidData(format!(
                "`t3 thread list` devolvió texto que no es UTF-8: {error}"
            ))
        })?;
        let rows: Vec<T3ThreadRow> = serde_json::from_str(&stdout).map_err(|error| {
            PortError::InvalidData(format!(
                "No se pudo leer la respuesta de `t3 thread list`: {error}"
            ))
        })?;
        let (settled, active): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .filter(|row| row.relationship_to_parent.as_deref() != Some("subagent"))
            .partition(|row| row.settled || row.settled_at.is_some());
        let mut threads: Vec<ThreadInfo> = active
            .into_iter()
            .map(|row| ThreadInfo {
                here: here.contains(&row.thread_id),
                id: row.thread_id,
                title: row.title,
                working: is_working(
                    &row.status,
                    row.waiting_for_input,
                    row.blocked_on_thread_wait
                        || waits_on_background_work(&row.pending_background_tasks),
                ),
                awaiting_user: row.waiting_for_input,
                url: row.link,
                updated_at: row.updated_at,
            })
            .collect();
        threads.sort_by(|left, right| {
            right
                .here
                .cmp(&left.here)
                .then_with(|| right.updated_at.cmp(&left.updated_at))
        });
        let value = ThreadCandidates {
            available: threads,
            settled: settled.into_iter().map(|row| row.thread_id).collect(),
        };
        self.store_candidates(repo, workspace_path, value.clone());
        Ok(value)
    }

    fn messages(&self, thread_id: &str) -> Result<Vec<ThreadMessage>, PortError> {
        let detail = self.show(thread_id)?;
        let working = is_working(&detail.status, detail.pending_request_count != 0, false);
        if !working
            && let Some(hit) = self
                .messages
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(thread_id)
            && hit.updated_at == detail.updated_at
        {
            return Ok(hit.messages.clone());
        }
        let args = ["thread", "show", "--messages", "40", "--json", thread_id].map(OsString::from);
        let output = self.run_t3(&args, self.list_timeout)?;
        if !output.status.success() {
            return Err(t3_failure(
                command_line(&self.t3, &args),
                stderr_text(&output),
            ));
        }
        let shown: T3ThreadMessages = serde_json::from_slice(&output.stdout).map_err(|error| {
            PortError::InvalidData(format!(
                "No se pudo leer la respuesta de `t3 thread show`: {error}"
            ))
        })?;
        let messages: Vec<ThreadMessage> = shown
            .messages
            .into_iter()
            .filter(|message| matches!(message.role.as_str(), "user" | "assistant"))
            .map(|message| ThreadMessage {
                from_user: message.role == "user",
                text: message.text,
                turn: message.run_id,
            })
            .collect();
        self.messages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                thread_id.to_string(),
                CachedMessages {
                    updated_at: detail.updated_at,
                    messages: messages.clone(),
                },
            );
        Ok(messages)
    }

    fn send(&self, thread_id: &str, message: &str) -> Result<(), PortError> {
        // The CLI has no atomic queue-only mode: a pending question would consume this message.
        if self.show(thread_id)?.pending_request_count != 0 {
            return Err(PortError::ThreadAwaitingUser);
        }
        let args = vec![
            OsString::from("thread"),
            OsString::from("send"),
            OsString::from(thread_id),
            OsString::from("-"),
            OsString::from("--json"),
        ];
        let output = self.run_delivery(&args, message)?;
        let ack: T3SendAck =
            serde_json::from_slice(&output.stdout).map_err(|_| PortError::ThreadDeliveryUnknown)?;
        match ack.delivery {
            T3Delivery::Answered => Err(PortError::ThreadAnswered),
            T3Delivery::Started
            | T3Delivery::Queued
            | T3Delivery::Steered
            | T3Delivery::Restarted => Ok(()),
        }
    }

    fn start(&self, repo: &Repo, title: &str, message: &str) -> Result<ThreadInfo, PortError> {
        let args = vec![
            OsString::from("thread"),
            OsString::from("start"),
            repo.root.as_os_str().to_os_string(),
            OsString::from("-"),
            OsString::from("--title"),
            OsString::from(title),
            OsString::from("--json"),
        ];
        let output = self.run_delivery(&args, message)?;
        let started: T3Started =
            serde_json::from_slice(&output.stdout).map_err(|_| PortError::ThreadDeliveryUnknown)?;
        if started.thread_id.trim().is_empty() {
            return Err(PortError::ThreadDeliveryUnknown);
        }
        // The thread already has its message: failing to read it back is not a failure.
        let details = self.show(&started.thread_id).ok();
        let awaiting_user = details
            .as_ref()
            .is_some_and(|thread| thread.pending_request_count != 0);
        let working = details
            .as_ref()
            .is_none_or(|thread| is_working(&thread.status, awaiting_user, false));
        Ok(ThreadInfo {
            id: started.thread_id,
            title: title.to_string(),
            working,
            awaiting_user,
            url: details
                .as_ref()
                .map(|thread| thread.link.clone())
                .unwrap_or_default(),
            updated_at: details.map(|thread| thread.updated_at).unwrap_or_default(),
            here: false,
        })
    }
}

fn waits_on_background_work(tasks: &[Value]) -> bool {
    tasks
        .iter()
        .any(|task| match task.get("kind").and_then(Value::as_str) {
            Some("command" | "monitor") => {
                task.get("awaited").and_then(Value::as_bool) == Some(true)
            }
            Some("subagent" | "background_task") => true,
            _ => false,
        })
}

fn is_working(status: &str, awaiting_user: bool, background_work: bool) -> bool {
    !awaiting_user
        && (matches!(status, "preparing" | "queued" | "starting" | "running")
            || (status == "waiting" && background_work))
}

#[derive(Deserialize)]
struct T3ThreadMessages {
    messages: Vec<T3Message>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct T3Message {
    role: String,
    text: String,
    #[serde(default)]
    run_id: Option<String>,
}

#[derive(Deserialize)]
struct T3ThreadStatus {
    thread: T3ThreadDetail,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct T3ThreadDetail {
    thread_id: String,
    pending_request_count: u32,
    #[serde(default)]
    status: String,
    #[serde(default)]
    link: String,
    #[serde(default)]
    updated_at: String,
}

#[derive(Deserialize)]
struct T3SendAck {
    delivery: T3Delivery,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum T3Delivery {
    Answered,
    Started,
    Queued,
    Steered,
    Restarted,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct T3Started {
    thread_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct T3ThreadRow {
    thread_id: String,
    relationship_to_parent: Option<String>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    link: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    waiting_for_input: bool,
    #[serde(default)]
    blocked_on_thread_wait: bool,
    #[serde(default)]
    pending_background_tasks: Vec<Value>,
    #[serde(default)]
    settled: bool,
    #[serde(default)]
    settled_at: Option<String>,
    #[serde(default)]
    updated_at: String,
}

#[derive(Debug, Deserialize)]
struct LimList {
    #[serde(default)]
    workspaces: Vec<LimWorkspace>,
}

#[derive(Debug, Deserialize)]
struct LimWorkspace {
    #[serde(default)]
    path: PathBuf,
    #[serde(default)]
    threads: Vec<LimThread>,
}

#[derive(Debug, Deserialize)]
struct LimThread {
    #[serde(default)]
    id: String,
}

fn here_from_lim(text: &str, workspace_path: &Path) -> HashSet<String> {
    let Ok(workspace_root) = fs::canonicalize(workspace_path) else {
        return HashSet::new();
    };
    let Ok(list) = serde_json::from_str::<LimList>(text) else {
        return HashSet::new();
    };
    // A checkout can hold others inside, so the row decides, not where a thread runs.
    list.workspaces
        .into_iter()
        .filter(|workspace| {
            fs::canonicalize(&workspace.path).is_ok_and(|path| path == workspace_root)
        })
        .flat_map(|workspace| workspace.threads)
        .map(|thread| thread.id)
        .collect()
}

fn find_program(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join(".cargo/bin"));
    }
    dirs.extend(EXTRA_BIN_DIRS.iter().map(PathBuf::from));
    dirs.into_iter()
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn command_line(program: &Path, args: &[OsString]) -> String {
    let mut parts = vec![program.display().to_string()];
    parts.extend(args.iter().map(|arg| arg.to_string_lossy().into_owned()));
    parts.join(" ")
}

fn stderr_text(output: &CommandOutput) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_string()
}

fn is_project_missing(stderr: &str) -> bool {
    stderr
        .to_ascii_lowercase()
        .contains("no t3 code project matches")
}

fn t3_failure(command: String, stderr: String) -> PortError {
    let lower = stderr.to_ascii_lowercase();
    never_sent(&lower).unwrap_or_else(|| {
        if lower.contains("could not reach the t3 code server")
            || lower.contains("connection refused")
            || lower.contains("econnrefused")
        {
            t3_closed()
        } else {
            PortError::CommandFailed { command, stderr }
        }
    })
}

/// The CLI prints the server's own errors too, so only messages that are known to come
/// before any delivery prove that nothing was sent. Anything else, a refused connection
/// included, may follow a delivery.
fn delivery_failure(stderr: &str) -> PortError {
    let lower = stderr.to_ascii_lowercase();
    if lower.starts_with("no t3 code project matches") {
        return PortError::InvalidData("Este repositorio no tiene un proyecto en T3".into());
    }
    // A question arrived after the check: the CLI could not use the message as its answer,
    // or the server refused the message before queuing it.
    let refused_by_cli = lower.starts_with("thread ")
        && lower.contains(" is waiting on ")
        && (lower.ends_with("answer it in t3 code.") || lower.ends_with("answer them in t3 code."));
    let refused_by_server = lower.starts_with("nothing was sent: thread ")
        && lower.contains(" is waiting on a question");
    if refused_by_cli || refused_by_server {
        return PortError::ThreadAwaitingUser;
    }
    never_sent(&lower).unwrap_or(PortError::ThreadDeliveryUnknown)
}

fn never_sent(lower: &str) -> Option<PortError> {
    if lower.starts_with("t3 code has moved or been removed") {
        Some(t3_missing())
    } else if lower.starts_with("no running t3 code server") {
        Some(t3_closed())
    } else {
        None
    }
}

fn t3_missing() -> PortError {
    PortError::Io(std::io::Error::new(ErrorKind::NotFound, T3_MISSING))
}

fn t3_closed() -> PortError {
    PortError::Io(std::io::Error::other(T3_CLOSED))
}

enum RunError {
    NotFound,
    Setup(std::io::Error),
    Io(std::io::Error),
    TimedOut,
}

struct CommandOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// The streams are files, not pipes: a process that the command leaves behind can keep
/// them open without holding this call or the output of the command.
fn run_command(
    program: &Path,
    args: &[OsString],
    input: Option<&[u8]>,
    timeout: Duration,
) -> Result<CommandOutput, RunError> {
    let stdin = match input {
        Some(bytes) => {
            let mut file = tempfile::tempfile().map_err(RunError::Setup)?;
            file.write_all(bytes)
                .and_then(|()| file.rewind())
                .map_err(RunError::Setup)?;
            Stdio::from(file)
        }
        None => Stdio::null(),
    };
    let stdout = NamedTempFile::new().map_err(RunError::Setup)?;
    let stderr = NamedTempFile::new().map_err(RunError::Setup)?;
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(stdin)
        .stdout(stdout.reopen().map_err(RunError::Setup)?)
        .stderr(stderr.reopen().map_err(RunError::Setup)?);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == ErrorKind::NotFound {
            RunError::NotFound
        } else {
            RunError::Setup(error)
        }
    })?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    terminate(&mut child);
                    return Err(RunError::TimedOut);
                }
                thread::sleep(POLL_INTERVAL);
            }
            Err(error) => {
                terminate(&mut child);
                return Err(RunError::Io(error));
            }
        }
    };
    Ok(CommandOutput {
        status,
        stdout: written(stdout).map_err(RunError::Io)?,
        stderr: written(stderr).map_err(RunError::Io)?,
    })
}

/// What the file holds now. Its position is not the writer's, so a process left behind
/// can neither move it nor make this read endless.
fn written(file: NamedTempFile) -> std::io::Result<Vec<u8>> {
    let file = file.into_file();
    let length = file.metadata()?.len();
    let mut bytes = Vec::new();
    file.take(length).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn terminate(child: &mut Child) {
    kill_process_group(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(unix)]
fn kill_process_group(pid: u32) {
    let _ = Command::new("/bin/kill")
        .arg("-KILL")
        .arg(format!("-{pid}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(unix))]
fn kill_process_group(_pid: u32) {}
