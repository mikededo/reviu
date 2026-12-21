//! A Reviu opened from Finder or the Dock starts with launchd's PATH
//! (`/usr/bin:/bin:/usr/sbin:/sbin`), where neither `jj` nor `t3` live, so
//! every jj project fails to open. Before anything else runs, such a launch
//! asks the user's login shell for its PATH and runs Reviu again with it:
//! setting the variable in place would need `unsafe`, and every process Reviu
//! starts (`jj`, `git`, `t3` and what they start) inherits it this way.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Set on the second run, so it does not ask the shell again.
const MARKER: &str = "REVIU_LOGIN_PATH";
/// A shell that hangs in its startup files must not keep Reviu from opening.
const SHELL_TIMEOUT: Duration = Duration::from_secs(3);
/// Where package managers usually put `jj` and `t3`, for when the shell fails.
const USUAL_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];
const USUAL_HOME_DIRS: [&str; 2] = [".cargo/bin", ".local/bin"];

/// Runs Reviu again with the login shell's PATH when launchd started it. Returns
/// only when it does not: from a terminal, on the second run, or when the
/// exec itself fails, which leaves Reviu running with the PATH it has.
pub(crate) fn adopt() {
    // Finder, the Dock and `open` start apps through launchd; a terminal does not.
    if std::os::unix::process::parent_id() != 1 || std::env::var_os(MARKER).is_some() {
        return;
    }
    let Ok(executable) = std::env::current_exe() else {
        return;
    };
    let current = std::env::var_os("PATH").unwrap_or_default();
    let found = login_shell_path().or_else(|| usual_dirs(std::env::var_os("HOME")));
    let Some(found) = found else {
        return;
    };
    let Some(path) = merged(&found, &current) else {
        return;
    };
    let _ = Command::new(executable)
        .args(std::env::args_os().skip(1))
        .env("PATH", path)
        .env(MARKER, "1")
        .exec();
}

fn login_shell_path() -> Option<OsString> {
    let shell = std::env::var_os("SHELL").unwrap_or_else(|| OsString::from("/bin/zsh"));
    // `env` prints the exported PATH joined by colons whatever the shell, fish
    // included; `-l` reads the files where Homebrew and installers set it.
    let child = Command::new(shell)
        .args(["-l", "-c", "/usr/bin/env"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    path_from_child(child, SHELL_TIMEOUT)
}

fn path_from_child(mut child: Child, timeout: Duration) -> Option<OsString> {
    let started = Instant::now();
    let mut stdout = child.stdout.take()?;
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut output = Vec::new();
        let path = stdout
            .read_to_end(&mut output)
            .ok()
            .and_then(|_| path_in_env(&output));
        let _ = send.send(path);
    });
    loop {
        let remaining = timeout.saturating_sub(started.elapsed());
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                return receive.recv_timeout(remaining).ok().flatten();
            }
            Ok(None) if !remaining.is_zero() => {
                thread::sleep(remaining.min(Duration::from_millis(10)))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// The PATH in `env` output. A startup file may print lines of its own before
/// it, so only a line that starts with `PATH=` counts.
fn path_in_env(output: &[u8]) -> Option<OsString> {
    output
        .split(|byte| *byte == b'\n')
        .filter_map(|line| line.strip_prefix(b"PATH="))
        .next_back()
        .filter(|path| !path.is_empty())
        .map(|path| OsStr::from_bytes(path).to_os_string())
}

fn usual_dirs(home: Option<OsString>) -> Option<OsString> {
    let home = home.map(PathBuf::from);
    let dirs = USUAL_DIRS.iter().map(PathBuf::from).chain(
        home.iter()
            .flat_map(|home| USUAL_HOME_DIRS.iter().map(move |dir| home.join(dir))),
    );
    let existing: Vec<PathBuf> = dirs.filter(|dir| Path::new(dir).is_dir()).collect();
    if existing.is_empty() {
        return None;
    }
    std::env::join_paths(existing).ok()
}

/// The found directories first, then the ones only the current PATH has. None
/// when that adds nothing, so a launch that already has them is not run twice.
fn merged(found: &OsStr, current: &OsStr) -> Option<OsString> {
    let current: Vec<PathBuf> = std::env::split_paths(current).collect();
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in std::env::split_paths(found).chain(current.iter().cloned()) {
        if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    if dirs.iter().all(|dir| current.contains(dir)) {
        return None;
    }
    std::env::join_paths(dirs).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_line_is_found_among_what_startup_files_print() {
        let output =
            b"Welcome back\nHOME=/Users/me\nPATH=/opt/homebrew/bin:/usr/bin\nSHELL=/bin/zsh\n";
        assert_eq!(
            path_in_env(output),
            Some(OsString::from("/opt/homebrew/bin:/usr/bin"))
        );
        assert_eq!(path_in_env(b"HOME=/Users/me\nMANPATH=/x\n"), None);
        assert_eq!(path_in_env(b"PATH=\n"), None);
    }

    #[test]
    fn a_successful_shell_cannot_keep_startup_waiting_on_an_inherited_pipe() {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "exec 3<&0; (read done <&3) & printf 'PATH=/test\\n'"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let inherited_stdin = child.stdin.take().unwrap();
        assert!(child.wait().unwrap().success());
        let (done, finished) = mpsc::channel::<()>();
        let release = thread::spawn(move || {
            let _ = finished.recv_timeout(Duration::from_secs(1));
            drop(inherited_stdin);
        });
        let path = path_from_child(child, Duration::from_millis(20));
        drop(done);
        release.join().unwrap();
        assert_eq!(path, None);
    }

    #[test]
    fn the_login_path_goes_first_and_keeps_what_only_launchd_had() {
        let merged = merged(
            OsStr::new("/opt/homebrew/bin:/usr/bin:/bin"),
            OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin"),
        );
        assert_eq!(
            merged,
            Some(OsString::from(
                "/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin"
            ))
        );
    }

    #[test]
    fn nothing_new_means_no_second_run() {
        assert_eq!(
            merged(
                OsStr::new("/usr/bin:/bin"),
                OsStr::new("/bin:/usr/bin:/sbin")
            ),
            None
        );
    }
}
