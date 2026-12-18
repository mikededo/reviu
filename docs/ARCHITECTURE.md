# Architecture

Reviu is a desktop app to review what an agent changed in a jj workspace or Git worktree, before or without a pull request. Reviu reads code and sends feedback to a T3 thread. It never edits code, moves commits or removes workspaces.

Terms are defined in [GLOSSARY.md](GLOSSARY.md). The guide format is in [GUIDE-MODEL.md](GUIDE-MODEL.md). The visual contract is `mockups/reviu-mockup.html`.

## Hexagonal layout

```
crates/core      reviu-core      domain + ports + use cases. No IO, no UI, no async runtime.
crates/jj        reviu-jj        driven adapter: the `jj` CLI behind the `Vcs` port.
crates/git       reviu-git       driven adapter: read-only `GitCli` behind the same `Vcs` port.
crates/store     reviu-store     driven adapter: files behind `ReviewStore`, `GuideStore`, `SettingsStore` and `ConfigStore`.
crates/t3        reviu-t3        driven adapter: the `t3` and `lim` CLIs behind `Threads`.
apps/desktop     reviu-desktop   driving adapter: the zgx window. Binary `reviu`, also the `reviu guide` commands. Composition root. Also implements `Launcher` (macOS `open -a`) and `VcsFor`.
```

Dependency rule, checked by the crate graph:

- `reviu-core` depends on no other crate of this workspace and on nothing that does IO or draws (`serde` is allowed).
- Adapters depend on `reviu-core` only. They never depend on each other or on zgx.
- `reviu-desktop` is the only crate that names zgx and the only one that names concrete adapters, in `main.rs`.

The desktop adapter hosts [Luau views on zgx](adr/0005-luau-views-on-zgx.md). Rust publishes view models through `ScriptHost`, serves individual diff rows on demand, and dispatches user actions to `update`. Luau modules under `apps/desktop/ui` draw those models and own local interaction state such as focus and scroll. They never call a port or load code from the reviewed workspace.

Publish one coherent `app.model` record. The desktop reuses immutable sidebar, Home, header, comparison, code and palette values independently. It skips publication if no section or scalar input changed. Keep each projection's input checks in sync with its builder and compare the result against the full projection in mounted tests. Use identity for shared diffs, row indexes and trees, not a deep comparison on the UI thread.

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
pub struct CommitId(String);        // full hex for commits; see Git snapshot identity below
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
pub struct Line { pub kind: LineKind, pub old_no: Option<u32>, pub new_no: Option<u32>, pub text: LineText, pub no_newline: bool }
pub fn parse_git_patch(patch: &str) -> Result<Vec<FileDiff>, PatchError>;

// domain/review.rs
pub enum Side { Old, New }
pub struct Anchor { pub path: RepoPath, pub side: Side, pub start: u32, pub end: u32, pub excerpt: String }
pub enum Target { File(RepoPath), Lines(Anchor), Guide { point: String, title: String } } // point: the id of a text of the guide
pub struct Comment { pub id: String, pub target: Target, pub body: String, pub made_at: CommitId }
pub enum ReviewStatus { Unreviewed, NewChanges, FeedbackSent, Reviewed }
pub struct FeedbackThread { pub id: String, pub title: String, pub url: String, pub workspace_path: PathBuf }
pub struct WorkspaceReview {
    pub reviewed_at: Option<CommitId>, pub feedback_sent_at: Option<CommitId>, pub hidden: bool,
    pub feedback_thread: Option<FeedbackThread>, // absent in older reviews
    pub seen: BTreeMap<RepoPath, u64>,  // path -> fingerprint it had when marked seen
    pub drafts: Vec<Comment>,
    pub read_stops: BTreeMap<String, u64>,       // stop id -> fingerprint of its code when it was read
    pub guide_request: Option<GuideRequest>,     // the thread asked for a guide, until a new one is saved
    pub ignored_stale_guide: Option<String>,     // `generated_at` of the guide whose stale notice the reader ignored
    pub note: String,             // general note for the pending review; empty when unset
}

// domain/theme.rs
pub enum Appearance { Dark, Light }
pub struct ThemeId(String);          // "theme-<n>", n = highest existing n + 1, or the first free one past the last number
pub struct CustomTheme { pub id: ThemeId, pub name: String, pub base: Appearance, pub tokens: BTreeMap<String, String> } // overrides only
pub enum TokenKind { Color, Number { min: f32, max: f32, step: f32 }, Font, Shadow, Choice(&'static [&'static str]) }
pub enum TokenGroup { Surfaces, Text, Lines, Accent, Changes, Guide, Comments, Syntax, Icons, Typography, Spacing, Sizes, Radii, Effects, Motion }
pub struct TokenSpec { pub name: &'static str, pub label: &'static str, pub group: TokenGroup, pub kind: TokenKind }
pub fn catalog() -> &'static [TokenSpec];
pub fn parse_token(spec: &TokenSpec, text: &str) -> Option<String>; // canonical text, None when invalid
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
    fn checkout_root(&self, cwd: &Path) -> Result<PathBuf, PortError>;             // canonical, never snapshots
    fn workspaces(&self, repo: &Repo) -> Result<Vec<Workspace>, PortError>;       // never snapshots
    fn diff(&self, repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError>;
    fn diff_if_changed(&self, repo: &Repo, ws: &Workspace, snapshot: Snapshot, previous: &Diff) -> Result<Option<Diff>, PortError>; // None only when proven equal
    fn file_at(&self, ws: &Workspace, revision: &CommitId, path: &RepoPath) -> Result<String, PortError>;
    fn list_files(&self, ws: &Workspace, snapshot: Snapshot) -> Result<Vec<RepoPath>, PortError>; // tracked and new files, never ignored ones
    fn read_file(&self, ws: &Workspace, path: &RepoPath) -> Result<FileContent, PortError>;       // the file on disk now, not a revision
}
pub trait ReviewStore: Send + Sync {
    fn handoff_thread(&self, repo: &Repo, checkout: &Path) -> Result<Option<String>, PortError>; // separate from review.json
    fn load(&self, repo: &Repo, workspace: &str) -> Result<WorkspaceReview, PortError>;  // missing = default
    fn save(&self, repo: &Repo, workspace: &str, review: &WorkspaceReview) -> Result<(), PortError>;
}
pub trait GuideStore: Send + Sync {
    fn load(&self, repo: &Repo, workspace: &str) -> Result<Option<Guide>, PortError>;
    fn save(&self, repo: &Repo, workspace: &str, guide: &Guide) -> Result<(), PortError>; // copies the images; on failure the previous guide stays
    fn images_dir(&self, repo: &Repo, workspace: &str) -> PathBuf;
    fn settle(&self, repo: &Repo, workspace: &str, reviewed_head: Option<&CommitId>, days: u32,
        verify_finished: &dyn Fn(&CommitId) -> Result<bool, PortError>) -> Result<bool, PortError>; // true: deleted
    fn settle_gone(&self, repo: &Repo, live: &[String], days: u32,
        verify_live: &dyn Fn() -> Result<Vec<String>, PortError>) -> Result<(), PortError>;
}
pub struct ThreadInfo { pub id: String, pub title: String, pub working: bool, pub awaiting_user: bool, pub url: String, pub updated_at: String, pub here: bool }
pub struct ThreadCandidates { pub available: Vec<ThreadInfo>, pub settled: Vec<String> }
pub struct ThreadMessage { pub from_user: bool, pub text: String, pub turn: Option<String> }
pub trait Threads: Send + Sync {
    fn for_workspace(&self, workspace_path: &Path) -> Result<Vec<ThreadInfo>, PortError>; // empty for now: no process per refresh
    fn candidates(&self, repo: &Repo, workspace_path: &Path) -> Result<Vec<ThreadInfo>, PortError>; // this workspace's first
    fn feedback_candidates(&self, repo: &Repo, workspace_path: &Path) -> Result<ThreadCandidates, PortError>; // also reports explicit settlements
    fn messages(&self, thread_id: &str) -> Result<Vec<ThreadMessage>, PortError>; // latest messages, oldest first; used by Guide
    fn send(&self, thread_id: &str, message: &str) -> Result<(), PortError>; // never interrupts; checks for pending user input
    fn start(&self, repo: &Repo, title: &str, message: &str) -> Result<ThreadInfo, PortError>;
}
pub trait SettingsStore: Send + Sync {
    fn load(&self) -> Result<Settings, PortError>;      // missing = default
    fn save(&self, settings: &Settings) -> Result<(), PortError>;
    fn guide_rules(&self, repo: &Repo) -> Result<String, PortError>;  // missing = empty
    fn save_guide_rules(&self, repo: &Repo, rules: &str) -> Result<(), PortError>;
}
```

Ports are synchronous and blocking. The desktop app calls them off the UI thread and writes the result into zgx state. `Threads::send` checks for pending user input immediately before sending and returns `ThreadAwaitingUser` without sending, because the message would become the answer. The T3 CLI cannot make the check and the send atomic. Feedback uses `feedback_candidates` and guide requests use `candidates`. Both use `send` and `start`; `for_workspace` stays unused for delivery. A delivery timeout or an unreadable successful start response is `ThreadDeliveryUnknown`: the remote action may already have happened. Listing and pre-check timeouts remain ordinary errors.

`diff_if_changed` serves background refresh only: the active full task and matching cached inactive stats. It honors `snapshot` and dirty working copies, and returns `None` only when it has proved the diff equals `previous`. Its default implementation performs a full `diff` and compares. Foreground loads and comparisons still use `diff` and `compare`. The jj adapter fixes Git path prefixes, three context lines and diff-style conflict markers so local rendering settings cannot invalidate the endpoint shortcut.

## App layer

`reviu-core::app` is a state machine with no IO. The UI sends a `Msg`, `update` changes the `AppState` and returns the `Effect`s it needs, and `run_effect` performs one effect against the ports and returns the `Msg` with its result. `run_effect` blocks, so the desktop app runs it off the UI thread. Nothing else in the app calls a port.

```rust
pub fn update(state: &mut AppState, msg: Msg) -> Vec<Effect>;
pub fn run_effect(ports: &Ports, effect: Effect) -> Msg;      // blocking
pub struct Ports { pub vcs: Arc<dyn Vcs>, pub reviews: Arc<dyn ReviewStore>, pub guides: Arc<dyn GuideStore>, pub threads: Arc<dyn Threads>, pub settings: Arc<dyn SettingsStore> }
```

### Themes

`Settings` adds `themes: Vec<CustomTheme>`, `dark_theme: Option<ThemeId>` and `light_theme: Option<ThemeId>`. `None`, a missing id or a theme with the other base resolves to the included theme. `ThemeChoice` still selects System, Dark or Light. See [ADR 0006](adr/0006-custom-themes-store-overrides.md).

```rust
pub struct ThemeDraft { pub theme: CustomTheme, pub saved: Option<CustomTheme>, pub filter: String } // saved is None for a new theme
// AppState: pub theme_draft: Option<ThemeDraft>
pub enum ThemeSource { Included(Appearance), Custom(ThemeId) }
pub enum ThemeMsg {
    Create(ThemeSource), Edit(ThemeId), Rename(String), SetToken { token: String, value: String }, ResetToken(String),
    Filter(String), Save, Discard, Delete(ThemeId), Assign { appearance: Appearance, theme: Option<ThemeId> }, UseIncluded,
}
```

- `Create` copies the source's overrides into a draft with a free name. The draft lives in `AppState`, survives a project switch and is written only by `Save`.
- The app wears the draft while it exists, whatever the appearance in use. `Discard` returns to the assigned theme.
- `SetToken` ignores an unknown token or an invalid value. A value equal to the default is still an override until `ResetToken`.
- `Save` needs a trimmed, non-empty name of up to 60 characters, unique without regard to case among custom and included themes. Saving a new theme also assigns it to its base appearance. Saving an existing one leaves assignments alone.
- `Delete` clears the assignments that used the theme. `UseIncluded` discards the draft and clears both assignments; it keeps the saved themes.
- `Create` and `Edit` do nothing while a draft has unsaved changes. While settings have not loaded, only `Discard` acts.
- Publish `themes` in the model (`can_edit`, `dark`, `light`, `custom`, `draft`). `can_edit` is false until settings load and disables every theme action. Assigned themes and the draft register in zgx under three fixed names, so deleted themes leave nothing behind. The draft carries the catalog already grouped and filtered, cached apart from its values so a colour drag rebuilds only the values. Only valid overrides are published.
- `ui/ds/theme.luau` keeps the default values and computes derived tokens such as `size.unifiedGutter` and `stack.connector`; they are not editable catalog entries. Layout code reads every token reactively; nothing captures one when a module loads.

### Expanding unchanged context

A gap belongs to the hunk that follows it. Its index is the hunk index, or the hunk count for the tail. A hunk header carries the omitted line count. A tail control can appear after a full trailing window of context because a patch does not specify the final file length. Once known, use the exact count and omit empty gaps.

The worker reads the original path at the immutable base commit. Every omitted line is identical on both sides, including for a dirty Git worktree. Derive new line numbers from the preceding hunk, preserving the original changes. Never read the current file from disk. Validate the base against the old side of the patch. Reject stale replies after a revision or workspace change. Allow one pending expansion per file.

`DiffRows` keeps a per-file map of `ExpandedFile { file: Arc<FileDiff>, total: u32, syntax_key: u64 }`. Row rendering, navigation, syntax and draft targeting read the expanded hunks. Preserve the canonical patch, its review fingerprints and both revision IDs. Keep expansions across layout changes, folding and equal refreshes. Invalidate syntax entries when line positions change.

### Rows of a diff (`app/diff_rows.rs`)

The Code tab is one virtual list over every file of the diff. Core decides the rows; the view only draws row `i`.

```rust
pub enum DiffLayout { Unified, Split }
pub enum Row {
    FileHeader { file: usize },
    HunkHeader { file: usize, hunk: usize },
    Tail { file: usize },
    Line { file: usize, hunk: usize, line: usize },                                   // Unified
    SplitLine { file: usize, hunk: usize, left: Option<usize>, right: Option<usize> }, // Split: indexes into hunk.lines
    Note { file: usize, note: FileNote },                                             // a file with nothing to show as lines
}
pub enum FileNote { Binary, ModeOnly, RenamedOnly, Empty }
pub struct RowRestore { pub row: usize, pub keep_inset: bool }
pub struct DiffRows {
    pub rows: RowIndex,
    pub file_starts: Vec<usize>,
    pub expanded: BTreeMap<usize, ExpandedFile>,
}
pub struct RowIndex { /* compact file/hunk metadata and contiguous row runs */ }
impl RowIndex {
    pub fn len(&self) -> usize;                                 // O(1) total count
    pub fn is_empty(&self) -> bool;
    pub fn get(&self, row: usize) -> Option<Row>;               // computed by value, near-log search
    // Iteration yields Row by value: `iter` and `IntoIterator for &RowIndex`.
}
impl DiffRows {
    pub fn build(diff: &Diff, layout: DiffLayout, collapsed: &BTreeSet<RepoPath>) -> DiffRows;
    pub fn file_at(&self, row: usize) -> Option<usize>;        // file the row belongs to; binary search on file_starts
    pub fn row_of_file(&self, file: usize) -> Option<usize>;
    pub fn next_change(&self, diff: &Diff, from_row: usize) -> Option<usize>;  // first row of the next run of changed lines
    pub fn prev_change(&self, diff: &Diff, from_row: usize) -> Option<usize>;
    pub fn restore_after_rebuild(&self, before: &Self, diff: &Diff, row: usize) -> Option<RowRestore>;
    pub fn restore_after_refresh(&self, before: &Self, previous: &Diff, current: &Diff, row: usize) -> Option<RowRestore>;
    pub fn restore_after_context(&self, before: &Self, diff: &Diff, row: usize) -> Option<RowRestore>;
}
```

- Files are emitted in the tree's display order (directories first, depth first, case-insensitive), not in patch order. `file` on a row stays the index into `diff.files`. `next_file` and `prev_file` walk that display order.
- A collapsed file contributes its `FileHeader` only.
- Split pairing, inside a hunk: a context line goes on both sides. A run of removed lines followed by a run of added lines is paired row by row; the longer run continues with `None` on the other side.
- A "change" for `next_change` is a maximal run of consecutive rows that hold an added or removed line. `n`/`p` jump between them across files.
- `RowRestore` is the reading-position decision after rows change. `restore_after_rebuild` keeps the same `Row` when it still exists; a row removed by collapsing its file resolves to that file's header and drops its inset (`keep_inset: false`). A header whose own file collapses drops it too, so the header just marked stays in view. `restore_after_refresh` maps by file path and offset within the file, and `restore_after_context` maps the expanded gap; both keep the measured pixel inset. The desktop publishes the chosen row and whether to keep the inset; Luau only applies it.

### File tree (`app/file_tree.rs`)

```rust
pub enum TreeKind { Dir { collapsed: bool }, File { file: usize, status: FileStatus, seen: bool } }
pub struct TreeRow { pub depth: u16, pub name: String, pub path: RepoPath, pub kind: TreeKind }
pub fn file_tree(diff: &Diff, review: &WorkspaceReview, filter: &str, collapsed_dirs: &BTreeSet<RepoPath>) -> Vec<TreeRow>;
```

- Only changed files. Directories first, then files, each sorted by name, case-insensitive.
- A chain of directories with a single child directory is shown as one row (`src/app/views`), as GitHub does.
- `filter` matches the path, case-insensitive, as a subsequence. With a filter, directories of matching files are shown expanded and `collapsed_dirs` is ignored.
- Rows under a collapsed directory are omitted.

### State (`app/state.rs`)

```rust
pub enum Load<T> { Idle, Loading, Ready(T), Failed(String) }
pub enum Route { Home, Workspace { name: String, tab: Tab } }
pub enum Tab { Code, Guide, Files }
pub enum ThemeChoice { System, Dark, Light }
pub struct Settings { pub theme: ThemeChoice, pub layout: DiffLayout, pub compact_headers: bool, pub hide_empty: bool, pub files: FileRules, pub guide_rules: String, pub guide_days: u32, pub guide_rail_open: bool, pub comments_panel_width: Option<u32>, pub wrap_code: bool, pub projects: Vec<Repo> }
pub enum FileKind { Generated, Lockfile, Vendored, AgentConfig, Test }
pub enum FileRule { Show, Fold, Apart } // Fold starts collapsed; Apart leaves the tree and the diff
pub struct DiffStats { pub files: u32, pub additions: u32, pub deletions: u32 }
pub struct WorkspaceEntry { pub workspace: Workspace, pub review: WorkspaceReview, pub review_error: Option<String>, pub threads: Vec<ThreadInfo>, pub stats: Load<DiffStats> }
pub struct OpenWorkspace {
    pub name: String,
    pub request: u64,                      // id of the diff request in flight; a result with another id is dropped
    pub diff: Load<Arc<Diff>>,
    pub rows: Arc<DiffRows>,               // rebuilt when diff, layout or collapsed change
    pub tree: Arc<Vec<TreeRow>>,           // rebuilt when diff, review, filter or collapsed_dirs change
    pub filter: String,
    pub collapsed: BTreeSet<RepoPath>,     // files
    pub collapsed_dirs: BTreeSet<RepoPath>,
    pub selected: BTreeSet<usize>,         // files selected in the tree
    pub select_anchor: Option<usize>,
    pending_context: BTreeMap<usize, u64>, // file -> active request
    pub scroll_to: Option<ScrollRequest>,  // the view applies it, then sends Msg::ScrollApplied(id)
}
pub struct ScrollRequest { pub id: u64, pub row: usize }
pub struct AppState {
    pub repo: Load<Repo>, pub workspaces: Vec<WorkspaceEntry>, pub show_hidden: bool,
    pub route: Route, pub open: Option<OpenWorkspace>,
    pub settings: Settings, pub settings_load: Load<()>, pub palette: Option<PaletteState>, pub notice: Option<Notice>,
}
pub enum Msg {
    Started { cwd: PathBuf }, SettingsLoaded(Result<Settings, String>), RepoLoaded(Result<(Repo, Vec<WorkspaceEntry>), String>), ForgetProject(PathBuf),
    StatsLoaded { workspace: String, request: u64, result: Result<Diff, String> },
    GoHome, OpenWorkspace(String), OpenCheckout(CheckoutRequest), Reload, ResumeRepoReload { cwd: PathBuf }, DiffLoaded { request: u64, result: Result<Diff, String> },
    SetTab(Tab), SetLayout(DiffLayout), SetTheme(ThemeChoice), SetFilter(String),
    SetCompactHeaders(bool), SetHideGenerated(bool), SetHideLockfiles(bool), SetHideEmpty(bool),
    ToggleDir(RepoPath), ClickFile { file: usize, shift: bool, toggle: bool }, ToggleCollapsed(usize),
    ExpandContext { row: usize }, ContextLoaded { request: u64, file: usize, result: Result<ExpandedFile, String> },
    ToggleSeen(usize), MarkSelectedSeen, NextChange { from_row: usize }, PrevChange { from_row: usize },
    NextFile { from_row: usize }, PrevFile { from_row: usize }, ScrollApplied(u64),
    ToggleDisplayedReview, SetReviewed { workspace: String, reviewed: bool }, SetHidden { workspace: String, hidden: bool }, ShowHidden(bool),
    Palette(PaletteMsg), Saved(Result<(), String>), DismissNotice,
}
pub enum Effect {
    LoadSettings, SaveSettings(Settings), LoadRepo { cwd: PathBuf }, LoadStats { repo: Repo, workspace: Workspace, request: u64 },
    LoadDiff { request: u64, repo: Repo, workspace: Workspace, snapshot: Snapshot },
    LoadContext { request: u64, workspace: Workspace, diff: Arc<Diff>, file: usize, gap: usize, previous: Option<ExpandedFile> },
    SaveReview { repo: Repo, workspace: String, review: WorkspaceReview },
    Feedback(FeedbackEffect),
}
```

`Settings`, `ThemeChoice` and `DiffLayout` are defined in `domain/settings.rs`, because the `SettingsStore` port names them and ports never depend on `app`.

Behaviour `update` must hold, each with a test:

- Known projects come from the config, not from `settings.projects`; see [Projects](#projects-appprojectsrs). `settings.projects` is read only to seed a config with no `projects` key. `ForgetProject` removes a declared project from the config, never the live one or one found through `roots`. Switching goes through the host's `project.switch` action, the same path as the folder picker.
- `Started` returns `LoadSettings` and `LoadRepo`, except that it returns no `LoadSettings` once settings are settled: the desktop runs `LoadSettings` synchronously through the `SettingsStore` port when it installs, before the script mounts, and applies the resulting `SettingsLoaded` before `Started`, so the first frame already has the saved theme and `hide_empty`. A failed read takes the same path as any other: notice, `settings_load` `Failed`, no save. `RepoLoaded` fills the workspaces and returns one `LoadStats` per workspace. Workspaces keep jj's order; the `default` workspace is listed last.
- `OpenWorkspace` changes the route and restores that workspace's last ready view in the same update. Only a genuinely cold open uses `Loading`. Home already reads each diff with `Snapshot::Skip` for statistics: reuse that result for the first paint. Keep a cache in `AppState` of ready workspaces (including empty diffs), keyed by resolved project root, workspace name and checkout path. One budget covers every project: target eight entries and 64 MiB of parsed diffs, expanded context and view state. A project switch keeps the other projects' entries; the arriving project keeps only those whose checkout path and head (`CommitId::checkout_id`, since a Git read carries a worktree fingerprint its listing never has) its listing still shows, so switching back to a workspace opened earlier restores it and its view at once. Evict unvisited entries first. Protect the most recent visit, the task a project switch is about to open, and the live project's active task, recovery and draft work even over budget. Background stats do not count as visits. The desktop runs at most two stats reads at once across initial load and discovery; opening a workspace never waits for a slot. Never show another workspace's data. Revalidate with `LoadDiff` and `Snapshot::Refresh` in the background. Ignore late stats after accepting a newer diff, not when starting a request that the user might interrupt. Clear the live project's cached views on a reload of the same repository; forgetting a project drops its entries. An unchanged refresh must not replace the displayed rows or disturb scroll, filter, selection or collapsed files. `Reload` does the same and keeps filter, collapsed sets and selection. A `DiffLoaded` whose `request` is not the current one changes nothing.
- A diff that arrives after the review's head changed updates the entry's `workspace.head` to `diff.range.head`, so the status is computed against what is on screen.
- `ClickFile`: plain click selects only that file and requests a scroll to its header. `shift` selects the range from `select_anchor`. `toggle` (Cmd) adds or removes one file. Neither `shift` nor `toggle` scrolls.
- `ToggleSeen` marks or unmarks a file and collapses it when it becomes seen, expands it when it stops being seen. `MarkSelectedSeen` marks every selected file. Each returns `SaveReview`.
- `SetReviewed`, `SetHidden` change the review and return `SaveReview`. Hiding the open workspace goes home. Hidden workspaces are left out of every list unless `show_hidden`.
- `SetLayout`, `SetTheme`, `SetCompactHeaders`, `SetHideGenerated`, `SetHideLockfiles` and `SetHideEmpty` update global settings and return `SaveSettings` once loaded. All four switches default to false. File visibility affects tree, diff, file jumps, selection and palette, not the underlying diff, its identity, drafts or seen flags. `app::view::hidden_files(&AppState) -> usize` reports the number omitted by settings, not the search query. `hide_empty` affects only Home, sidebar and palette: it omits known zero-change workspaces and, so a list never shows a row its first read then removes, workspaces whose stats are not known yet (no ready stats and no fallback) until that read completes. It retains the active workspace, keeps failed workspaces discoverable, and keeps a live recovery entry, whose reads are suppressed, since no read would ever decide it. Core remembers the stats of each completed read, live or overview, by root and by workspace name, path and the head of the diff that produced them; a failed read drops the record. Each listing, live, polled or overview, resolves against its own listed heads which entries may fall back to them; a listing that is discarded resolves nothing. `AppState::known_stats(root, entry)` returns the entry's ready stats or, while they are idle or loading, that fallback, so a reload or a project switch does not show a known-empty workspace for the length of a read. A demoted live entry whose read is still pending is read again as an overview entry. Restoring a cached diff shows its stats without remembering them. Reads are issued as before. A moved head and a failed read get no fallback. A Git listing names only the commit, never the worktree's uncommitted state, so a read of a dirty worktree (a `worktree:` head) falls back to its listing only when it found changes: its counts may show, but an empty result never hides the workspace. A live recovery entry, whose reads are suppressed, has no known stats at all, not even its last ready ones, so it is never hidden as empty. A poll that lists a checkout back from recovery before any read answered issues a tracked read, since background reads drop failures and could leave it unread.
- A failed effect sets `notice` with a short Spanish message; it never panics and never leaves a `Loading` behind.
- Only missing files default silently. On review read failure, keep the workspace readable, expose `review_error`, show a notice and block review mutations and writes for that workspace until a successful load. Other workspaces remain writable. On settings read failure, show a notice and allow session-only theme and layout changes. Never save settings before `settings_load` is `Ready(())`.
- The state is saved optimistically: the UI shows the change before `Saved` arrives.

### Feedback (`app/state/feedback.rs`)

`Msg::Feedback(FeedbackMsg)` handles opening, closing, retrying candidate discovery, choosing a destination and sending. `FeedbackEffect::{Candidates, Send}` calls the `Threads` port off the UI thread. A panel session is keyed by repository root, workspace name and checkout path. Opening reissues discovery; replies and control events must match the current request ticket. A successful start selects the created thread manually and supersedes any candidate lookup already in flight for that panel. Keep that target even if a newer list omits it, until a list includes it or explicitly reports it settled. Omission alone does not establish that it is gone. Once observed, the ordinary rule applies: keep a manual choice if it is still available. Otherwise prefer the listed handoff for this canonical checkout, then the last feedback destination if its checkout matches and the thread is listed. Fall back to the unique `here` candidate, or leave the choice empty. `Nuevo hilo` is always an explicit option. Its preview includes the checkout path because a new thread starts at the repository root.

Core builds the preview and delivery text together and exposes `FeedbackPanel` for the desktop projection. `show_empty` shows an empty comments list when there are no drafts or receipt, even with a note. `can_copy` requires a non-empty message, independent of the destination or an in-flight delivery. Send captures the destination, exact text, displayed head and pending items. Limit delivery to one in flight per repository root and checkout path, even if the workspace is renamed. Keep the original name for reconciliation and saving.

Acknowledgement removes only submitted items that still match, records the receipt and snapshot head, and replays the same conditional changes as a `ReviewEdit` against overlapping reloads. An in-memory receipt belongs to the checkout that sent it. Keep the anchors of cleared drafts in that checkout's session so an already-open editor can explicitly save its changed text as pending feedback even if acknowledgement won the race. Returning from Home registers that existing composer session again without resetting the editor. Never recreate the unchanged delivered text.

The T3 adapter checks for pending input and sends with `--json`. T3 can still take the message as an answer if input becomes pending between those calls. Map `delivery: "answered"` to `ThreadAnswered` and tell the reader what happened, with a web link when available. Missing or unreadable acknowledgements and command errors that may follow dispatch are `ThreadDeliveryUnknown`; only confirmed pre-dispatch failures are definite. None of these outcomes clears feedback.

The host treats a delivery as a pending feedback write. Home reloads and project switches wait for it and for the existing save barrier. Discovery protects its original checkout while delivery or the resulting save is outstanding. Closing joins delivery workers before draining the save worker, so the window can stay up to the port's timeout while a send finishes. If a feedback write still fails, the first close request is refused with a notice and the next one closes. Core still validates the root, name and checkout path before applying a result.

### Files of the checkout (`domain/files.rs`, `app/repo_tree.rs`, `app/state/files.rs`)

The Files tab (*Código* in the UI; the diff tab `Tab::Code` is *Cambios*) browses every file of the open workspace, not only the changed ones, and keeps several open at once. It reads the checkout on disk, so it shows what the agent has written even before a commit.

```rust
// domain/files.rs
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
pub enum FileContent { Text(FileText), Binary, TooLarge { bytes: u64 }, Missing }
impl FileContent { pub fn from_bytes(bytes: Vec<u8>) -> Self; }  // a NUL in the first 8000 bytes is Binary; otherwise lossy UTF-8
pub struct FileText { /* text, line starts, columns, fingerprint */ }
impl FileText {
    pub fn new(text: String) -> Self;
    pub fn as_str(&self) -> &str;
    pub fn line_count(&self) -> usize;                  // a final newline opens no extra line
    pub fn line(&self, index: usize) -> Option<&str>;   // without its `\n` or `\r\n`
    pub fn columns(&self) -> usize;                     // longest line, counted as `view::longest_line` counts
    pub fn fingerprint(&self) -> u64;                   // hash of the text
}

// app/repo_tree.rs
pub enum RepoRowKind { Dir { collapsed: bool }, File }
pub struct RepoRow { pub depth: u16, pub name: String, pub folder: String, pub path: RepoPath, pub kind: RepoRowKind }
pub struct RepoFiles { /* sorted paths and the folder tree built from them */ }
impl RepoFiles {
    pub fn new(paths: Vec<RepoPath>) -> Self;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn contains(&self, path: &RepoPath) -> bool;
    pub fn rows(&self, expanded: &BTreeSet<RepoPath>) -> Vec<RepoRow>;  // walks only open folders
    pub fn search(&self, query: &str) -> Vec<RepoRow>;                  // flat, best first, at most SEARCH_LIMIT (200)
}

// app/state/files.rs
pub struct FileBrowser {
    pub files: Load<Arc<RepoFiles>>,
    pub filter: String,
    pub expanded: BTreeSet<RepoPath>,   // folders start closed
    pub rows: Arc<Vec<RepoRow>>,        // rebuilt when files, filter or expanded change
    pub tabs: Vec<OpenFile>,            // in the order they were opened
    pub active: Option<RepoPath>,       // always one of `tabs`
    list_request: Option<u64>,
}
pub struct OpenFile { pub path: RepoPath, pub content: Load<Arc<FileContent>>, request: Option<u64> }
pub enum FilesMsg {
    Filter(String), ToggleDir(RepoPath),
    Open(RepoPath), Close(RepoPath), Step(i32),         // Step moves between open files and wraps
    Listed { request: u64, result: Result<Arc<RepoFiles>, String> },
    Read { request: u64, path: RepoPath, result: Result<FileContent, String> },
}
pub struct FileTabView { pub path: RepoPath, pub name: String, pub folder: String, pub active: bool }
// Msg::Files(FilesMsg)
// Effect::ListFiles { workspace: Workspace, request: u64, snapshot: Snapshot }, Effect::ReadFile { workspace: Workspace, request: u64, path: RepoPath }
impl AppState { pub fn file_browser(&self) -> Option<&FileBrowser>; } // of the open workspace
impl FileBrowser { pub fn active_file(&self) -> Option<&OpenFile>; pub fn tab_views(&self) -> Vec<FileTabView>; }
```

- `AppState` keeps one browser per checkout path, for the session. Its open files, filter and folders survive switching tab, workspace and Home. Drop it when its checkout leaves the listing or another repository loads. Never key it by workspace name: another checkout can take the name.
- Entering the tab lists the files with `Snapshot::Refresh` and reads the active file again. The first visit shows `Loading`; later ones keep what they had until the reply arrives. `Reload` does the same while the tab is open. A workspace kept only for recovery is never listed or read.
- `RepoFiles` is built in `run_effect`, off the UI thread. A chain of folders with a single child folder is one row, as in the changed-files tree. Folders come first, then files, each case-insensitive. `rows` costs what is open, not the size of the repository.
- A query replaces the tree with flat results. `folder` holds the rest of the path and is empty in the tree. Files whose name matches come before those where only the path does, then tighter matches, then earlier ones, then shorter paths. A query with `/` matches the path only. Typing in a repository of 50,000 files must stay within a frame.
- `Open` accepts a listed file or one that already has a tab. It activates the tab, adding it at the end when new, opens its folders in the tree and reads the file. A file already read stays on screen while it is read again. `Close` activates the next tab, or the previous one when it was the last.
- `tab_views` sets `folder` only when two open files share a name: the shortest run of parent folders that tells them apart.
- Request ids come from their own counter. `next_request` would cancel the background diff read of that pass. A reply applies to the browser and tab that asked for it, even after the reader changed workspace, and a late one is dropped.
- While the tab is open, each background pass lists the files and reads the active file, both with request 0. The listing uses `Snapshot::Skip` when the pass queued the diff read, which has just taken the snapshot, and `Snapshot::Refresh` when the comparison has a fixed end and nothing else would; never while a comment is being written. The host skips both while a foreground file read is in flight and drops their replies when one started meanwhile, so an older read never replaces a newer one. A listing that arrives for a checkout that came back from recovery opens its browser again. An equal result publishes nothing and a failed one leaves what was there.
- Adapters read the file from disk without following a link out of the checkout: a symbolic link shows its target, as Git stores it. A path with anything but plain components is rejected. A file that no longer exists is `Missing`, not an error.

**Blame.** `Vcs::blame(&self, ws, path, text: &str) -> Result<FileBlame, PortError>` attributes the text displayed in the tab. `FileBlame` (`domain/files.rs`) maps lines to shared `BlameLine { commit: Option<CommitId>, author, time: Option<i64>, summary }` entries, one per commit; `commit: None` is a line without a commit. `OpenFile.blame: Load<Arc<FileBlame>>` starts `Idle`. `FilesMsg::Blame(path)` asks for it, only for an open tab with text and only when `Idle` or `Failed`, through `Effect::Blame { workspace, request, path, text }`. `FilesMsg::Blamed { request, path, result }` applies only to the matching pending request; a mismatched line count fails. Blame is never asked on open, reload or a background pass. A successful foreground read resets blame to `Idle` even if text is unchanged; background reads reset it only if text changed. Closing the tab drops its request and result. Both adapters validate path containment without reading the file content from disk. Git feeds the view's text to `git blame --porcelain --contents -` in a temporary bare repository that can read the original history but has no original config, attributes or index. jj annotates `@` at a pinned operation without merging concurrent heads or snapshotting, and rejects attribution unless the annotation content equals the displayed text after lossy decoding. A jj working-copy commit counts as uncommitted while it has no description; Git treats an all-zero commit as uncommitted. Untracked and empty files and files in an unborn Git repository show as uncommitted. The desktop answers `files.blame { path, line }` with nil until ready, else `{ author, when, summary, uncommitted }`, `when` from `relative_time(time, now)`; `app.files.blame.version` signals completed requests and foreground reads without rebuilding the `files` section for blame alone. Action: `files_blame`.

The desktop publishes the section `files` (nil outside a workspace or before the first visit): `key` (the checkout), `state`, `error`, `filter`, `count`, `rows` (`depth`, `name`, `folder`, `path`, `dir`, `collapsed`), `tabs` (`path`, `name`, `folder`, `active`) and `file` (`path`, `state` of `loading`, `text`, `binary`, `too_large`, `missing` or `failed`, `error`, `bytes`, `lines`, `columns`, `version`). The view asks for the text line by line with `files.line { path, line }`, which answers `{ text, spans }`. `spans` is nil until the highlighter finishes and `app.syntax.version` changes. Highlighting a file does not belong to the diff's syntax generation, so a diff refresh never cancels it. Actions: `files_filter`, `files_toggle_dir`, `files_open`, `files_close` and `files_step`.

### What the views read (`app/view.rs`)

Pure functions from `&AppState` to plain data, one per region, so a view never inspects the domain:

```rust
pub fn sidebar(state: &AppState) -> Vec<SidebarProject>;       // every project; see Projects below
pub struct ProjectItem { pub name: String, pub root: String, pub active: bool, pub removable: bool }
pub fn projects(state: &AppState) -> Vec<ProjectItem>;         // Home's project list, from the same slots
pub struct HomeModel { pub reviewed: u32, pub total: u32, pub additions: u32, pub deletions: u32, pub drafts: u32, pub has_hidden: bool, pub next: Option<String>, pub cards: Vec<HomeCard>, pub settled: bool } // settled: settings, config, the live listing, every overview, legacy project seeding and every first read under hide_empty have answered, so empty cards are final
pub struct HomeCard { pub name: String, pub project: PathBuf, pub repo: String, pub title: String, pub status: ReviewStatus, pub working: bool, pub drafts: u32, pub stats: Load<DiffStats> }
pub fn home(state: &AppState) -> HomeModel;
pub struct HeaderModel { pub can_review: bool, pub name: String, pub repo: String, pub status: ReviewStatus, pub working: bool, pub base: String, pub head: String, pub files: u32, pub additions: u32, pub deletions: u32, pub drafts: u32 }
pub fn header(state: &AppState) -> Option<HeaderModel>;       // base/head are short commit ids
```

`HomeCard.title` is the first line of the head's description, or the workspace name when it is empty. `cards` holds at most five visible workspaces: those in `recent` first, latest first, then the rest of every listed project whose overview is ready, the live project first; `project` is its root and `repo` its name. The totals and `next` stay the live project's: `next` is its first workspace that is not reviewed. The palette lists the same workspaces; another project's uses `Command::OpenProjectWorkspace`, which confirms as `Msg::OpenProjectWorkspace`.

### Projects (`app/projects.rs`)

Reviu opens with every configured project. One is live, the rest are overviews ([ADR 0008](adr/0008-one-live-project-the-rest-as-overviews.md)). The live project is what `AppState.repo` and `AppState.workspaces` already hold; nothing in the live machinery changes.

```rust
// domain/config.rs
pub enum LaunchApp { Editor, Terminal }
pub struct Config { pub projects: Vec<PathBuf>, pub roots: Vec<PathBuf>, pub editor: Option<String>, pub terminal: Option<String>, pub has_projects_key: bool }

// ports
pub trait ConfigStore: Send + Sync {
    fn load(&self) -> Result<Config, PortError>;                        // missing file = default; `~` expanded; unknown keys ignored
    fn add_project(&self, path: &Path) -> Result<(), PortError>;        // appends to `projects`, keeps comments, order and formatting; no-op when a listed entry resolves to the same directory
    fn remove_project(&self, path: &Path) -> Result<(), PortError>;     // removes it from `projects`; no-op when absent
    fn seed_projects(&self, paths: &[PathBuf]) -> Result<bool, PortError>; // writes all of them only when `projects` is missing; false when it already exists
    // Every write is one read–modify–replace under an exclusive advisory lock on a sibling lock file, so two Reviu processes cannot lose each other's edits.
    fn discover(&self, roots: &[PathBuf]) -> Result<Vec<PathBuf>, PortError>; // direct children holding `.jj` or `.git`, sorted by name; a missing root is skipped
}
pub trait Launcher: Send + Sync {
    fn open_with(&self, app: &str, path: &Path) -> Result<(), PortError>; // the app name from the config, e.g. "Zed"
}
pub trait VcsFor: Send + Sync {
    fn vcs(&self, path: &Path) -> Arc<dyn Vcs>;                         // jj or Git for that checkout, as the launch picks it
}
// Ports gains `config`, `launcher` and `vcs_for`. Overview effects use `vcs_for`; the live project keeps `vcs`.

// app/projects.rs
pub fn project_paths(config: &Config, discovered: &[PathBuf]) -> Vec<(PathBuf, bool)>; // (path, declared)
pub struct ProjectSlot { pub path: PathBuf, pub declared: bool, pub overview: Load<ProjectOverview> }
pub struct ProjectOverview { pub repo: Repo, pub workspaces: Vec<WorkspaceEntry>, pub parents: BTreeMap<String, WorkspaceParent> }
// AppState gains:
pub config: Load<Config>,
pub projects: Vec<ProjectSlot>,
pub pending_open: Option<(PathBuf, String)>,       // resolved project root, workspace: waits for its own parents reply unless it opens from the task cache
pub folded_projects: BTreeSet<PathBuf>,            // session only
pub recent: Vec<(PathBuf, String)>,                // workspaces opened this session (root, name), latest first, at most 20; session only
pub open_empty: BTreeSet<PathBuf>,                 // projects whose «Sin cambios» group is unfolded; session only
pub open_stacks: BTreeSet<(PathBuf, String)>,      // rows whose `+N` is unfolded; session only
pub parents: BTreeMap<String, WorkspaceParent>,    // live project: workspace -> the workspace it is stacked on

// Msg
ConfigLoaded(Result<(Config, Vec<PathBuf>), String>),
OverviewLoaded { path: PathBuf, result: Result<(Repo, Vec<WorkspaceEntry>), String> },
OverviewStatsLoaded { path: PathBuf, workspace: String, result: Result<Diff, String> },
ParentsLoaded { root: PathBuf, request: u64, result: Result<BTreeMap<String, WorkspaceParent>, String> },
OpenProjectWorkspace { project: PathBuf, workspace: String },
SwitchFromCache { project: PathBuf },              // desktop: show the pending open from the task cache before its project lists
ProjectSwitchFailed(PathBuf),
ConfigWritten(Result<(), String>), ProjectsSeeded(Result<bool, String>), OpenWithFinished(Result<(), String>),
ToggleProject(PathBuf), ToggleEmpty(PathBuf), ToggleStack { project: PathBuf, workspace: String },
SetProjectReviewed { project: PathBuf, workspace: String, reviewed: bool },
SetProjectHidden { project: PathBuf, workspace: String, hidden: bool },
OpenIn { project: PathBuf, workspace: String, app: LaunchApp },
// Effect
LoadConfig, LoadOverview { path: PathBuf }, LoadOverviewStats { path: PathBuf, repo: Repo, workspace: Workspace },
LoadParents { path: PathBuf, repo: Repo, request: u64 }, AddProject(PathBuf), RemoveProject(PathBuf), SeedProjects(Vec<PathBuf>), SwitchProject { path: PathBuf },
OpenWith { app: String, path: PathBuf },
```

- `project_paths`: declared projects in order, then discovered ones not already declared. Compare paths after `~` expansion and trailing-slash normalization; keep the first occurrence. Pure, with a test.
- `Started` also returns `LoadConfig`. `ConfigLoaded` builds the slots and returns one `LoadOverview` per slot that is not the live project. The live project's slot reads from `AppState.workspaces`, never from its overview. Without a `projects` key and with a non-empty `settings.projects`, return one `SeedProjects` with all known roots. Clear `settings.projects` and save the settings only after `Ok(true)`, or after `Ok(false)` once the loaded config lists every legacy root by resolved path; otherwise keep them, so the next launch tries again. A failed config read shows a notice, keeps the live project as the only slot and never writes the config.
- A slot is identified by its repository root once its overview or live read resolves it; the configured spelling is kept only for config edits. Two slots that resolve to the same root (a symlink, `..`) collapse into the first, so one review is never written through two slots. Replies carry the slot's root and are dropped when it no longer matches.
- A ready live repository that no slot lists is added as a declared slot and returns `AddProject`, once both the repository and the config are loaded, whichever arrives last. This replaces appending to `settings.projects`.
- An overview reads the repository, its workspaces and their reviews with no snapshot, then its stats through the same two-slot fan-out as Home, then `LoadParents`. Overviews are read at start, on a manual reload and when the live project changes: the project that stops being live keeps its last entries as its overview, without a new read; stats still missing or in flight at that moment are requested again as overview reads, and its `working` flags are cleared because nothing refreshes them. They are not polled.
- `OpenProjectWorkspace` on the live project behaves as `OpenWorkspace`. On another project it sets `pending_open` and returns `SwitchProject`. When that project's overview lists the workspace unstacked, it also returns the workspace's task `LoadDiff`, so the read runs alongside the listing instead of after it; the desktop runs it with that project's VCS (`AppState::prefetch_project`). Its reply never opens anything by itself: before `RepoLoaded` it waits in the task cache, which the listing then filters like any other entry; after it, it fills the opened task only if the listing shows that checkout at that head and the open has no diff yet, and is cached only if nothing newer is. A newer open, or the pending open ending other than by opening that workspace, drops the read's identity, so a late reply for it is ignored. The open still issues its own `LoadDiff`, which revalidates the prefetched diff; the desktop runs its existing switch, which waits for the save barrier and pending feedback, through the same single-switch guard as the picker and Home: a newer sidebar request replaces an older sidebar one, but never cancels a picker or Home switch in flight. When `RepoLoaded` arrives for that root, core keeps the overview's parent edges and their parent-relative stats for drawing the rows, reads no stats against them, and requests a fresh parents read with a ticket for that open; that reply replaces the graph and reads the stats of every edge it changed or that has none for the listed heads. Only the matching reply settles the open: success opens on the returned parent if there is one, failure opens on `Task`, and a missing workspace leaves Home visible with a Spanish notice. Poll reads never coalesce, cancel or settle this read. A listing reload invalidates the old ticket and issues a new one from the replacement listing. A newer `OpenProjectWorkspace`, a matching `ProjectSwitchFailed`, forgetting the target project, or a cancelled or failed reload clears the pending open. Cancellation shows a short Spanish notice, including when feedback could not be saved.
- A switch to a cached task does not wait for the listing. When the overview lists the workspace unstacked, its first parents read has answered, and the task cache holds that checkout at the listed head (`AppState::can_switch_from_cache`), `OpenProjectWorkspace` reads nothing ahead, and the desktop, instead of its switch, swaps to that project's VCS, advances the switch and repository generations, and applies `SwitchFromCache` in the same frame, unless feedback is unsaved or still being written, which keeps the waiting switch. Core makes the project live on its overview's listing and graph, opens the task from the cache as an in-project warm switch does, with a live parents read and stats reads, and issues `LoadRepo` for the real listing. It sets the destination's cache entry aside while it caches the departing task, so trimming never evicts it; a waiting switch protects its pending open the same way. Until the listing answers, nothing reads a diff: the overview's path may now hold another repository, and the adapters read whatever is there. An open or a workspace reload in that window only paints. The listing must name the same root. It is applied as a poll (`refresh_workspaces`), so a moved head, a new path or a missing workspace replaces or closes the open exactly as a poll would, then the open workspace is read with a new request. An entry whose review the overview could not read takes the review the listing read; a recovery entry keeps its own. Another root or a failed listing fails the switch: Home, no live project, the project an overview again, and the desktop never gives that root the live adapter. The desktop keeps the stats reads the switch queued (`AppState::listing_is_provisional`). A stacked workspace still waits for its fresh parent, because its comparison depends on it. As in the in-project warm switch, a Git task cached before an uncommitted edit shows until its revalidating read replaces it, because the cache compares heads without the working-copy fingerprint.
- Opening from the task cache checks the cached diff against the latest listing at that moment, so a poll that moved the head between `RepoLoaded` and the pending open's parents reply never paints the older read.
- `SetProjectReviewed` and `SetProjectHidden` on the live project behave as `SetReviewed` and `SetHidden`. On an overview they change its entry and return `SaveReview` with the overview's repo, under the same rules: blocked while that entry has a `review_error`.
- `ForgetProject` on a declared slot that is not live removes the slot and returns `RemoveProject`. ⌘O and Home keep dispatching `project.switch`; the resulting `RepoLoaded` adds the project as above.
- `OpenIn` resolves the app from the config and returns `OpenWith` with the workspace path. It does nothing when the config does not name that app. `OpenWithFinished(Err(_))` shows a short Spanish notice naming the app; `Ok` changes nothing.
- `LoadParents` asks `Vcs::workspace_parents`. Read after each successful repository or overview listing and on manual reload. A live poll requests a read only when the listing's workspace heads differ from those of the last requested read, not the last successful one. Outside the dedicated open read, keep at most one live parents read in flight per resolved root. Apply its reply if the root still matches, then read the newest queued listing if heads changed while it ran. Failure keeps the previous parents and does not retry on unchanged polls; the next head change or a manual reload requests again. A listing that drops a workspace prunes its parent edges, and its reappearance counts as a head change even if it returns at the same commit. A dedicated open reply chooses the comparison without replacing a graph already refreshed by a newer poll. Background refresh also re-reads stacked row stats against the parent's commit when it re-reads a working copy. A graph change does not change an already-open comparison or replace Home stats or the full-task cache.

```rust
// domain/workspace.rs
pub struct WorkspaceParent { pub name: String, pub tip: CommitId } // the workspace stacked on, and the commit of it this one builds on
// Vcs
fn workspace_parents(&self, repo: &Repo) -> Result<BTreeMap<String, WorkspaceParent>, PortError>;
```

A workspace's tip is its working-copy commit, or that commit's parent when the working copy is empty and has no bookmark or branch. To find what workspace W is stacked on, walk the ancestors of W's working-copy commit, nearest first, excluding that commit itself, and stop at trunk. At each commit, the candidates are every workspace, W included, whose working-copy commit or tip it is. Prefer the one whose working-copy commit it is. If that leaves W alone, the commit is W's own tip: keep walking. If it leaves exactly one other workspace, that workspace is the parent and `WorkspaceParent.tip` is this commit. If it leaves several, W has no parent, so empty siblings created on the same bookmark stay side by side instead of naming each other. Parents never form a cycle. So a fresh empty workspace created on top of another one is stacked on it and has no changes of its own. Leave out the default jj workspace as a child or a parent, workspaces whose tip is trunk, and a merge on the path. Never snapshot; read jj with `--ignore-working-copy`, Git from refs and worktree HEADs.

A stacked workspace shows its own changes: its sidebar stats are `compare(parent.tip, None, Snapshot::Skip)`, not the full task, and opening it starts on `Comparison::Range { base: parent.tip, head: None }` instead of `Task`. Core accepts `parent.tip` as a range endpoint because the port returned it for this workspace. A cold open of a stacked workspace shows `Loading` rather than painting the full-task stats diff first. When parents have not loaded yet, open on `Task` and do not switch once they arrive; the next visit uses the parent. Whether a stacked workspace is empty follows its own stats, and so does whether its sidebar row waits under `hide_empty` (`sidebar_pending`), never its full-task stats. Parent-relative stats live by resolved root and survive promotion, demotion and overview reloads while the edge stays; a reread keeps the last completed result for the same workspace head and parent tip and shows it until the reread answers, so a stacked row known to be empty never shows as a row during a switch. A failed read drops it.

```rust
// app/view.rs
pub enum ProjectState { Loading, Ready, Failed(String) }
pub struct SidebarProject {
    pub path: PathBuf, pub name: String, pub live: bool, pub folded: bool, pub state: ProjectState, pub removable: bool,
    pub inert: bool,                             // listing known and nothing to list: no rows, no Sin cambios group
    pub rows: Vec<SidebarItem>, pub empty: Vec<SidebarItem>, pub empty_open: bool,
    pub rail: Vec<usize>,                        // body indices that hang from the project line, in order
}
pub struct SidebarItem {
    pub name: String, pub path: PathBuf, pub status: ReviewStatus, pub working: bool, pub active: bool, pub hidden: bool,
    pub stats: Option<DiffStats>,                // AppState::known_stats; None if unknown or failed
    pub stacked: bool,                           // indented one level, with a connector
    pub parent: Option<String>,                  // the row it builds on; None for roots
    pub more: u32,                               // `+N`: workspaces stacked on this row and not shown; 0 when none
    pub open: bool,                              // its `+N` is unfolded
}
// The model also publishes `launch: { editor: bool, terminal: bool }` so the menu shows only configured apps.
```

- Rows keep the project's workspace order. Each root is followed by its stacked workspaces, depth first, siblings in that same order. A root's direct children always show. A stacked row with descendants of its own hides them behind `more` unless it is in `open_stacks`; unfolded, all of them follow it, flattened.
- `empty` holds workspaces whose stats are ready with zero files, in order, outside the stack forest: a child of an empty workspace becomes a root. With `hide_empty` the group is empty and its row is omitted. `hide_empty` keeps its meaning in Home and the palette.
- Hidden workspaces follow `show_hidden` as today. The active row is the open workspace of the live project.
- The status circle gains `"empty"` for rows in `empty`; `working` wins over it.
- `SidebarConnectors` caches the connector layout per resolved project by the visible rows' names, order, parents and indents. The desktop publishes `connectors`: each segment has the child `name` and zero-based `row`, a zero-based `start_row` and `start` (`ring_bottom`, `ring_top` or `elbow_bottom`), `turn` for an elbow, and `last` when that elbow ends its line and is drawn rounded. Shared vertical spans tile without overlap. Stats changes that leave the topology intact reuse the layout.
- Projects keep the config's order, except that inert ones follow every other project, still in config order. A loading or failed project is never inert, and a project whose rows wait for their first read under `hide_empty` is not either, so a project moves at most once, when its rows are known.
- `rail` indexes the group's body as drawn: `rows`, then the *Sin cambios* row when shown, then `empty` while `empty_open`. It lists the roots (`!stacked`), the *Sin cambios* row and the unfolded empty rows; the project line ends at the last one and is absent when the list is empty or the project is folded.

### Command palette (`app/palette.rs`)

```rust
pub enum PaletteGroup { Workspaces, Files, Guide, Actions }
pub enum Command { OpenWorkspace(String), OpenProjectWorkspace { project: PathBuf, workspace: String }, JumpToFile(usize), GoHome, Reload, SetTab(Tab), SetLayout(DiffLayout), SetWrapCode(bool), SetTheme(ThemeChoice), ToggleReviewed, MarkSelectedSeen, ShowHidden(bool) }
pub struct PaletteItem { pub group: PaletteGroup, pub title: String, pub detail: String, pub command: Command }
pub struct PaletteState { pub query: String, pub selected: usize, pub items: Vec<PaletteItem> }
pub enum PaletteMsg { Open, Close, Query(String), Move(i32), Confirm }
```

- Items are recomputed on `Open` and `Query`, and, keeping the selected item, whenever a listing or an accepted stats reply, live or overview, changes which workspaces are visible. An empty query lists workspaces, then actions. `>` at the start limits to actions, `@` to files of the open workspace.
- Matching is a case-insensitive subsequence over the title; better matches (shorter span, earlier start) come first; ties keep group order.
- `Move` wraps around. `Confirm` closes the palette and behaves exactly as the `Msg` the command stands for.

### Choosing a comparison

The workspace starts in *Tarea completa*. Choosing *Desde la última revisión* uses the workspace's saved `reviewed_at` as the base and includes the current working copy. Resolve the saved ID once per choice. Do not silently substitute trunk for a missing base. A historical Git worktree fingerprint is not an object. Report an unavailable comparison and leave the last accepted diff intact. *Intervalo* lets the reviewer choose a listed revision for either endpoint or use the current working copy as the upper endpoint.

```rust
// Vcs, in addition to diff (the full task)
fn list_revisions(&self, ws: &Workspace) -> Result<Vec<Revision>, PortError>;
fn compare(&self, repo: &Repo, ws: &Workspace, base: &CommitId, head: Option<&CommitId>, snapshot: Snapshot) -> Result<Diff, PortError>;

// app::state
pub enum Comparison { Task, SinceReview { base: CommitId }, Range { base: CommitId, head: Option<CommitId> } }
// OpenWorkspace
pub comparison: Comparison,
pub revisions: Load<Vec<Revision>>,
pub revisions_request: Option<u64>,
pub pending_comparison: Option<Comparison>,
// Msg
ListRevisions,
RevisionsLoaded { request: u64, result: Result<Vec<Revision>, String> },
SelectComparison(Comparison),
// Effect
LoadRevisions { workspace: Workspace, request: u64 },
LoadComparison { request: u64, repo: Repo, workspace: Workspace, base: CommitId, head: Option<CommitId>, snapshot: Snapshot },
```

List up to 100 recent ancestors of the active checkout, newest first, on demand. A listing failure must not block returning to the full task. The UI sends only IDs from the active history or local stack for a custom range. Validate these in core and validate full hexadecimal object IDs at the VCS boundary, including persisted bases. Descriptions are literal text, never revision expressions. For `compare`, `None` means the current snapshot including local edits. A fixed endpoint means exactly that commit. Identify the same dirty Git working copy consistently across bases. Preserve existing isolated Git reads and jj snapshot rules.

The desktop dispatches `list_revisions` and `select_comparison` with `kind` equal to `task`, `since_review` or `range`, and full `base` and optional `head` for a range. Core resolves the last review from saved state. Expose `comparison` with `kind`, full `base` and optional `head`, `reviewed_at`, `loading`, `revisions_state`, `revisions` (commit, short, description) and optional `stack` (levels in core order with index, title, active, parent, branch, base and optional head; no position text). Use independent request identities for history and the diff. Accept a comparison and its diff together only on success. A stale completion cannot change the active view. Reload reuses the active choice. Leaving the workspace discards transient choices. Keep Home stats, current workspace head and the full-task cache independent of a range.

### Local stacks

```rust
// domain/workspace.rs
pub struct StackGraph { pub base: CommitId, pub base_name: String, pub head: CommitId, pub nodes: Vec<StackNode> }
pub struct StackNode {
    pub commit: CommitId, pub parents: Vec<CommitId>, pub description: String,
    pub refs: Vec<String>, pub workspaces: Vec<String>, pub empty: bool,
}
// Vcs
fn stack_graph(&self, ws: &Workspace) -> Result<Option<StackGraph>, PortError>;
```

Discover the graph for the active workspace without a snapshot or network access. Use the same fork point as the full task. The head is a real commit, even for a dirty Git worktree. The base name identifies trunk. Each node describes one local commit above the base with its actual parent IDs, first description line, local branches or bookmarks and workspace names. Include unnamed intermediate commits, the active path, and every local descendant of a commit on the active path that leads to a named tip, so siblings that branch anywhere on the path are part of the tree (jj: `(base..head) | ((base..head):: & ::(bookmarks() | working_copies()))`). Git does not need to detect empty commits. An empty, unbookmarked jj working copy directly above a bookmark can represent that same level. Exclude remote bookmarks and avoid treating conflicting bookmarks as a unique tip. Missing or ambiguous history must never silently change the displayed comparison.

```rust
// app/stack.rs
pub struct Stack { pub checkout: CommitId, pub current: usize, pub levels: Vec<StackLevel> }
pub struct StackLevel {
    pub commit: CommitId, pub label: String, pub description: String,
    pub parent: Option<usize>,   // index of the level it sits on; None only for trunk at index 0
    pub branch: bool,            // off the main line: drawn indented one step
}
impl Stack { pub fn suggested_range(&self, index: usize) -> (&CommitId, Option<&CommitId>); } // (parent's commit, None for the current level)
// OpenWorkspace
pub stack: Option<Stack>,
// Effect
LoadStack { workspace: Workspace, request: u64 },
// Msg
StackLoaded { request: u64, stack: Option<Stack> },
```

Discover local levels off the UI thread after a successful diff load. Discard old responses on navigation or a newer diff request. In core, build the tree of named levels above the task base: a level is a named tip (counted once per commit), and its parent is the nearest named ancestor, or trunk. Skip unnamed intermediate commits. Keep trunk at index zero. The main line is the active path from trunk to the checkout plus the chain above the checkout while each level has exactly one child; every other level is a branch. `levels` keeps trunk at index zero and every level after its parent; siblings are ordered by label without regard to case, and each level's subtree follows it before the next sibling. The view draws them in reverse, newest first. Indent never exceeds one step: a branch's own descendants are branches too. Discard incomplete graphs above 4096 commits and reject a task graph if the fork or checkout changed after the diff was read. Keep the actual checkout ID even when folding an empty jj workspace into its parent. Hide the indicator when the tree has fewer than two levels above trunk or on ambiguous merge ancestry. Keep the accepted diff on lookup failure.

Choosing a level applies `suggested_range` at once with `SelectComparison`, without the comparison dialog: for the current level the upper endpoint is the working copy, for another level that fixed revision, and the base is its parent's commit. Selecting the trunk row is not offered. The revision control in the header still opens the dialog, where the reader can change either endpoint. Accept only IDs in the active stack, the active revision list or the workspace's own parent tip. Resolve aliases to one row and keep repository text literal. The history limit applies to the log, independently of named stack tips. The header control shows only the branch icon; `HeaderModel` carries no position text.

Each published level carries `spine` (a segment with `starts_at_marker` and `ends_at_marker`, or nil), `elbow`, and `branch_rows` (the number of row heights in that level's branch-lane segment). Core derives them from the parent edges so the main spine stops at its highest attached level and the spans do not overlap.

The header follows the anchored `ui.popover` pattern in `.refs/zgx/crates/zgx-script/examples/popups/app.luau` and the placement used in `.refs/zeron/apps/zgx/ui/ds/dropdown.luau`. Use the shared button for activation and focus.

### Local draft comments

`Msg::AddFileDraft { id: String, workspace: String, base: CommitId, head: CommitId, path: RepoPath, body: String }` creates a `Target::File(RepoPath)` with the same identity, validation, save and recovery rules as a line draft. Require an exact path in the displayed diff, including folded or binary files. The desktop action `add_file_draft` carries the project-scoped `workspace_key` and the full `code.base`, `code.head`, workspace and path captured at composition time. Never invent a side or line number for a file. `TreeRowView.drafts: u32` counts file and line drafts for this exact path, including outdated anchors. Directories have zero.

`Msg::AddDraft { id: String, workspace: String, base: CommitId, head: CommitId, path: RepoPath, side: Side, start: u32, end: u32, body: String }` anchors a non-empty comment to a contiguous range in the displayed diff. The desktop supplies an opaque local id. Core captures the first line excerpt and rejects an empty or duplicate id. The desktop sends a stable target captured when composing, never a row index that a refresh could repurpose. Reject an add if its workspace, base, head or target changed. `Msg::EditDraft { workspace: String, id: String, body: String }` and `Msg::DeleteDraft { workspace: String, id: String }` operate by identity. Every mutation uses the existing review save, error guards and reload reconciliation. Never send drafts to T3 here.

`app::view::drafts(&AppState) -> Vec<DraftView>` exposes `id`, `body`, `path` (strings), `side` (optional `Side`), `start`, `end` (optional line numbers), `excerpt` (the anchored first line, empty for a file comment) and `outdated` (bool). Keep outdated drafts reachable even when their file is filtered out or deleted.

`Msg::SetReviewNote { workspace: String, note: String }` stores the general note on the review and saves it. The same text does not save again. A review read error blocks it, and a failed save leaves the note and drafts in place. `app::view::review_preview(&AppState) -> ReviewPreview` groups drafts by path, in draft order within each path and paths in order, and builds the message the reader would send: file location, excerpt, body, then the comments on the guide under «Sobre la guía», then the trimmed note. An outdated anchor stays in that message with its stored excerpt. Home has an empty preview. The desktop publishes it on `code.review` and edits it with `set_review_note`. Panel groups expose `ReviewFileGroup.dir` (including the trailing slash) and `.name`, `ReviewGuideItemView.stop_title` (the saved title if the stop cannot resolve), and `ReviewItemView.range: Option<String>` (absent for file comments). `revealable` on both item views says whether `RevealDraft` has a destination: the file is in the displayed diff and not hidden, or the stop is in the loaded guide (true before the guide loads). `ReviewPreview.revision` is the same short head used in its `message`. The desktop shows the groups, not the message; Copy and Send use the message. Withdrawing a draft still uses `DeleteDraft`.

`Msg::RevealDraft { workspace: String, id: String }` navigates from the comments panel without a composer session. Code comments switch to Code; a current line anchor unfolds its file and requests a scroll to its first line, and whole-file or outdated anchors use the file header if displayed. Guide points switch to Guide and select their containing stop. `Msg::SetCommentsPanelWidth(Option<u32>)` saves the preferred overlay width in window points (`None` resets to the theme minimum). The desktop clamps the rendered width to the theme minimum and 40% of the window, without discarding the preference on window resize.

### Guide (`app/guide_author.rs`, `app/state/guide.rs`, `app/guide_view.rs`)

The format, rules and commands are in [GUIDE-MODEL.md](GUIDE-MODEL.md).

- **Writing.** `cli.rs` parses `reviu guide …` before any window exists and calls `guide_author`. `prepare` validates the draft, reads every code reference at the revisions of a fresh diff and reports all the problems at once. Check and save use the same image validation, including a bounded read. The store serializes writes and expiry with an advisory lock outside the guide directory. Replacing the JSON commits the guide; a later image cleanup failure does not invalidate it. `brief` composes the instructions, the reviewer's rules, the changed files and the current guide.
- **Loading.** `Effect::LoadGuide` reads the stored guide and, when it is a new one, resolves its code off the UI thread: the diff on screen if the range is the same, otherwise the stored range. It loads when the Guide tab opens and in the background pass while that tab is open. An unchanged guide publishes nothing, and a failed background read keeps the one on screen.
- **Resolved code.** A reference holds paired rows like the split view, with the lines its range replaces. When a revision cannot be read it holds only the stored excerpt (`saved`).
- **Reading.** A stop is read while the fingerprint of its code is the one stored in `read_stops`. Editing its prose keeps the mark and changing its code removes it. Reading never marks files as seen or the task as reviewed.
- **Comments.** A comment on a line of the guide's code is an ordinary line draft when that line is in the task diff on screen. Otherwise, and for texts, it is a `Target::Guide`. Validate the clicked line's path and text against the current guide before saving. Close the composer only when the exact draft id appears.
- **Images.** The installed app bundles its interface, and a bundled script reads nothing from the disk. `host/images.rs` reads the images of the open guide and hands them to the script as `host:<path>`, the same way in every build. The desktop keeps the script host for this, so the functions it registers hold only a weak reference to the desktop.
- **Requests.** One click claims a request id for the repository and checkout. Off the UI thread, `RequestGuide` lists candidates. A thread is eligible unless it waits for the user; the port never lists another agent's helpers. Use the current guide's author if eligible, then the thread last asked for it, then `feedback_thread` if it was for this checkout, wherever they run; otherwise the only eligible thread of this checkout; otherwise a new thread, whose message says to find the one that did the work. The adapter checks for pending input immediately before sending; if detected, choose again without that thread. The CLI cannot make the check and the send atomic. A failed list does not start a thread. `ThreadAnswered` and `ThreadDeliveryUnknown` end the request without trying another thread: the message may have arrived. The view says so, links to the thread and offers to ask again. Only a guide other than the one shown when asking clears it, and expiry keeps waiting for that guide. The reader can also drop one that failed or stopped (`IgnoreGuideNotice`), never one that may have arrived. A thread counts as stopped without saving once a guide read that follows its listing finds nothing new. If that read fails, show the error and allow another request, because the stored guide cannot be trusted. Record the result on the original review even after navigation. A guide loaded with another `generated_at` satisfies the request, even if it loads before the send result. New guide timestamps have sub-second precision. Changes to `guide_request` and `read_stops` use the review's failed-write recovery, which never resends a message.
- **Waiting.** While a guide is awaited, `watch_guide` replaces the background pass for guide reads: every two seconds, whatever the repository's size, it runs `background_guide_reads` in order. `LoadGuideProgress` reads the stops announced with `reviu guide plan` and the thread's messages; every fourth turn lists the threads; the stored guide comes last. A line counts only if the thread said it in the turn of the request itself, so work it was finishing before does not show. Both are optional: when a read fails, the last text stays. Once the thread has stopped without a guide, the project's slower pass takes over and no longer reads what it says. Every reading carries the request it was made for, and every guide read a `KnownGuide`: the guide that was on screen and the stop of its thread that had already been seen. One that arrives after a newer request or guide is dropped, and only a read that began after the stop can confirm it. A request clears the previous plan and saving the guide removes it. `guide-plan.json` sits outside the guide's folder, which expiry deletes.
- **Other files.** `OtherFile` is a file of the diff that no stop references, with its `FileStatus`, its kind and the agent's note. A stale guide has none, because its references belong to another diff.
- **Rules.** `Settings.guide_rules` holds the general rules and `GuideRulesState` the two editors and the open repository's text, which `LoadGuideRules` reads from its own file. Typing changes only the state. `SaveGuideRules` and `SaveRepoGuideRules` write after a short pause in typing or when the editor loses focus, and a failed read of the repository's rules disables its editor so that nothing overwrites the file.
- **Expiry.** Do not run `SettleGuide` or `SettleGoneGuides` before settings load successfully. Keep separate countdowns for review of the current task head and absence from a successful workspace listing. When a deletion is due, re-read the markers and the guide under the lock. Verify a reviewed task with a fresh diff and a persisted review, or verify absence with a fresh listing. A failed read does not delete anything. Recheck about hourly and retry failed checks on a later pass.

### Scroll position

Without wrapping, each row scrolls sideways on its own and the rows of a file share one offset. The offset is clamped per row, so all of them get the width of the file's longest line: `view::longest_line`, measured once per file and sent with each row as `across`.

The desktop view remembers the top visible diff row per workspace. After every rows change it restores that row explicitly: core chooses the new row with `RowRestore` (`restore_after_rebuild`, `restore_after_refresh` or `restore_after_context`) and the host publishes the row and whether to keep the measured inset. The view places the row, its inset and the pinned header before that layout paints, once a layout repeats the one before (or after `LANDING_PASSES` tries): `on_visible` arrives after the paint and `ui.after(0)` has no fixed order with it, so a correction there can show one frame out of place. When a context read completes, use the reading position at completion so scrolling during the read still works. A newly mounted virtual list initially estimates row heights, so restoring the same pixel offset can land on different lines. Seed the new list with the estimated height of the rows before the mapped row. Once the row is measured, restore the distance already scrolled into it. Keep that distance in the desktop view. When the estimated list is too short to reach the saved row, seek it once with `scroll_to_row` after layout. Remeasure the first visible row on resize. Wheel input and explicit navigation cancel pending restoration. Leaving the full task saves its file-path and row anchor for restoration against the final task projection on return. Core owns row arithmetic (`file_at`, `row_of_file`, `next_change`, `RowRestore`) and requests jumps through `scroll_to`; it never stores pixels.

## Decisions

- **Repository selection.** At launch use the nearest enclosing repository marker (`.jj` wins a tie with `.git`). A linked Git worktree has a `.git` file. Never switch adapters on command failure. All Git worktrees share the primary checkout's repo identity. List the primary and linked checkouts, not every branch; exclude bare and prunable entries. Use stable worktree names, not branch names, for review storage.
- **Git range.** Follow lim's trunk order: `origin/HEAD`, `origin/main`, `main`, then `origin/master` or `master`. Compare the merge base with the final working tree, including staged, unstaged and non-ignored untracked content once. Without a known trunk use HEAD as the base for local edits. For an unborn branch use the empty tree. Neither snapshot mode may modify the repository, index or refs. The reviewed state must distinguish edits at unchanged HEAD; never label a dirty snapshot as a real Git commit.
- **Git snapshot identity.** A dirty worktree is not a commit. Its review key is `worktree:<HEAD or unborn>:<16-digit patch fingerprint>`. Use the real short HEAD and a local-changes label for display, not a shortened review key. Only full commit hashes qualify for commit-based guide paths. The working tree may differ from the listed HEAD; derive review status from the accepted diff's identity.
- **What the diff shows.** From the fork point of the workspace with trunk to the workspace's working-copy commit: everything the task changed, as a pull request would show it. An explicit comparison replaces both endpoints for the open view.
- **Freshness.** The desktop schedules one background pass at a time. Pause four seconds between passes, increasing to four times the last pass duration up to 30 seconds. Run blocking effects on workers. A manual reload, project change or newer foreground request supersedes a pending read.
- **Discovery.** An in-flight feedback send also holds its original checkout until delivery and the resulting review write finish. `review.json` stays keyed by repository root and workspace name. A replacement inherits the review and the commit-valued `feedback_sent_at`, which only reports sent for a matching head. It cannot inherit the in-memory receipt, and core ignores its saved `feedback_thread` unless the receipt path matches this checkout. Reconcile each successful local listing by workspace name and path. Retain the in-memory reviews, pending writes and cached views of surviving workspaces. Load stats for new or changed inactive entries. Rotate through one other task per pass to detect Git edits without a commit. Listing and stats always skip jj snapshots. Each composer shares only its open flag by workspace key. Retain removed workspaces with an open composer or an unacknowledged feedback write (draft or note) and exclude their paths from the pass. Recovery keeps saved drafts under the original name for the current session. When another checkout reuses that name, wait for the composer and pending feedback write to finish, then retain the name-based review and replace the checkout and its cached diff. A manual Home reload or same-root project picker result applies the same recovery guard whenever the repository root and workspaces are still retained, regardless of a transient listing failure: it checks both name and path, retries failed feedback writes, waits for the save barrier, keeps waiting while feedback writes are Pending and cancels only on Failed, and suppresses reads for recovery entries. A failed project switch restarts a current repository load that is still pending instead of stranding it. A blocked reload resumes its own repository request even if the reader opened a workspace meanwhile, and any reload or project change that abandons a repository reload clears its mark. The repository request generation advances where the host issues the repository read, covering palette reloads too. A monotonic feedback-write sequence bumps when a review write is enqueued; if it changed while a reload, project switch or picker listing was in flight, the older listing is discarded and the read is reissued instead of applying stale reviews. Keep recovery entries in the task cache with their cached diffs only while the checkout path matches, retain all cached diffs across listing errors until the next successful reconciliation, suppress checkout reads until they reappear, mark a suppressed cold diff Failed, and clear pending comparison state when recovery suppresses its read. Continue updating other workspaces. Retry failed stack lookups without clearing an accepted stack.
- **Live comparisons.** Use the same `Snapshot::Refresh` as manual reload for the open task or comparison against a working copy. A fixed pair of commits stays fixed. Keep the last accepted diff during reads and transient errors. Defer passive diff replacement while the composer is open. Only replace rows on a changed diff. Remap the reading position by file path and offset within the file, including the foreground response after a cached restore. The header always describes the accepted comparison.
- **Where state lives.** Outside the reviewed repos: `<data dir>/reviu/repos/<repo key>/<workspace key>/review.json` and `.../guides/<head commit>.json`. Each key uses a sanitized name (up to 64 characters), a hyphen and a 16-digit hex FNV-1a hash of the repo root or original workspace name, respectively. `<data dir>` is `~/Library/Application Support` on macOS. The same repository directory has a separate `handoffs.json`, mapping canonical checkout paths to thread IDs and launch timestamps. Renaming a workspace does not change this key, and reusing a name at a different path cannot inherit the old path's handoff. A malformed map yields no handoffs; the next write moves it to the first free `handoffs.json.corrupt-<timestamp>[-n]` beside the original and writes a fresh map. This does not touch `review.json`.
- **One workspace at a time.** The app opens on the repo of the directory it was launched from.
- **One instance.** `apps/desktop/src/instance.rs` holds `instance.lock` and serves `instance.sock` in the data directory; later launches forward a request and exit ([ADR 0009](adr/0009-one-instance-behind-a-socket.md)). A launcher captures `launched_at_ms` from the wall clock (milliseconds since the epoch) before any VCS lookup. A threaded launcher includes that timestamp, `T3CODE_THREAD_ID` and, when discovered, `CheckoutLocation { repo_root, checkout_path }` in the handoff frame of `instance::Request { path, target, thread, checkout, launched_at_ms }`. The launcher finds the canonical checkout through the selected VCS (`jj --ignore-working-copy root` or `git rev-parse --show-toplevel`), not by matching a workspace listing. The socket server serializes atomic writes to `handoffs.json` before dispatching opens. For the same repository root and checkout path, the store keeps the handoff with the greatest launch timestamp, regardless of connection order or open outcome. A missing timestamp counts as oldest; the later write wins ties. Failed handoff writes show the standard save notice and do not change the open result. Candidate discovery reads the handoff for the canonical path of the active checkout; a recorded handoff refreshes discovery if that repository's panel is open. The window switches via the same guard and save barrier as `⌘O`: the resolved project becomes live and the previous live project becomes an overview. Core receives `Msg::OpenCheckout(CheckoutRequest { id, path, tab, fresh_parents })` and selects the available workspace whose checkout path is the deepest prefix of `path`. If none matches, it requests one fresh listing. A workspace opened after a CLI project switch waits for its own parents reply, just like a cross-project sidebar open of a task that is not cached; the requested tab and CLI success apply only after it opens. Navigation, a newer open or a failed listing ends a pending request. The desktop drains `CheckoutOutcome`s with `AppState::take_checkout_outcomes` and answers the launcher, which exits 1 with the reason when nothing opened. A first bare launch stays on Home. A bare relaunch in a repository goes to that project's Home independently of any handoff; outside a repository it only brings the window forward on its current route.
- **zgx is pinned** to the revision cloned in `.refs/zgx`, so the reference source and the dependency are the same code.

### Comparison consistency

The accepted `DiffRange` identifies the review surface. The header totals, Guide summary, navigation, palette, context, seen fingerprints, highlighting and line targets use the accepted diff. Invalidate in-flight work, expansion and positional state that cannot be reused when either endpoint changes. `Guide::is_stale_for(&self, range: &DiffRange) -> bool` compares both endpoints. Keep drafts in the workspace review, with their original anchors. Show missing or mismatched anchors as outdated, including old-side anchors where only the base changed. A file draft needs only its path. Reject stale composer submissions without discarding text. Reviewing a past head must never mark newer changes as reviewed.

The desktop uses `code.reading_key` for scroll positions, scoped to the checkout path (plus both endpoints for historical ranges), and keeps the repository-and-name `workspace_key` for draft ownership. Historical positions include both endpoints and expire when leaving the interval because its expanded rows are discarded. The header only enables the review action when `can_review` indicates a ready diff and a readable review. The header and palette send `ToggleDisplayedReview` to record the displayed head. The sidebar sends `SetReviewed` for the live workspace even if a historical range is open. Home and the sidebar keep the live task status.
