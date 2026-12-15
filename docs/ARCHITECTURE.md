# Architecture

Reviu is a desktop app to review what an agent changed in a jj workspace, before or without a pull request. Reviu reads code and sends feedback to a T3 thread. It never edits code, moves commits or removes workspaces.

Terms are defined in [GLOSSARY.md](GLOSSARY.md). The guide format is in [GUIDE-MODEL.md](GUIDE-MODEL.md). The visual contract is `mockups/reviu-mockup.html`.

## Hexagonal layout

```
crates/core      reviu-core      domain + ports + use cases. No IO, no UI, no async runtime.
crates/jj        reviu-jj        driven adapter: the `jj` CLI behind the `Vcs` port.
crates/store     reviu-store     driven adapter: JSON files behind `ReviewStore` and `GuideStore`.
crates/t3        reviu-t3        driven adapter: T3 and `lim` behind `Threads` (later).
apps/desktop     reviu-desktop   driving adapter: the zgx window. Binary `reviu`. Composition root.
```

Dependency rule, checked by the crate graph:

- `reviu-core` depends on no other crate of this workspace and on nothing that does IO or draws (`serde` is allowed).
- Adapters depend on `reviu-core` only. They never depend on each other or on zgx.
- `reviu-desktop` is the only crate that names zgx and the only one that names concrete adapters, in `main.rs`.

Inside `reviu-core`:

```
domain/   pure data and rules: workspace, diff, review, guide
ports/    traits the outside world implements: Vcs, ReviewStore, GuideStore, Threads
app/      use cases and view models: what the UI shows and what a key press means
```

`app/` holds every decision the UI makes: which rows exist, which file is current, what a command does, what status a workspace has. The zgx views in `apps/desktop` only map that state to elements and forward events. A behaviour is testable in `reviu-core` with fake ports, with no window.

## Domain

```rust
// domain/workspace.rs
pub struct RepoPath(String);        // path inside the repo, `/` separated
pub struct CommitId(String);        // full hex
pub struct ChangeId(String);
pub struct Repo { pub root: PathBuf, pub name: String }
pub struct Revision { pub commit: CommitId, pub change: ChangeId, pub description: String }
pub struct Workspace { pub name: String, pub path: PathBuf, pub head: Revision, pub is_default: bool }
pub struct DiffRange { pub base: CommitId, pub head: CommitId }

// domain/diff.rs
pub struct Diff { pub range: DiffRange, pub files: Vec<FileDiff> }
pub enum FileStatus { Added, Modified, Deleted, Renamed, Copied }
pub struct FileDiff {
    pub path: RepoPath, pub old_path: Option<RepoPath>, pub status: FileStatus,
    pub binary: bool, pub hunks: Vec<Hunk>,
    pub additions: u32, pub deletions: u32,
    pub fingerprint: u64,           // hash of this file's patch text; changes when the file's diff changes
}
pub struct Hunk { pub old_start: u32, pub old_len: u32, pub new_start: u32, pub new_len: u32, pub heading: String, pub lines: Vec<Line> }
pub enum LineKind { Context, Added, Removed }
pub struct Line { pub kind: LineKind, pub old_no: Option<u32>, pub new_no: Option<u32>, pub text: String, pub no_newline: bool }
pub fn parse_git_patch(patch: &str) -> Result<Vec<FileDiff>, PatchError>;

// domain/review.rs
pub enum Side { Old, New }
pub struct Anchor { pub path: RepoPath, pub side: Side, pub start: u32, pub end: u32, pub excerpt: String }
pub enum Target { File(RepoPath), Lines(Anchor) }
pub struct Comment { pub id: String, pub target: Target, pub body: String, pub made_at: CommitId }
pub enum ReviewStatus { Unreviewed, NewChanges, FeedbackSent, Reviewed }
pub struct WorkspaceReview {
    pub reviewed_at: Option<CommitId>, pub feedback_sent_at: Option<CommitId>, pub hidden: bool,
    pub seen: BTreeMap<RepoPath, u64>,  // path -> fingerprint it had when marked seen
    pub drafts: Vec<Comment>,
    pub guide_responses: BTreeMap<String, GuideResponse>, // guide item id -> response
}
```

Rules that live in the domain:

- `WorkspaceReview::status(head)`: `Reviewed` when `reviewed_at == head`; else `FeedbackSent` when `feedback_sent_at == head`; else `NewChanges` when either is set; else `Unreviewed`. "The agent is working" is not a review status. It comes from `Threads` and is shown on top of the status.
- A file is seen only while `seen[path] == file.fingerprint`. A file whose diff changed after it was marked seen is unseen again.
- `Anchor.excerpt` is the text of the first anchored line. Line numbers move, so an anchor is valid only while that line still holds that text. Reviu never moves an anchor on its own: an anchor that no longer matches is shown as outdated.

## Ports

```rust
pub enum Snapshot { Refresh, Skip }
pub trait Vcs: Send + Sync {
    fn repo(&self, cwd: &Path) -> Result<Repo, PortError>;
    fn workspaces(&self, repo: &Repo) -> Result<Vec<Workspace>, PortError>;       // never snapshots
    fn diff(&self, repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError>;
}
pub trait ReviewStore: Send + Sync {
    fn load(&self, repo: &Repo, workspace: &str) -> Result<WorkspaceReview, PortError>;  // missing = default
    fn save(&self, repo: &Repo, workspace: &str, review: &WorkspaceReview) -> Result<(), PortError>;
}
pub trait GuideStore: Send + Sync {
    fn latest(&self, repo: &Repo, workspace: &str) -> Result<Option<Guide>, PortError>;
    fn path_for(&self, repo: &Repo, workspace: &str, head: &CommitId) -> PathBuf;
}
pub struct ThreadInfo { pub id: String, pub title: String, pub working: bool, pub awaiting_user: bool, pub url: String }
pub trait Threads: Send + Sync {
    fn for_workspace(&self, workspace_path: &Path) -> Result<Vec<ThreadInfo>, PortError>;
}
```

Ports are synchronous and blocking. The desktop app calls them off the UI thread and writes the result into zgx state. Sending a review and requesting a guide are added to `Threads` when that step is built.

## Decisions

- **What the diff shows.** From the fork point of the workspace with trunk to the workspace's working-copy commit: everything the task changed, as a pull request would show it. Other ranges (comparing revisions) come later through `DiffRange`.
- **Freshness.** Opening or reloading a workspace takes a jj snapshot of that workspace first (`Snapshot::Refresh`), so the diff includes edits the agent has not recorded yet. Listing workspaces never snapshots. The header always shows the commit being read. Reload is manual.
- **Where state lives.** Outside the reviewed repos: `<data dir>/reviu/repos/<repo name>-<hash of repo root>/<workspace>/review.json` and `.../guides/<head commit>.json`. `<data dir>` is `~/Library/Application Support` on macOS.
- **One workspace at a time.** The app opens on the repo of the directory it was launched from.
- **zgx is pinned** to the revision cloned in `.refs/zgx`, so the reference source and the dependency are the same code.
