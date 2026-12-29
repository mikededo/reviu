use crate::domain::workspace::CommitId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullRequestState {
    Open,
    Draft,
    Merged,
    Closed,
}

impl PullRequestState {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Open | Self::Draft)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Failed,
    Running,
    Passed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    pub seconds: Option<u64>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewVerdict {
    Approved,
    ChangesRequested,
    Commented,
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub who: String,
    pub verdict: ReviewVerdict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub number: u64,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub url: Option<String>,
    pub state: PullRequestState,
    pub author: String,
    pub created_at: i64,
    pub base: String,
    pub head: CommitId,
    pub additions: u64,
    pub deletions: u64,
    pub checks: Vec<Check>,
    pub reviews: Vec<Review>,
    pub issues: Vec<Issue>,
}

/// How far a checkout is beyond a published commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distance {
    Same,
    Ahead(usize),
    /// No new commits, but files with changes nobody committed.
    LocalChanges,
    /// The published commit is not in the checkout's history.
    Different,
}

/// Whether a description has nothing to read: a template's HTML comments, which
/// its Markdown does not show, count as nothing.
pub fn body_is_blank(body: &str) -> bool {
    let mut rest = body;
    while let Some((before, comment)) = rest.split_once("<!--") {
        if !before.trim().is_empty() {
            return false;
        }
        rest = comment.split_once("-->").map_or("", |(_, after)| after);
    }
    rest.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_with_only_comments_is_blank() {
        assert!(body_is_blank(" \n"));
        assert!(body_is_blank("<!-- one -->\n<!-- two\nlines -->\n"));
        assert!(body_is_blank("<!-- never closed"));
        assert!(!body_is_blank("<!-- note -->\nText"));
        assert!(!body_is_blank("Text <!-- note -->"));
    }
}
