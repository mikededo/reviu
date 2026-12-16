use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::guide::{
    ChangeKind, Guide, GuideProblem, GuideResponse, ItemDetail, Risk, SectionKind,
};
use reviu_core::domain::review::Side;
use reviu_core::domain::workspace::{CommitId, DiffRange};

const EXAMPLE: &str = r#"
{
  "schema": 1,
  "workspace": "session-bridge-removal",
  "source": { "base": "55288dad2665abcd", "head": "d0e4e9949159abcd", "thread_id": null, "generated_at": "2026-12-15T20:10:00Z" },
  "kind": "cleanup",
  "intent": "Remove the old session bridge now that every client reads the session from the API.",
  "approach": "Deleted the bridge and its cookie. Callers now use `getSession()`.",
  "sections": [
    {
      "kind": "removals",
      "title": "Removed, and what depended on it",
      "body": null,
      "items": [
        {
          "id": "bridge-cookie",
          "title": "`session_bridge` cookie is no longer set",
          "body": "Sessions opened before this change keep the old cookie until it expires.",
          "anchors": [
            { "path": "apps/api/src/session.ts", "side": "old", "start": 41, "end": 58, "excerpt": "export function setBridgeCookie(res: Response) {" }
          ],
          "detail": { "type": "removal", "impact": "The mobile app read this cookie until 3.2.", "check": "Log in on a 3.1 build." }
        }
      ]
    },
    {
      "kind": "decisions",
      "title": "Decisions",
      "body": null,
      "items": [
        {
          "id": "no-migration",
          "title": "No migration for open sessions",
          "body": "Old cookies expire by themselves in two days.",
          "anchors": [],
          "detail": {
            "type": "decision",
            "why": "A migration would touch auth for a two-day window.",
            "alternatives": [ { "option": "Rewrite cookies on the next request", "rejected_because": "Adds a write path to every request." } ],
            "risk": "medium"
          }
        }
      ]
    }
  ]
}
"#;

fn example_guide() -> Guide {
    Guide::from_json(EXAMPLE).unwrap()
}

fn session_diff() -> Diff {
    let mut patch = String::from(
        "diff --git a/apps/api/src/session.ts b/apps/api/src/session.ts
--- a/apps/api/src/session.ts
+++ b/apps/api/src/session.ts
@@ -41,18 +41,18 @@
",
    );
    for line_no in 41..=58 {
        if line_no == 41 {
            patch.push_str(" export function setBridgeCookie(res: Response) {\n");
        } else {
            patch.push_str(&format!(" line {line_no}\n"));
        }
    }
    let files = parse_git_patch(&patch).unwrap();
    Diff {
        range: DiffRange {
            base: CommitId::new("55288dad2665abcd"),
            head: CommitId::new("d0e4e9949159abcd"),
        },
        files,
    }
}

#[test]
fn parses_and_validates_the_documented_example() {
    let guide = example_guide();
    assert_eq!(guide.schema, 1);
    assert_eq!(guide.workspace, "session-bridge-removal");
    assert_eq!(guide.kind, ChangeKind::Cleanup);
    assert_eq!(guide.sections.len(), 2);
    assert_eq!(guide.sections[0].kind, SectionKind::Removals);
    assert_eq!(guide.sections[0].items[0].id, "bridge-cookie");
    assert_eq!(guide.sections[0].items[0].anchors[0].side, Side::Old);
    assert!(matches!(
        guide.sections[0].items[0].detail,
        ItemDetail::Removal { .. }
    ));
    assert!(matches!(
        guide.sections[1].items[0].detail,
        ItemDetail::Decision {
            risk: Risk::Medium,
            ..
        }
    ));
    assert!(guide.validate(None).is_empty());
    assert!(guide.validate(Some(&session_diff())).is_empty());
    let serialized = serde_json::to_string(&guide).unwrap();
    assert_eq!(Guide::from_json(&serialized).unwrap(), guide);
}

#[test]
fn detects_a_stale_guide_for_both_range_endpoints() {
    let guide = example_guide();
    let current = DiffRange {
        base: CommitId::new("55288dad2665abcd"),
        head: CommitId::new("d0e4e9949159abcd"),
    };
    assert!(!guide.is_stale_for(&current));
    assert!(guide.is_stale_for(&DiffRange {
        base: CommitId::new("ffffffffffffffff"),
        head: CommitId::new("d0e4e9949159abcd"),
    }));
    assert!(guide.is_stale_for(&DiffRange {
        base: CommitId::new("55288dad2665abcd"),
        head: CommitId::new("ffffffffffffffff"),
    }));
}

#[test]
fn serializes_guide_enums_and_responses_as_documented() {
    assert_eq!(
        serde_json::to_string(&SectionKind::OutOfScope).unwrap(),
        r#""out_of_scope""#
    );
    assert_eq!(serde_json::to_string(&ChangeKind::Ui).unwrap(), r#""ui""#);
    assert_eq!(serde_json::to_string(&Risk::High).unwrap(), r#""high""#);
    assert_eq!(
        serde_json::to_string(&ItemDetail::Note).unwrap(),
        r#"{"type":"note"}"#
    );
    assert_eq!(
        serde_json::to_string(&GuideResponse::Ok).unwrap(),
        r#"{"type":"ok"}"#
    );
    assert_eq!(
        serde_json::to_string(&GuideResponse::Comment("hello".to_string())).unwrap(),
        r#"{"type":"comment","text":"hello"}"#
    );
    assert_eq!(
        serde_json::to_string(&GuideResponse::Question("why?".to_string())).unwrap(),
        r#"{"type":"question","text":"why?"}"#
    );
    let parsed: GuideResponse =
        serde_json::from_str(r#"{"type":"question","text":"why?"}"#).unwrap();
    assert_eq!(parsed, GuideResponse::Question("why?".to_string()));
    let parsed: GuideResponse = serde_json::from_str(r#"{"type":"ok"}"#).unwrap();
    assert_eq!(parsed, GuideResponse::Ok);
}

#[test]
fn rejects_unknown_fields() {
    let top_level = r#"
    {
      "schema": 1,
      "workspace": "w",
      "source": { "base": "a", "head": "b", "thread_id": null, "generated_at": "2026-01-01T00:00:00Z" },
      "kind": "fix",
      "intent": "i",
      "approach": "a",
      "sections": [],
      "extra": true
    }"#;
    assert!(Guide::from_json(top_level).is_err());

    let detail_unknown = r#"
    {
      "schema": 1,
      "workspace": "w",
      "source": { "base": "a", "head": "b", "thread_id": null, "generated_at": "2026-01-01T00:00:00Z" },
      "kind": "fix",
      "intent": "i",
      "approach": "a",
      "sections": [
        { "kind": "notes", "title": "Notes", "body": null, "items": [
          { "id": "n", "title": "n", "body": "", "anchors": [],
            "detail": { "type": "note", "extra": 1 } }
        ] }
      ]
    }"#;
    assert!(Guide::from_json(detail_unknown).is_err());

    let anchor_unknown = r#"
    {
      "schema": 1,
      "workspace": "w",
      "source": { "base": "a", "head": "b", "thread_id": null, "generated_at": "2026-01-01T00:00:00Z" },
      "kind": "fix",
      "intent": "i",
      "approach": "a",
      "sections": [
        { "kind": "notes", "title": "Notes", "body": null, "items": [
          { "id": "n", "title": "n", "body": "", "anchors": [
            { "path": "a", "side": "new", "start": 1, "end": 1, "excerpt": "x", "extra": 1 }
          ], "detail": { "type": "note" } }
        ] }
      ]
    }"#;
    assert!(Guide::from_json(anchor_unknown).is_err());

    assert!(serde_json::from_str::<GuideResponse>(r#"{"type":"ok","extra":1}"#).is_err());
}

#[test]
fn reports_each_validation_problem() {
    let mut guide = example_guide();
    guide.schema = 2;
    assert!(
        guide
            .validate(None)
            .contains(&GuideProblem::UnsupportedSchema { found: 2 })
    );

    let mut guide = example_guide();
    guide.sections[1].items[0].id = "bridge-cookie".to_string();
    assert!(
        guide
            .validate(None)
            .contains(&GuideProblem::DuplicateItemId {
                id: "bridge-cookie".to_string()
            })
    );

    let mut guide = example_guide();
    guide.sections[0].items[0].id = String::new();
    assert!(guide.validate(None).contains(&GuideProblem::EmptyItemId {
        section: 0,
        item: 0
    }));

    let mut guide = example_guide();
    guide.sections[0].title = String::new();
    assert!(guide.validate(None).contains(&GuideProblem::EmptyTitle {
        section: 0,
        item: None
    }));
    let mut guide = example_guide();
    guide.sections[0].items[0].title = "  ".to_string();
    assert!(guide.validate(None).contains(&GuideProblem::EmptyTitle {
        section: 0,
        item: Some(0)
    }));

    let mut guide = example_guide();
    guide.sections[0].items[0].detail = ItemDetail::Note;
    assert!(
        guide
            .validate(None)
            .contains(&GuideProblem::DetailMismatch {
                id: "bridge-cookie".to_string(),
                section: SectionKind::Removals,
            })
    );

    let guide = example_guide();
    let empty_diff = Diff {
        range: DiffRange {
            base: CommitId::new("a"),
            head: CommitId::new("b"),
        },
        files: Vec::new(),
    };
    let problems = guide.validate(Some(&empty_diff));
    assert!(problems.iter().any(|problem| matches!(
        problem,
        GuideProblem::OutdatedAnchor { item_id, .. } if item_id == "bridge-cookie"
    )));
}
