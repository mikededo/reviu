# Guide model

A **Guide** explains one workspace's change as a sequence of **Stops**, one idea each, so the reviewer can understand it without reading every line. Scope and reasons are in [PRODUCT.md](PRODUCT.md) and [ADR 0003](adr/0003-guide-is-json-written-on-demand.md). This page is the contract: types, validation, storage and the commands the agent uses.

The agent supplies meaning: words, anchors into the code and the data of each visual. Reviu supplies the rest: it reads the code, lays out diagrams, builds the overview and the list of other files. No markup, styles, colors, coordinates or arbitrary URLs in a guide.

## What the agent writes

The agent writes a **draft** and hands it to `reviu guide save`. Reviu adds `schema` and `source`, so the agent never copies commit ids or dates.

```rust
pub struct GuideDraft {
    pub title: String,               // the whole change in one line: "Tres fallos arreglados"
    pub lead: String,                // one or two sentences
    pub stops: Vec<Stop>,            // 1..=12, in reading order
    pub set_aside: Vec<SetAside>,    // default empty: why a file needs no reading
}
pub struct SetAside { pub path: RepoPath, pub note: String }

pub struct Stop {
    pub id: String,                  // slug, unique in the guide, kept when the guide is updated
    pub area: String,                // the part of the product it touches: "Consulta de deudas"
    pub title: String,               // what was happening or what is new, not the name of the task
    pub lead: String,                // what it means, in plain words
    pub before: Option<String>,      // for the overview; both or neither
    pub after: Option<String>,
    pub visual: Option<Visual>,      // beside the title
    pub context: Option<Context>,    // what the reader must know first; omit when nothing
    pub changes: Vec<Change>,        // the code that matters
    pub decisions: Vec<Decision>,
    pub questions: Vec<Question>,    // what the agent doubts or wants to clarify
    pub tests: Vec<CodeRef>,         // folded, with their label
    pub more: Vec<CodeRef>,          // folded: imports, unchanged code that helps
}
pub struct Context { pub title: String, pub body: String, pub visual: Option<Visual>, pub source: Option<String> }
pub struct Change { pub id: String, pub title: String, pub body: String, pub code: Vec<CodeRef> }
pub struct Decision { pub id: String, pub title: String, pub body: String, pub reason: Option<String> } // None: the reason is unknown, and Reviu says so
pub struct Question { pub id: String, pub title: String, pub body: String }

pub struct CodeRef {
    pub label: String,               // what to look at: "La tarjeta ignora un alta anulada"
    pub path: RepoPath,
    pub side: Side,                  // "old" | "new", default "new"
    pub start: u32, pub end: u32,    // lines on that side, inclusive
    pub excerpt: String,             // text of the first line; catches a wrong line number
}
```

Every `Vec` defaults to empty and every `Option` to none, so a small change needs a small file. Unknown fields are rejected. Text is one or more paragraphs separated by a blank line, with `` `code` `` and `**strong**` as the only markup.

### Visuals

```rust
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Visual {
    Flow { graphs: Vec<FlowGraph> },                       // 1..=2, for example «Antes» and «Ahora»
    Timeline { events: Vec<TimelineEvent> },               // 2..=8, in date order
    Tables { tables: Vec<DbTable>, relations: Vec<DbRelation> }, // 1..=6 tables
    Table { columns: Vec<TableColumn>, rows: Vec<Vec<String>> }, // 2..=5 columns, 1..=12 rows
    Images { items: Vec<GuideImage> },                     // 1..=4
}
pub struct FlowGraph { pub label: Option<String>, pub nodes: Vec<FlowNode>, pub edges: Vec<FlowEdge> }
pub struct FlowNode { pub id: String, pub text: String, pub detail: Option<String>, pub tone: Tone, pub question: bool }
pub struct FlowEdge { pub from: String, pub to: String, pub label: Option<String> }
pub enum Tone { Plain, Before, After }                     // default Plain
pub struct TimelineEvent { pub start: String, pub end: Option<String>, pub label: String, pub note: Option<String>, pub tone: Tone }
pub struct DbTable { pub name: String, pub state: TableState, pub columns: Vec<DbColumn> }   // ≤ 16 columns
pub enum TableState { Existing, New, Changed, Removed }    // default Existing
pub struct DbColumn { pub name: String, pub note: Option<String>, pub state: TableState }
pub struct DbRelation { pub from_table: String, pub from_column: String, pub to_table: String, pub label: Option<String> }
pub struct TableColumn { pub title: String, pub tone: Tone }
pub struct GuideImage { pub label: String, pub file: String } // png, jpg or gif; ≤ 8 MB each
```

Reviu computes positions from order and structure. A flow is laid out left to right in layers: it must be acyclic, with at most 12 nodes per graph, 5 layers deep and 4 nodes in one layer. Dates are literal text in the order given.

`file` in a draft is a path, absolute or relative to the draft. `save` copies the image next to the guide and stores the new relative name.

### Limits that keep it readable

`area` ≤ 40 characters, titles and labels ≤ 90, `lead` ≤ 280, `before` and `after` ≤ 160, other text ≤ 900. At most 4 changes, 6 decisions and 6 questions per stop, and 120 lines per `CodeRef`.

A draft is held to more than a stored guide, so that the words explain and the code only proves them: a change with code needs a `body`, and its references stop at 40 lines.

## What Reviu stores

```rust
pub struct Guide { pub schema: u32 /* 3 */, pub source: GuideSource, pub guide: GuideDraft }
pub struct GuideSource { pub workspace: String, pub base: CommitId, pub head: CommitId, pub thread_id: Option<String>, pub generated_at: String /* RFC 3339 */ }
```

The file is `{ "schema": 3, "source": {…}, "guide": {…draft…} }`. One guide per workspace, outside the reviewed repository:

```
<data dir>/repos/<repo key>/<workspace key>/guide/guide.json
<data dir>/repos/<repo key>/<workspace key>/guide/images/<content hash>.<ext>
<data dir>/repos/<repo key>/<workspace key>/guide/finished-at
<data dir>/repos/<repo key>/rules.md
```

Saving replaces the guide atomically and removes images it no longer uses. A failed save leaves the previous guide intact. Schemas 1 and 2 are not read: no released version wrote them.

## Rules

- **Ids** of stops, changes, decisions and questions are unique across the guide, match `[a-z0-9-]+`, and stay the same when the guide is updated for the same point. `overview` and `files` are reserved.
- **Code references** resolve against `source.base` and `source.head`. Lines may be outside the diff, to show unchanged code that helps. In a draft, `excerpt` is compared without surrounding whitespace, then stored exactly. A line that does not exist or does not match is an error with the text actually found there.
- **Reviu reads the code itself.** The stored excerpt is only shown, and marked as saved, when the revision can no longer be read.
- **A guide is stale** when `source.base` or `source.head` differs from the diff on screen, so choosing another comparison makes it stale too. Reviu keeps showing it with the code it was written for, says so and offers to request the update.
- **A read stop** stores a fingerprint of its code. It is read while the fingerprint matches, so rewriting the prose or changing other code keeps it read. A stop without code uses its title and lead.
- **Comments on a guide** are ordinary drafts. On a line they use `Target::Lines`. On a text they use `Target::Guide { point, title }`, where `point` is an id, or `<stop>/visual` and `<stop>/context`. They survive a guide that drops the point, with the saved title.
- **The overview** comes from `title`, `lead` and each stop's `title`, `before` and `after`. **Other files** lists every changed file that no stop references, with the agent's note or Reviu's file kind. Reviu computes both.
- **Expiry.** Two countdowns start separately: when the workspace is marked reviewed at its current head, and when it disappears. New changes, unmarking or saving a new guide stop the first; the workspace coming back stops the second. After the chosen number of days Reviu checks again and deletes the `guide` directory. Comments live in the review and stay. A check that fails deletes nothing.

## Commands

They run in the workspace, or with `--workspace <path>`. They never modify the reviewed repository.

```sh
reviu guide brief          # how to write a guide, my rules, the changed files and the current guide: all an agent needs
reviu guide plan <title>…   # the stops being written, shown to the waiting reviewer until the guide is saved
reviu guide check <file>   # validate a draft; prints every problem; exit 1 when invalid
reviu guide save <file>    # validate and store; prints nothing to fix or the same problems
reviu guide show           # the stored draft as JSON, to update it
```

`brief` is also how the rules reach the agent: the request Reviu sends only says what to run and where, so a thread that updates the guide later reads the current rules.
