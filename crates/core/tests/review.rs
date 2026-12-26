use std::collections::BTreeMap;

use reviu_core::domain::diff::{Diff, FileDiff, FileStatus, Hunk, Line, LineKind};
use reviu_core::domain::review::{
    Anchor, AnchorState, Comment, FeedbackThread, GuideRequest, ReviewMark, ReviewStatus, SeenMark,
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
        content_fingerprint: fingerprint,
        old_mode: None,
        new_mode: None,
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
            content_fingerprint: 7,
            old_mode: None,
            new_mode: None,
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
    seen.insert(RepoPath::new("src/a.rs"), SeenMark::Legacy(9));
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
            reply_to: None,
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
    assert_eq!(review.drafts[0].reply_to, None);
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
                reply_to: None,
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
                    reply_to: None,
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

fn parsed_file(patch: &str) -> FileDiff {
    reviu_core::domain::diff::parse_git_patch(patch)
        .expect("fixture patch parses")
        .into_iter()
        .next()
        .expect("fixture has a file")
}

const BASE_PATCH: &str = "\
diff --git a/src/a.rs b/src/a.rs
index 1111111..2222222 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,3 +1,3 @@ fn main()
 context
-old line
+new line
 tail
";

#[test]
fn a_seen_file_stays_seen_when_a_rebase_shifts_lines_and_index() {
    let before = parsed_file(BASE_PATCH);
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before);
    assert!(review.is_seen(&before));

    let rebased = parsed_file(
        "\
diff --git a/src/a.rs b/src/a.rs
index aaaaaaa..bbbbbbb 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -40,3 +40,3 @@ fn renamed_place()
 context
-old line
+new line
 tail
",
    );
    assert_ne!(before.fingerprint, rebased.fingerprint);
    assert_eq!(before.content_fingerprint, rebased.content_fingerprint);
    assert!(review.is_seen(&rebased));
}

#[test]
fn a_changed_added_line_context_or_mode_unsees_the_file() {
    let before = parsed_file(BASE_PATCH);
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before);

    let added = parsed_file(&BASE_PATCH.replace("+new line", "+newer line"));
    assert!(!review.is_seen(&added));

    let context = parsed_file(&BASE_PATCH.replace(" context", " other context"));
    assert!(!review.is_seen(&context));

    let mode = parsed_file(
        "diff --git a/src/a.rs b/src/a.rs\nold mode 100644\nnew mode 100755\nindex 1111111..2222222\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,3 +1,3 @@ fn main()\n context\n-old line\n+new line\n tail\n",
    );
    assert!(!review.is_seen(&mode));
    assert!(review.changed_since_seen(&mode).is_none());
    let index_mode = parsed_file(&BASE_PATCH.replace("100644", "100755"));
    assert!(!review.is_seen(&index_mode));
    assert!(review.changed_since_seen(&index_mode).is_none());
    assert_ne!(
        before.content_fingerprint, index_mode.content_fingerprint,
        "the trailing index mode stays in the content fingerprint"
    );
}

#[test]
fn changed_file_facts_never_fold_or_count_lines() {
    let before = parsed_file(BASE_PATCH);
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before);
    let renamed = parsed_file(
        "diff --git a/src/a.rs b/src/b.rs\nsimilarity index 90%\nrename from src/a.rs\nrename to src/b.rs\n--- a/src/a.rs\n+++ b/src/b.rs\n@@ -1,3 +1,4 @@ fn main()\n context\n-old line\n+new line\n+another\n tail\n",
    );
    assert!(!review.is_seen(&renamed));
    assert!(review.changed_since_seen(&renamed).is_none());
    let deleted = parsed_file(
        "diff --git a/src/a.rs b/src/a.rs\ndeleted file mode 100644\n--- a/src/a.rs\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-context\n-old line\n-tail\n",
    );
    assert!(review.changed_since_seen(&deleted).is_none());
}

#[test]
fn changing_only_the_rename_source_clears_the_seen_mark() {
    let rename = |from| {
        parsed_file(&format!(
            "diff --git a/{from} b/dest.rs\nsimilarity index 70%\nrename from {from}\nrename to dest.rs\n--- a/{from}\n+++ b/dest.rs\n@@ -1 +1 @@\n-old\n+new\n"
        ))
    };
    let first = rename("first.rs");
    let second = rename("second.rs");
    assert_eq!(first.path, second.path);
    assert_eq!(first.hunks, second.hunks);
    let mut review = WorkspaceReview::default();
    review.mark_seen(&first);
    assert!(review.is_seen(&first));
    assert!(!review.is_seen(&second));
    assert!(review.changed_since_seen(&second).is_none());
}

#[test]
fn a_binary_file_keeps_the_full_fingerprint() {
    let first = parsed_file(
        "diff --git a/blob.bin b/blob.bin\nindex 1111111..2222222 100644\nBinary files a/blob.bin and b/blob.bin differ\n",
    );
    let second = parsed_file(
        "diff --git a/blob.bin b/blob.bin\nindex 3333333..4444444 100644\nBinary files a/blob.bin and b/blob.bin differ\n",
    );
    let mut review = WorkspaceReview::default();
    review.mark_seen(&first);
    assert!(review.is_seen(&first));
    assert_eq!(first.content_fingerprint, first.fingerprint);
    assert!(!review.is_seen(&second));
    assert_eq!(second.content_fingerprint, second.fingerprint);
}

#[test]
fn legacy_seen_marks_keep_working_and_round_trip_as_numbers() {
    let file = parsed_file(BASE_PATCH);
    let json = format!(r#"{{"seen":{{"src/a.rs":{}}}}}"#, file.fingerprint);
    let review: WorkspaceReview = serde_json::from_str(&json).expect("legacy review loads");
    assert!(review.is_seen(&file));

    let rebased = parsed_file(&BASE_PATCH.replace("1111111", "9999999"));
    assert!(
        !review.is_seen(&rebased),
        "legacy compares the full fingerprint"
    );

    let written = serde_json::to_string(&review).expect("review serializes");
    assert!(written.contains(&format!(":{}", file.fingerprint)));
    let parsed: WorkspaceReview = serde_json::from_str(&written).expect("review reloads");
    assert_eq!(parsed, review);
}

#[test]
fn a_new_seen_mark_round_trips_without_storing_line_text() {
    let file = parsed_file(BASE_PATCH);
    let mut review = WorkspaceReview::default();
    review.mark_seen(&file);
    let mark = review.seen.get(&RepoPath::new("src/a.rs")).expect("mark");
    let json = serde_json::to_string(mark).expect("mark serializes");
    assert!(!json.contains("old line"));
    assert!(!json.contains("new line"));
    assert!(!json.contains("context"));
    let parsed: SeenMark = serde_json::from_str(&json).expect("mark parses");
    assert_eq!(&parsed, mark);
    assert_eq!(parsed, SeenMark::of(&file));
}

fn added_file_patch(lines: &[String]) -> String {
    let mut patch = format!(
        "diff --git a/src/a.rs b/src/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/a.rs\n@@ -0,0 +1,{} @@\n",
        lines.len()
    );
    for line in lines {
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    patch
}

fn changed_lines(before: &[&str], after: &[&str]) -> reviu_core::domain::review::ChangedSinceSeen {
    let before = parsed_file(&added_file_patch(
        &before.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
    ));
    let after = parsed_file(&added_file_patch(
        &after.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
    ));
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before);
    review.changed_since_seen(&after).expect("changed mark")
}

#[test]
fn changed_line_matching_keeps_repeated_lines_honest() {
    let repeated = changed_lines(&["a", "}", "}", "b"], &["a", "}", "}", "}", "}", "b"]);
    assert_eq!(repeated.new_count, 2);
    assert_eq!(repeated.gone_count, 0);
    assert_eq!(
        repeated.new_lines,
        vec![false, false, false, true, true, false]
    );

    let block = changed_lines(&["1", "2", "3"], &["1", "9", "9", "9", "2", "3"]);
    assert_eq!(block.new_count, 3);
    assert_eq!(block.new_lines, vec![false, true, true, true, false, false]);
    assert_eq!(block.gone_count, 0);

    let removed = changed_lines(&["1", "2", "3", "4"], &["1", "4"]);
    assert_eq!(removed.new_count, 0);
    assert_eq!(removed.gone_count, 2);
    assert_eq!(removed.new_lines, vec![false, false]);

    let changed = changed_lines(&["1", "2", "3"], &["1", "7", "3"]);
    assert_eq!(changed.new_count, 1);
    assert_eq!(changed.gone_count, 1);
}

#[test]
fn changed_line_matching_handles_moved_blocks_in_order() {
    let moved = changed_lines(&["a", "b", "c", "d"], &["c", "d", "a", "b"]);
    assert_eq!(moved.new_count, 2);
    assert_eq!(moved.gone_count, 2);
    assert_eq!(moved.new_lines.iter().filter(|&&line| line).count(), 2);
}

#[test]
fn changed_line_matching_falls_back_to_the_unmatched_middle_when_large() {
    let old: Vec<String> = (0..1_001).map(|value| format!("old {value}")).collect();
    let new: Vec<String> = (0..1_001).map(|value| format!("new {value}")).collect();
    let before = parsed_file(&added_file_patch(&old));
    let after = parsed_file(&added_file_patch(&new));
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before);
    let changed = review.changed_since_seen(&after).expect("changed mark");
    assert_eq!(changed.new_count, 1_001);
    assert_eq!(changed.gone_count, 1_001);
    assert!(changed.new_lines.iter().all(|&line| line));
}

#[test]
fn an_unmatched_context_line_is_marked_new_without_counting_as_a_changed_line() {
    let before = parsed_file(BASE_PATCH);
    let after = parsed_file(&BASE_PATCH.replace(" context", " other context"));
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before);
    let changed = review.changed_since_seen(&after).expect("changed mark");
    assert_eq!(changed.new_count, 0);
    assert_eq!(changed.gone_count, 0);
    assert_eq!(changed.new_lines, vec![true, false, false, false]);
}

#[test]
fn context_lines_and_missing_newline_flags_are_part_of_the_record() {
    let before = parsed_file(BASE_PATCH);
    let after = parsed_file(&BASE_PATCH.replace(" context", " other context"));
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before);
    let changed = review.changed_since_seen(&after).expect("changed mark");
    assert!(changed.new_lines[0]);
    let without_flag = parsed_file(
        "diff --git a/src/a.rs b/src/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/a.rs\n@@ -0,0 +1 @@\n+a\n\\ No newline at end of file\n",
    );
    let with_flag = parsed_file(
        "diff --git a/src/a.rs b/src/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/a.rs\n@@ -0,0 +1 @@\n+a\n",
    );
    assert_ne!(
        with_flag.content_fingerprint,
        without_flag.content_fingerprint
    );
    let mut review = WorkspaceReview::default();
    review.mark_seen(&with_flag);
    assert!(!review.is_seen(&without_flag));
}

#[test]
fn a_seen_mark_can_report_what_changed_since_it_was_seen() {
    let before = parsed_file(BASE_PATCH);
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before);
    let after = parsed_file(
        &BASE_PATCH
            .replace("@@ -1,3 +1,3 @@", "@@ -1,3 +1,4 @@")
            .replace("+new line", "+new line\n+another line"),
    );
    let changed = review.changed_since_seen(&after).expect("changed mark");
    assert_eq!(changed.new_count, 1);
    assert_eq!(changed.gone_count, 0);
    assert!(review.was_seen_and_changed(&after));
    assert!(review.changed_since_seen(&before).is_none());
}

#[test]
fn outside_marks_never_touch_the_task_record() {
    let file = parsed_file(BASE_PATCH);
    let path = RepoPath::new("src/a.rs");
    let mut review = WorkspaceReview::default();
    review.mark_seen_outside(&file);
    assert!(review.is_seen_outside(&file));
    assert!(!review.is_seen(&file));
    assert!(review.seen.is_empty());
    assert_eq!(
        review.seen_outside.get(&path),
        Some(&file.content_fingerprint)
    );

    review.mark_seen(&file);
    review.unmark_seen_outside(&file);
    assert!(!review.is_seen_outside(&file));
    assert!(!review.seen.contains_key(&path));
    assert!(!review.seen_outside.contains_key(&path));

    let other = parsed_file(&BASE_PATCH.replace("+new line", "+other line"));
    review.mark_seen(&other);
    review.mark_seen_outside(&file);
    review.unmark_seen_outside(&file);
    assert!(review.seen.contains_key(&path));
    assert!(!review.seen_outside.contains_key(&path));
}

#[test]
fn outside_seen_accepts_a_matching_task_mark_or_legacy_mark() {
    let file = parsed_file(BASE_PATCH);
    let path = RepoPath::new("src/a.rs");
    let mut review = WorkspaceReview::default();
    review.mark_seen(&file);
    assert!(review.is_seen_outside(&file));

    let other = parsed_file(&BASE_PATCH.replace("+new line", "+other line"));
    assert!(!review.is_seen_outside(&other));

    let legacy = parsed_file(BASE_PATCH);
    let mut review = WorkspaceReview::default();
    review
        .seen
        .insert(path, SeenMark::Legacy(legacy.fingerprint));
    assert!(review.is_seen_outside(&legacy));
    let rebased = parsed_file(&BASE_PATCH.replace("1111111", "9999999"));
    assert!(!review.is_seen_outside(&rebased));
}

#[test]
fn outside_marks_round_trip_and_disappear_when_empty() {
    let file = parsed_file(BASE_PATCH);
    let empty = serde_json::to_string(&WorkspaceReview::default()).unwrap();
    assert!(!empty.contains("seen_outside"));
    let mut review = WorkspaceReview::default();
    review.mark_seen_outside(&file);
    let json = serde_json::to_string(&review).unwrap();
    assert!(json.contains("seen_outside"));
    let parsed: WorkspaceReview = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, review);
}

#[test]
fn an_inserted_block_of_repeated_braces_is_new_since_seen() {
    let before = parsed_file(&added_file_patch(&["a", "}", "}", "b"].map(String::from)));
    let after = parsed_file(&added_file_patch(
        &["a", "}", "}", "}", "}", "b"].map(String::from),
    ));
    let mut review = WorkspaceReview::default();
    review.mark_seen(&before);
    let changed = review.changed_since_seen(&after).expect("changed mark");
    assert_eq!(changed.new_count, 2);
    assert_eq!(changed.gone_count, 0);
    assert_eq!(
        changed.new_lines,
        vec![false, false, false, true, true, false]
    );
}

#[test]
fn reply_to_round_trips_and_stays_out_of_json_when_absent() {
    let mut review = WorkspaceReview {
        drafts: vec![Comment {
            id: "reply".into(),
            target: Target::File(RepoPath::new("src/a.rs")),
            body: "Respuesta".into(),
            reply_to: None,
            made_at: commit("head"),
        }],
        ..WorkspaceReview::default()
    };
    let plain = serde_json::to_string(&review).unwrap();
    assert!(!plain.contains("reply_to"));

    review.drafts[0].reply_to = Some("sent-1".into());
    let json = serde_json::to_string(&review).unwrap();
    assert!(json.contains("\"reply_to\":\"sent-1\""));
    let parsed: WorkspaceReview = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, review);
}
