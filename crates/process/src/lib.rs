//! Running an external command with a deadline and capturing its streams.

use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::NamedTempFile;

const POLL_INTERVAL: Duration = Duration::from_millis(10);
const EXTRA_BIN_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

pub enum RunError {
    NotFound,
    Setup(std::io::Error),
    Io(std::io::Error),
    TimedOut,
}

pub struct CommandOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// The streams are files, not pipes: a process that the command leaves behind can keep
/// them open without holding this call or the output of the command.
pub fn run_command(
    program: &Path,
    args: &[OsString],
    input: Option<&[u8]>,
    cwd: Option<&Path>,
    env: &[(&str, &str)],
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
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    for (name, value) in env {
        command.env(name, value);
    }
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
    // Not `/bin/kill`: some Linux versions read `-KILL -<pid>` as every process.
    #[cfg(unix)]
    let _ = rustix::process::kill_process_group(
        rustix::process::Pid::from_child(child),
        rustix::process::Signal::KILL,
    );
    let _ = child.kill();
    let _ = child.wait();
}

pub fn find_program(name: &str) -> Option<PathBuf> {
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
        .filter_map(|candidate| std::path::absolute(candidate).ok())
        .find(|candidate| is_executable(candidate))
}

pub fn is_executable(path: &Path) -> bool {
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
