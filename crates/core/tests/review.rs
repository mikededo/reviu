use std::collections::BTreeMap;

use reviu_core::domain::diff::{Diff, FileDiff, FileStatus, Hunk, Line, LineKind};
use reviu_core::domain::review::{
    Anchor, AnchorState, Comment, FeedbackThread, GuideRequest, ReviewMark, ReviewStatus,
    SentComment, Side, StopMark, Target, WorkspaceReview,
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

#[test]
fn sent_comments_round_trip_and_empty_fields_stay_out_of_json() {
    let empty = WorkspaceReview::default();
    let json = serde_json::to_string(&empty).unwrap();
    assert!(!json.contains("sent_comments"));
    assert!(!json.contains("last_mark"));

    let legacy: WorkspaceReview = serde_json::from_str(
        r#"{"reviewed_at":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","hidden":true}"#,
    )
    .unwrap();
    assert_eq!(
        legacy.reviewed_at,
        Some(commit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"))
    );
    assert!(legacy.sent_comments.is_empty());
    assert_eq!(legacy.last_mark, None);
    let json = serde_json::to_string(&legacy).unwrap();
    assert!(!json.contains("sent_comments"));
    assert!(!json.contains("last_mark"));

    let review = WorkspaceReview {
        reviewed_at: Some(commit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")),
        feedback_sent_at: Some(commit("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")),
        last_mark: Some(ReviewMark::Feedback),
        sent_comments: vec![SentComment {
            id: "0123456789ab".into(),
            comment: Comment {
                id: "c1".into(),
                target: Target::File(RepoPath::new("src/a.rs")),
                body: "Revisa esto".into(),
                made_at: commit("cccccccccccccccccccccccccccccccccccccccc"),
            },
            head: commit("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
            thread: "thread-1".into(),
        }],
        ..WorkspaceReview::default()
    };
    let json = serde_json::to_string(&review).unwrap();
    assert!(json.contains("sent_comments"));
    assert!(json.contains("last_mark"));
    let parsed: WorkspaceReview = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, review);
}

#[test]
fn since_base_uses_a_usable_mark_and_the_later_one_when_two_exist() {
    let reviewed = commit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let feedback = commit("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    let dirty = commit("worktree:abcdef0123456789abcdef0123456789abcdef01:1234567890abcdef");

    let none = WorkspaceReview::default();
    assert_eq!(none.since_base(), None);

    let only_reviewed = WorkspaceReview {
        reviewed_at: Some(reviewed.clone()),
        ..WorkspaceReview::default()
    };
    assert_eq!(
        only_reviewed.since_base(),
        Some((reviewed.clone(), ReviewMark::Reviewed))
    );

    let only_feedback = WorkspaceReview {
        feedback_sent_at: Some(feedback.clone()),
        ..WorkspaceReview::default()
    };
    assert_eq!(
        only_feedback.since_base(),
        Some((feedback.clone(), ReviewMark::Feedback))
    );

    let old_both = WorkspaceReview {
        reviewed_at: Some(reviewed.clone()),
        feedback_sent_at: Some(feedback.clone()),
        ..WorkspaceReview::default()
    };
    assert_eq!(
        old_both.since_base(),
        Some((reviewed.clone(), ReviewMark::Reviewed)),
        "old files without an order prefer the review"
    );

    let mut reviewed_last = WorkspaceReview::default();
    reviewed_last.mark_feedback_sent(
        &feedback,
        &FeedbackThread {
            id: "thread".into(),
            title: "Hilo".into(),
            url: "https://example.test/thread".into(),
            workspace_path: "/repo/a".into(),
        },
    );
    reviewed_last.mark_reviewed(&reviewed);
    assert_eq!(
        reviewed_last.since_base(),
        Some((reviewed.clone(), ReviewMark::Reviewed))
    );

    let mut feedback_last = WorkspaceReview::default();
    feedback_last.mark_reviewed(&reviewed);
    feedback_last.mark_feedback_sent(
        &feedback,
        &FeedbackThread {
            id: "thread".into(),
            title: "Hilo".into(),
            url: "https://example.test/thread".into(),
            workspace_path: "/repo/a".into(),
        },
    );
    assert_eq!(
        feedback_last.since_base(),
        Some((feedback.clone(), ReviewMark::Feedback))
    );

    let dirty_review = WorkspaceReview {
        reviewed_at: Some(dirty.clone()),
        feedback_sent_at: Some(feedback.clone()),
        last_mark: Some(ReviewMark::Reviewed),
        ..WorkspaceReview::default()
    };
    assert_eq!(
        dirty_review.since_base(),
        Some((feedback.clone(), ReviewMark::Feedback)),
        "a worktree head is not a commit"
    );

    let dirty_feedback = WorkspaceReview {
        reviewed_at: Some(reviewed.clone()),
        feedback_sent_at: Some(dirty.clone()),
        last_mark: Some(ReviewMark::Feedback),
        ..WorkspaceReview::default()
    };
    assert_eq!(
        dirty_feedback.since_base(),
        Some((reviewed.clone(), ReviewMark::Reviewed))
    );

    let both_dirty = WorkspaceReview {
        reviewed_at: Some(dirty.clone()),
        feedback_sent_at: Some(dirty),
        ..WorkspaceReview::default()
    };
    assert_eq!(both_dirty.since_base(), None);
}

#[test]
fn sent_identity_distinguishes_each_delivery_field() {
    use reviu_core::domain::review::sent_comment_id;

    let file = Target::File(RepoPath::new("src/a.rs"));
    let other_file = Target::File(RepoPath::new("src/b.rs"));
    let head = commit("one");
    let other_head = commit("two");
    let original = sent_comment_id("draft", &file, "Body", &head);
    assert_eq!(sent_comment_id("draft", &file, "Body", &head), original);
    for (id, target, body, sent_head) in [
        ("other", &file, "Body", &head),
        ("draft", &other_file, "Body", &head),
        ("draft", &file, "Edit", &head),
        ("draft", &file, "Body", &other_head),
        ("draft", &file, "Bod", &commit("yone")),
    ] {
        assert_ne!(sent_comment_id(id, target, body, sent_head), original);
    }
}

#[test]
fn resolving_sent_comments_removes_only_the_named_ids() {
    let mut review = WorkspaceReview {
        sent_comments: ["a", "b", "c"]
            .into_iter()
            .map(|id| SentComment {
                id: format!("sent-{id}"),
                comment: Comment {
                    id: id.into(),
                    target: Target::File(RepoPath::new("src/a.rs")),
                    body: id.into(),
                    made_at: commit("head"),
                },
                head: commit("head"),
                thread: "thread".into(),
            })
            .collect(),
        ..WorkspaceReview::default()
    };
    review.resolve_sent_comments(&["sent-b".into()]);
    assert_eq!(
        review
            .sent_comments
            .iter()
            .map(|sent| sent.id.as_str())
            .collect::<Vec<_>>(),
        ["sent-a", "sent-c"]
    );
    review.resolve_sent_comments(&["sent-a".into(), "sent-c".into()]);
    assert!(review.sent_comments.is_empty());
}
