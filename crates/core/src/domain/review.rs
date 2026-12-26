use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize};

use crate::domain::diff::{Diff, FileDiff, Line, LineKind};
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub following_lines: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_base: Option<CommitId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<RepoPath>,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentComment {
    pub id: String,
    pub comment: Comment,
    pub head: CommitId,
    pub thread: String,
}

pub fn sent_comment_id(draft_id: &str, target: &Target, body: &str, head: &CommitId) -> String {
    let target = serde_json::to_string(target).expect("a comment target is valid JSON");
    let fields = [draft_id, target.as_str(), body, head.as_str()];
    let mut bytes = Vec::new();
    for field in fields {
        bytes.extend_from_slice(&(field.len() as u64).to_be_bytes());
        bytes.extend_from_slice(field.as_bytes());
    }
    format!(
        "{:012x}",
        crate::domain::fnv1a_64(&bytes) & 0xffff_ffff_ffff
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewMark {
    Reviewed,
    Feedback,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopFingerprint {
    pub code: u64,
    pub content: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StopMark {
    Legacy(u64),
    Full(StopFingerprint),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeenChanges {
    pub hash: u64,
    pub lines: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SeenMark {
    Legacy(u64),
    Changed(SeenChanges),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedSinceSeen {
    pub new_lines: Vec<bool>,
    pub new_count: u32,
    pub gone_count: u32,
}

impl ChangedSinceSeen {
    pub fn is_new(&self, changed_index: usize) -> bool {
        self.new_lines.get(changed_index).copied().unwrap_or(true)
    }
}

const MAX_LCS_CELLS: usize = 1_000_000;
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn changed_line_code(line: &Line) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    let prefix = match line.kind {
        LineKind::Added => b'+',
        LineKind::Removed => b'-',
        LineKind::Context => b' ',
    };
    for byte in [prefix]
        .into_iter()
        .chain(line.text.as_bytes().iter().copied())
    {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn changed_line_codes(file: &FileDiff) -> Vec<u32> {
    file.hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind != LineKind::Context)
        .map(changed_line_code)
        .collect()
}

fn encode_codes(codes: &[u32]) -> String {
    let mut out = String::with_capacity(codes.len().saturating_mul(16).div_ceil(3));
    let mut acc: u32 = 0;
    let mut bits = 0;
    for &code in codes {
        for byte in code.to_be_bytes() {
            acc = (acc << 8) | u32::from(byte);
            bits += 8;
            while bits >= 6 {
                bits -= 6;
                out.push(BASE64[((acc >> bits) & 0x3f) as usize] as char);
            }
        }
    }
    if bits > 0 {
        out.push(BASE64[((acc << (6 - bits)) & 0x3f) as usize] as char);
    }
    out
}

fn decode_base64_char(ch: char) -> Option<u32> {
    match ch {
        'A'..='Z' => Some(ch as u32 - 'A' as u32),
        'a'..='z' => Some(ch as u32 - 'a' as u32 + 26),
        '0'..='9' => Some(ch as u32 - '0' as u32 + 52),
        '-' => Some(62),
        '_' => Some(63),
        _ => None,
    }
}

fn decode_codes(text: &str) -> Option<Vec<u32>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for ch in text.chars() {
        acc = (acc << 6) | decode_base64_char(ch)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push(((acc >> bits) & 0xff) as u8);
        }
    }
    if bits > 0 && acc & ((1 << bits) - 1) != 0 {
        return None;
    }
    if bits == 6 || bytes.len() % 4 != 0 {
        return None;
    }
    Some(
        bytes
            .chunks_exact(4)
            .map(|chunk| u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect(),
    )
}

/// Marks which current changed lines are new since `recorded` was seen, and
/// how many recorded lines disappeared. A large unmatched middle is all new.
pub fn compare_changed_lines(recorded: &[u32], current: &[u32]) -> ChangedSinceSeen {
    let mut prefix = 0;
    while prefix < recorded.len() && prefix < current.len() && recorded[prefix] == current[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < recorded.len() - prefix
        && suffix < current.len() - prefix
        && recorded[recorded.len() - 1 - suffix] == current[current.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_mid = &recorded[prefix..recorded.len() - suffix];
    let new_mid = &current[prefix..current.len() - suffix];
    let mut new_lines = vec![false; current.len()];
    let mut matched_mid = 0usize;
    if !old_mid.is_empty() && !new_mid.is_empty() {
        let n = old_mid.len();
        let m = new_mid.len();
        if n.saturating_mul(m) <= MAX_LCS_CELLS {
            let mut dp = vec![0u32; (n + 1) * (m + 1)];
            for i in 1..=n {
                for j in 1..=m {
                    let index = i * (m + 1) + j;
                    dp[index] = if old_mid[i - 1] == new_mid[j - 1] {
                        dp[(i - 1) * (m + 1) + (j - 1)] + 1
                    } else {
                        dp[(i - 1) * (m + 1) + j].max(dp[i * (m + 1) + (j - 1)])
                    };
                }
            }
            matched_mid = dp[n * (m + 1) + m] as usize;
            for item in &mut new_lines[prefix..prefix + m] {
                *item = true;
            }
            let mut i = n;
            let mut j = m;
            while i > 0 && j > 0 {
                if old_mid[i - 1] == new_mid[j - 1] {
                    new_lines[prefix + j - 1] = false;
                    i -= 1;
                    j -= 1;
                } else if dp[(i - 1) * (m + 1) + j] >= dp[i * (m + 1) + (j - 1)] {
                    i -= 1;
                } else {
                    j -= 1;
                }
            }
        } else {
            new_lines[prefix..prefix + m].fill(true);
        }
    } else if old_mid.is_empty() {
        new_lines[prefix..prefix + new_mid.len()].fill(true);
    }
    let matched = prefix + matched_mid + suffix;
    let new_count = (current.len() - matched.min(current.len())) as u32;
    let gone_count = recorded.len().saturating_sub(matched) as u32;
    ChangedSinceSeen {
        new_lines,
        new_count,
        gone_count,
    }
}

impl SeenMark {
    pub fn is_seen(&self, file: &FileDiff) -> bool {
        match self {
            Self::Legacy(fingerprint) => *fingerprint == file.fingerprint,
            Self::Changed(changes) => changes.hash == file.content_fingerprint,
        }
    }

    pub fn of(file: &FileDiff) -> Self {
        Self::Changed(SeenChanges {
            hash: file.content_fingerprint,
            lines: encode_codes(&changed_line_codes(file)),
        })
    }

    pub fn changed_since_seen(&self, file: &FileDiff) -> Option<ChangedSinceSeen> {
        let Self::Changed(changes) = self else {
            return None;
        };
        if changes.hash == file.content_fingerprint {
            return None;
        }
        let recorded = decode_codes(&changes.lines)?;
        Some(compare_changed_lines(&recorded, &changed_line_codes(file)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct WorkspaceReview {
    pub reviewed_at: Option<CommitId>,
    pub feedback_sent_at: Option<CommitId>,
    pub feedback_thread: Option<FeedbackThread>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_mark: Option<ReviewMark>,
    pub hidden: bool,
    pub seen: BTreeMap<RepoPath, SeenMark>,
    pub drafts: Vec<Comment>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sent_comments: Vec<SentComment>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub read_stops: BTreeMap<String, StopMark>,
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
    last_mark: Option<ReviewMark>,
    hidden: bool,
    seen: BTreeMap<RepoPath, SeenMark>,
    drafts: Vec<Comment>,
    sent_comments: Vec<SentComment>,
    #[serde(rename = "guide_responses")]
    _guide_responses: Option<IgnoredAny>,
    read_stops: BTreeMap<String, StopMark>,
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
            last_mark: json.last_mark,
            hidden: json.hidden,
            seen: json.seen,
            drafts: json.drafts,
            sent_comments: json.sent_comments,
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
        self.seen
            .get(&file.path)
            .is_some_and(|mark| mark.is_seen(file))
    }

    pub fn changed_since_seen(&self, file: &FileDiff) -> Option<ChangedSinceSeen> {
        let mark = self.seen.get(&file.path)?;
        if mark.is_seen(file) {
            return None;
        }
        mark.changed_since_seen(file)
    }

    pub fn mark_seen(&mut self, file: &FileDiff) {
        self.seen.insert(file.path.clone(), SeenMark::of(file));
    }

    pub fn unmark_seen(&mut self, path: &RepoPath) {
        self.seen.remove(path);
    }

    pub fn is_stop_read(&self, id: &str, fingerprint: StopMark) -> bool {
        match (self.read_stops.get(id), fingerprint) {
            (Some(StopMark::Legacy(saved)), StopMark::Full(current)) => *saved == current.code,
            (saved, current) => saved == Some(&current),
        }
    }

    pub fn mark_stop_read(&mut self, id: &str, fingerprint: StopMark) {
        self.read_stops.insert(id.to_string(), fingerprint);
    }

    pub fn unmark_stop_read(&mut self, id: &str) {
        self.read_stops.remove(id);
    }

    pub fn marked_reviewed_at(&mut self, head: Option<CommitId>) {
        if let Some(head) = head {
            self.mark_reviewed(&head);
        } else {
            self.unmark_reviewed();
        }
    }

    pub fn mark_reviewed(&mut self, head: &CommitId) {
        self.reviewed_at = Some(head.clone());
        self.last_mark = Some(ReviewMark::Reviewed);
    }

    pub fn unmark_reviewed(&mut self) {
        self.reviewed_at = None;
        if self.last_mark == Some(ReviewMark::Reviewed) {
            self.last_mark = None;
        }
    }

    pub fn mark_feedback_sent(&mut self, head: &CommitId, thread: &FeedbackThread) {
        self.feedback_sent_at = Some(head.clone());
        self.feedback_thread = Some(thread.clone());
        self.last_mark = Some(ReviewMark::Feedback);
    }

    pub fn resolve_sent_comments(&mut self, ids: &[String]) {
        self.sent_comments
            .retain(|sent| !ids.iter().any(|id| id == &sent.id));
    }

    pub fn since_base(&self) -> Option<(CommitId, ReviewMark)> {
        let reviewed = self
            .reviewed_at
            .as_ref()
            .filter(|id| id.is_full_object_id());
        let feedback = self
            .feedback_sent_at
            .as_ref()
            .filter(|id| id.is_full_object_id());
        match (reviewed, feedback) {
            (Some(reviewed), None) => Some((reviewed.clone(), ReviewMark::Reviewed)),
            (None, Some(feedback)) => Some((feedback.clone(), ReviewMark::Feedback)),
            (Some(reviewed), Some(feedback)) => {
                if self.last_mark == Some(ReviewMark::Feedback) {
                    Some((feedback.clone(), ReviewMark::Feedback))
                } else {
                    // Reviews written before last_mark existed have no order: prefer the review.
                    Some((reviewed.clone(), ReviewMark::Reviewed))
                }
            }
            (None, None) => None,
        }
    }
}

impl Anchor {
    pub fn state(&self, diff: &Diff) -> AnchorState {
        let file = diff.files.iter().find(|file| file.path == self.path);
        file_lines(file)
            .state(self)
            .unwrap_or(AnchorState::Outdated)
    }
}

pub(crate) struct FileLines<'a> {
    old: BTreeMap<u32, &'a str>,
    new: BTreeMap<u32, &'a str>,
}

pub(crate) fn file_lines(file: Option<&FileDiff>) -> FileLines<'_> {
    let mut lines = FileLines {
        old: BTreeMap::new(),
        new: BTreeMap::new(),
    };
    let Some(file) = file else {
        return lines;
    };
    for hunk in &file.hunks {
        for line in &hunk.lines {
            if let Some(number) = line.old_no {
                lines.old.entry(number).or_insert(line.text.as_str());
            }
            if let Some(number) = line.new_no {
                lines.new.entry(number).or_insert(line.text.as_str());
            }
        }
    }
    lines
}

impl<'a> FileLines<'a> {
    pub(crate) fn on(&self, side: Side) -> &BTreeMap<u32, &'a str> {
        match side {
            Side::Old => &self.old,
            Side::New => &self.new,
        }
    }

    pub(crate) fn state(&self, anchor: &Anchor) -> Option<AnchorState> {
        if anchor.start == 0 || anchor.start > anchor.end {
            return Some(AnchorState::Outdated);
        }
        let lines = self.on(anchor.side);
        let following = anchor.end - anchor.start;
        if !anchor.following_lines.is_empty() && anchor.following_lines.len() != following as usize
        {
            return Some(AnchorState::Outdated);
        }
        let mut count = 0;
        for (&number, &text) in lines.range(anchor.start..=anchor.end) {
            let expected = if number == anchor.start {
                Some(&anchor.excerpt)
            } else {
                anchor
                    .following_lines
                    .get((number - anchor.start - 1) as usize)
            };
            if expected.is_some_and(|expected| expected != text) {
                return Some(AnchorState::Outdated);
            }
            count += 1;
        }
        (count == following + 1).then_some(AnchorState::Valid)
    }
}
