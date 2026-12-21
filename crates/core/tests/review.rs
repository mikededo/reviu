use std::collections::BTreeMap;

use reviu_core::domain::diff::{Diff, FileDiff, FileStatus, Hunk, Line, LineKind};
use reviu_core::domain::review::{
    Anchor, AnchorState, Comment, GuideRequest, ReviewStatus, Side, StopMark, Target,
    WorkspaceReview,
};
use reviu_core::domain::workspace::{CommitId, DiffRange, RepoPath};

fn commit(id: &str) -> CommitId {
    CommitId::new(id)
}

fn file(path: &str, fingerprint: u64) -> FileDiff {
    FileDiff {
        path: RepoPath::new(path),
        old_path: None,
        status: FileStatus::Modified,
        binary: false,
        hunks: Vec::new(),
        additions: 0,
        deletions: 0,
        fingerprint,
    }
}

fn sample_diff() -> Diff {
    Diff {
        range: DiffRange {
            base: commit("base"),
            head: commit("head"),
        },
        files: vec![FileDiff {
            path: RepoPath::new("src/a.rs"),
            old_path: None,
            status: FileStatus::Modified,
            binary: false,
            additions: 1,
            deletions: 1,
            fingerprint: 7,
            hunks: vec![
                Hunk {
                    old_start: 1,
                    old_len: 3,
                    new_start: 1,
                    new_len: 3,
                    heading: String::new(),
                    lines: vec![
                        Line {
                            kind: LineKind::Context,
                            old_no: Some(1),
                            new_no: Some(1),
                            text: "line1".to_string().into(),
                            no_newline: false,
                        },
                        Line {
                            kind: LineKind::Removed,
                            old_no: Some(2),
                            new_no: None,
                            text: "old2".to_string().into(),
                            no_newline: false,
                        },
                        Line {
                            kind: LineKind::Added,
                            old_no: None,
                            new_no: Some(2),
                            text: "new2".to_string().into(),
                            no_newline: false,
                        },
                        Line {
                            kind: LineKind::Context,
                            old_no: Some(3),
                            new_no: Some(3),
                            text: "line3".to_string().into(),
                            no_newline: false,
                        },
                    ],
                },
                Hunk {
                    old_start: 10,
                    old_len: 1,
                    new_start: 10,
                    new_len: 1,
                    heading: String::new(),
                    lines: vec![Line {
                        kind: LineKind::Context,
                        old_no: Some(10),
                        new_no: Some(10),
                        text: "line10".to_string().into(),
                        no_newline: false,
                    }],
                },
            ],
        }],
    }
}

fn anchor(path: &str, side: Side, start: u32, end: u32, excerpt: &str) -> Anchor {
    Anchor {
        path: RepoPath::new(path),
        side,
        start,
        end,
        excerpt: excerpt.to_string(),
        following_lines: Vec::new(),
        context_base: None,
        old_path: None,
    }
}

#[test]
fn computes_review_status_from_head_and_timestamps() {
    let head = commit("head");
    let other = commit("other");

    let review = WorkspaceReview::default();
    assert_eq!(review.status(&head), ReviewStatus::Unreviewed);

    let review = WorkspaceReview {
        reviewed_at: Some(other.clone()),
        ..WorkspaceReview::default()
    };
    assert_eq!(review.status(&head), ReviewStatus::NewChanges);

    let review = WorkspaceReview {
        feedback_sent_at: Some(other.clone()),
        ..WorkspaceReview::default()
    };
    assert_eq!(review.status(&head), ReviewStatus::NewChanges);

    let review = WorkspaceReview {
        feedback_sent_at: Some(head.clone()),
        ..WorkspaceReview::default()
    };
    assert_eq!(review.status(&head), ReviewStatus::FeedbackSent);

    let review = WorkspaceReview {
        reviewed_at: Some(head.clone()),
        ..WorkspaceReview::default()
    };
    assert_eq!(review.status(&head), ReviewStatus::Reviewed);

    let review = WorkspaceReview {
        reviewed_at: Some(head.clone()),
        feedback_sent_at: Some(head.clone()),
        ..WorkspaceReview::default()
    };
    assert_eq!(review.status(&head), ReviewStatus::Reviewed);

    let mut review = WorkspaceReview::default();
    review.mark_reviewed(&head);
    assert_eq!(review.status(&head), ReviewStatus::Reviewed);
    review.unmark_reviewed();
    assert_eq!(review.status(&head), ReviewStatus::Unreviewed);
}

#[test]
fn seen_requires_matching_fingerprint() {
    let original = file("src/a.rs", 42);
    let mut review = WorkspaceReview::default();
    assert!(!review.is_seen(&original));

    review.mark_seen(&original);
    assert!(review.is_seen(&original));

    let changed = file("src/a.rs", 43);
    assert!(!review.is_seen(&changed));

    review.mark_seen(&changed);
    assert!(review.is_seen(&changed));

    review.unmark_seen(&RepoPath::new("src/a.rs"));
    assert!(!review.is_seen(&changed));
}

#[test]
fn anchor_is_valid_when_lines_and_excerpt_match() {
    let diff = sample_diff();
    assert_eq!(
        anchor("src/a.rs", Side::Old, 1, 3, "line1").state(&diff),
        AnchorState::Valid
    );
    assert_eq!(
        anchor("src/a.rs", Side::New, 1, 3, "line1").state(&diff),
        AnchorState::Valid
    );
    assert_eq!(
        anchor("src/a.rs", Side::Old, 2, 2, "old2").state(&diff),
        AnchorState::Valid
    );
    assert_eq!(
        anchor("src/a.rs", Side::New, 2, 2, "new2").state(&diff),
        AnchorState::Valid
    );
    assert_eq!(
        anchor("src/a.rs", Side::Old, 10, 10, "line10").state(&diff),
        AnchorState::Valid
    );
}

#[test]
fn anchor_is_outdated_in_each_invalid_case() {
    let diff = sample_diff();
    assert_eq!(
        anchor("missing.rs", Side::New, 1, 1, "line1").state(&diff),
        AnchorState::Outdated
    );
    assert_eq!(
        anchor("src/a.rs", Side::New, 1, 1, "wrong").state(&diff),
        AnchorState::Outdated
    );
    assert_eq!(
        anchor("src/a.rs", Side::Old, 2, 2, "new2").state(&diff),
        AnchorState::Outdated
    );
    assert_eq!(
        anchor("src/a.rs", Side::Old, 2, 4, "old2").state(&diff),
        AnchorState::Outdated
    );
    assert_eq!(
        anchor("src/a.rs", Side::Old, 3, 10, "line3").state(&diff),
        AnchorState::Outdated
    );
    assert_eq!(
        anchor("src/a.rs", Side::Old, 0, 1, "line1").state(&diff),
        AnchorState::Outdated
    );
    assert_eq!(
        anchor("src/a.rs", Side::Old, 3, 2, "line3").state(&diff),
        AnchorState::Outdated
    );
}

#[test]
fn review_types_round_trip_through_json() {
    let mut seen = BTreeMap::new();
    seen.insert(RepoPath::new("src/a.rs"), 9u64);
    let mut review = WorkspaceReview {
        reviewed_at: Some(commit("abc")),
        hidden: true,
        seen,
        drafts: vec![Comment {
            id: "c1".to_string(),
            target: Target::Guide {
                point: "fecha-de-alta/visual".to_string(),
                title: "La tarjeta decía una fecha equivocada".to_string(),
            },
            body: "check this".to_string(),
            made_at: commit("def"),
        }],
        ..WorkspaceReview::default()
    };
    review.mark_stop_read("fecha-de-alta", StopMark::Legacy(42));
    assert!(review.is_stop_read("fecha-de-alta", StopMark::Legacy(42)));
    assert!(!review.is_stop_read("fecha-de-alta", StopMark::Legacy(41)));
    review.unmark_stop_read("fecha-de-alta");
    assert!(!review.is_stop_read("fecha-de-alta", StopMark::Legacy(42)));
    review.mark_stop_read("fecha-de-alta", StopMark::Legacy(42));

    let json = serde_json::to_string(&review).unwrap();
    let parsed: WorkspaceReview = serde_json::from_str(&json).unwrap();
    assert_eq!(review, parsed);

    let anchor_json = r#"{"path":"src/a.rs","side":"old","start":2,"end":2,"excerpt":"old2"}"#;
    let parsed_anchor: Anchor = serde_json::from_str(anchor_json).unwrap();
    assert_eq!(parsed_anchor.side, Side::Old);

    let unknown_anchor = r#"{"path":"a","side":"old","start":1,"end":1,"excerpt":"x","extra":1}"#;
    assert!(serde_json::from_str::<Anchor>(unknown_anchor).is_err());
}

#[test]
fn review_rejects_unknown_fields_and_defaults_missing_ones() {
    let partial: WorkspaceReview = serde_json::from_str(r#"{"hidden":true}"#).unwrap();
    assert!(partial.hidden);
    assert_eq!(partial.reviewed_at, None);
    assert!(partial.drafts.is_empty());
    assert!(serde_json::from_str::<WorkspaceReview>(r#"{"hidden":true,"draftz":[]}"#).is_err());
}

#[test]
fn legacy_review_json_with_guide_responses_loads_and_is_not_rewritten() {
    let legacy = r#"{
      "reviewed_at": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "hidden": true,
      "seen": { "src/a.rs": 11 },
      "drafts": [
        {
          "id": "c1",
          "target": { "guide": { "point": "fecha", "title": "La fecha" } },
          "body": "Revisa esto",
          "made_at": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
        }
      ],
      "guide_responses": { "old": { "type": "ok" } },
      "note": "nota"
    }"#;
    let review: WorkspaceReview = serde_json::from_str(legacy).unwrap();
    assert_eq!(
        review.reviewed_at,
        Some(commit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"))
    );
    assert!(review.hidden);
    assert_eq!(review.note, "nota");
    assert_eq!(review.read_stops, BTreeMap::new());
    assert_eq!(review.guide_request, None);
    assert_eq!(review.drafts.len(), 1);
    let json = serde_json::to_string(&review).unwrap();
    assert!(!json.contains("guide_responses"));
    assert!(!json.contains("read_stops"));
    assert!(!json.contains("guide_request"));

    let other: WorkspaceReview = serde_json::from_str(r#"{"guide_responses":{}}"#).unwrap();
    assert_eq!(other, WorkspaceReview::default());
    assert!(serde_json::from_str::<WorkspaceReview>(r#"{"draftz":[]}"#).is_err());
}

#[test]
fn guide_request_and_read_stops_round_trip_when_set() {
    let review = WorkspaceReview {
        read_stops: BTreeMap::from([("stop-a".to_string(), StopMark::Legacy(7))]),
        guide_request: Some(GuideRequest {
            thread_id: "thread-1".to_string(),
            thread_title: "Guía".to_string(),
            thread_url: "https://t3.example/thread-1".to_string(),
            previous: Some("2026-01-01T00:00:00Z".to_string()),
        }),
        ..WorkspaceReview::default()
    };
    let json = serde_json::to_string(&review).unwrap();
    assert!(json.contains("read_stops"));
    assert!(json.contains("guide_request"));
    let parsed: WorkspaceReview = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, review);
}
