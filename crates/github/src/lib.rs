//! Driven adapter: a workspace's pull requests through the user's `gh`.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::Duration;

use reviu_core::domain::pull_request::{
    Check, CheckState, Issue, PullRequest, PullRequestState, Review, ReviewVerdict,
};
use reviu_core::domain::workspace::{CommitId, Repo};
use reviu_core::ports::{PortError, PullRequests};
use reviu_process::{RunError, run_command};
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(15);
const FIELDS: &str = "number,title,body,state,isDraft,author,createdAt,url,baseRefName,headRefOid,isCrossRepository,additions,deletions,statusCheckRollup,latestReviews,reviewRequests,closingIssuesReferences";
// An empty GH_REPO counts as unset: an inherited one would answer for another repository.
const ENV: [(&str, &str); 4] = [
    ("GH_REPO", ""),
    ("GH_PROMPT_DISABLED", "1"),
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("NO_COLOR", "1"),
];
const GH_MISSING: &str = "No encuentro `gh`";

#[derive(Clone)]
pub struct GitHubPullRequests {
    gh: PathBuf,
    timeout: Duration,
}

impl Default for GitHubPullRequests {
    fn default() -> Self {
        Self::new()
    }
}

impl GitHubPullRequests {
    pub fn new() -> Self {
        Self::with_binary(reviu_process::find_program("gh").unwrap_or_else(|| PathBuf::from("gh")))
    }

    pub fn with_binary(gh: impl Into<PathBuf>) -> Self {
        Self {
            gh: gh.into(),
            timeout: TIMEOUT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn list(&self, repo: &Repo, branch: &str) -> Result<Vec<RawPullRequest>, PortError> {
        let head = format!("--head={branch}");
        let args = [
            "pr", "list", &head, "--state", "all", "--limit", "30", "--json", FIELDS,
        ]
        .map(OsString::from);
        let command = format!("gh pr list {head}");
        let output = run_command(&self.gh, &args, None, Some(&repo.root), &ENV, self.timeout)
            .map_err(|error| match error {
                RunError::NotFound => {
                    PortError::Io(std::io::Error::new(ErrorKind::NotFound, GH_MISSING))
                }
                RunError::Setup(error) | RunError::Io(error) => PortError::Io(error),
                RunError::TimedOut => PortError::Io(std::io::Error::new(
                    ErrorKind::TimedOut,
                    format!("`{command}` no respondió a tiempo"),
                )),
            })?;
        if !output.status.success() {
            return Err(PortError::CommandFailed {
                command,
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        serde_json::from_slice(&output.stdout).map_err(|error| {
            PortError::InvalidData(format!(
                "No se pudo leer la respuesta de `gh pr list`: {error}"
            ))
        })
    }
}

impl PullRequests for GitHubPullRequests {
    fn find(&self, repo: &Repo, branches: &[String]) -> Result<Option<PullRequest>, PortError> {
        for branch in branches {
            let raw = self.list(repo, branch)?;
            if let Some(pr) = choose(raw) {
                return Ok(Some(convert(pr)));
            }
        }
        Ok(None)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPullRequest {
    number: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    author: Option<RawAuthor>,
    #[serde(default)]
    created_at: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    base_ref_name: String,
    #[serde(default)]
    head_ref_oid: String,
    #[serde(default)]
    is_cross_repository: bool,
    #[serde(default)]
    additions: u64,
    #[serde(default)]
    deletions: u64,
    #[serde(default)]
    status_check_rollup: Option<Vec<RawCheck>>,
    #[serde(default)]
    latest_reviews: Option<Vec<RawReview>>,
    #[serde(default)]
    review_requests: Option<Vec<RawReviewRequest>>,
    #[serde(default)]
    closing_issues_references: Option<Vec<RawIssue>>,
}

#[derive(Debug, Deserialize)]
struct RawAuthor {
    #[serde(default)]
    login: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCheck {
    #[serde(rename = "__typename", default)]
    typename: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    workflow_name: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    started_at: Option<String>,
    #[serde(default)]
    completed_at: Option<String>,
    #[serde(default)]
    details_url: Option<String>,
    #[serde(default)]
    context: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    target_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawReview {
    #[serde(default)]
    author: Option<RawAuthor>,
    #[serde(default)]
    state: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawReviewRequest {
    #[serde(default)]
    login: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    slug: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawIssue {
    #[serde(default)]
    number: u64,
    #[serde(default)]
    url: Option<String>,
}

/// `gh` also lists same-named branches of forks, which are somebody else's.
fn choose(candidates: Vec<RawPullRequest>) -> Option<RawPullRequest> {
    candidates
        .into_iter()
        .filter(|pr| !pr.is_cross_repository)
        .max_by_key(|pr| (pr.state == "OPEN", pr.number))
}

fn convert(raw: RawPullRequest) -> PullRequest {
    let state = match raw.state.as_str() {
        "OPEN" if raw.is_draft => PullRequestState::Draft,
        "OPEN" => PullRequestState::Open,
        "MERGED" => PullRequestState::Merged,
        _ => PullRequestState::Closed,
    };
    PullRequest {
        number: raw.number,
        title: raw.title,
        body: raw.body.replace("\r\n", "\n"),
        url: https(&raw.url),
        state,
        author: author_name(raw.author.as_ref()),
        created_at: epoch(&raw.created_at).unwrap_or(0),
        base: raw.base_ref_name,
        head: CommitId::new(raw.head_ref_oid),
        additions: raw.additions,
        deletions: raw.deletions,
        checks: checks(raw.status_check_rollup.unwrap_or_default()),
        reviews: reviews(
            raw.latest_reviews.unwrap_or_default(),
            raw.review_requests.unwrap_or_default(),
        ),
        issues: raw
            .closing_issues_references
            .unwrap_or_default()
            .into_iter()
            .map(|issue| Issue {
                number: issue.number,
                url: issue.url.as_deref().and_then(https),
            })
            .collect(),
    }
}

fn author_name(author: Option<&RawAuthor>) -> String {
    author
        .and_then(|author| author.login.as_deref())
        .filter(|login| !login.is_empty())
        .unwrap_or("ghost")
        .to_string()
}

fn https(url: &str) -> Option<String> {
    url.starts_with("https://").then(|| url.to_string())
}

fn epoch(text: &str) -> Option<i64> {
    let seconds = text.parse::<jiff::Timestamp>().ok()?.as_second();
    (seconds > 0).then_some(seconds)
}

fn elapsed(started: Option<i64>, completed: Option<i64>) -> Option<u64> {
    u64::try_from(completed? - started?).ok()
}

/// A rerun repeats its check, so only the newest counts.
fn checks(raw: Vec<RawCheck>) -> Vec<Check> {
    let mut latest: Vec<RawCheck> = Vec::new();
    for check in raw {
        match latest.iter_mut().find(|other| other.is_rerun_of(&check)) {
            Some(other) if check.order() >= other.order() => *other = check,
            Some(_) => {}
            None => latest.push(check),
        }
    }
    latest.into_iter().filter_map(check).collect()
}

impl RawCheck {
    fn is_rerun_of(&self, other: &Self) -> bool {
        self.typename == "CheckRun"
            && other.typename == "CheckRun"
            && self.workflow_name == other.workflow_name
            && self.name == other.name
    }

    /// A queued run has no start yet, and it is the newest. A run cancelled in
    /// the queue has no start either, but it does have an end.
    fn order(&self) -> (bool, Option<i64>) {
        let queued = self.started().is_none() && self.status.as_deref() != Some("COMPLETED");
        (queued, self.started().or_else(|| self.completed()))
    }

    fn completed(&self) -> Option<i64> {
        self.completed_at.as_deref().and_then(epoch)
    }

    fn started(&self) -> Option<i64> {
        self.started_at.as_deref().and_then(epoch)
    }
}

fn check(raw: RawCheck) -> Option<Check> {
    match raw.typename.as_str() {
        "CheckRun" => {
            let state = match (raw.status.as_deref(), raw.conclusion.as_deref()) {
                (Some("COMPLETED"), Some("SUCCESS" | "NEUTRAL")) => CheckState::Passed,
                (Some("COMPLETED"), Some("SKIPPED")) => return None,
                (Some("COMPLETED"), _) => CheckState::Failed,
                _ => CheckState::Running,
            };
            Some(Check {
                state,
                seconds: elapsed(raw.started(), raw.completed()),
                url: raw.details_url.as_deref().and_then(https),
                name: raw.name.unwrap_or_default(),
            })
        }
        "StatusContext" => Some(Check {
            state: match raw.state.as_deref() {
                Some("SUCCESS") => CheckState::Passed,
                Some("PENDING" | "EXPECTED") => CheckState::Running,
                _ => CheckState::Failed,
            },
            seconds: None,
            url: raw.target_url.as_deref().and_then(https),
            name: raw.context.unwrap_or_default(),
        }),
        _ => None,
    }
}

fn reviews(latest: Vec<RawReview>, requests: Vec<RawReviewRequest>) -> Vec<Review> {
    let mut out: Vec<Review> = Vec::new();
    for review in latest {
        let Some(state) = review.state else {
            continue;
        };
        let verdict = match state.as_str() {
            "APPROVED" => ReviewVerdict::Approved,
            "CHANGES_REQUESTED" => ReviewVerdict::ChangesRequested,
            "COMMENTED" => ReviewVerdict::Commented,
            _ => continue,
        };
        out.push(Review {
            who: author_name(review.author.as_ref()),
            verdict,
        });
    }
    for request in requests {
        if let Some(login) = &request.login {
            out.retain(|review| &review.who != login);
        }
        let Some(who) = request.login.or(request.name).or(request.slug) else {
            continue;
        };
        out.push(Review {
            who,
            verdict: ReviewVerdict::Pending,
        });
    }
    out
}
