use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reviu_core::domain::pull_request::{Check, CheckState, PullRequestState, ReviewVerdict};
use reviu_core::domain::workspace::{CommitId, Repo};
use reviu_core::ports::{PortError, PullRequests};
use reviu_github::GitHubPullRequests;

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).expect("write script");
    let mut permissions = fs::metadata(&path).expect("metadata").permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions).expect("make executable");
    path
}

fn repo(root: PathBuf) -> Repo {
    Repo {
        name: "project".into(),
        root,
    }
}

fn github(
    dir: &Path,
    body: &str,
    branches: &[&str],
) -> Option<reviu_core::domain::pull_request::PullRequest> {
    let gh = write_script(dir, "gh", body);
    let client = GitHubPullRequests::with_binary(gh);
    let branches: Vec<String> = branches.iter().map(|b| b.to_string()).collect();
    client
        .find(&repo(dir.to_path_buf()), &branches)
        .expect("find")
}

#[test]
fn runs_gh_with_expected_arguments_environment_and_cwd() {
    let temp = tempfile::tempdir().expect("temp dir");
    let gh = write_script(
        temp.path(),
        "gh",
        r#"printf '%s\n' "$@" > "$(dirname "$0")/args.txt"
pwd > "$(dirname "$0")/cwd.txt"
printf '%s\n' "$GH_PROMPT_DISABLED|$GH_NO_UPDATE_NOTIFIER|$NO_COLOR|$GH_REPO" > "$(dirname "$0")/env.txt"
echo '[]'"#,
    );
    let client = GitHubPullRequests::with_binary(gh);
    let found = client
        .find(&repo(temp.path().to_path_buf()), &["feature-x".to_string()])
        .expect("find");
    assert!(found.is_none());
    let args: Vec<String> = fs::read_to_string(temp.path().join("args.txt"))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        args,
        [
            "pr",
            "list",
            "--head=feature-x",
            "--state",
            "all",
            "--limit",
            "30",
            "--json",
            "number,title,body,state,isDraft,author,createdAt,url,baseRefName,headRefOid,isCrossRepository,additions,deletions,statusCheckRollup,latestReviews,reviewRequests,closingIssuesReferences",
        ]
    );
    assert_eq!(
        fs::read_to_string(temp.path().join("cwd.txt"))
            .unwrap()
            .trim(),
        temp.path().canonicalize().unwrap().to_string_lossy()
    );
    assert_eq!(
        fs::read_to_string(temp.path().join("env.txt"))
            .unwrap()
            .trim(),
        "1|1|1|"
    );
}

#[test]
fn chooses_the_open_local_pull_request_and_skips_forks() {
    let dir = tempfile::tempdir().expect("temp dir");
    let json = r#"[
        {"number": 99, "state": "OPEN", "isDraft": false, "isCrossRepository": true, "extra": {"x": 1}},
        {"number": 20, "state": "CLOSED", "isDraft": false, "isCrossRepository": false},
        {"number": 12, "state": "OPEN", "isDraft": false, "isCrossRepository": false},
        {"number": 10, "state": "OPEN", "isDraft": true, "isCrossRepository": false}
    ]"#;
    fs::write(dir.path().join("list.json"), json).expect("write list");
    let pr = github(
        dir.path(),
        r#"cat "$(dirname "$0")/list.json""#,
        &["feature"],
    )
    .expect("a PR");
    assert_eq!(pr.number, 12);
    assert_eq!(pr.state, PullRequestState::Open);

    fs::write(
        dir.path().join("list.json"),
        r#"[{"number": 4, "state": "CLOSED"}, {"number": 9, "state": "MERGED"}]"#,
    )
    .expect("write list");
    let pr = github(
        dir.path(),
        r#"cat "$(dirname "$0")/list.json""#,
        &["feature"],
    )
    .expect("a PR");
    assert_eq!(pr.number, 9);
    assert_eq!(pr.state, PullRequestState::Merged);
}

#[test]
fn tries_branches_in_order_until_one_gives_a_pull_request() {
    let dir = tempfile::tempdir().expect("temp dir");
    let gh = write_script(
        dir.path(),
        "gh",
        r#"case "$3" in
    --head=first) echo '[]' ;;
    --head=second) cat "$(dirname "$0")/list.json" ;;
    *) echo "unexpected $3" >&2; exit 1 ;;
esac"#,
    );
    fs::write(
        dir.path().join("list.json"),
        r#"[{"number": 7, "state": "OPEN", "isDraft": true, "title": "Hola"}]"#,
    )
    .expect("write list");
    let client = GitHubPullRequests::with_binary(gh);
    let pr = client
        .find(
            &repo(dir.path().to_path_buf()),
            &[
                "first".to_string(),
                "second".to_string(),
                "third".to_string(),
            ],
        )
        .expect("find")
        .expect("a PR");
    assert_eq!(pr.number, 7);
    assert_eq!(pr.state, PullRequestState::Draft);
    assert_eq!(pr.title, "Hola");
}

#[test]
fn parses_checks_reviews_issues_and_author() {
    let dir = tempfile::tempdir().expect("temp dir");
    let json = r#"[
        {
            "number": 214,
            "title": "El cupón ya no descuenta el envío",
            "body": "Uno\r\nDos",
            "state": "OPEN",
            "isDraft": false,
            "author": null,
            "createdAt": "2026-12-20T10:30:00Z",
            "url": "https://github.com/acme/app/pull/214",
            "baseRefName": "main",
            "headRefOid": "0123456789abcdef0123456789abcdef01234567",
            "additions": 36,
            "deletions": 4,
            "statusCheckRollup": [
                {"__typename":"CheckRun","name":"tests","workflowName":"ci","status":"COMPLETED","conclusion":"FAILURE","startedAt":"2026-12-20T10:00:00Z","completedAt":"2026-12-20T10:01:12Z","detailsUrl":"https://github.com/a/runs/1"},
                {"__typename":"CheckRun","name":"tipos","workflowName":"ci","status":"COMPLETED","conclusion":"SUCCESS","startedAt":"2026-12-20T10:00:00Z","completedAt":"2026-12-20T10:00:38Z","detailsUrl":"http://insecure.example"},
                {"__typename":"CheckRun","name":"tests","workflowName":"ci","status":"COMPLETED","conclusion":"SUCCESS","startedAt":"2026-12-20T10:02:00Z","completedAt":"2026-12-20T10:02:40Z"},
                {"__typename":"CheckRun","name":"tests","workflowName":"ci","status":"COMPLETED","conclusion":"CANCELLED","startedAt":"0001-01-01T00:00:00Z","completedAt":"2026-12-20T10:01:30Z"},
                {"__typename":"CheckRun","name":"omitido","workflowName":"ci","status":"COMPLETED","conclusion":"SKIPPED"},
                {"__typename":"CheckRun","name":"preview","workflowName":"pr","status":"QUEUED","startedAt":"0001-01-01T00:00:00Z"},
                {"__typename":"CheckRun","name":"preview","workflowName":"pr","status":"COMPLETED","conclusion":"SUCCESS","startedAt":"2026-12-20T10:00:00Z","completedAt":"2026-12-20T10:00:38Z"},
                {"__typename":"CheckRun","name":"extraño","workflowName":"ci","status":"COMPLETED","conclusion":"TIMED_OUT"},
                {"__typename":"StatusContext","context":"deploy","state":"PENDING","startedAt":"0001-01-01T00:00:00Z"},
                {"__typename":"StatusContext","context":"viejo","state":"FAILURE","targetUrl":"https://ci.example/job"},
                {"__typename":"StatusContext","context":"ok","state":"SUCCESS"}
            ],
            "latestReviews": [
                {"author":{"login":"nvidal"},"state":"CHANGES_REQUESTED"},
                {"author":{"login":"mikel-r"},"state":"COMMENTED"},
                {"author":{"login":"viejo"},"state":"DISMISSED"},
                {"author":{"login":"espera"},"state":"PENDING"},
                {"author":null,"state":"APPROVED"}
            ],
            "reviewRequests": [
                {"__typename":"User","login":"nvidal"},
                {"__typename":"Team","name":"Core","slug":"acme/core"}
            ],
            "closingIssuesReferences": [
                {"number":198,"url":"https://github.com/acme/app/issues/198"},
                {"number":199,"url":"http://insecure.example/199"}
            ]
        }
    ]"#;
    fs::write(dir.path().join("list.json"), json).expect("write list");
    let pr = github(
        dir.path(),
        r#"cat "$(dirname "$0")/list.json""#,
        &["feature"],
    )
    .expect("a PR");
    assert_eq!(pr.number, 214);
    assert_eq!(pr.body, "Uno\nDos");
    assert_eq!(pr.author, "ghost");
    assert_eq!(pr.created_at, 1_797_762_600);
    assert_eq!(pr.base, "main");
    assert_eq!(
        pr.head,
        CommitId::new("0123456789abcdef0123456789abcdef01234567")
    );
    assert_eq!((pr.additions, pr.deletions), (36, 4));
    assert_eq!(
        pr.checks,
        vec![
            Check {
                name: "tests".into(),
                state: CheckState::Passed,
                seconds: Some(40),
                url: None,
            },
            Check {
                name: "tipos".into(),
                state: CheckState::Passed,
                seconds: Some(38),
                url: None,
            },
            Check {
                name: "preview".into(),
                state: CheckState::Running,
                seconds: None,
                url: None,
            },
            Check {
                name: "extraño".into(),
                state: CheckState::Failed,
                seconds: None,
                url: None,
            },
            Check {
                name: "deploy".into(),
                state: CheckState::Running,
                seconds: None,
                url: None,
            },
            Check {
                name: "viejo".into(),
                state: CheckState::Failed,
                seconds: None,
                url: Some("https://ci.example/job".into()),
            },
            Check {
                name: "ok".into(),
                state: CheckState::Passed,
                seconds: None,
                url: None,
            },
        ]
    );
    assert_eq!(pr.reviews.len(), 4);
    assert_eq!(pr.reviews[0].who, "mikel-r");
    assert_eq!(pr.reviews[0].verdict, ReviewVerdict::Commented);
    assert_eq!(pr.reviews[1].who, "ghost");
    assert_eq!(pr.reviews[1].verdict, ReviewVerdict::Approved);
    assert_eq!(pr.reviews[2].who, "nvidal");
    assert_eq!(pr.reviews[2].verdict, ReviewVerdict::Pending);
    assert_eq!(pr.reviews[3].who, "Core");
    assert_eq!(pr.reviews[3].verdict, ReviewVerdict::Pending);
    assert_eq!(pr.issues.len(), 2);
    assert_eq!(pr.issues[0].number, 198);
    assert_eq!(
        pr.issues[0].url.as_deref(),
        Some("https://github.com/acme/app/issues/198")
    );
    assert_eq!(pr.issues[1].url, None);
}

#[test]
fn missing_gh_non_zero_exit_and_timeout_are_errors_without_body() {
    let dir = tempfile::tempdir().expect("temp dir");
    let missing = GitHubPullRequests::with_binary(dir.path().join("no-gh"));
    let error = missing
        .find(&repo(dir.path().to_path_buf()), &["feature".to_string()])
        .expect_err("missing gh");
    assert!(matches!(error, PortError::Io(_)));
    assert_eq!(error.to_string(), "No encuentro `gh`");

    let failing = GitHubPullRequests::with_binary(write_script(
        dir.path(),
        "gh-fail",
        "echo 'no auth' >&2\nexit 2",
    ));
    let error = failing
        .find(&repo(dir.path().to_path_buf()), &["feature".to_string()])
        .expect_err("failure");
    match error {
        PortError::CommandFailed { command, stderr } => {
            assert!(command.contains("pr list --head=feature"));
            assert_eq!(stderr, "no auth");
        }
        other => panic!("{other:?}"),
    }

    let slow = GitHubPullRequests::with_binary(write_script(dir.path(), "gh-slow", "sleep 5"))
        .with_timeout(Duration::from_millis(100));
    let error = slow
        .find(&repo(dir.path().to_path_buf()), &["feature".to_string()])
        .expect_err("timeout");
    assert!(matches!(error, PortError::Io(_)));
    assert!(error.to_string().contains("no respondió a tiempo"));
}
