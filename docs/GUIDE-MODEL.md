# Guide model

A **Guide** explains one workspace's change at a large scale, so the reviewer can understand it without reading every line: what was done, how, which decisions were taken and why, and where to look first. It is optional and requested from Reviu. An agent in a T3 thread writes it, from the diff and the thread's conversation.

The guide is one JSON file. JSON, not Markdown, because Reviu links every point to code and attaches the reviewer's response to it, and both need stable ids and exact anchors. Text fields hold Markdown.

## Shape

```rust
pub struct Guide {
    pub schema: u32,                 // 1
    pub workspace: String,
    pub source: GuideSource,
    pub kind: ChangeKind,
    pub intent: String,              // md: what the task was meant to achieve, as the agent understood it
    pub approach: String,            // md: how it was solved, in a few sentences
    pub sections: Vec<Section>,      // shown in this order
}
pub struct GuideSource { pub base: CommitId, pub head: CommitId, pub thread_id: Option<String>, pub generated_at: String /* RFC 3339 */ }
pub enum ChangeKind { Feature, Ui, Dx, Cleanup, Fix, Mixed }
pub struct Section { pub kind: SectionKind, pub title: String, pub body: Option<String>, pub items: Vec<Item> }
pub enum SectionKind { Decisions, Patterns, Concerns, Removals, Groups, OutOfScope, Notes }
pub struct Item {
    pub id: String,                  // stable slug, unique in the guide: "cookie-ttl"
    pub title: String,
    pub body: String,                // md
    pub anchors: Vec<Anchor>,        // where it shows in the diff; may be empty
    pub detail: ItemDetail,
}
pub enum ItemDetail {
    Decision { why: String, alternatives: Vec<Alternative>, risk: Risk },
    Pattern  { follows: String },                     // the existing file or symbol whose pattern was reused
    Concern  { question: String, risk: Risk },        // something the agent is unsure about
    Removal  { impact: String, check: String },       // what depended on it, and what to verify
    Group    { files: Vec<RepoPath> },                // files to read together, in this order
    Note,
}
pub struct Alternative { pub option: String, pub rejected_because: String }
pub enum Risk { Low, Medium, High }
pub enum GuideResponse { Ok, Comment(String), Question(String) }
```

`Anchor` is the one from the review domain: `path`, `side`, `start`, `end`, `excerpt`.

## Rules

- **The agent chooses the sections and their order.** `kind` says what the reviewer cares about most, and the order follows it. For `Cleanup`, `Removals` goes right after the summary. For `Ui`, what is seen and the data behind it. For `Dx`, the goal, then what it implies for the rest of the code. Reviu renders the sections as given and does not reorder them.
- **A section kind fixes the detail of its items**: `Decisions` holds `Decision`, `Patterns` holds `Pattern`, `Concerns` holds `Concern`, `Removals` holds `Removal`, `Groups` holds `Group`, `OutOfScope` and `Notes` hold `Note`. Validation rejects a mismatch.
- **Item ids are unique** and stay the same when the guide is regenerated for the same point, so the reviewer's responses survive.
- **Anchors must match the diff** of `source.base..source.head`: the path is in the diff, the lines exist on that side, and `excerpt` equals the first anchored line. Validation reports each anchor that does not.
- **A guide is stale** when either `source.base` or `source.head` differs from the corresponding endpoint of the accepted comparison. Reviu still shows it, says so, and offers to regenerate. Anchors that no longer match are shown as outdated, never moved.
- **Decisions with anchors appear in the Code tab** as annotations on those lines, linking back to the guide.
- **Responses are the reviewer's, not part of the guide.** They are stored in `WorkspaceReview.guide_responses` and sent with the review. `Ok` tells the agent the decision was accepted.
- An empty section is omitted. A guide with no sections is valid: `intent` and `approach` alone are a guide for a small change.

## File and contract with the agent

Path: `GuideStore::path_for(repo, workspace, head)`, outside the reviewed repo. The CLI exposes the contract, so the generating agent needs nothing else:

```sh
reviu guide path  <workspace>     # prints where to write the file for the current head
reviu guide check <file>          # validates schema, ids, details and anchors; exit 0 when valid
```

## Example

```json
{
  "schema": 1,
  "workspace": "session-bridge-removal",
  "source": { "base": "55288dad2665…", "head": "d0e4e9949159…", "thread_id": null, "generated_at": "2026-12-15T20:10:00Z" },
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
```

Serialization: enums are lowercase snake case (`"out_of_scope"`), `ItemDetail` is internally tagged with `type`, `GuideResponse` is `{"type":"ok"}` / `{"type":"comment","text":"…"}` / `{"type":"question","text":"…"}`. Unknown fields are rejected, so a typo does not pass silently.
