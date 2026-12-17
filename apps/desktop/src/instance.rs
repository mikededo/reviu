//! One Reviu per user. The first process takes `instance.lock` in the data
//! directory and listens on a socket; later launches hand it their request
//! and exit, so two windows never write the same review or settings.

use std::fs::{self, File, TryLockError};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use reviu_core::app::state::Tab;
use reviu_core::domain::fnv1a_64;
use zgx::task::LatestSender;

const LOCK: &str = "instance.lock";
const SOCKET: &str = "instance.sock";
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
pub struct Request {
    pub path: PathBuf,
    pub target: Target,
}

pub struct Incoming {
    pub request: Request,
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

pub fn serve(listener: UnixListener, incoming: LatestSender<Incoming>) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let incoming = incoming.clone();
            std::thread::spawn(move || answer(stream, &incoming));
        }
    });
}

fn answer(stream: UnixStream, incoming: &LatestSender<Incoming>) {
    let _ = stream.set_read_timeout(Some(REPLY_TIMEOUT));
    let mut line = String::new();
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    if BufReader::new(stream).read_line(&mut line).is_err() {
        return;
    }
    let outcome = match decode_request(&line) {
        Some(request) => deliver(request, incoming),
        None => Err("unreadable request".to_string()),
    };
    let _ = writer.write_all(encode_reply(&outcome).as_bytes());
}

fn deliver(request: Request, incoming: &LatestSender<Incoming>) -> Result<String, String> {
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
    let line = encode_request(request)?;
    let mut stream = connect(&socket_path(dir), started)?;
    stream
        .write_all(line.as_bytes())
        .map_err(|error| error.to_string())?;
    let _ = stream.set_read_timeout(Some(REPLY_TIMEOUT));
    let mut reply = String::new();
    BufReader::new(stream)
        .read_line(&mut reply)
        .map_err(|error| error.to_string())?;
    decode_reply(&reply)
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

fn encode_request(request: &Request) -> Result<String, String> {
    let path = request
        .path
        .to_str()
        .filter(|path| !path.contains(['\n', '\t']))
        .ok_or_else(|| format!("unsupported path: {}", request.path.display()))?;
    let target = match request.target {
        Target::Project => "project",
        Target::Workspace(Tab::Code) => "code",
        Target::Workspace(Tab::Guide) => "guide",
        Target::Workspace(Tab::Files) => return Err("unsupported CLI tab".to_string()),
    };
    Ok(format!("{target}\t{path}\n"))
}

fn decode_request(line: &str) -> Option<Request> {
    let (target, path) = line.strip_suffix('\n')?.split_once('\t')?;
    let target = match target {
        "project" => Target::Project,
        "code" => Target::Workspace(Tab::Code),
        "guide" => Target::Workspace(Tab::Guide),
        _ => return None,
    };
    let path = PathBuf::from(path);
    path.is_absolute().then_some(Request { path, target })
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

    fn request(path: &str, target: Target) -> Request {
        Request {
            path: PathBuf::from(path),
            target,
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
        serve(listener, sender);
        let handler = std::thread::spawn(move || {
            let incoming = block_on(receiver.recv()).expect("a request arrives");
            let _ = incoming.reply.send(Err("busy".to_string()));
            incoming.request
        });

        let sent = request("/work/repo", Target::Workspace(Tab::Guide));
        assert_eq!(forward(&dir, &sent, false), Err("busy".to_string()));
        assert_eq!(handler.join().expect("handler"), sent);

        drop(lock);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn requests_survive_the_wire_and_reject_what_they_cannot_carry() {
        for target in [
            Target::Project,
            Target::Workspace(Tab::Code),
            Target::Workspace(Tab::Guide),
        ] {
            let sent = request("/a b/c", target);
            let line = encode_request(&sent).expect("encodes");
            assert_eq!(decode_request(&line), Some(sent));
        }
        assert!(encode_request(&request("/a\nb", Target::Project)).is_err());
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
