//! What the header button and the pull request dialog show.

use crate::app::state::AppState;
use crate::app::view::format_answer;
use crate::domain::files::relative_time;
use crate::domain::pull_request::{
    Check, CheckState, Distance, Issue, PullRequest, PullRequestState, Review, ReviewVerdict,
    body_is_blank,
};

const BLANK_BODY: &str = "La PR no tiene descripción";
const NOT_UPDATED: &str = "No se pudo actualizar";
const OPEN_IN_GITHUB: &str = "Abrir en GitHub";
const CHECKS: &str = "Checks";
const REVIEWS: &str = "Revisión";
const ISSUES: &str = "Issue";
const DESTINATION: &str = "Destino";
const RUNNING: &str = "En curso";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonView {
    pub label: String,
    pub accessible: String,
    pub merged: bool,
}

pub fn button(state: &AppState) -> Option<ButtonView> {
    let pr = state.pull_request.current()?;
    Some(ButtonView {
        label: format!("#{}", pr.number),
        accessible: match pr.state {
            PullRequestState::Merged => format!("Ver la PR {}, fusionada", pr.number),
            _ => format!("Ver la PR {}", pr.number),
        },
        merged: pr.state == PullRequestState::Merged,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyView {
    pub text: String,
    pub formatted: bool,
    pub blank: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckView {
    pub index: usize,
    pub name: String,
    pub note: String,
    pub accessible: String,
    pub state: &'static str,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksView {
    pub title: &'static str,
    pub count: String,
    pub open: Vec<CheckView>,
    pub passed: Vec<CheckView>,
    pub passed_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewView {
    pub who: String,
    pub verdict: &'static str,
    pub pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewsView {
    pub title: &'static str,
    pub rows: Vec<ReviewView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueView {
    pub index: usize,
    pub number: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuesView {
    pub title: &'static str,
    pub rows: Vec<IssueView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogView {
    pub title: String,
    pub number: String,
    pub state_label: &'static str,
    pub merged: bool,
    pub byline: String,
    pub additions: u64,
    pub deletions: u64,
    pub distance: Option<String>,
    pub not_updated: Option<&'static str>,
    pub url: Option<String>,
    pub open_label: &'static str,
    pub body: BodyView,
    pub checks: Option<ChecksView>,
    pub reviews: Option<ReviewsView>,
    pub issues: Option<IssuesView>,
    pub destination_title: &'static str,
    pub destination: String,
}

pub fn dialog(state: &AppState) -> Option<DialogView> {
    if !state.pull_request.is_open() {
        return None;
    }
    let pr = state.pull_request.current()?;
    let now = state.pull_request.now();
    Some(DialogView {
        title: pr.title.clone(),
        number: format!("#{}", pr.number),
        state_label: state_label(pr.state),
        merged: pr.state == PullRequestState::Merged,
        byline: byline(pr, now),
        additions: pr.additions,
        deletions: pr.deletions,
        distance: distance_label(pr, state.pull_request.distance()),
        not_updated: state.pull_request.stale().then_some(NOT_UPDATED),
        url: pr.url.clone(),
        open_label: OPEN_IN_GITHUB,
        body: body(&pr.body),
        checks: checks(&pr.checks),
        reviews: reviews(&pr.reviews),
        issues: issues(&pr.issues),
        destination_title: DESTINATION,
        destination: pr.base.clone(),
    })
}

fn state_label(state: PullRequestState) -> &'static str {
    match state {
        PullRequestState::Open => "Abierta",
        PullRequestState::Draft => "Borrador",
        PullRequestState::Merged => "Fusionada",
        PullRequestState::Closed => "Cerrada",
    }
}

fn byline(pr: &PullRequest, now: i64) -> String {
    if pr.created_at > 0 {
        format!("{}, {}", pr.author, relative_time(pr.created_at, now))
    } else {
        pr.author.clone()
    }
}

fn distance_label(pr: &PullRequest, distance: Option<Distance>) -> Option<String> {
    if !pr.state.is_open() {
        return None;
    }
    match distance? {
        Distance::Same => None,
        Distance::Ahead(1) => Some("1 commit sin subir".to_string()),
        Distance::Ahead(n) => Some(format!("{n} commits sin subir")),
        Distance::LocalChanges => Some("Cambios sin subir".to_string()),
        Distance::Different => Some("No coincide con el workspace".to_string()),
    }
}

fn body(raw: &str) -> BodyView {
    if body_is_blank(raw) {
        return BodyView {
            text: BLANK_BODY.to_string(),
            formatted: false,
            blank: true,
        };
    }
    let text = raw.trim_start_matches('\n').trim_end();
    BodyView {
        formatted: format_answer(text),
        text: text.to_string(),
        blank: false,
    }
}

fn checks(checks: &[Check]) -> Option<ChecksView> {
    if checks.is_empty() {
        return None;
    }
    let passed_count = checks
        .iter()
        .filter(|check| check.state == CheckState::Passed)
        .count();
    let rows = |wanted: CheckState| {
        checks
            .iter()
            .enumerate()
            .filter(|(_, check)| check.state == wanted)
            .map(|(index, check)| CheckView {
                index,
                name: check.name.clone(),
                note: note(check),
                accessible: spoken(check),
                state: check_state(check.state),
                url: check.url.clone(),
            })
            .collect::<Vec<_>>()
    };
    let mut open = rows(CheckState::Failed);
    open.extend(rows(CheckState::Running));
    let passed = rows(CheckState::Passed);
    Some(ChecksView {
        title: CHECKS,
        count: format!("{passed_count} de {}", checks.len()),
        open,
        passed,
        passed_label: (passed_count > 0).then(|| match passed_count {
            1 => "1 correcto".to_string(),
            n => format!("{n} correctos"),
        }),
    })
}

fn note(check: &Check) -> String {
    if check.state == CheckState::Running {
        return RUNNING.to_string();
    }
    check.seconds.map_or_else(String::new, duration)
}

fn spoken(check: &Check) -> String {
    let verdict = match check.state {
        CheckState::Failed => "falló",
        CheckState::Running => "en curso",
        CheckState::Passed => "correcto",
    };
    match check.seconds.filter(|_| check.state != CheckState::Running) {
        Some(seconds) => format!("{}, {verdict}, {}", check.name, duration(seconds)),
        None => format!("{}, {verdict}", check.name),
    }
}

fn duration(seconds: u64) -> String {
    if seconds < 60 {
        return format!("{seconds} s");
    }
    let minutes = seconds / 60;
    let rest = seconds % 60;
    if rest == 0 {
        format!("{minutes} min")
    } else {
        format!("{minutes} min {rest} s")
    }
}

fn check_state(state: CheckState) -> &'static str {
    match state {
        CheckState::Failed => "failed",
        CheckState::Running => "running",
        CheckState::Passed => "passed",
    }
}

fn reviews(reviews: &[Review]) -> Option<ReviewsView> {
    if reviews.is_empty() {
        return None;
    }
    Some(ReviewsView {
        title: REVIEWS,
        rows: reviews
            .iter()
            .map(|review| ReviewView {
                who: review.who.clone(),
                verdict: match review.verdict {
                    ReviewVerdict::Approved => "Aprobada",
                    ReviewVerdict::ChangesRequested => "Pide cambios",
                    ReviewVerdict::Commented => "Comentó",
                    ReviewVerdict::Pending => "Pendiente",
                },
                pending: review.verdict == ReviewVerdict::Pending,
            })
            .collect(),
    })
}

fn issues(issues: &[Issue]) -> Option<IssuesView> {
    if issues.is_empty() {
        return None;
    }
    Some(IssuesView {
        title: ISSUES,
        rows: issues
            .iter()
            .enumerate()
            .map(|(index, issue)| IssueView {
                index,
                number: format!("#{}", issue.number),
                url: issue.url.clone(),
            })
            .collect(),
    })
}
