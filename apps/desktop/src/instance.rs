//! One Reviu per user. The first process takes `instance.lock` in the data
//! directory and listens on a socket; later launches hand it their request
//! and exit, so two windows never write the same review or settings.

use std::fs::{self, File, TryLockError};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use reviu_core::app::state::Tab;
use reviu_core::domain::{fnv1a_64, workspace::CommitId};
use zgx::task::LatestSender;

const LOCK: &str = "instance.lock";
const SOCKET: &str = "instance.sock";
const HANDOFF_FRAME: &str = "handoff\t";
const INSTALLED_FRAME: &str = "installed\t";
const INSTALLED_COMMIT_FRAME: &str = "installed-commit\t";
const UNREADABLE_REQUEST: &str = "unreadable request";
// A project switch first waits for pending review writes, and those can wait
// for a T3 delivery to time out.
const REPLY_TIMEOUT: Duration = Duration::from_secs(90);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(15);
const RETRY_DELAY: Duration = Duration::from_millis(50);
// macOS limits a socket path to 104 bytes, including the terminator.
const SOCKET_PATH_LIMIT: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Project,
    Workspace(Tab),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutLocation {
    pub repo_root: PathBuf,
    pub checkout_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub path: PathBuf,
    pub target: Target,
    pub thread: Option<String>,
    pub checkout: Option<CheckoutLocation>,
    pub launched_at_ms: Option<u64>,
}

pub struct Installed {
    pub build: String,
    pub bundle: PathBuf,
    pub commit: Option<CommitId>,
}

pub struct Incoming<T = Request> {
    pub request: T,
    pub reply: mpsc::Sender<Result<String, String>>,
}

pub enum Claim {
    /// This process is the window. Keep the lock alive until it exits, so
    /// another launch cannot take over the socket.
    Primary {
        lock: File,
        listener: Result<UnixListener, String>,
    },
    Running,
}

pub fn claim(dir: &Path) -> Result<Claim, String> {
    fs::create_dir_all(dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let lock = File::create(dir.join(LOCK)).map_err(|error| error.to_string())?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(Claim::Running),
        Err(TryLockError::Error(error)) => return Err(error.to_string()),
    }
    let socket = socket_path(dir);
    // Only the lock holder binds, so a socket file found here is stale.
    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)
        .map_err(|error| format!("cannot listen on {}: {error}", socket.display()));
    Ok(Claim::Primary { lock, listener })
}

fn socket_path(dir: &Path) -> PathBuf {
    let beside = dir.join(SOCKET);
    if beside.as_os_str().len() <= SOCKET_PATH_LIMIT {
        return beside;
    }
    let hash = fnv1a_64(dir.as_os_str().as_encoded_bytes());
    std::env::temp_dir().join(format!("reviu-{hash:016x}.sock"))
}

pub fn running(dir: &Path) -> bool {
    File::open(dir.join(LOCK))
        .is_ok_and(|lock| matches!(lock.try_lock(), Err(TryLockError::WouldBlock)))
}

pub fn serve(
    listener: UnixListener,
    incoming: LatestSender<Incoming>,
    installed: LatestSender<Incoming<Installed>>,
    record: impl FnMut(&CheckoutLocation, &str, Option<u64>) + Send + 'static,
) {
    let record = Arc::new(Mutex::new(record));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let incoming = incoming.clone();
            let installed = installed.clone();
            let record = record.clone();
            std::thread::spawn(move || answer(stream, &incoming, &installed, &record));
        }
    });
}

fn answer(
    stream: UnixStream,
    incoming: &LatestSender<Incoming>,
    installed: &LatestSender<Incoming<Installed>>,
    record: &Mutex<impl FnMut(&CheckoutLocation, &str, Option<u64>)>,
) {
    let _ = stream.set_read_timeout(Some(REPLY_TIMEOUT));
    let mut line = String::new();
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    if BufReader::new(stream).read_line(&mut line).is_err() {
        return;
    }
    if let Some((commit, frame)) = installed_frame(&line) {
        let reply = match frame.split_once('\t') {
            Some((build, path)) if valid_build(build) => {
                crate::update::installed_bundle(Path::new(path))
                    .ok_or_else(|| "invalid installed bundle".into())
                    .and_then(|bundle| {
                        deliver(
                            Installed {
                                build: build.to_owned(),
                                bundle,
                                commit,
                            },
                            installed,
                        )
                    })
            }
            None if valid_build(frame) => Ok(String::new()),
            _ => Err(UNREADABLE_REQUEST.into()),
        };
        let _ = writer.write_all(encode_reply(&reply).as_bytes());
        return;
    }
    let reply = match decode_request(&line) {
        Some(request) => {
            if let (Some(checkout), Some(thread)) = (&request.checkout, &request.thread) {
                let mut record = record
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                record(checkout, thread, request.launched_at_ms);
            }
            let prefix = if request.thread.is_some() {
                HANDOFF_FRAME
            } else {
                ""
            };
            format!("{prefix}{}", encode_reply(&deliver(request, incoming)))
        }
        None => encode_reply(&Err(UNREADABLE_REQUEST.to_string())),
    };
    let _ = writer.write_all(reply.as_bytes());
}

fn deliver<T>(request: T, incoming: &LatestSender<Incoming<T>>) -> Result<String, String> {
    let (reply, outcome) = mpsc::channel();
    if !incoming.send(Incoming { request, reply }) {
        return Err("Reviu is closing".to_string());
    }
    match outcome.recv_timeout(REPLY_TIMEOUT) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => Err("Reviu did not answer in time".to_string()),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            Err("a newer request replaced this one".to_string())
        }
    }
}

/// Hands `request` to the running window. `started` is true when this
/// launch has just started that window, which needs a moment to listen.
pub fn forward(dir: &Path, request: &Request, started: bool) -> Result<String, String> {
    let socket = socket_path(dir);
    let line = encode_request(request)?;
    let reply = exchange(&socket, &line, started)?;
    if line.starts_with(HANDOFF_FRAME)
        && reply
            .strip_prefix("error\t")
            .and_then(|line| line.strip_suffix('\n'))
            == Some(UNREADABLE_REQUEST)
    {
        // A legacy window rejects the new verb before opening anything.
        return decode_reply(&exchange(&socket, &encode_open(request)?, false)?);
    }
    decode_reply(reply.strip_prefix(HANDOFF_FRAME).unwrap_or(&reply))
}

fn installed_frame(line: &str) -> Option<(Option<CommitId>, &str)> {
    let line = line.strip_suffix('\n')?;
    if let Some(frame) = line.strip_prefix(INSTALLED_FRAME) {
        return Some((None, frame));
    }
    let (commit, frame) = line
        .strip_prefix(INSTALLED_COMMIT_FRAME)?
        .split_once('\t')?;
    crate::update::is_commit(commit).then(|| (Some(CommitId::new(commit)), frame))
}

fn valid_build(build: &str) -> bool {
    !build.is_empty()
        && build.len() <= 64
        && build
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

pub fn notify_installed(
    dir: &Path,
    build: &str,
    executable: &Path,
    commit: Option<&str>,
) -> Result<String, String> {
    if !running(dir) {
        return Ok(String::new());
    }
    if !valid_build(build) {
        return Err("invalid installed build ID".into());
    }
    let path =
        wire_path(executable).ok_or_else(|| "unsupported installed bundle path".to_string())?;
    let socket = socket_path(dir);
    if let Some(commit) = commit {
        let reply = exchange(
            &socket,
            &format!("{INSTALLED_COMMIT_FRAME}{commit}\t{build}\t{path}\n"),
            false,
        )?;
        if reply
            .strip_prefix("error\t")
            .and_then(|line| line.strip_suffix('\n'))
            != Some(UNREADABLE_REQUEST)
        {
            return decode_reply(&reply);
        }
    }
    decode_reply(&exchange(
        &socket,
        &format!("{INSTALLED_FRAME}{build}\t{path}\n"),
        false,
    )?)
}

fn exchange(socket: &Path, line: &str, started: bool) -> Result<String, String> {
    let mut stream = connect(socket, started)?;
    stream
        .write_all(line.as_bytes())
        .map_err(|error| error.to_string())?;
    let _ = stream.set_read_timeout(Some(REPLY_TIMEOUT));
    let mut reply = String::new();
    BufReader::new(stream)
        .read_line(&mut reply)
        .map_err(|error| error.to_string())?;
    Ok(reply)
}

fn connect(socket: &Path, started: bool) -> Result<UnixStream, String> {
    let deadline = Instant::now()
        + if started {
            STARTUP_TIMEOUT
        } else {
            Duration::ZERO
        };
    loop {
        match UnixStream::connect(socket) {
            Ok(stream) => return Ok(stream),
            Err(error) if Instant::now() >= deadline => {
                return Err(format!("cannot reach the running Reviu: {error}"));
            }
            Err(_) => std::thread::sleep(RETRY_DELAY),
        }
    }
}

fn wire_path(path: &Path) -> Option<&str> {
    path.to_str().filter(|path| !path.contains(['\n', '\t']))
}

fn encode_open(request: &Request) -> Result<String, String> {
    let path = wire_path(&request.path)
        .ok_or_else(|| format!("unsupported path: {}", request.path.display()))?;
    let target = match request.target {
        Target::Project => "project",
        Target::Workspace(Tab::Code) => "code",
        Target::Workspace(Tab::Guide) => "guide",
        Target::Workspace(Tab::Files) => return Err("unsupported CLI tab".to_string()),
    };
    Ok(format!("{target}\t{path}\n"))
}

fn encode_request(request: &Request) -> Result<String, String> {
    let frame = encode_open(request)?;
    let Some(id) = request.thread.as_deref().filter(|id| valid_thread(id)) else {
        return Ok(frame);
    };
    let timestamp = request
        .launched_at_ms
        .map(|ms| format!("{ms}\t"))
        .unwrap_or_default();
    if let Some(checkout) = &request.checkout
        && let Some(root) = wire_path(&checkout.repo_root)
        && let Some(path) = wire_path(&checkout.checkout_path)
    {
        return Ok(format!(
            "{HANDOFF_FRAME}{id}\t{timestamp}{root}\t{path}\t{frame}"
        ));
    }
    Ok(format!("{HANDOFF_FRAME}{id}\t{timestamp}{frame}"))
}

fn valid_thread(id: &str) -> bool {
    !id.is_empty() && !id.contains(['\n', '\t'])
}

fn decode_request(line: &str) -> Option<Request> {
    let frame = line.strip_suffix('\n')?;
    let (thread, checkout, launched_at_ms, frame) =
        if let Some(extended) = frame.strip_prefix(HANDOFF_FRAME) {
            let (id, frame) = extended.split_once('\t')?;
            let id = Some(id).filter(|id| valid_thread(id))?;
            let (launched_at_ms, frame) = frame
                .split_once('\t')
                .and_then(|(stamp, rest)| Some((Some(stamp.parse().ok()?), rest)))
                .unwrap_or((None, frame));
            if frame.starts_with('/') {
                let (root, rest) = frame.split_once('\t')?;
                let (path, frame) = rest.split_once('\t')?;
                let checkout = CheckoutLocation {
                    repo_root: root.into(),
                    checkout_path: path.into(),
                };
                if !checkout.checkout_path.is_absolute() {
                    return None;
                }
                (Some(id.to_string()), Some(checkout), launched_at_ms, frame)
            } else {
                (Some(id.to_string()), None, launched_at_ms, frame)
            }
        } else {
            (None, None, None, frame)
        };
    let (target, path) = frame.split_once('\t')?;
    let target = match target {
        "project" => Target::Project,
        "code" => Target::Workspace(Tab::Code),
        "guide" => Target::Workspace(Tab::Guide),
        _ => return None,
    };
    let path = PathBuf::from(path);
    path.is_absolute().then_some(Request {
        path,
        target,
        thread,
        checkout,
        launched_at_ms,
    })
}

fn encode_reply(outcome: &Result<String, String>) -> String {
    let (status, message) = match outcome {
        Ok(message) => ("ok", message),
        Err(message) => ("error", message),
    };
    format!("{status}\t{}\n", message.replace('\n', " "))
}

fn decode_reply(line: &str) -> Result<String, String> {
    let complete = line
        .strip_suffix('\n')
        .and_then(|line| line.split_once('\t'));
    match complete {
        Some(("ok", message)) => Ok(message.to_string()),
        Some(("error", message)) => Err(message.to_string()),
        _ => Err("Reviu closed before it answered".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(value) = future.as_mut().poll(&mut context) {
                return value;
            }
            std::thread::sleep(RETRY_DELAY);
        }
    }

    fn request(path: &str, target: Target, thread: Option<&str>) -> Request {
        Request {
            path: PathBuf::from(path),
            target,
            thread: thread.map(str::to_string),
            checkout: None,
            launched_at_ms: thread.map(|_| 100),
        }
    }

    #[test]
    fn a_second_claim_finds_the_running_window_and_reaches_it() {
        let dir = std::env::temp_dir().join(format!("reviu-instance-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let Ok(Claim::Primary {
            lock,
            listener: Ok(listener),
        }) = claim(&dir)
        else {
            panic!("the first claim owns the instance");
        };
        assert!(matches!(claim(&dir), Ok(Claim::Running)));

        let (sender, mut receiver) = zgx::task::latest::<Incoming>();
        let (recorded, record) = mpsc::channel();
        serve(
            listener,
            sender,
            zgx::task::latest().0,
            move |checkout, thread, launched_at_ms| {
                recorded
                    .send((checkout.clone(), thread.to_string(), launched_at_ms))
                    .unwrap();
            },
        );
        let handler = std::thread::spawn(move || {
            let incoming = block_on(receiver.recv()).expect("a request arrives");
            assert_eq!(
                record.try_recv().unwrap(),
                (
                    incoming.request.checkout.clone().unwrap(),
                    "thread-1".into(),
                    Some(100),
                )
            );
            let _ = incoming.reply.send(Err(UNREADABLE_REQUEST.to_string()));
            incoming.request
        });

        let mut sent = request(
            "/work/repo/nested/src",
            Target::Workspace(Tab::Guide),
            Some("thread-1"),
        );
        sent.checkout = Some(CheckoutLocation {
            repo_root: "/work/repo".into(),
            checkout_path: "/work/repo/nested".into(),
        });
        assert_eq!(
            forward(&dir, &sent, false),
            Err(UNREADABLE_REQUEST.to_string())
        );
        assert_eq!(handler.join().expect("handler"), sent);

        drop(lock);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pathless_install_from_an_old_cli_is_acknowledged_without_a_restart_target() {
        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_all(b"installed\told-build\n").unwrap();
        answer(
            server,
            &zgx::task::latest().0,
            &zgx::task::latest().0,
            &Mutex::new(|_: &CheckoutLocation, _: &str, _: Option<u64>| panic!("not a handoff")),
        );
        let mut reply = String::new();
        BufReader::new(client).read_line(&mut reply).unwrap();
        assert_eq!(decode_reply(&reply), Ok(String::new()));
    }

    #[test]
    fn an_install_never_claims_an_instance_or_falls_back_to_an_open_frame() {
        let dir = std::env::temp_dir().join(format!("reviu-legacy-install-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let executable = Path::new("/tmp/Reviu.app/Contents/MacOS/reviu");
        assert_eq!(
            notify_installed(&dir, "new-build", executable, None),
            Ok(String::new())
        );
        assert!(!dir.exists());

        let Ok(Claim::Primary {
            lock: _lock,
            listener: Ok(listener),
        }) = claim(&dir)
        else {
            panic!("the old window listens");
        };
        let commit = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let old_window = std::thread::spawn(move || {
            for frame in [
                format!("installed-commit\t{commit}\t"),
                "installed\t".into(),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                assert_eq!(
                    line,
                    format!("{frame}new-build\t/tmp/Reviu.app/Contents/MacOS/reviu\n")
                );
                assert!(decode_request(&line).is_none());
                stream.write_all(b"error\tunreadable request\n").unwrap();
            }
        });
        assert_eq!(
            notify_installed(&dir, "new-build", executable, Some(commit)),
            Err(UNREADABLE_REQUEST.into())
        );
        old_window.join().unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_old_window_still_opens_the_workspace_without_the_thread() {
        let dir = std::env::temp_dir().join(format!("reviu-legacy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let listener = UnixListener::bind(socket_path(&dir)).unwrap();
        let handler = std::thread::spawn(move || {
            for (line, reply) in [
                (
                    "handoff\tthread-1\t100\t/work/repo\t/work/repo/nested\tguide\t/work/repo/nested/src\n",
                    "error\tunreadable request\n",
                ),
                (
                    "guide\t/work/repo/nested/src\n",
                    "ok\topened workspace repo\n",
                ),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut received = String::new();
                BufReader::new(&stream).read_line(&mut received).unwrap();
                assert_eq!(received, line);
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        let mut sent = request(
            "/work/repo/nested/src",
            Target::Workspace(Tab::Guide),
            Some("thread-1"),
        );
        sent.checkout = Some(CheckoutLocation {
            repo_root: "/work/repo".into(),
            checkout_path: "/work/repo/nested".into(),
        });
        assert_eq!(
            forward(&dir, &sent, false),
            Ok("opened workspace repo".into())
        );
        handler.join().unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_older_launch_cannot_overwrite_a_newer_handoff_after_a_pre_connect_delay() {
        use reviu_core::domain::workspace::Repo;
        use reviu_core::ports::ReviewStore;
        use reviu_store::FsStore;

        let dir = std::env::temp_dir().join(format!("reviu-order-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("repo");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let repo = Repo {
            root: root.clone(),
            name: "repo".into(),
        };
        let listener = UnixListener::bind(socket_path(&dir)).unwrap();
        let (sender, mut receiver) = zgx::task::latest::<Incoming>();
        let store = FsStore::new(dir.clone());
        let writer = store.clone();
        serve(
            listener,
            sender,
            zgx::task::latest().0,
            move |checkout, thread, stamp| {
                writer
                    .save_handoff(&checkout.repo_root, &checkout.checkout_path, thread, stamp)
                    .unwrap();
            },
        );
        let handler = std::thread::spawn(move || {
            for _ in 0..2 {
                let incoming = block_on(receiver.recv()).unwrap();
                incoming.reply.send(Ok(String::new())).unwrap();
            }
        });
        let older = Request {
            path: root.clone(),
            target: Target::Project,
            thread: Some("older".into()),
            checkout: Some(CheckoutLocation {
                repo_root: root.clone(),
                checkout_path: root.clone(),
            }),
            launched_at_ms: Some(100),
        };
        let newer = Request {
            thread: Some("newer".into()),
            launched_at_ms: Some(200),
            ..older.clone()
        };

        assert!(forward(&dir, &newer, false).is_ok());
        assert!(forward(&dir, &older, false).is_ok());
        handler.join().unwrap();
        assert_eq!(
            store.handoff_thread(&repo, &root).unwrap().as_deref(),
            Some("newer")
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn requests_survive_the_wire_and_reject_what_they_cannot_carry() {
        for target in [
            Target::Project,
            Target::Workspace(Tab::Code),
            Target::Workspace(Tab::Guide),
        ] {
            for thread in [None, Some("thread-1")] {
                let sent = request("/a b/c", target.clone(), thread);
                let line = encode_request(&sent).expect("encodes");
                assert_eq!(decode_request(&line), Some(sent));
            }
        }
        assert_eq!(
            decode_request("guide\t/a b/c\n"),
            Some(request("/a b/c", Target::Workspace(Tab::Guide), None))
        );
        assert_eq!(
            decode_request("handoff\tthread-1\t/a\t/a/b\tproject\t/a/b/c\n"),
            Some(Request {
                checkout: Some(CheckoutLocation {
                    repo_root: "/a".into(),
                    checkout_path: "/a/b".into(),
                }),
                launched_at_ms: None,
                ..request("/a/b/c", Target::Project, Some("thread-1"))
            })
        );
        assert!(encode_request(&request("/a\nb", Target::Project, None)).is_err());
        assert_eq!(decode_request("guide\trelative\n"), None);
        assert_eq!(
            decode_reply(&encode_reply(&Ok("opened feature".to_string()))),
            Ok("opened feature".to_string())
        );
        assert_eq!(
            decode_reply(&encode_reply(&Err("no\nway".to_string()))),
            Err("no way".to_string())
        );
        assert!(decode_reply("").is_err());
    }
}
