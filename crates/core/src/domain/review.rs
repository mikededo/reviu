use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize};

use crate::domain::diff::{Diff, FileDiff, Line};
use crate::domain::workspace::{CommitId, RepoPath};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Old,
    #[default]
    New,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub path: RepoPath,
    pub side: Side,
    pub start: u32,
    pub end: u32,
    pub excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    File(RepoPath),
    Lines(Anchor),
    Guide { point: String, title: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Comment {
    pub id: String,
    pub target: Target,
    pub body: String,
    pub made_at: CommitId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Unreviewed,
    NewChanges,
    FeedbackSent,
    Reviewed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedbackThread {
    pub id: String,
    pub title: String,
    pub url: String,
    pub workspace_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuideRequest {
    pub thread_id: String,
    pub thread_title: String,
    pub thread_url: String,
    #[serde(default)]
    pub previous: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct WorkspaceReview {
    pub reviewed_at: Option<CommitId>,
    pub feedback_sent_at: Option<CommitId>,
    pub feedback_thread: Option<FeedbackThread>,
    pub hidden: bool,
    pub seen: BTreeMap<RepoPath, u64>,
    pub drafts: Vec<Comment>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub read_stops: BTreeMap<String, u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guide_request: Option<GuideRequest>,
    /// When the guide was written whose age the reader does not want to hear about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignored_stale_guide: Option<String>,
    pub note: String,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct WorkspaceReviewJson {
    reviewed_at: Option<CommitId>,
    feedback_sent_at: Option<CommitId>,
    feedback_thread: Option<FeedbackThread>,
    hidden: bool,
    seen: BTreeMap<RepoPath, u64>,
    drafts: Vec<Comment>,
    #[serde(rename = "guide_responses")]
    _guide_responses: Option<IgnoredAny>,
    read_stops: BTreeMap<String, u64>,
    guide_request: Option<GuideRequest>,
    ignored_stale_guide: Option<String>,
    note: String,
}

impl<'de> Deserialize<'de> for WorkspaceReview {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let json = WorkspaceReviewJson::deserialize(deserializer)?;
        Ok(WorkspaceReview {
            reviewed_at: json.reviewed_at,
            feedback_sent_at: json.feedback_sent_at,
            feedback_thread: json.feedback_thread,
            hidden: json.hidden,
            seen: json.seen,
            drafts: json.drafts,
            read_stops: json.read_stops,
            guide_request: json.guide_request,
            ignored_stale_guide: json.ignored_stale_guide,
            note: json.note,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorState {
    Valid,
    Outdated,
}

impl WorkspaceReview {
    pub fn status(&self, head: &CommitId) -> ReviewStatus {
        if self.reviewed_at.as_ref() == Some(head) {
            return ReviewStatus::Reviewed;
        }
        if self.feedback_sent_at.as_ref() == Some(head) {
            return ReviewStatus::FeedbackSent;
        }
        if self.reviewed_at.is_some() || self.feedback_sent_at.is_some() {
            return ReviewStatus::NewChanges;
        }
        ReviewStatus::Unreviewed
    }

    pub fn is_seen(&self, file: &FileDiff) -> bool {
        self.seen.get(&file.path) == Some(&file.fingerprint)
    }

    pub fn mark_seen(&mut self, file: &FileDiff) {
        self.seen.insert(file.path.clone(), file.fingerprint);
    }

    pub fn unmark_seen(&mut self, path: &RepoPath) {
        self.seen.remove(path);
    }

    pub fn is_stop_read(&self, id: &str, fingerprint: u64) -> bool {
        self.read_stops.get(id) == Some(&fingerprint)
    }

    pub fn mark_stop_read(&mut self, id: &str, fingerprint: u64) {
        self.read_stops.insert(id.to_string(), fingerprint);
    }

    pub fn unmark_stop_read(&mut self, id: &str) {
        self.read_stops.remove(id);
    }

    pub fn mark_reviewed(&mut self, head: &CommitId) {
        self.reviewed_at = Some(head.clone());
    }

    pub fn unmark_reviewed(&mut self) {
        self.reviewed_at = None;
    }
}

impl Anchor {
    pub fn state(&self, diff: &Diff) -> AnchorState {
        if self.start == 0 || self.start > self.end {
            return AnchorState::Outdated;
        }
        let Some(file) = diff.files.iter().find(|file| file.path == self.path) else {
            return AnchorState::Outdated;
        };
        let lines: Vec<&Line> = file
            .hunks
            .iter()
            .flat_map(|hunk| hunk.lines.iter())
            .filter(|line| match self.side {
                Side::Old => line.old_no.is_some(),
                Side::New => line.new_no.is_some(),
            })
            .collect();
        for number in self.start..=self.end {
            let exists = lines.iter().any(|line| match self.side {
                Side::Old => line.old_no == Some(number),
                Side::New => line.new_no == Some(number),
            });
            if !exists {
                return AnchorState::Outdated;
            }
        }
        let first_text = lines.iter().find_map(|line| match self.side {
            Side::Old if line.old_no == Some(self.start) => Some(&line.text),
            Side::New if line.new_no == Some(self.start) => Some(&line.text),
            _ => None,
        });
        if first_text.is_some_and(|text| text.as_str() == self.excerpt.as_str()) {
            AnchorState::Valid
        } else {
            AnchorState::Outdated
        }
    }
}
