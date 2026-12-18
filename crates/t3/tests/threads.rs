use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use reviu_core::domain::workspace::Repo;
use reviu_core::ports::{PortError, Threads};
use reviu_t3::T3Threads;
use serde_json::{Value, json};

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).expect("write script");
    let mut permissions = fs::metadata(&path).expect("script metadata").permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions).expect("make script executable");
    path
}

fn log_args(name: &str) -> String {
    format!(r#"printf '%s\n' "$@" > "$(dirname "$0")/{name}-args.txt""#)
}

fn t3_listing(dir: &Path, rows: Value) -> PathBuf {
    fs::write(
        dir.join("t3-list.json"),
        serde_json::to_string(&rows).expect("serialize threads"),
    )
    .expect("write list");
    write_script(
        dir,
        "t3",
        &format!("{}\ncat \"$(dirname \"$0\")/t3-list.json\"", log_args("t3")),
    )
}

fn lim_listing(dir: &Path, listing: Value) -> PathBuf {
    fs::write(
        dir.join("lim.json"),
        serde_json::to_string(&listing).expect("serialize lim"),
    )
    .expect("write lim");
    write_script(
        dir,
        "lim",
        &format!("{}\ncat \"$(dirname \"$0\")/lim.json\"", log_args("lim")),
    )
}

fn repo_at(root: PathBuf) -> Repo {
    Repo {
        name: "project".into(),
        root,
    }
}

fn read_lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .expect("read args log")
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn candidates_sort_here_first_then_newest_and_report_settlements_separately() {
    let temp = tempfile::tempdir().expect("temp dir");
    let repo_root = temp.path().join("project");
    let workspace = temp.path().join("workspace");
    let nested = workspace.join("nested");
    let sibling = temp.path().join("workspace-extra");
    let other = workspace.join(".worktrees/other");
    for dir in [&repo_root, &workspace, &nested, &sibling, &other] {
        fs::create_dir_all(dir).expect("create dir");
    }
    let rows = json!([
        {
            "threadId": "own-old",
            "title": "Propio antiguo",
            "link": "https://app.t3.codes/threads/env/own-old",
            "status": "waiting",
            "waitingForInput": true,
            "settled": false,
            "settledAt": null,
            "updatedAt": "2026-01-01T00:00:00.000Z"
        },
        {
            "threadId": "own-new",
            "title": "Propio nuevo",
            "link": "https://app.t3.codes/threads/env/own-new",
            "status": "running",
            "waitingForInput": false,
            "settled": false,
            "settledAt": null,
            "updatedAt": "2026-01-03T00:00:00.000Z"
        },
        {
            "threadId": "other-new",
            "title": "Ajeno nuevo",
            "link": "https://app.t3.codes/threads/env/other-new",
            "status": "idle",
            "waitingForInput": false,
            "settled": false,
            "settledAt": null,
            "updatedAt": "2026-01-04T00:00:00.000Z"
        },
        {
            "threadId": "other-mid",
            "title": "Ajeno medio",
            "link": "https://app.t3.codes/threads/env/other-mid",
            "status": "running",
            "waitingForInput": false,
            "settled": false,
            "settledAt": null,
            "updatedAt": "2026-01-02T00:00:00.000Z"
        },
        {
            "threadId": "own-settled",
            "title": "Propio cerrado",
            "link": "https://app.t3.codes/threads/env/own-settled",
            "status": "idle",
            "waitingForInput": false,
            "settled": true,
            "settledAt": "2026-01-05T00:00:00.000Z",
            "updatedAt": "2026-01-05T00:00:00.000Z"
        },
        {
            "threadId": "nested-new",
            "title": "Dentro de subcarpeta",
            "link": "https://app.t3.codes/threads/env/nested-new",
            "status": "running",
            "waitingForInput": false,
            "settled": false,
            "settledAt": null,
            "updatedAt": "2026-01-02T12:00:00.000Z"
        }
    ]);
    let t3 = t3_listing(temp.path(), rows);
    let lim = lim_listing(
        temp.path(),
        json!({
            "workspaces": [
                {
                    "path": workspace.to_string_lossy(),
                    "threads": [
                        { "id": "own-old", "path": workspace.to_string_lossy(), "title": "", "updated_at": "", "archived": false },
                        { "id": "own-new", "path": workspace.to_string_lossy(), "title": "", "updated_at": "", "archived": false },
                        { "id": "nested-new", "path": nested.to_string_lossy(), "title": "", "updated_at": "", "archived": false },
                        { "id": "own-settled", "path": workspace.to_string_lossy(), "title": "", "updated_at": "", "archived": false }
                    ]
                },
                {
                    "path": other.to_string_lossy(),
                    "threads": [
                        { "id": "other-new", "path": other.to_string_lossy(), "title": "", "updated_at": "", "archived": false },
                        { "id": "other-mid", "path": other.to_string_lossy(), "title": "", "updated_at": "", "archived": false }
                    ]
                },
                {
                    "path": sibling.to_string_lossy(),
                    "threads": [
                        { "id": "sibling", "path": sibling.to_string_lossy(), "title": "", "updated_at": "", "archived": false }
                    ]
                }
            ]
        }),
    );
    let threads = T3Threads::with_binaries(&t3, Some(lim));
    let repo = repo_at(repo_root.clone());

    let candidates = threads
        .feedback_candidates(&repo, &workspace)
        .expect("list candidates");
    assert_eq!(candidates.settled, ["own-settled"]);
    let found = candidates.available;

    let ids: Vec<&str> = found.iter().map(|thread| thread.id.as_str()).collect();
    assert_eq!(
        ids,
        ["own-new", "nested-new", "own-old", "other-new", "other-mid"]
    );
    assert!(found[0].here);
    assert!(found[1].here);
    assert!(found[2].here);
    assert!(!found[3].here);
    assert!(!found[4].here);
    assert!(found[0].working);
    assert!(!found[2].working);
    assert!(found[2].awaiting_user);
    assert_eq!(found[0].url, "https://app.t3.codes/threads/env/own-new");
    assert_eq!(
        read_lines(&temp.path().join("t3-args.txt")),
        [
            "thread".to_string(),
            "list".to_string(),
            "--project".to_string(),
            repo_root.to_string_lossy().into_owned(),
            "--json".to_string(),
        ]
    );
    assert_eq!(
        read_lines(&temp.path().join("lim-args.txt")),
        ["dev", "ls", "--json"]
    );
}

#[test]
fn candidates_distinguish_background_work_from_pending_user_input() {
    let temp = tempfile::tempdir().expect("temp dir");
    let rows = serde_json::from_str(
        r#"[
        {"threadId":"background","title":"Background","status":"waiting",
         "pendingBackgroundTasks":[{"taskId":"agent-1","kind":"subagent","childThreadId":"child"}]},
        {"threadId":"question","title":"Question","status":"waiting","waitingForInput":true,
         "pendingBackgroundTasks":[{"taskId":"agent-2","kind":"subagent"}]},
        {"threadId":"child","title":"Child","status":"running","parentThreadId":"background",
         "relationshipToParent":"subagent"},
        {"threadId":"fork","title":"Fork","status":"queued","parentThreadId":"background",
         "relationshipToParent":"fork"},
        {"threadId":"monitor","title":"Monitor","status":"waiting",
         "pendingBackgroundTasks":[{"taskId":"monitor-1","kind":"monitor"}]},
        {"threadId":"finished","title":"Finished","status":"completed"}
    ]"#,
    )
    .expect("thread list JSON");
    let t3 = t3_listing(temp.path(), rows);
    let threads = T3Threads::with_binaries(&t3, None)
        .candidates(&repo_at(temp.path().join("project")), temp.path())
        .expect("list");
    let thread = |id| {
        threads
            .iter()
            .find(|thread| thread.id == id)
            .expect("thread")
    };
    assert!(thread("background").working);
    assert!(!thread("background").awaiting_user);
    assert!(!thread("question").working);
    assert!(thread("question").awaiting_user);
    assert!(threads.iter().all(|thread| thread.id != "child"));
    assert!(thread("fork").working);
    assert!(!thread("monitor").working);
    assert!(!thread("finished").working);
}

#[test]
fn candidates_without_lim_or_with_failing_lim_keep_listing() {
    let temp = tempfile::tempdir().expect("temp dir");
    let workspace = temp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("create workspace");
    let rows = json!([
        {
            "threadId": "old",
            "title": "Old",
            "link": "https://app.t3.codes/threads/env/old",
            "status": "idle",
            "waitingForInput": false,
            "settled": false,
            "settledAt": null,
            "updatedAt": "2026-01-01T00:00:00.000Z"
        },
        {
            "threadId": "new",
            "title": "New",
            "link": "https://app.t3.codes/threads/env/new",
            "status": "running",
            "waitingForInput": false,
            "settled": false,
            "settledAt": null,
            "updatedAt": "2026-01-02T00:00:00.000Z"
        }
    ]);
    let t3 = t3_listing(temp.path(), rows);
    let repo = repo_at(temp.path().join("project"));

    let without_lim = T3Threads::with_binaries(&t3, None)
        .candidates(&repo, &workspace)
        .expect("list without lim");
    assert_eq!(
        without_lim
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        ["new", "old"]
    );
    assert!(without_lim.iter().all(|thread| !thread.here));

    let failing_lim = write_script(temp.path(), "lim", "echo fallo >&2\nexit 3");
    let with_failing_lim = T3Threads::with_binaries(&t3, Some(failing_lim))
        .candidates(&repo, &workspace)
        .expect("list with failing lim");
    assert_eq!(
        with_failing_lim
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        ["new", "old"]
    );
    assert!(with_failing_lim.iter().all(|thread| !thread.here));
}

#[test]
fn missing_project_returns_empty_list() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(
        temp.path(),
        "t3",
        "echo \"No T3 Code project matches '/tmp/x'. Pass a project id or a path inside a project.\" >&2\nexit 1",
    );
    let threads = T3Threads::with_binaries(&t3, None);
    let repo = repo_at(temp.path().join("missing"));
    let found = threads
        .candidates(&repo, temp.path())
        .expect("missing project is empty");
    assert!(found.is_empty());
}

#[test]
fn for_workspace_never_runs_a_process() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(
        temp.path(),
        "t3",
        "echo ran > \"$(dirname \"$0\")/ran.txt\"\necho '[]'",
    );
    let threads = T3Threads::with_binaries(&t3, None);
    let found = threads.for_workspace(temp.path()).expect("for workspace");
    assert!(found.is_empty());
    assert!(!temp.path().join("ran.txt").exists());
}

#[test]
fn missing_t3_binary_reports_spanish_message() {
    let temp = tempfile::tempdir().expect("temp dir");
    let threads = T3Threads::with_binaries(temp.path().join("missing-t3"), None);
    let error = threads
        .candidates(&repo_at(temp.path().join("project")), temp.path())
        .expect_err("missing binary");
    assert_eq!(error.to_string(), "No encuentro la terminal de T3");
}

#[test]
fn failing_command_reports_stderr() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(temp.path(), "t3", "echo 'boom detail' >&2\nexit 2");
    let threads = T3Threads::with_binaries(&t3, None);
    let error = threads
        .candidates(&repo_at(temp.path().join("project")), temp.path())
        .expect_err("failing command");
    match error {
        PortError::CommandFailed { command, stderr } => {
            assert!(command.contains("thread list"));
            assert!(stderr.contains("boom detail"));
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }
}

#[test]
fn closed_t3_reports_spanish_message() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(
        temp.path(),
        "t3",
        "echo 'No running T3 Code server uses /tmp/home. Start T3 Code, then retry.' >&2\nexit 1",
    );
    let threads = T3Threads::with_binaries(&t3, None);
    let error = threads
        .candidates(&repo_at(temp.path().join("project")), temp.path())
        .expect_err("closed t3");
    assert_eq!(error.to_string(), "T3 no está abierto");
}

#[test]
fn timeout_kills_the_child_and_reports_it() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(
        temp.path(),
        "t3",
        "echo $$ > \"$(dirname \"$0\")/pid.txt\"\nexec sleep 30",
    );
    let threads = T3Threads::with_binaries(&t3, None)
        .with_timeouts(Duration::from_secs(1), Duration::from_secs(1));
    let started = Instant::now();
    let error = threads
        .candidates(&repo_at(temp.path().join("project")), temp.path())
        .expect_err("timeout");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(error.to_string().contains("no respondió a tiempo"));
    let pid = fs::read_to_string(temp.path().join("pid.txt"))
        .expect("pid file")
        .trim()
        .to_string();
    let alive = Command::new("/bin/kill")
        .args(["-0", &pid])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("probe process");
    assert!(!alive.success(), "timed-out process {pid} is still alive");
}

#[test]
fn large_output_is_read_without_deadlock() {
    let temp = tempfile::tempdir().expect("temp dir");
    let workspace = temp.path().join("workspace");
    fs::create_dir_all(&workspace).expect("create workspace");
    let big_title = "x".repeat(300_000);
    let rows = json!([{
        "threadId": "big",
        "title": big_title,
        "link": "https://app.t3.codes/threads/env/big",
        "status": "running",
        "waitingForInput": false,
        "settled": false,
        "settledAt": null,
        "updatedAt": "2026-01-01T00:00:00.000Z"
    }]);
    let t3 = t3_listing(temp.path(), rows);
    let found = T3Threads::with_binaries(&t3, None)
        .candidates(&repo_at(temp.path().join("project")), &workspace)
        .expect("large output");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].title.len(), 300_000);
}

#[test]
fn send_passes_message_bytes_on_stdin_unchanged() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(
        temp.path(),
        "t3",
        &format!(
            r#"if [ "$2" = "show" ]; then
    [ "$*" = "thread show --messages 0 --json thread-123" ]
    echo '{{"thread":{{"threadId":"thread-123","pendingRequestCount":0}},"messages":[],"error":null}}'
    exit
fi
{}
cat > "$(dirname "$0")/stdin.bin"
echo '{{"threadId":"thread-123","delivery":"queued"}}'"#,
            log_args("t3")
        ),
    );
    let threads = T3Threads::with_binaries(&t3, None);
    let message = "Revisa «esto»: acentos, comillas \"dobles\" y 'simples', `código`, $VAR, \\ barra\nlínea dos\n\nfin  ";
    threads.send("thread-123", message).expect("send");
    let written = fs::read(temp.path().join("stdin.bin")).expect("stdin capture");
    assert_eq!(written, message.as_bytes());
    assert_eq!(
        read_lines(&temp.path().join("t3-args.txt")),
        ["thread", "send", "thread-123", "-", "--json"]
    );
}

#[test]
fn send_reports_when_the_cli_answers_a_question_after_the_precheck() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(
        temp.path(),
        "t3",
        r#"if [ "$2" = "show" ]; then
    echo '{"thread":{"threadId":"thread-123","pendingRequestCount":0}}'
    exit
fi
cat >/dev/null
case " $* " in
    *' --json '*) echo '{"threadId":"thread-123","requestId":"question-1","delivery":"answered"}';;
    *) echo 'Answered.';;
esac"#,
    );
    let result = T3Threads::with_binaries(t3, None).send("thread-123", "Pending");
    assert!(
        matches!(result, Err(PortError::ThreadAnswered)),
        "{result:?}"
    );
}

#[test]
fn send_without_a_delivery_acknowledgement_is_unknown() {
    for stdout in ["not JSON", r#"{"threadId":"thread-123"}"#] {
        let temp = tempfile::tempdir().expect("temp dir");
        let t3 = write_script(
            temp.path(),
            "t3",
            &format!(
                r#"if [ "$2" = "show" ]; then
    echo '{{"thread":{{"threadId":"thread-123","pendingRequestCount":0}}}}'
    exit
fi
cat >/dev/null
printf '%s\n' '{stdout}'"#
            ),
        );
        let result = T3Threads::with_binaries(t3, None).send("thread-123", "Pending");
        assert!(
            matches!(result, Err(PortError::ThreadDeliveryUnknown)),
            "{stdout}: {result:?}"
        );
    }
}

#[test]
fn send_rechecks_for_pending_user_input_and_does_not_invoke_send() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(
        temp.path(),
        "t3",
        r#"if [ "$2" = "show" ]; then
    echo '{"thread":{"threadId":"thread-123","pendingRequestCount":1,"pendingQuestionRequestIds":["question-1"]},"messages":[],"error":null}'
else
    touch "$(dirname "$0")/sent"
fi"#,
    );
    let threads = T3Threads::with_binaries(&t3, None);
    assert!(matches!(
        threads.send("thread-123", "guide request"),
        Err(PortError::ThreadAwaitingUser)
    ));
    assert!(!temp.path().join("sent").exists());
}

#[test]
fn send_and_start_timeouts_do_not_claim_that_delivery_failed() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(
        temp.path(),
        "t3",
        r#"if [ "$2" = "show" ]; then
    echo '{"thread":{"threadId":"thread-123","pendingRequestCount":0}}'
    exit
fi
exec sleep 30"#,
    );
    let threads = T3Threads::with_binaries(t3, None)
        .with_timeouts(Duration::from_secs(2), Duration::from_millis(100));
    let repo = repo_at(temp.path().join("project"));
    assert!(matches!(
        threads.send("thread-123", "Pending"),
        Err(PortError::ThreadDeliveryUnknown)
    ));
    assert!(matches!(
        threads.start(&repo, "Feedback", "Pending"),
        Err(PortError::ThreadDeliveryUnknown)
    ));
}

fn failed_delivery_cli(dir: &Path, stderr: &str) -> T3Threads {
    fs::write(dir.join("failure.txt"), stderr).expect("CLI error fixture");
    let t3 = write_script(
        dir,
        "t3",
        r#"if [ "$2" = "show" ]; then
    echo '{"thread":{"threadId":"thread-123","pendingRequestCount":0}}'
    exit
fi
cat >/dev/null
cat "$(dirname "$0")/failure.txt" >&2
exit 1"#,
    );
    T3Threads::with_binaries(t3, None)
}

#[test]
fn failed_delivery_without_proof_of_rejection_is_unknown() {
    for stderr in [
        "Could not reach the T3 Code server at http://127.0.0.1:3080. fetch failed",
        "Could not reach the T3 Code server at http://127.0.0.1:3080. connect ECONNREFUSED",
        "Unable to send to the provider: connect ECONNREFUSED",
        "Unexpected tool response after dispatch",
    ] {
        let temp = tempfile::tempdir().expect("temp dir");
        let threads = failed_delivery_cli(temp.path(), stderr);
        let repo = repo_at(temp.path().join("project"));
        let send = threads.send("thread-123", "Pending");
        let start = threads.start(&repo, "Feedback", "Pending");
        assert!(
            matches!(send, Err(PortError::ThreadDeliveryUnknown)),
            "send: {stderr}: {send:?}"
        );
        assert!(
            matches!(start, Err(PortError::ThreadDeliveryUnknown)),
            "start: {stderr}: {start:?}"
        );
    }
}

#[test]
fn delivery_known_to_be_blocked_explains_why_in_spanish() {
    for (stderr, expected) in [
        (
            "T3 Code has moved or been removed",
            "No encuentro la terminal de T3",
        ),
        (
            "No running T3 Code server uses /tmp/home. Start T3 Code, then retry.",
            "T3 no está abierto",
        ),
    ] {
        let temp = tempfile::tempdir().expect("temp dir");
        let threads = failed_delivery_cli(temp.path(), stderr);
        let repo = repo_at(temp.path().join("project"));
        let start = threads
            .start(&repo, "Feedback", "Pending")
            .expect_err("blocked start");
        let send = threads
            .send("thread-123", "Pending")
            .expect_err("blocked send");
        for error in [start, send] {
            match error {
                PortError::InvalidData(text) => assert_eq!(text, expected),
                other => assert_eq!(other.to_string(), expected),
            }
        }
    }
}

#[test]
fn starting_without_a_project_is_a_definite_failure() {
    let temp = tempfile::tempdir().expect("temp dir");
    let threads = failed_delivery_cli(
        temp.path(),
        "No T3 Code project matches '/tmp/x'. Pass a project id or a path inside a project.",
    );
    let repo = repo_at(temp.path().join("project"));
    let result = threads.start(&repo, "Feedback", "Pending");
    assert!(
        matches!(&result, Err(PortError::InvalidData(text)) if text == "Este repositorio no tiene un proyecto en T3"),
        "{result:?}"
    );
}

#[test]
fn a_question_the_message_cannot_answer_blocks_the_send() {
    for stderr in [
        "Thread thread-123 is waiting on a question this message does not answer. Answer it in T3 Code.",
        "Thread thread-123 is waiting on 2 questions. Answer them in T3 Code.",
        "Nothing was sent: thread thread-123 is waiting on a question, and a message cannot reach it. Read the question with t3_pending_request.",
    ] {
        let temp = tempfile::tempdir().expect("temp dir");
        let result = failed_delivery_cli(temp.path(), stderr).send("thread-123", "Pending");
        assert!(
            matches!(result, Err(PortError::ThreadAwaitingUser)),
            "{stderr}: {result:?}"
        );
    }
}

#[test]
fn a_started_thread_without_a_readable_id_has_unknown_delivery() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(temp.path(), "t3", "echo 'not JSON'");
    let threads = T3Threads::with_binaries(t3, None);
    let repo = repo_at(temp.path().join("project"));
    assert!(matches!(
        threads.start(&repo, "Feedback", "Pending"),
        Err(PortError::ThreadDeliveryUnknown)
    ));
}

#[test]
fn a_process_left_behind_does_not_hold_a_finished_command() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(
        temp.path(),
        "t3",
        "sleep 20 &\necho $! > \"$(dirname \"$0\")/pid.txt\"\necho '[{\"threadId\":\"one\"}]'",
    );
    let started = Instant::now();
    let found = T3Threads::with_binaries(&t3, None)
        .candidates(&repo_at(temp.path().join("project")), temp.path());
    let elapsed = started.elapsed();
    let pid = fs::read_to_string(temp.path().join("pid.txt")).expect("pid file");
    let _ = Command::new("/bin/kill").arg(pid.trim()).status();
    assert_eq!(found.expect("list")[0].id, "one");
    assert!(elapsed < Duration::from_secs(8), "waited {elapsed:?}");
}

#[test]
fn start_succeeds_without_the_details_of_the_new_thread() {
    let temp = tempfile::tempdir().expect("temp dir");
    let repo_root = temp.path().join("project");
    let t3 = write_script(
        temp.path(),
        "t3",
        &format!(
            "[ \"$2\" = start ] || exit 1\n{}\ncat > \"$(dirname \"$0\")/stdin.bin\"\necho '{{\"threadId\":\"new-1\",\"projectId\":\"p-1\",\"runId\":\"r-1\"}}'",
            log_args("t3")
        ),
    );
    let threads = T3Threads::with_binaries(&t3, None);
    let repo = repo_at(repo_root.clone());
    let title = "Nueva guía: revisar «cambios»";
    let message = "mensaje\ncon líneas y acentos: ñ";
    let started = threads.start(&repo, title, message).expect("start");
    assert_eq!(started.id, "new-1");
    assert_eq!(started.title, title);
    assert!(started.working);
    assert!(!started.awaiting_user);
    assert!(started.url.is_empty());
    assert!(!started.here);
    assert_eq!(
        fs::read(temp.path().join("stdin.bin")).expect("stdin capture"),
        message.as_bytes()
    );
    assert_eq!(
        read_lines(&temp.path().join("t3-args.txt")),
        [
            "thread".to_string(),
            "start".to_string(),
            repo_root.to_string_lossy().into_owned(),
            "-".to_string(),
            "--title".to_string(),
            title.to_string(),
            "--json".to_string(),
        ]
    );
}

#[test]
fn start_reads_the_link_and_the_state_of_the_new_thread() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(
        temp.path(),
        "t3",
        r#"if [ "$2" = "show" ]; then
    echo '{"thread":{"threadId":"new-2","title":"Otro","link":"https://app.t3.codes/threads/env/new-2","status":"failed","pendingRequestCount":0,"updatedAt":"2026-01-01T00:00:00.000Z"},"messages":[],"error":null}'
else
    echo '{"threadId":"new-2","projectId":"p-1","runId":"r-1"}'
fi"#,
    );
    let started = T3Threads::with_binaries(&t3, None)
        .start(&repo_at(temp.path().join("project")), "Pedido", "hola")
        .expect("start");
    assert_eq!(started.id, "new-2");
    assert_eq!(started.title, "Pedido");
    assert_eq!(started.url, "https://app.t3.codes/threads/env/new-2");
    assert!(!started.working);
    assert_eq!(started.updated_at, "2026-01-01T00:00:00.000Z");
}

#[test]
fn messages_keep_their_turn_and_author() {
    let temp = tempfile::tempdir().expect("temp dir");
    let t3 = write_script(
        temp.path(),
        "t3",
        r#"printf '%s\n' "$*" >> "$(dirname "$0")/t3-args.txt"
if [ "$*" = "thread show --messages 0 --json thread-123" ]; then
  echo '{"thread":{"threadId":"thread-123","status":"idle","pendingRequestCount":0,"updatedAt":"2026-01-01T00:00:00.000Z"},"messages":[],"error":null}'
elif [ "$*" = "thread show --messages 40 --json thread-123" ]; then
  echo '{"thread":{"threadId":"thread-123"},"messages":[{"role":"user","runId":"r1","text":"Haz la guía"},{"role":"assistant","runId":"r1","text":"Leo el cambio."},{"role":"system","runId":"r1","text":"Contexto compactado."},{"role":"user","runId":null,"text":"Y luego esto"}],"error":null}'
else
  echo "unexpected: $*" >&2
  exit 1
fi"#,
    );
    let threads = T3Threads::with_binaries(&t3, None);
    let messages = threads.messages("thread-123").expect("messages");
    let seen: Vec<_> = messages
        .iter()
        .map(|message| {
            (
                message.from_user,
                message.turn.as_deref(),
                message.text.as_str(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (true, Some("r1"), "Haz la guía"),
            (false, Some("r1"), "Leo el cambio."),
            (true, None, "Y luego esto"),
        ]
    );
    let again = threads.messages("thread-123").expect("cached messages");
    assert_eq!(again, messages);
    assert_eq!(
        read_lines(&temp.path().join("t3-args.txt")),
        [
            "thread show --messages 0 --json thread-123".to_string(),
            "thread show --messages 40 --json thread-123".to_string(),
            "thread show --messages 0 --json thread-123".to_string(),
        ]
    );
}
