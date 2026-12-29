mod checkout;
mod comment_editors;
pub use comment_editors::{DiffBufferPlace, park_diff_buffer, workspace_identity};
pub mod feedback;
pub mod files;
pub mod guide;
mod guide_rules;
pub mod names;
mod projects;
pub mod pull_request;
mod refresh;
use feedback::{Feedback, FeedbackEffect, FeedbackMsg, SentEdit};
mod theme;
pub use checkout::{CheckoutOutcome, CheckoutRequest};
pub use files::{FileBrowser, FileTabView, FilesMsg, OpenFile};
pub use guide::{
    CodeCell, CodeKey, CodeRow, GuideLoad, GuideLoadResult, OtherFile, ResolvedCode, ResolvedGuide,
    choose_guide_thread, guide_request_message, guide_view_request, known_guide,
};
pub use guide_rules::{
    GUIDE_DAY_OPTIONS, GuideRulesState, RepoGuideRulesView, repo_guide_rules_view,
};
pub use refresh::run_background_effect;
pub use theme::{ThemeDraft, ThemeMsg, ThemeSource};

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;

use crate::app::context::{self, ExpandedFile};
use crate::app::diff_map;
use crate::app::diff_rows::{
    ComposerLines, ContextViews, DiffRows, FileNote, FoldId, FoldPart, OutlineView, Row, SeenCache,
    SeenView, held_back,
};
use crate::app::file_tree::{TreeKind, TreeRow, file_tree_filtered_seen};
use crate::app::find::{
    FindMatch, FindMsg, FindOutcome, FindSource, FindStart, FindState, address,
};
use crate::app::palette::{self, Command, PaletteMsg, PaletteState};
use crate::app::projects::ProjectSlot;
use crate::app::stack::Stack;
use crate::app::test_outline::PendingReveal;
use crate::app::test_outline::{Outline, Outlines, RevealedTestGaps, Session, TestSort};
use crate::app::updates::{self, Changelog, UpdateCommits};
use crate::app::view;
use crate::domain::config::{Config, LaunchApp};
use crate::domain::diff::{Diff, FileDiff, FileStatus, Hunk, Line, LineKind};
use crate::domain::diff_detail::DiffDetail;
use crate::domain::markdown::MarkdownView;
use crate::domain::review::{
    Anchor, Comment, FeedbackAnswer, GuideRequest, ReviewMark, ReviewStatus, SeenMark, SentComment,
    Side, StopMark, Target, WorkspaceReview, file_lines,
};
use crate::domain::workspace::{
    CommitId, HistoryCommit, RefsVersion, Repo, RepoPath, Workspace, WorkspaceBookmarks,
    WorkspaceKey, WorkspaceKind, WorkspaceLayout, WorkspaceParent,
};
use crate::ports::{
    DiffTarget, PortError, PullRequests, ReviewStore, Snapshot, ThreadInfo, Threads, Vcs,
};

pub use crate::domain::settings::{
    DiffLayout, FileKind, FileRule, Settings, TestBody, ThemeChoice,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub enum Load<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Load<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(value) => Some(value),
            Load::Idle | Load::Loading | Load::Failed(_) => None,
        }
    }

    pub fn is_loading(&self) -> bool {
        matches!(self, Load::Loading)
    }

    pub fn is_settled(&self) -> bool {
        matches!(self, Load::Ready(_) | Load::Failed(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Home,
    Workspace { name: String, tab: Tab },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    #[default]
    Code,
    Guide,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct DiffStats {
    pub files: u32,
    pub additions: u32,
    pub deletions: u32,
}

impl DiffStats {
    pub fn of(diff: &Diff) -> DiffStats {
        let mut stats = DiffStats {
            files: diff.files.len() as u32,
            additions: 0,
            deletions: 0,
        };
        for file in &diff.files {
            stats.additions = stats.additions.saturating_add(file.additions);
            stats.deletions = stats.deletions.saturating_add(file.deletions);
        }
        stats
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub workspace: Workspace,
    pub review: WorkspaceReview,
    pub review_error: Option<String>,
    pub threads: Vec<ThreadInfo>,
    pub stats: Load<DiffStats>,
}

const READY_CACHE_LIMIT: usize = 8;
const READY_CACHE_BUDGET_BYTES: usize = 64 * 1024 * 1024;
const OVERSIZED_CACHE_ENTRY_BYTES: usize = READY_CACHE_BUDGET_BYTES / 2;

#[derive(Debug, Clone, PartialEq, Eq)]
enum ReviewEdit {
    Reviewed(Option<CommitId>),
    Hidden(bool),
    Seen {
        path: RepoPath,
        mark: Option<SeenMark>,
    },
    SeenOutside {
        path: RepoPath,
        content_fingerprint: u64,
        fingerprint: u64,
        mark: bool,
    },
    DraftAdded(Comment),
    DraftEdited {
        id: String,
        body: String,
    },
    DraftDeleted {
        id: String,
    },
    DraftRestored {
        identity: WorkspaceIdentity,
        comment: Comment,
        index: usize,
    },
    Note(String),
    ReadStop {
        id: String,
        fingerprint: Option<StopMark>,
    },
    FeedbackSent(Box<SentEdit>),
    SentResolved {
        ids: Vec<String>,
    },
    GuideRequest(Option<GuideRequest>),
    StaleGuideIgnored(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct WorkspaceIdentity {
    root: PathBuf,
    name: String,
    path: PathBuf,
    kind: WorkspaceKind,
}

impl WorkspaceIdentity {
    pub(super) fn new(root: &Path, workspace: &Workspace) -> Self {
        Self {
            root: root.to_path_buf(),
            name: workspace.name.clone(),
            path: workspace.path.clone(),
            kind: workspace.kind,
        }
    }

    fn matches(&self, workspace: &Workspace) -> bool {
        (self.name.as_str(), self.path.as_path(), self.kind) == workspace_location(workspace)
    }
}

fn workspace_location(workspace: &Workspace) -> (&str, &Path, WorkspaceKind) {
    (&workspace.name, &workspace.path, workspace.kind)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DeferredDelivery {
    Feedback(Box<SentEdit>),
    Guide(Option<GuideRequest>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingReviewEdit {
    seq: u64,
    workspace: String,
    edit: ReviewEdit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedView {
    expanded: BTreeMap<usize, ExpandedFile>,
    revealed_test_gaps: RevealedTestGaps,
    filter: String,
    collapsed: BTreeSet<RepoPath>,
    collapsed_dirs: BTreeSet<RepoPath>,
    selected: BTreeSet<usize>,
    select_anchor: Option<usize>,
    guide_stop: String,
}

impl Default for CachedView {
    fn default() -> Self {
        Self {
            expanded: BTreeMap::new(),
            revealed_test_gaps: RevealedTestGaps::new(),
            filter: String::new(),
            collapsed: BTreeSet::new(),
            collapsed_dirs: BTreeSet::new(),
            selected: BTreeSet::new(),
            select_anchor: None,
            guide_stop: "overview".to_string(),
        }
    }
}

/// The task diff of another project's workspace, read while the switch to
/// that project lists it, so opening it does not wait for the listing first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Prefetch {
    root: PathBuf,
    workspace: Workspace,
    /// The read in flight; `None` once its diff waits in the cache, which
    /// keeps it from eviction until the switch opens it.
    request: Option<u64>,
}

/// A ready task diff, by the resolved root of its project, so a project's
/// entries wait out a switch to another one within the same budget.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedWorkspace {
    root: PathBuf,
    name: String,
    /// The checkout the diff was read from, so a later listing can tell it
    /// is still the same one.
    path: PathBuf,
    kind: WorkspaceKind,
    diff: Arc<Diff>,
    view: Option<CachedView>,
    diff_bytes: usize,
    expanded_bytes: usize,
    view_overhead_bytes: usize,
}

impl CachedWorkspace {
    fn new(
        (root, path, kind): (PathBuf, PathBuf, WorkspaceKind),
        name: String,
        diff: Arc<Diff>,
        view: Option<CachedView>,
    ) -> Self {
        Self {
            root,
            path,
            kind,
            diff_bytes: diff_bytes(&diff),
            expanded_bytes: 0,
            view_overhead_bytes: view.as_ref().map_or(0, view_overhead_bytes),
            name,
            diff,
            view,
        }
    }

    /// The listed checkout is the one this diff was read from, at the same
    /// head: a Git worktree read may carry the uncommitted-state fingerprint
    /// its listing never has.
    fn shows(&self, workspace: &Workspace) -> bool {
        self.name == workspace.name
            && self.kind == workspace.kind
            && self.path == workspace.path
            && self.diff.range.head.checkout_id() == workspace.head.commit.checkout_id()
    }

    fn bytes(&self) -> usize {
        self.diff_bytes
            .saturating_add(self.expanded_bytes)
            .saturating_add(self.view_overhead_bytes)
    }
}

fn file_payload_bytes(file: &FileDiff, shared: &mut HashSet<usize>) -> usize {
    let mut bytes = file.path.as_str().len()
        + file.old_path.as_ref().map_or(0, |path| path.as_str().len())
        + file.hunks.capacity() * size_of::<Hunk>();
    for hunk in &file.hunks {
        bytes = bytes
            .saturating_add(hunk.heading.capacity())
            .saturating_add(hunk.lines.capacity() * size_of::<Line>());
        for run in hunk
            .lines
            .chunk_by(|a, b| a.text.allocation_id() == b.text.allocation_id())
        {
            let text = &run[0].text;
            if shared.insert(text.allocation_id()) {
                bytes = bytes.saturating_add(text.allocation_bytes());
            }
        }
    }
    bytes
}

fn file_diff_bytes(file: &FileDiff, shared: &mut HashSet<usize>) -> usize {
    size_of::<FileDiff>().saturating_add(file_payload_bytes(file, shared))
}

fn diff_bytes(diff: &Diff) -> usize {
    let mut bytes = size_of::<Diff>()
        .saturating_add(diff.range.base.as_str().len())
        .saturating_add(diff.range.head.as_str().len())
        .saturating_add(diff.files.capacity() * size_of::<FileDiff>());
    let mut shared = HashSet::new();
    for file in &diff.files {
        bytes = bytes.saturating_add(file_payload_bytes(file, &mut shared));
    }
    bytes
}

fn expanded_bytes(expanded: &BTreeMap<usize, ExpandedFile>, base: &Diff) -> usize {
    let mut bytes = expanded
        .len()
        .saturating_mul(size_of::<(usize, ExpandedFile)>());
    let mut shared = HashSet::new();
    for file in expanded.keys().filter_map(|&index| base.files.get(index)) {
        for hunk in &file.hunks {
            for run in hunk
                .lines
                .chunk_by(|a, b| a.text.allocation_id() == b.text.allocation_id())
            {
                shared.insert(run[0].text.allocation_id());
            }
        }
    }
    let mut seen = BTreeSet::new();
    for entry in expanded.values() {
        let pointer = Arc::as_ptr(&entry.file);
        if seen.insert(pointer) {
            bytes = bytes.saturating_add(file_diff_bytes(&entry.file, &mut shared));
        }
    }
    bytes
}

fn view_overhead_bytes(view: &CachedView) -> usize {
    let mut bytes = size_of::<CachedView>().saturating_add(view.filter.capacity());
    for path in view.collapsed.iter().chain(&view.collapsed_dirs) {
        bytes = bytes.saturating_add(size_of::<RepoPath>().saturating_add(path.as_str().len()));
    }
    for spans in view.revealed_test_gaps.values() {
        bytes = bytes
            .saturating_add(size_of::<((usize, usize), Vec<std::ops::Range<usize>>)>())
            .saturating_add(
                spans
                    .capacity()
                    .saturating_mul(size_of::<std::ops::Range<usize>>()),
            );
    }
    bytes
        .saturating_add(view.guide_stop.capacity())
        .saturating_add(view.selected.len().saturating_mul(size_of::<usize>()))
}

impl AppState {
    fn cache_root(&self) -> PathBuf {
        self.repo_root.clone().unwrap_or_default()
    }

    /// Where a live workspace's ready task is cached: its project and checkout.
    fn cache_key(&self, name: &str) -> (PathBuf, PathBuf, WorkspaceKind) {
        let (path, kind) = self
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == name)
            .map(|entry| (entry.workspace.path.clone(), entry.workspace.kind))
            .unwrap_or_default();
        (self.cache_root(), path, kind)
    }

    /// Whether the task cache holds `workspace` of project `root` as listed.
    fn caches_checkout(&self, root: &Path, workspace: &Workspace) -> bool {
        self.ready_cache
            .iter()
            .any(|cached| cached.root == root && cached.shows(workspace))
    }

    /// Removes the cached task of workspace `name` of project `root`.
    fn take_cached_of(&mut self, root: &Path, name: &str) -> Option<CachedWorkspace> {
        let position = self
            .ready_cache
            .iter()
            .position(|entry| entry.root == root && entry.name == name)?;
        self.ready_cache.remove(position)
    }

    /// The cached task of the live project's workspace `name`.
    fn cached(&self, name: &str) -> Option<&CachedWorkspace> {
        let root = self.repo_root.as_deref()?;
        self.ready_cache
            .iter()
            .find(|cached| cached.root == root && cached.name == name)
    }
}

fn cache_protected(state: &AppState, cached: &CachedWorkspace) -> bool {
    if state.prefetch.as_ref().is_some_and(|prefetch| {
        prefetch.root == cached.root && prefetch.workspace.name == cached.name
    }) || state
        .pending_open
        .as_ref()
        .is_some_and(|(root, name)| *root == cached.root && *name == cached.name)
    {
        return true;
    }
    if state.repo_root.as_deref() != Some(cached.root.as_path()) {
        return false;
    }
    let name = cached.name.as_str();
    let active = match &state.route {
        Route::Workspace { name: route, .. } => route == name,
        _ => state
            .open
            .as_ref()
            .is_some_and(|open| open.name == name && open.comparison != Comparison::Task),
    };
    active
        || state.recovery.contains(name)
        || state
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == name)
            .is_some_and(|entry| !entry.review.drafts.is_empty())
}

fn trim_cache(state: &mut AppState) {
    let mut total = state
        .ready_cache
        .iter()
        .map(CachedWorkspace::bytes)
        .sum::<usize>();
    while state.ready_cache.len() > READY_CACHE_LIMIT || total > READY_CACHE_BUDGET_BYTES {
        // A background stats update is not a visit. Keep the last reading position warm
        // even if its diff alone exceeds the budget.
        let recent = state
            .ready_cache
            .iter()
            .rposition(|entry| entry.view.is_some());
        let candidate = state
            .ready_cache
            .iter()
            .enumerate()
            .filter(|(index, entry)| Some(*index) != recent && !cache_protected(state, entry))
            .min_by_key(|(_, entry)| {
                (
                    entry.view.is_some(),
                    entry.bytes() <= OVERSIZED_CACHE_ENTRY_BYTES,
                )
            });
        let Some((index, entry)) = candidate else {
            break;
        };
        total -= entry.bytes();
        state.ready_cache.remove(index);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Comparison {
    Task,
    SinceReview {
        base: CommitId,
        mark: ReviewMark,
    },
    Range {
        base: CommitId,
        head: Option<CommitId>,
    },
}

#[derive(Debug, Clone, PartialEq)]
struct DiffPreview {
    request: u64,
    diff: Arc<Diff>,
    chosen_folds: BTreeSet<RepoPath>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenWorkspace {
    pub name: String,
    pub request: u64,
    pub diff: Load<Arc<Diff>>,
    preview: Option<DiffPreview>,
    pub comparison: Comparison,
    pub stack: Option<Stack>,
    /// Stack discovered before its diff arrived, so a parallel read is kept.
    pending_stack: Option<Option<Stack>>,
    /// The open request whose stack read is already running.
    stack_request: Option<u64>,
    pub(crate) palette_files: Vec<crate::app::palette::PaletteFile>,
    pub revisions: Load<Vec<HistoryCommit>>,
    pub revisions_request: Option<u64>,
    pub pending_comparison: Option<Comparison>,
    pub rows: Arc<DiffRows>,
    pub find: Option<FindState>,
    pub find_version: u64,
    pub(crate) detail: DiffDetail,
    pub tree: Arc<Vec<TreeRow>>,
    pub filter: String,
    pub collapsed: BTreeSet<RepoPath>,
    pub collapsed_dirs: BTreeSet<RepoPath>,
    /// Large files the reader asked to see, by the patch they asked for, until
    /// the reader leaves the workspace: unlike the rest of the view, it is not
    /// cached, so no background read can bring an old reveal back.
    pub shown_large: BTreeMap<RepoPath, u64>,
    pub seen_show_all: BTreeSet<RepoPath>,
    seen_revealed: BTreeMap<RepoPath, BTreeSet<crate::app::diff_rows::SeenGapKey>>,
    seen_cache: SeenCache,
    pub selected: BTreeSet<usize>,
    pub select_anchor: Option<usize>,
    outlines: Outlines,
    pending_context: BTreeMap<usize, u64>,
    diff_bytes: usize,
    expanded_bytes: usize,
    pub scroll_to: Option<ScrollRequest>,
    pub(super) composer_session: Option<u64>,
    pub(super) composer_lines: Option<ComposerLines>,
    composer_scroll: Option<ComposerScroll>,
    pub(super) rows_generation: u64,
    pub guide_stop: String,
    pub guide_load: GuideLoad,
    pub(super) guide_load_request: Option<u64>,
    pub(super) guide_load_foreground: bool,
    pub(super) guide_deleted: bool,
}

impl OpenWorkspace {
    pub fn displayed_diff(&self) -> Option<&Arc<Diff>> {
        self.diff.ready().or_else(|| {
            let preview = self.preview.as_ref()?;
            (self.request == preview.request && self.diff.is_loading()).then_some(&preview.diff)
        })
    }

    pub fn displayed_detail(&self) -> Option<&DiffDetail> {
        self.diff.ready().map(|_| &self.detail)
    }

    pub(super) fn anchor_file(&self, index: usize) -> Option<&FileDiff> {
        self.outlines
            .loaded
            .get(&index)
            .and_then(Option::as_ref)
            .map(|outline| outline.verified.file.as_ref())
            .or_else(|| {
                self.rows
                    .expanded
                    .get(&index)
                    .map(|entry| entry.file.as_ref())
            })
            .or_else(|| self.diff.ready()?.files.get(index))
    }

    pub fn new(name: String, request: u64) -> Self {
        Self {
            name,
            request,
            diff: Load::Loading,
            preview: None,
            comparison: Comparison::Task,
            stack: None,
            pending_stack: None,
            stack_request: None,
            palette_files: Vec::new(),
            revisions: Load::Idle,
            revisions_request: None,
            pending_comparison: None,
            rows: Arc::new(DiffRows::empty()),
            find: None,
            find_version: 0,
            detail: DiffDetail::default(),
            tree: Arc::new(Vec::new()),
            filter: String::new(),
            collapsed: BTreeSet::new(),
            collapsed_dirs: BTreeSet::new(),
            shown_large: BTreeMap::new(),
            seen_show_all: BTreeSet::new(),
            seen_revealed: BTreeMap::new(),
            seen_cache: SeenCache::default(),
            selected: BTreeSet::new(),
            select_anchor: None,
            outlines: Outlines::default(),
            pending_context: BTreeMap::new(),
            diff_bytes: 0,
            expanded_bytes: 0,
            scroll_to: None,
            composer_session: None,
            composer_lines: None,
            composer_scroll: None,
            rows_generation: 0,
            guide_stop: "overview".to_string(),
            guide_load: GuideLoad::Idle,
            guide_load_request: None,
            guide_load_foreground: false,
            guide_deleted: false,
        }
    }

    fn clear_composer_scroll(&mut self) {
        if let Some(composer) = self.composer_scroll.take()
            && self
                .scroll_to
                .is_some_and(|request| request.id == composer.request)
        {
            self.scroll_to = None;
        }
    }

    fn expire_composer_scroll(&mut self) {
        if let Some(composer) = self.composer_scroll.take()
            && (self.composer_session != Some(composer.session)
                || self.rows_generation != composer.rows_generation)
            && self
                .scroll_to
                .is_some_and(|request| request.id == composer.request)
        {
            self.scroll_to = None;
        }
    }

    fn replace_rows(&mut self, rows: Arc<DiffRows>) {
        self.rows = rows;
        self.rows_generation = self.rows_generation.wrapping_add(1);
        self.expire_composer_scroll();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollAlign {
    Start,
    Nearest,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollRequest {
    pub id: u64,
    pub row: usize,
    pub align: ScrollAlign,
    pub delta: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ComposerScroll {
    request: u64,
    session: u64,
    rows_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

impl Notice {
    fn error(text: &str) -> Self {
        Self {
            text: text.to_string(),
            error: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoticeKind {
    SettingsLoad,
    RepoOpen,
    ReviewLoad,
    DiffLoad,
    JjRefresh,
    ContextLoad,
    Comparison,
    SaveFailure,
    DraftRejected,
    GuideLoad,
    ConfigLoad,
    ConfigWrite,
    ProjectSwitch,
    ProjectAction,
    NextPending,
    OpenWith,
    Checkout,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NoticePart {
    kind: NoticeKind,
    text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartState {
    Available,
    UnsavedWork,
    SettingsNotSaved,
    Requested,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateNotice {
    Available,
    Updating,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledUpdate {
    pub build: String,
    pub bundle: PathBuf,
    pub commit: Option<CommitId>,
    pub restart: RestartState,
    /// The reader chose to restart even though unsaved text or settings are
    /// lost: what can no longer be saved must not keep the update out.
    pub discard_unsaved: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppState {
    pub(super) update_notice: Option<UpdateNotice>,
    pub(super) installed_update: Option<InstalledUpdate>,
    pub(super) changelog: Changelog,
    pub repo: Load<Repo>,
    pub workspaces: Vec<WorkspaceEntry>,
    pub show_hidden: bool,
    pub route: Route,
    pub open: Option<OpenWorkspace>,
    pub settings: Settings,
    tests: Session,
    outline_reads: BTreeSet<u64>,
    pub settings_load: Load<()>,
    pub config: Load<Config>,
    pub projects: Vec<ProjectSlot>,
    pub pending_open: Option<(PathBuf, String)>,
    pub folded_projects: BTreeSet<PathBuf>,
    pub open_empty: BTreeSet<PathBuf>,
    project_roots: BTreeMap<PathBuf, PathBuf>,
    pub parents: BTreeMap<String, WorkspaceParent>,
    pub bookmarks: BTreeMap<String, WorkspaceBookmarks>,
    pub open_stacks: BTreeSet<(PathBuf, String)>,
    pub open_levels: BTreeSet<(PathBuf, String)>,
    /// The bookmark level a sub-row click chose, resolved again against the
    /// layout the project switch reads.
    pending_open_level: Option<CommitId>,
    parent_reads: projects::ParentReads,
    last_stats: projects::LastStats,
    project_seed: Load<()>,
    verify_legacy_seed: bool,
    deferred_project_adds: Vec<PathBuf>,
    pub theme_draft: Option<ThemeDraft>,
    asks_before_closing: bool,
    pub palette: Option<PaletteState>,
    pub palette_shortcut: Option<super::shortcuts::Request>,
    pub palette_diff_row: usize,
    pub notice: Option<Notice>,
    notice_parts: Vec<NoticePart>,
    deleted_draft: Option<comment_editors::DeletedDraft>,
    pub comment_buffers: comment_editors::Buffers,
    pub next_request: u64,
    pub next_find: u64,
    pub next_scroll: u64,
    cwd: Option<PathBuf>,
    repo_load_path: Option<PathBuf>,
    next_stats: u64,
    recovery: BTreeSet<String>,
    stack_refresh: Option<u64>,
    stats_requests: BTreeMap<String, u64>,
    ready_cache: VecDeque<CachedWorkspace>,
    repo_root: Option<PathBuf>,
    /// The live project whose listing came from its overview until its own
    /// read, already requested, revalidates it.
    provisional_listing: Option<PathBuf>,
    next_review_edit: u64,
    review_edits: Vec<PendingReviewEdit>,
    deferred_deliveries: BTreeMap<WorkspaceIdentity, Vec<DeferredDelivery>>,
    /// Notes typed just before their review stopped reading, by repository root and
    /// workspace name like the review file, which a moved checkout keeps.
    held_notes: BTreeMap<(PathBuf, String), String>,
    review_load_mark: Option<u64>,
    feedback: Feedback,
    answers: BTreeMap<WorkspaceIdentity, BTreeMap<String, FeedbackAnswer>>,
    answer_requests: BTreeMap<WorkspaceIdentity, u64>,
    next_answer_request: u64,
    resolved_sent_comments: BTreeMap<WorkspaceIdentity, BTreeMap<String, SentComment>>,
    deleted_draft_ids: BTreeMap<WorkspaceIdentity, BTreeSet<String>>,
    pub guide_command: String,
    pub guide_rules: GuideRulesState,
    guide_sends: BTreeMap<u64, guide::GuideSend>,
    guide_request_errors: BTreeMap<(PathBuf, String, PathBuf), guide::FailedRequest>,
    pub(super) guide_watches: BTreeMap<String, guide::GuideRequestWatch>,
    guide_settle: BTreeMap<(String, PathBuf), (Option<CommitId>, u32)>,
    guide_settle_retry: bool,
    guide_listed: Vec<String>,
    unfiltered_listing: Option<Vec<String>>,
    guide_gone_settle: Option<(Vec<String>, u32)>,
    guide_gone_in_flight: bool,
    guide_gone_retry: bool,
    pub(super) next_guide_request: u64,
    file_browsers: BTreeMap<WorkspaceKey, FileBrowser>,
    pub(super) next_file_request: u64,
    pending_checkout: Option<checkout::PendingCheckout>,
    prefetch: Option<Prefetch>,
    checkout_outcomes: Vec<(u64, CheckoutOutcome)>,
    names: Option<Box<names::Reading>>,
    pub(super) pull_request: pull_request::State,
    pub(super) map_cache: Option<diff_map::MapCache>,
    #[cfg(feature = "test-counters")]
    pub(super) map_builds: usize,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            update_notice: None,
            installed_update: None,
            changelog: Changelog::default(),
            repo: Load::Idle,
            workspaces: Vec::new(),
            show_hidden: false,
            route: Route::Home,
            open: None,
            settings: Settings::default(),
            tests: Session::default(),
            outline_reads: BTreeSet::new(),
            settings_load: Load::Idle,
            config: Load::Idle,
            projects: Vec::new(),
            pending_open: None,
            folded_projects: BTreeSet::new(),
            open_empty: BTreeSet::new(),
            project_roots: BTreeMap::new(),
            parents: BTreeMap::new(),
            bookmarks: BTreeMap::new(),
            open_stacks: BTreeSet::new(),
            open_levels: BTreeSet::new(),
            pending_open_level: None,
            parent_reads: projects::ParentReads::default(),
            last_stats: projects::LastStats::default(),
            project_seed: Load::Idle,
            verify_legacy_seed: false,
            deferred_project_adds: Vec::new(),
            theme_draft: None,
            asks_before_closing: false,
            palette: None,
            palette_shortcut: None,
            palette_diff_row: 0,
            notice: None,
            notice_parts: Vec::new(),
            deleted_draft: None,
            comment_buffers: comment_editors::Buffers::default(),
            next_request: 0,
            next_find: 0,
            next_scroll: 0,
            cwd: None,
            repo_load_path: None,
            next_stats: 0,
            recovery: BTreeSet::new(),
            stack_refresh: None,
            stats_requests: BTreeMap::new(),
            ready_cache: VecDeque::new(),
            repo_root: None,
            provisional_listing: None,
            next_review_edit: 0,
            review_edits: Vec::new(),
            deferred_deliveries: BTreeMap::new(),
            held_notes: BTreeMap::new(),
            review_load_mark: None,
            feedback: Feedback::default(),
            answers: BTreeMap::new(),
            answer_requests: BTreeMap::new(),
            next_answer_request: 0,
            resolved_sent_comments: BTreeMap::new(),
            deleted_draft_ids: BTreeMap::new(),
            guide_command: "reviu guide".to_string(),
            guide_rules: GuideRulesState::default(),
            guide_sends: BTreeMap::new(),
            guide_request_errors: BTreeMap::new(),
            guide_watches: BTreeMap::new(),
            guide_settle: BTreeMap::new(),
            guide_settle_retry: false,
            guide_listed: Vec::new(),
            unfiltered_listing: None,
            guide_gone_settle: None,
            guide_gone_in_flight: false,
            guide_gone_retry: false,
            next_guide_request: 0,
            file_browsers: BTreeMap::new(),
            next_file_request: 0,
            pending_checkout: None,
            prefetch: None,
            checkout_outcomes: Vec::new(),
            names: None,
            pull_request: pull_request::State::default(),
            map_cache: None,
            #[cfg(feature = "test-counters")]
            map_builds: 0,
        }
    }

    /// Outcomes of `Msg::OpenCheckout` requests that settled since the last call.
    pub fn take_checkout_outcomes(&mut self) -> Vec<(u64, CheckoutOutcome)> {
        std::mem::take(&mut self.checkout_outcomes)
    }

    fn set_notice(&mut self, kind: NoticeKind, text: &str) {
        if self.notice.is_none() {
            self.notice_parts.clear();
        }
        if kind == NoticeKind::SaveFailure {
            self.notice_parts
                .retain(|part| part.kind == NoticeKind::JjRefresh);
        } else {
            self.notice_parts.retain(|part| {
                matches!(part.kind, NoticeKind::SaveFailure | NoticeKind::JjRefresh)
            });
        }
        self.notice_parts.push(NoticePart {
            kind,
            text: text.to_string(),
        });
        self.sync_notice();
    }

    fn sync_notice(&mut self) {
        self.notice = if self.notice_parts.is_empty() {
            None
        } else {
            let text = self
                .notice_parts
                .iter()
                .map(|part| part.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            Some(Notice::error(&text))
        };
    }

    pub(super) fn previewing(&self, workspace: &str) -> bool {
        self.open.as_ref().is_some_and(|open| {
            open.name == workspace && open.diff.is_loading() && open.preview.is_some()
        })
    }

    pub fn wants_diff_preview(&self, request: u64) -> bool {
        active_request(self, request)
            && self
                .open
                .as_ref()
                .is_some_and(|open| open.diff.is_loading() && open.pending_comparison.is_none())
    }

    pub fn needs_stats(&self, workspace: &str, request: u64) -> bool {
        self.stats_requests.get(workspace) == Some(&request)
    }

    /// The project whose checkout `request` prefetches, so the desktop
    /// reads it with that project's VCS rather than the live one's.
    pub fn prefetch_project(&self, request: u64) -> Option<&Path> {
        let prefetch = self.prefetch.as_ref()?;
        if prefetch.request != Some(request) {
            return None;
        }
        self.pending_open.as_ref().map(|(key, _)| key.as_path())
    }

    /// Ends the pending open by opening `name`. A prefetch of it still in
    /// flight lands in that open; a landed one is restored from the cache.
    pub(super) fn finish_pending_open(&mut self, name: &str) {
        let prefetch = self.prefetch.take().filter(|prefetch| {
            prefetch.request.is_some()
                && Some(&prefetch.root) == self.repo_root.as_ref()
                && prefetch.workspace.name == name
        });
        self.clear_pending_open();
        self.prefetch = prefetch;
    }

    /// Whether the pending open can show its workspace before its project
    /// lists: see `Msg::SwitchFromCache`.
    pub fn can_switch_from_cache(&self) -> bool {
        self.pending_open
            .as_ref()
            .is_some_and(|(root, name)| projects::cached_switch(self, root, name).is_some())
    }

    /// Whether the live project `root` awaits the read that replaces the
    /// listing its switch took from the overview.
    pub fn listing_is_provisional(&self, root: &Path) -> bool {
        self.provisional_listing.as_deref() == Some(root)
    }

    pub fn clear_pending_open(&mut self) {
        checkout::cancel_parent_wait(self);
        self.prefetch = None;
        self.pending_open = None;
        self.pending_open_level = None;
        self.parent_reads.pending_open = None;
    }

    pub fn abandon_repo_reload(&mut self) {
        self.reset_repo_reload();
        checkout::cancel(self);
        if self.pending_open.is_some() {
            self.clear_pending_open();
            self.set_notice(
                NoticeKind::ProjectSwitch,
                "Se canceló la apertura del workspace",
            );
        }
    }

    pub fn cancel_reload_for_pending_feedback(&mut self) {
        let notice = if self.has_deferred_deliveries() {
            "No se pudo guardar el recibo del feedback enviado."
        } else {
            "Hay cambios de la revisión pendientes de guardar"
        };
        self.set_notice(NoticeKind::SaveFailure, notice);
        self.abandon_repo_reload();
    }

    pub fn reset_repo_reload(&mut self) {
        self.provisional_listing = None;
        self.review_edits.clear();
        self.review_load_mark = None;
        self.repo_load_path = None;
    }

    pub fn record_repo_load_path(&mut self, path: PathBuf) {
        self.repo_load_path = Some(path);
    }

    pub fn project_key<'a>(&'a self, slot: &'a ProjectSlot) -> &'a Path {
        self.project_roots.get(&slot.path).unwrap_or(&slot.path)
    }

    pub fn retains_repo_root(&self, root: &Path) -> bool {
        self.repo_root.as_deref() == Some(root)
    }

    pub fn repo_reload_pending(&self) -> bool {
        self.review_load_mark.is_some()
    }

    pub fn repo_guide_rules_saving(&self) -> bool {
        self.guide_rules.repo_pending.is_some()
    }

    pub fn repo_guide_rules_save_failed(&self) -> bool {
        self.guide_rules.repo_save_failed
    }

    pub fn has_unsaved_repo_guide_rules(&self) -> bool {
        self.repo_guide_rules_saving() || self.guide_rules.repo_text != self.guide_rules.repo_saved
    }

    /// Whether the window has to stay open until the reader decides about unsaved work.
    pub fn ask_before_closing(&mut self, unsaved_editor: bool) -> bool {
        self.asks_before_closing = self.has_unsaved_editor(unsaved_editor)
            || self.theme_draft.as_ref().is_some_and(ThemeDraft::dirty);
        self.asks_before_closing
    }

    /// Text in the editors on screen, which only the views know, or already out of them.
    fn has_unsaved_editor(&self, on_screen: bool) -> bool {
        on_screen || self.comment_buffers.has_diff_buffers() || !self.held_notes.is_empty()
    }

    pub fn asks_before_closing(&self) -> bool {
        self.asks_before_closing
    }

    pub fn has_deferred_deliveries(&self) -> bool {
        !self.deferred_deliveries.is_empty()
    }

    fn defer_delivery(&mut self, identity: WorkspaceIdentity, edit: DeferredDelivery) {
        self.deferred_deliveries
            .entry(identity)
            .or_default()
            .push(edit);
    }

    fn listed_workspace(&self, root: &Path, name: &str) -> Option<&WorkspaceEntry> {
        let entries = if self.retains_repo_root(root) {
            self.workspaces.as_slice()
        } else {
            self.projects
                .iter()
                .filter_map(|slot| slot.overview.ready())
                .find(|overview| overview.repo.root == root)?
                .workspaces
                .as_slice()
        };
        entries.iter().find(|entry| entry.workspace.name == name)
    }

    pub fn any_review_locked(&self) -> bool {
        self.workspaces
            .iter()
            .any(|entry| entry.review_error.is_some())
    }

    pub fn review_is_locked(&self, root: &Path, workspace: &str) -> bool {
        self.listed_workspace(root, workspace)
            .is_some_and(|entry| entry.review_error.is_some())
    }

    pub fn merge_repaired_reviews(
        &self,
        repo: &Repo,
        listed: &mut [WorkspaceEntry],
        pending: impl Fn(&str) -> bool,
    ) -> BTreeSet<String> {
        if !self.retains_repo_root(&repo.root) {
            return BTreeSet::new();
        }
        let mut repaired = BTreeSet::new();
        for entry in listed {
            if entry.review_error.is_some() || !pending(&entry.workspace.name) {
                continue;
            }
            let Some(old) = self.workspaces.iter().find(|old| {
                old.review_error.is_some() && same_checkout(&old.workspace, &entry.workspace)
            }) else {
                continue;
            };
            let review = &mut entry.review;
            let held = &old.review;
            let identity = WorkspaceIdentity::new(&repo.root, &entry.workspace);
            let resolved = self.resolved_sent_comments.get(&identity);
            let deleted = self.deleted_draft_ids.get(&identity);
            // The file on disk predates the save that failed: what it says of a draft
            // or the note is older than what is held.
            review.drafts.retain(|draft| {
                held.drafts.iter().any(|kept| kept.id == draft.id)
                    || !(held
                        .sent_comments
                        .iter()
                        .chain(resolved.into_iter().flat_map(BTreeMap::values))
                        .any(|sent| sent.comment.id == draft.id)
                        || deleted.is_some_and(|ids| ids.contains(&draft.id)))
            });
            for draft in &held.drafts {
                match review.drafts.iter_mut().find(|saved| saved.id == draft.id) {
                    Some(saved) => saved.clone_from(draft),
                    None => review.drafts.push(draft.clone()),
                }
            }
            review.note.clone_from(&held.note);
            if let Some(resolved) = resolved {
                review
                    .sent_comments
                    .retain(|sent| !resolved.contains_key(&sent.id));
            }
            let sent_count = review.sent_comments.len();
            for sent in &held.sent_comments {
                if !review.sent_comments.iter().any(|saved| saved.id == sent.id) {
                    review.sent_comments.push(sent.clone());
                }
            }
            if review.sent_comments.len() != sent_count {
                review.feedback_sent_at.clone_from(&held.feedback_sent_at);
                review.feedback_thread.clone_from(&held.feedback_thread);
                review.last_mark = held.last_mark;
            }
            for (path, mark) in &held.seen {
                review
                    .seen
                    .entry(path.clone())
                    .or_insert_with(|| mark.clone());
            }
            for (path, fingerprint) in &held.seen_outside {
                review
                    .seen_outside
                    .entry(path.clone())
                    .or_insert(*fingerprint);
            }
            for (id, fingerprint) in &old.review.read_stops {
                review.read_stops.entry(id.clone()).or_insert(*fingerprint);
            }
            if review.reviewed_at.is_none() && held.reviewed_at.is_some() {
                review.reviewed_at.clone_from(&held.reviewed_at);
                review.last_mark = held.last_mark;
            }
            repaired.insert(entry.workspace.name.clone());
        }
        repaired
    }

    pub fn failed_feedback_retries(&self, failed: &BTreeSet<String>) -> Vec<Effect> {
        let Some(repo) = self.repo.ready().cloned() else {
            return Vec::new();
        };
        self.workspaces
            .iter()
            .filter(|entry| entry.review_error.is_none() && failed.contains(&entry.workspace.name))
            .map(|entry| Effect::SaveReview {
                repo: repo.clone(),
                workspace: entry.workspace.name.clone(),
                review: entry.review.clone(),
            })
            .collect()
    }

    pub fn project_switch_busy(&mut self) {
        self.set_notice(
            NoticeKind::ProjectSwitch,
            "Espera a que termine de abrirse el proyecto",
        );
    }

    pub fn draft_undo_token(&self) -> Option<u64> {
        comment_editors::undo_token(self)
    }

    pub fn clear_stale_project_notice(&mut self) -> bool {
        let cleared_undo = self.deleted_draft.take().is_some();
        if self.notice.is_none() {
            self.notice_parts.clear();
            return cleared_undo;
        }
        let before = self.notice.clone();
        self.notice_parts
            .retain(|part| part.kind == NoticeKind::SaveFailure);
        self.sync_notice();
        cleared_undo || self.notice != before
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    Names(Box<names::Message>),
    /// Shows the answer's selected site where the diff has it.
    GoToNameSite,
    UpdateChecked {
        current: CommitId,
        remote: CommitId,
    },
    UpdateRequested,
    UpdateBuildResumed,
    UpdateBuildFinished {
        succeeded: bool,
    },
    BuildInstalled {
        build: String,
        bundle: PathBuf,
        commit: Option<CommitId>,
    },
    UpdateDetailsRequested(i64),
    UpdateDetailsLoaded {
        target: CommitId,
        commits: Option<UpdateCommits>,
    },
    RestartForUpdate {
        unsaved_editor: bool,
        unsaved_settings: bool,
        discard_unsaved: bool,
    },
    UpdateRestartCancelled,
    Started {
        cwd: PathBuf,
    },
    SettingsLoaded(Result<Settings, String>),
    RepoLoaded(Result<(Repo, Vec<WorkspaceEntry>), String>),
    /// A pass's listing with the refs version read right after it, on the
    /// same worker: a bookmark or branch can move while every head stays put.
    RepoPolled {
        listing: Result<(Repo, Vec<WorkspaceEntry>), String>,
        refs: Option<RefsVersion>,
    },
    BackgroundJjFailed(&'static str),
    ForgetProject(PathBuf),
    ConfigLoaded(Result<(Config, Vec<PathBuf>), String>),
    OverviewLoaded {
        path: PathBuf,
        result: Result<(Repo, Vec<WorkspaceEntry>), String>,
    },
    ParentsLoaded {
        root: PathBuf,
        request: u64,
        result: Result<WorkspaceLayout, String>,
    },
    ParentStatsLoaded {
        root: PathBuf,
        workspace: String,
        request: u64,
        result: Result<DiffStats, String>,
    },
    LevelStatsLoaded {
        root: PathBuf,
        base: CommitId,
        head: CommitId,
        request: u64,
        result: Result<DiffStats, String>,
    },
    OverviewStatsLoaded {
        path: PathBuf,
        request: u64,
        workspace: String,
        result: Result<Diff, String>,
    },
    OpenProjectWorkspace {
        project: PathBuf,
        workspace: String,
    },
    /// The desktop switches to the pending open's project without waiting
    /// for its listing, once `AppState::can_switch_from_cache` allows it.
    SwitchFromCache {
        project: PathBuf,
    },
    ProjectSwitchFailed(PathBuf),
    ConfigWritten(Result<(), String>),
    ProjectsSeeded(Result<bool, String>),
    OpenWithFinished(Result<(), String>),
    ToggleProject(PathBuf),
    ToggleEmpty(PathBuf),
    ToggleStack {
        project: PathBuf,
        workspace: String,
    },
    ToggleLevels {
        project: PathBuf,
        workspace: String,
    },
    /// Opens a bookmark sub-row: the workspace on the range of its level at
    /// `commit`, as the accepted layout gives it when the message lands.
    OpenBookmarkLevel {
        project: PathBuf,
        workspace: String,
        commit: CommitId,
    },
    RefsVersionLoaded {
        root: PathBuf,
        version: Option<RefsVersion>,
    },
    ToggleProjectReviewed {
        project: PathBuf,
        workspace: String,
    },
    ToggleProjectHidden {
        project: PathBuf,
        workspace: String,
    },
    OpenIn {
        project: PathBuf,
        workspace: String,
        app: LaunchApp,
    },
    StatsLoaded {
        workspace: String,
        request: u64,
        result: Result<Diff, String>,
    },
    GoHome,
    OpenWorkspace(String),
    OpenCheckout(CheckoutRequest),
    Reload,
    ResumeRepoReload {
        cwd: PathBuf,
    },
    DiffPreview {
        request: u64,
        diff: Diff,
    },
    DiffLoaded {
        request: u64,
        result: Result<Diff, String>,
    },
    StackLoaded {
        request: u64,
        stack: Option<Stack>,
    },
    ListRevisions,
    RevisionsLoaded {
        request: u64,
        result: Result<Vec<HistoryCommit>, String>,
    },
    SelectComparison(Comparison),
    OpenPullRequest(i64),
    ClosePullRequest,
    PullRequestLoaded {
        request: u64,
        found: pull_request::Found,
    },
    PullRequestDue {
        request: u64,
        now: i64,
    },
    SetTab(Tab),
    SetLayout(DiffLayout),
    SetTheme(ThemeChoice),
    SetCompactHeaders(bool),
    SetGuideRailOpen(bool),
    SetCommentsPanelWidth(Option<u32>),
    SetSidebarWidth(Option<u32>),
    SetFilesWidth(Option<u32>),
    SetWrapCode(bool),
    SetMarkdownView(MarkdownView),
    OpenMarkdownFormatted(RepoPath),
    OpenMarkdownLink {
        workspace: Workspace,
        path: RepoPath,
    },
    SetFileHidden {
        kind: FileKind,
        hidden: bool,
    },
    SetApart(bool),
    SetSimplifiedTests(bool),
    SetTestBody(TestBody),
    SetStripTestIndent(bool),
    SortTests(TestSort),
    ToggleTest(usize),
    SetHideEmpty(bool),
    SetGuideRules(String),
    SaveGuideRules,
    SetRepoGuideRules(String),
    SaveRepoGuideRules,
    SetGuideDays(u32),
    GuideRulesLoaded {
        repo: Repo,
        result: Result<String, String>,
    },
    RepoGuideRulesSaved {
        repo: Repo,
        request: u64,
        rules: String,
        result: Result<(), String>,
    },
    SetFilter(String),
    ToggleDir(RepoPath),
    ClickFile {
        file: usize,
        shift: bool,
        toggle: bool,
    },
    ExpandContext(FoldClick),
    ExpandSeen(FoldClick),
    OutlineLoaded {
        request: u64,
        file: usize,
        outline: Option<Arc<Outline>>,
    },
    ContextLoaded {
        request: u64,
        file: usize,
        result: Result<ExpandedFile, String>,
    },
    ToggleCollapsed(usize),
    /// Shows a file held back for its size, until its patch changes.
    ShowLargeFile(usize),
    /// 0 holds back no file.
    SetLargeDiffLines(u32),
    /// Collapses or expands every visible file at once. `from_row` is the
    /// row being read, so its file stays in view after the rows change.
    SetAllCollapsed {
        collapsed: bool,
        from_row: Option<usize>,
    },
    ToggleSeen(usize),
    ToggleSeenView(usize),
    MarkSelectedSeen,
    NextChangedFile {
        from_row: usize,
    },
    NextChange {
        from_row: usize,
    },
    PrevChange {
        from_row: usize,
    },
    NextFile {
        from_row: usize,
    },
    PrevFile {
        from_row: usize,
    },
    ScrollApplied(u64),
    OpenNextPending,
    MarkCompletedReview,
    OpenCompletedComments,
    OpenFooterWorkspace {
        project: PathBuf,
        workspace: String,
    },
    ToggleDisplayedReview,
    SetReviewed {
        workspace: String,
        reviewed: bool,
    },
    SetHidden {
        workspace: String,
        hidden: bool,
    },
    AddFileDraft {
        id: String,
        workspace: String,
        base: CommitId,
        head: CommitId,
        path: RepoPath,
        body: String,
    },
    AddDraft {
        id: String,
        workspace: String,
        base: CommitId,
        head: CommitId,
        path: RepoPath,
        side: Side,
        start: u32,
        end: u32,
        body: String,
    },
    EditDraft {
        workspace: String,
        id: String,
        body: String,
    },
    DeleteDraft {
        workspace: String,
        id: String,
    },
    ScrollToDraft {
        workspace: String,
        id: String,
    },
    RevealDraft {
        workspace: String,
        id: String,
    },
    ResolveSentComment {
        workspace: String,
        id: String,
    },
    ParkReply {
        workspace: String,
        sent_id: String,
    },
    ResolveAllSent {
        workspace: String,
    },
    RevealSent {
        workspace: String,
        id: String,
    },
    RevealMove {
        workspace: String,
        path: RepoPath,
        side: Side,
        line: u32,
        destination: (RepoPath, Side, u32),
    },
    ScrollToComposer {
        row: usize,
        session: u64,
        delta: f64,
    },
    SetComposerSession {
        session: Option<u64>,
    },
    SetLineComposerSession {
        session: u64,
        lines: ComposerLines,
    },
    SetReviewNote {
        workspace: String,
        note: String,
    },
    AddGuideDraft {
        id: String,
        workspace: String,
        point: String,
        title: String,
        body: String,
    },
    AddReplyDraft {
        id: String,
        workspace: String,
        sent_id: String,
        body: String,
    },
    AddGuideLineDraft {
        id: String,
        workspace: String,
        key: CodeKey,
        path: RepoPath,
        text: String,
        side: Side,
        number: u32,
        body: String,
    },
    GuideLoaded {
        request: u64,
        workspace: String,
        known: guide::KnownGuide,
        result: Result<GuideLoadResult, String>,
    },
    SelectStop(String),
    NextStop,
    PrevStop,
    ReadStop {
        id: String,
        read: bool,
    },
    ReadAndNext,
    RequestGuide,
    /// Hides what is said of the guide on screen: that it is stale, or that a request
    /// for another one came to nothing.
    IgnoreGuideNotice,
    GuideRequested {
        request: u64,
        result: Result<ThreadInfo, guide::GuideRequestFailure>,
    },
    GuideCandidatesLoaded {
        workspace: String,
        attempt: u64,
        result: Result<Vec<ThreadInfo>, String>,
    },
    GuideProgressLoaded {
        workspace: String,
        request: u64,
        progress: guide::GuideProgress,
    },
    GuideSettled {
        repo: Repo,
        workspace: Workspace,
        result: Result<bool, String>,
    },
    GuidesSettled {
        repo: Repo,
        result: Result<(), String>,
    },
    CheckGuideExpiry {
        hourly: bool,
    },
    SetGuideCommand(String),
    ShowHidden(bool),
    Palette(PaletteMsg),
    Find(FindMsg),
    FindMatches {
        request: u64,
        result: FindOutcome,
    },
    Theme(ThemeMsg),
    Feedback(FeedbackMsg),
    Files(FilesMsg),
    AnswersLoaded {
        request: u64,
        repo_root: PathBuf,
        workspace: Workspace,
        result: Result<BTreeMap<String, FeedbackAnswer>, String>,
    },
    Saved(Result<(), String>),
    DismissNotice,
    KeepEditing,
    ProjectActionStarted,
    ProjectActionFailed(String),
    UndoDraftDelete(u64),
    DismissDraftUndo(u64),
    DraftUndoExpired(u64),
    PaletteShortcutHandled(u64),
    ToggleLayout,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Names(Box<names::Work>),
    InstallUpdate,
    LoadUpdateDetails(CommitId),
    Feedback(FeedbackEffect),
    ExpireDraftUndo {
        token: u64,
        delay: std::time::Duration,
    },
    LoadSettings,
    LoadConfig,
    LoadOverview {
        path: PathBuf,
    },
    LoadParents {
        path: PathBuf,
        repo: Repo,
        request: u64,
    },
    LoadParentStats {
        repo: Repo,
        workspace: Workspace,
        base: CommitId,
        request: u64,
    },
    LoadLevelStats {
        repo: Repo,
        workspace: Workspace,
        base: CommitId,
        head: CommitId,
        request: u64,
    },
    LoadOverviewStats {
        path: PathBuf,
        request: u64,
        repo: Repo,
        workspace: Workspace,
    },
    AddProject(PathBuf),
    RemoveProject(PathBuf),
    SeedProjects(Vec<PathBuf>),
    SwitchProject {
        path: PathBuf,
    },
    OpenWith {
        app: String,
        path: PathBuf,
    },
    SaveSettings(Settings),
    LoadGuideRules {
        repo: Repo,
    },
    SaveGuideRules {
        repo: Repo,
        request: u64,
        rules: String,
    },
    LoadRepo {
        cwd: PathBuf,
    },
    /// The background pass's listing, which also reads the refs version.
    PollRepo {
        cwd: PathBuf,
    },
    LoadStats {
        repo: Repo,
        workspace: Workspace,
        request: u64,
    },
    LoadContext {
        request: u64,
        workspace: Workspace,
        diff: Arc<Diff>,
        file: usize,
        gap: usize,
        whole: bool,
        previous: Option<ExpandedFile>,
    },
    LoadContextGaps {
        request: u64,
        workspace: Workspace,
        diff: Arc<Diff>,
        file: usize,
        gaps: Vec<usize>,
        previous: Option<ExpandedFile>,
    },
    LoadDiff {
        request: u64,
        repo: Repo,
        workspace: Workspace,
        snapshot: Snapshot,
    },
    FindMatches {
        request: u64,
        query: String,
        source: Arc<FindSource>,
    },
    ListFiles {
        workspace: Workspace,
        request: u64,
        snapshot: Snapshot,
    },
    ReadFile {
        workspace: Workspace,
        request: u64,
        path: RepoPath,
    },
    Blame {
        workspace: Workspace,
        request: u64,
        path: RepoPath,
        text: String,
    },
    LoadStack {
        workspace: Workspace,
        request: u64,
        known: Vec<Workspace>,
    },
    LoadRevisions {
        workspace: Workspace,
        request: u64,
    },
    LoadComparison {
        request: u64,
        repo: Repo,
        workspace: Workspace,
        base: CommitId,
        head: Option<CommitId>,
        snapshot: Snapshot,
    },
    LoadAnswers {
        request: u64,
        repo: Repo,
        workspace: Workspace,
    },
    LoadPullRequest {
        request: u64,
        repo: Repo,
        workspace: Workspace,
    },
    RefreshPullRequest {
        request: u64,
        delay: std::time::Duration,
    },
    SaveReview {
        repo: Repo,
        workspace: String,
        review: WorkspaceReview,
    },
    SaveGuideRequest {
        repo: Repo,
        workspace: String,
        request: GuideRequest,
    },
    LoadGuide {
        request: u64,
        repo: Repo,
        workspace: Workspace,
        current: Option<Arc<Diff>>,
        known: guide::KnownGuide,
    },
    LoadGuideCandidates {
        repo: Repo,
        workspace: Workspace,
        attempt: u64,
    },
    LoadGuideProgress {
        repo: Repo,
        workspace: Workspace,
        thread_id: String,
        request: u64,
    },
    RequestGuide {
        request: u64,
        repo: Repo,
        workspace: Workspace,
        known: Vec<String>,
        update: bool,
        command: String,
    },
    SettleGuide {
        repo: Repo,
        workspace: Workspace,
        reviewed_head: Option<CommitId>,
        days: u32,
    },
    SettleGoneGuides {
        repo: Repo,
        live: Vec<String>,
        days: u32,
    },
}

#[derive(Clone)]
pub struct Ports {
    pub vcs: Arc<dyn Vcs>,
    pub reviews: Arc<dyn ReviewStore>,
    pub guides: Arc<dyn crate::ports::GuideStore>,
    pub answers: Arc<dyn crate::ports::AnswerStore>,
    pub threads: Arc<dyn Threads>,
    pub settings: Arc<dyn crate::ports::SettingsStore>,
    pub config: Arc<dyn crate::ports::ConfigStore>,
    pub launcher: Arc<dyn crate::ports::Launcher>,
    pub vcs_for: Arc<dyn crate::ports::VcsFor>,
    pub pull_requests: Arc<dyn PullRequests>,
}

pub fn run_effect(ports: &Ports, effect: Effect) -> Msg {
    run_effect_with_preview(ports, effect, None)
}

pub fn run_effect_with_preview(
    ports: &Ports,
    effect: Effect,
    preview: Option<&mut dyn FnMut(Msg)>,
) -> Msg {
    match effect {
        Effect::Names(_) => unreachable!("the host runs name searches"),
        Effect::InstallUpdate => Msg::UpdateBuildFinished { succeeded: false },
        Effect::FindMatches {
            request,
            query,
            source,
        } => Msg::FindMatches {
            request,
            result: crate::app::find::search(&source, &query),
        },
        Effect::LoadUpdateDetails(target) => Msg::UpdateDetailsLoaded {
            target,
            commits: None,
        },
        Effect::Feedback(effect) => feedback::run(ports, effect),
        Effect::ExpireDraftUndo { .. } => unreachable!("the host schedules draft undo expiry"),
        Effect::RefreshPullRequest { .. } => {
            unreachable!("the host schedules pull request refreshes")
        }
        Effect::LoadSettings => {
            Msg::SettingsLoaded(ports.settings.load().map_err(|error| error.to_string()))
        }
        Effect::LoadGuideRules { repo } => Msg::GuideRulesLoaded {
            repo: repo.clone(),
            result: ports
                .settings
                .guide_rules(&repo)
                .map_err(|error| error.to_string()),
        },
        Effect::SaveGuideRules {
            repo,
            request,
            rules,
        } => {
            let result = ports
                .settings
                .save_guide_rules(&repo, &rules)
                .map_err(|error| error.to_string());
            Msg::RepoGuideRulesSaved {
                repo,
                request,
                rules,
                result,
            }
        }
        Effect::SaveSettings(settings) => Msg::Saved(
            ports
                .settings
                .save(&settings)
                .map_err(|error| error.to_string()),
        ),
        Effect::LoadRepo { cwd } => Msg::RepoLoaded(list_repo(ports, &cwd).map_err(vcs_error)),
        Effect::PollRepo { cwd } => {
            let listing = list_repo(ports, &cwd);
            let refs = match listing.as_ref() {
                Ok((repo, _)) => match ports.vcs.refs_version(repo) {
                    Ok(refs) => refs,
                    Err(error) => {
                        if let Some(text) = jj_recovery_hint(&error) {
                            return Msg::BackgroundJjFailed(text);
                        }
                        None
                    }
                },
                Err(_) => None,
            };
            refresh::background_reply(listing, |listing| Msg::RepoPolled { listing, refs })
        }
        effect @ (Effect::LoadConfig
        | Effect::LoadOverview { .. }
        | Effect::LoadOverviewStats { .. }
        | Effect::LoadParents { .. }
        | Effect::LoadParentStats { .. }
        | Effect::LoadLevelStats { .. }
        | Effect::AddProject(_)
        | Effect::RemoveProject(_)
        | Effect::SeedProjects(_)
        | Effect::SwitchProject { .. }
        | Effect::OpenWith { .. }) => projects::run_effect(ports, effect),
        Effect::LoadStats {
            repo,
            workspace,
            request,
        } => {
            let result = ports
                .vcs
                .diff(&repo, &workspace, Snapshot::Skip)
                .map_err(|error| error.to_string());
            Msg::StatsLoaded {
                workspace: workspace.name,
                request,
                result,
            }
        }
        Effect::LoadContext {
            request,
            workspace,
            diff,
            file,
            gap,
            whole,
            previous,
        } => {
            if whole
                && let Some(original) = diff.files.get(file)
                && matches!(original.status, FileStatus::Added | FileStatus::Deleted)
            {
                return Msg::OutlineLoaded {
                    request,
                    file,
                    outline: Outline::from_patch(original),
                };
            }
            let result = diff
                .files
                .get(file)
                .ok_or_else(|| "missing file".to_owned())
                .and_then(|original| {
                    let path = original.old_path.as_ref().unwrap_or(&original.path);
                    let source = ports
                        .vcs
                        .file_at(&workspace, &diff.range.base, path)
                        .map_err(|error| error.to_string())?;
                    let current = previous
                        .as_ref()
                        .map_or(original, |entry| entry.file.as_ref());
                    if whole {
                        context::whole(original, &source)
                    } else {
                        context::expand(current, gap, &source)
                    }
                    .ok_or_else(|| "context does not match the patch".to_owned())
                });
            if whole {
                Msg::OutlineLoaded {
                    request,
                    file,
                    outline: result.ok().and_then(Outline::from_context),
                }
            } else {
                Msg::ContextLoaded {
                    request,
                    file,
                    result,
                }
            }
        }
        Effect::LoadContextGaps {
            request,
            workspace,
            diff,
            file,
            gaps,
            previous,
        } => {
            let result = diff
                .files
                .get(file)
                .ok_or_else(|| "missing file".to_owned())
                .and_then(|original| {
                    let path = original.old_path.as_ref().unwrap_or(&original.path);
                    let source = ports
                        .vcs
                        .file_at(&workspace, &diff.range.base, path)
                        .map_err(|error| error.to_string())?;
                    let current = previous
                        .as_ref()
                        .map_or(original, |entry| entry.file.as_ref());
                    context::expand_gaps(current, &gaps, &source)
                        .ok_or_else(|| "context does not match the patch".to_owned())
                });
            Msg::ContextLoaded {
                request,
                file,
                result,
            }
        }
        Effect::LoadDiff {
            request,
            repo,
            workspace,
            snapshot,
        } => {
            let result = match preview {
                Some(send) => ports.vcs.open_diff(
                    &repo,
                    &workspace,
                    DiffTarget::Task,
                    snapshot,
                    &mut |diff| send(Msg::DiffPreview { request, diff }),
                ),
                None => ports.vcs.diff(&repo, &workspace, snapshot),
            }
            .map_err(vcs_error);
            Msg::DiffLoaded { request, result }
        }
        Effect::LoadStack {
            workspace,
            request,
            known,
        } => {
            // Discovery is optional. Its failure must not invalidate the accepted diff.
            let stack = ports
                .vcs
                .stack_with_known(&workspace, &known)
                .ok()
                .flatten()
                .and_then(Stack::from_graph);
            Msg::StackLoaded { request, stack }
        }
        Effect::LoadRevisions { workspace, request } => {
            let result = ports
                .vcs
                .list_revisions(&workspace)
                .map_err(|error| error.to_string());
            Msg::RevisionsLoaded { request, result }
        }
        Effect::LoadComparison {
            request,
            repo,
            workspace,
            base,
            head,
            snapshot,
        } => {
            let result = match preview {
                Some(send) => ports.vcs.open_diff(
                    &repo,
                    &workspace,
                    DiffTarget::Compare {
                        base: &base,
                        head: head.as_ref(),
                    },
                    snapshot,
                    &mut |diff| send(Msg::DiffPreview { request, diff }),
                ),
                None => ports
                    .vcs
                    .compare(&repo, &workspace, &base, head.as_ref(), snapshot),
            }
            .map_err(vcs_error);
            Msg::DiffLoaded { request, result }
        }
        Effect::LoadAnswers {
            request,
            repo,
            workspace,
        } => {
            let result = ports
                .answers
                .load(&repo, &workspace.name)
                .map_err(|error| error.to_string());
            Msg::AnswersLoaded {
                request,
                repo_root: repo.root,
                workspace,
                result,
            }
        }
        Effect::LoadPullRequest {
            request,
            repo,
            workspace,
        } => Msg::PullRequestLoaded {
            request,
            found: pull_request::find(ports, &repo, &workspace),
        },
        Effect::SaveReview {
            repo,
            workspace,
            review,
        } => Msg::Saved(
            ports
                .reviews
                .save(&repo, &workspace, &review)
                .map_err(|error| error.to_string()),
        ),
        Effect::SaveGuideRequest {
            repo,
            workspace,
            request,
        } => Msg::Saved(
            ports
                .reviews
                .load(&repo, &workspace)
                .and_then(|mut review| {
                    review.guide_request = Some(request);
                    ports.reviews.save(&repo, &workspace, &review)
                })
                .map_err(|error| error.to_string()),
        ),
        effect @ (Effect::ListFiles { .. } | Effect::ReadFile { .. } | Effect::Blame { .. }) => {
            files::run_effect(ports, effect)
        }
        effect @ (Effect::LoadGuide { .. }
        | Effect::LoadGuideCandidates { .. }
        | Effect::LoadGuideProgress { .. }
        | Effect::RequestGuide { .. }
        | Effect::SettleGuide { .. }
        | Effect::SettleGoneGuides { .. }) => guide::run_effect(ports, effect),
    }
}

fn jj_recovery_hint(error: &PortError) -> Option<&'static str> {
    match error {
        PortError::JjDivergentOperations => Some(
            "jj tiene operaciones divergentes en este repositorio. Ejecuta `jj status` en él y vuelve a intentarlo.",
        ),
        PortError::JjStaleWorkingCopy => Some(
            "La copia de trabajo de jj está desactualizada. Ejecuta `jj workspace update-stale` y vuelve a intentarlo.",
        ),
        PortError::JjWorkingCopyBusy => Some(
            "Otro comando de jj mantiene bloqueada la copia de trabajo. Espera a que termine y vuelve a intentarlo.",
        ),
        _ => None,
    }
}

fn vcs_error(error: PortError) -> String {
    jj_recovery_hint(&error).map_or_else(|| error.to_string(), str::to_owned)
}

fn load_repo(
    ports: &Ports,
    vcs: &dyn Vcs,
    cwd: &Path,
    threads: impl Fn(&Workspace) -> Vec<ThreadInfo>,
) -> Result<(Repo, Vec<WorkspaceEntry>), PortError> {
    let repo = vcs.repo(cwd)?;
    let workspaces = vcs.workspaces(&repo)?;
    let entries = workspaces
        .into_iter()
        .map(|workspace| {
            let (review, review_error) = match ports.reviews.load(&repo, &workspace.name) {
                Ok(review) => (review, None),
                Err(error) => (WorkspaceReview::default(), Some(error.to_string())),
            };
            WorkspaceEntry {
                threads: threads(&workspace),
                workspace,
                review,
                review_error,
                stats: Load::Idle,
            }
        })
        .collect();
    Ok((repo, entries))
}

pub fn update(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    let shortcuts = state
        .palette
        .as_ref()
        .map(|_| palette::shortcut_actions(state).collect::<Vec<_>>());
    if let Msg::Names(msg) = msg {
        return names::update(state, *msg);
    }
    let mut effects = reduce(state, msg);
    names::reconcile(state, &mut effects);
    pull_request::reconcile(state, &mut effects);
    let mut discard_preview_rows = false;
    if let Some(open) = &mut state.open
        && open.find.is_some()
        && !matches!(&state.route, Route::Workspace { name, tab: Tab::Code } if *name == open.name)
    {
        close_find(open);
    }
    if let Some(open) = &mut state.open
        && let Some(preview) = &open.preview
        && (preview.request != open.request
            || !open.diff.is_loading()
            || state.route == Route::Home)
    {
        open.preview = None;
        if open.diff.ready().is_none() {
            close_find(open);
            open.replace_rows(Arc::new(DiffRows::empty()));
            open.tree = Arc::default();
            open.scroll_to = None;
            discard_preview_rows = true;
        }
    }
    if discard_preview_rows {
        install_rows(state, Arc::new(DiffRows::empty()));
    }
    if let Some(shortcuts) = shortcuts
        && state.palette.is_some()
        && shortcuts.into_iter().ne(palette::shortcut_actions(state))
    {
        refresh_palette(state);
    }
    feedback::sync_checkout(state, &mut effects);
    request_outlines(state, &mut effects);
    diff_map::refresh(state);
    effects
}

fn list_repo(ports: &Ports, cwd: &Path) -> Result<(Repo, Vec<WorkspaceEntry>), PortError> {
    load_repo(ports, ports.vcs.as_ref(), cwd, |workspace| {
        workspace.checkout_path().map_or_else(Vec::new, |path| {
            ports.threads.for_workspace(path).unwrap_or_default()
        })
    })
}

fn reduce(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    match msg {
        Msg::Names(msg) => names::update(state, *msg),
        Msg::GoToNameSite => names::go_to_site(state),
        Msg::UpdateChecked { current, remote } => {
            if state.installed_update.is_none() {
                state.update_notice = match state.update_notice {
                    notice @ Some(UpdateNotice::Updating) => notice,
                    _ if current == remote => None,
                    notice @ Some(UpdateNotice::Failed) => notice,
                    _ => Some(UpdateNotice::Available),
                };
                state.changelog.head = Some(remote);
            }
            Vec::new()
        }
        Msg::UpdateRequested => {
            if matches!(
                state.update_notice,
                Some(UpdateNotice::Available | UpdateNotice::Failed)
            ) {
                state.update_notice = Some(UpdateNotice::Updating);
                return vec![Effect::InstallUpdate];
            }
            Vec::new()
        }
        Msg::UpdateBuildResumed => {
            state.update_notice = Some(UpdateNotice::Updating);
            Vec::new()
        }
        Msg::UpdateBuildFinished { succeeded } => {
            if state.update_notice == Some(UpdateNotice::Updating) {
                state.update_notice = (!succeeded).then_some(UpdateNotice::Failed);
            }
            Vec::new()
        }
        Msg::UpdateDetailsRequested(now) => updates::request(state, now),
        Msg::UpdateDetailsLoaded { target, commits } => {
            state.changelog.loaded(target, commits);
            Vec::new()
        }
        Msg::BuildInstalled {
            build,
            bundle,
            commit,
        } => {
            let restart = match &state.installed_update {
                Some(notice) => {
                    if notice.build == build && notice.bundle == bundle {
                        return Vec::new();
                    }
                    notice.restart
                }
                None => RestartState::Available,
            };
            if state.update_notice == Some(UpdateNotice::Available) {
                state.update_notice = None;
            }
            state.installed_update = Some(InstalledUpdate {
                build,
                bundle,
                commit,
                restart,
                discard_unsaved: false,
            });
            Vec::new()
        }
        Msg::RestartForUpdate {
            unsaved_editor,
            unsaved_settings,
            discard_unsaved,
        } => {
            let unsaved_editor = state.has_unsaved_editor(unsaved_editor);
            if let Some(notice) = &mut state.installed_update {
                notice.discard_unsaved |= discard_unsaved;
                let rules = &state.guide_rules;
                let unsaved = unsaved_editor
                    || rules.general != rules.general_saved
                    || rules.repo_text != rules.repo_saved
                    || state.theme_draft.as_ref().is_some_and(ThemeDraft::dirty);
                notice.restart = if notice.discard_unsaved {
                    RestartState::Requested
                } else if unsaved {
                    RestartState::UnsavedWork
                } else if unsaved_settings {
                    RestartState::SettingsNotSaved
                } else {
                    RestartState::Requested
                };
            }
            Vec::new()
        }
        Msg::UpdateRestartCancelled => {
            if let Some(notice) = &mut state.installed_update {
                notice.restart = RestartState::Available;
                notice.discard_unsaved = false;
            }
            Vec::new()
        }
        Msg::SetReviewed { ref workspace, .. }
        | Msg::AddFileDraft { ref workspace, .. }
        | Msg::AddDraft { ref workspace, .. }
        | Msg::AddGuideDraft { ref workspace, .. }
        | Msg::AddGuideLineDraft { ref workspace, .. }
        | Msg::EditDraft { ref workspace, .. }
        | Msg::DeleteDraft { ref workspace, .. }
        | Msg::SetReviewNote { ref workspace, .. }
            if state.previewing(workspace) =>
        {
            Vec::new()
        }
        Msg::Feedback(msg) => feedback::update(state, msg),
        Msg::Files(msg) => files::handle(state, msg),
        Msg::Started { cwd } => {
            state.cwd = Some(cwd.clone());
            state.ready_cache.clear();
            state.file_browsers.clear();
            state.stats_requests.clear();
            state.repo_root = None;
            state.parents.clear();
            state.bookmarks.clear();
            state.clear_pending_open();
            state.parent_reads.restart();
            state.repo = Load::Loading;
            state.config = Load::Loading;
            // The desktop applies settings before `Started` so the first frame
            // has them; only a state that has none yet reads them here.
            let mut effects = Vec::new();
            if !state.settings_load.is_settled() {
                state.settings_load = Load::Loading;
                effects.push(Effect::LoadSettings);
            }
            effects.extend(start_repo_load(state, cwd));
            effects.push(Effect::LoadConfig);
            effects
        }
        Msg::SettingsLoaded(result) => {
            let mut visibility_effects = Vec::new();
            match result {
                Ok(settings) => {
                    guide_rules::settings_loaded(state, &settings);
                    let previous = std::mem::replace(&mut state.settings, settings);
                    state.settings_load = Load::Ready(());
                    if previous.files != state.settings.files
                        || previous.set_apart != state.settings.set_apart
                    {
                        visibility_effects = apply_file_visibility_change(state, &previous);
                    } else {
                        if previous.layout != state.settings.layout
                            || previous.simplified_tests != state.settings.simplified_tests
                            || previous.test_body != state.settings.test_body
                        {
                            rebuild_rows(state);
                        }
                        if previous.hide_empty != state.settings.hide_empty {
                            refresh_palette(state);
                        }
                    }
                }
                Err(text) => {
                    state.settings_load = Load::Failed(text);
                    state.set_notice(
                        NoticeKind::SettingsLoad,
                        "No se pudo cargar la configuración",
                    );
                }
            }
            let mut effects = visibility_effects;
            effects.extend(guide::settle_all(state));
            effects.extend(projects::settings_ready(state));
            effects
        }
        Msg::RepoLoaded(result) if state.provisional_listing.is_some() => {
            confirm_provisional_listing(state, result)
        }
        Msg::RepoLoaded(Ok((repo, _)))
            if state.has_unsaved_repo_guide_rules()
                && state
                    .guide_rules
                    .repo
                    .as_ref()
                    .is_some_and(|current| current.root != repo.root) =>
        {
            state.set_notice(
                NoticeKind::SaveFailure,
                "Guarda las reglas de la guía antes de cambiar de proyecto",
            );
            Vec::new()
        }
        Msg::RepoLoaded(Ok((repo, workspaces))) => live_listing_loaded(state, repo, workspaces),
        msg @ (Msg::ForgetProject(_)
        | Msg::ConfigLoaded(_)
        | Msg::OverviewLoaded { .. }
        | Msg::OverviewStatsLoaded { .. }
        | Msg::ParentsLoaded { .. }
        | Msg::ParentStatsLoaded { .. }
        | Msg::LevelStatsLoaded { .. }
        | Msg::RefsVersionLoaded { .. }
        | Msg::ProjectSwitchFailed(_)
        | Msg::ConfigWritten(_)
        | Msg::ProjectsSeeded(_)
        | Msg::OpenWithFinished(_)
        | Msg::ToggleProject(_)
        | Msg::ToggleEmpty(_)
        | Msg::ToggleStack { .. }
        | Msg::ToggleLevels { .. }
        | Msg::ToggleProjectReviewed { .. }
        | Msg::ToggleProjectHidden { .. }
        | Msg::OpenIn { .. }) => projects::update(state, msg),
        msg @ Msg::OpenProjectWorkspace { .. } => {
            checkout::cancel(state);
            projects::update(state, msg)
        }
        Msg::OpenBookmarkLevel {
            project,
            workspace,
            commit,
        } => projects::open_level(state, project, workspace, commit),
        Msg::SwitchFromCache { project } if !state.has_unsaved_repo_guide_rules() => {
            state.deleted_draft = None;
            projects::switch_from_cache(state, project)
        }
        Msg::SwitchFromCache { .. } => Vec::new(),
        Msg::RepoLoaded(Err(text)) => live_listing_failed(state, text),
        Msg::BackgroundJjFailed(text) => state
            .accept_background(Msg::BackgroundJjFailed(text))
            .unwrap_or_default(),
        Msg::RepoPolled { listing, refs } => {
            let root = listing.as_ref().ok().map(|(repo, _)| repo.root.clone());
            let mut effects = reduce(state, Msg::RepoLoaded(listing));
            if let Some(root) = root {
                effects.extend(reduce(
                    state,
                    Msg::RefsVersionLoaded {
                        root,
                        version: refs,
                    },
                ));
            }
            effects
        }
        Msg::StatsLoaded {
            workspace,
            request,
            result,
        } => stats_loaded(state, workspace, request, result),
        Msg::GoHome => {
            state.clear_pending_open();
            checkout::cancel(state);
            leave_open(state);
            if let Some(open) = state.open.as_mut() {
                open.pending_comparison = None;
                open.revisions_request = None;
            }
            state.route = Route::Home;
            Vec::new()
        }
        Msg::OpenWorkspace(name) => {
            checkout::cancel(state);
            open_workspace(state, name)
        }
        Msg::OpenCheckout(request) => checkout::open_checkout(state, request),
        Msg::Reload => {
            let mut effects = reload(state);
            effects.extend(projects::reload_overviews(state));
            effects
        }
        Msg::ResumeRepoReload { cwd } => resume_repo_reload(state, cwd),
        Msg::DiffPreview { request, diff } => {
            if state.wants_diff_preview(request)
                && let Some(open) = &mut state.open
            {
                open.collapsed = folds_for(
                    FoldState {
                        previous_diff: open.diff.ready().map(Arc::as_ref),
                        previous: &open.collapsed,
                        task: open.comparison == Comparison::Task,
                        preview_chosen: None,
                    },
                    None,
                    &state.settings,
                    &diff,
                );
                open.preview = Some(DiffPreview {
                    request,
                    diff: Arc::new(diff),
                    chosen_folds: BTreeSet::new(),
                });
                rebuild_rows(state);
                rebuild_tree(state);
                return find_reissue(state, false);
            }
            Vec::new()
        }
        Msg::DiffLoaded { request, result } => diff_loaded(state, request, result),
        Msg::StackLoaded { request, stack } => {
            if active_request(state, request)
                && let Some(open) = &mut state.open
            {
                if open.comparison == Comparison::Task && open.diff.ready().is_none() {
                    open.pending_stack = Some(stack);
                } else {
                    let accepted = accept_stack(open, stack);
                    open.stack = accepted;
                    open.pending_stack = None;
                }
            }
            Vec::new()
        }
        Msg::ListRevisions => list_revisions(state),
        Msg::RevisionsLoaded { request, result } => {
            revisions_loaded(state, request, result);
            Vec::new()
        }
        Msg::SelectComparison(comparison) => select_comparison(state, comparison),
        Msg::OpenPullRequest(now) => pull_request::open(state, now),
        Msg::ClosePullRequest => {
            pull_request::close(state);
            Vec::new()
        }
        Msg::PullRequestLoaded { request, found } => pull_request::loaded(state, request, found),
        Msg::PullRequestDue { request, now } => pull_request::due(state, request, now),
        Msg::SetTab(new_tab) => {
            let Route::Workspace { tab, .. } = &mut state.route else {
                return Vec::new();
            };
            let changed = *tab != new_tab;
            if new_tab == Tab::Files && !changed {
                return Vec::new();
            }
            *tab = new_tab;
            if changed && let Some(open) = state.open.as_mut() {
                open.clear_composer_scroll();
                if new_tab != Tab::Code {
                    close_find(open);
                }
            }
            match new_tab {
                Tab::Guide => guide::guide_load_effect(state, true),
                // Entering Files snapshots on its own. A diff that is already on screen
                // was taken earlier, so it does not cover files written since.
                Tab::Files => files::enter(state, Snapshot::Refresh),
                Tab::Code => Vec::new(),
            }
        }
        Msg::ToggleLayout => {
            let layout = match state.settings.layout {
                DiffLayout::Unified => DiffLayout::Split,
                DiffLayout::Split => DiffLayout::Unified,
            };
            update(state, Msg::SetLayout(layout))
        }
        Msg::SetLayout(layout) => {
            let mut effects = Vec::new();
            if state.settings.layout != layout {
                state.settings.layout = layout;
                rebuild_rows(state);
            }
            effects.extend(save_settings_if_loaded(state));
            effects
        }
        Msg::SetTheme(theme) => {
            state.settings.theme = theme;
            save_settings_if_loaded(state)
        }
        Msg::SetCompactHeaders(compact) => {
            state.settings.compact_headers = compact;
            save_settings_if_loaded(state)
        }
        Msg::SetWrapCode(wrap) => {
            state.settings.wrap_code = wrap;
            save_settings_if_loaded(state)
        }
        Msg::SetMarkdownView(view) => {
            let changed = state.settings.markdown_view != view;
            files::set_markdown_view(state, view);
            if changed {
                save_settings_if_loaded(state)
            } else {
                Vec::new()
            }
        }
        Msg::OpenMarkdownFormatted(path) => {
            let eligible = state.open.as_ref().and_then(|open| {
                let diff = open.displayed_diff()?;
                let file = diff.files.iter().find(|file| file.path == path)?;
                Some(view::can_open_formatted(state, open, diff, file))
            });
            if eligible == Some(true) {
                open_file_in_code(state, path, Some(MarkdownView::Formatted))
            } else {
                Vec::new()
            }
        }
        Msg::OpenMarkdownLink { workspace, path } => {
            if state
                .markdown_workspace()
                .is_some_and(|active| WorkspaceKey::from(active) == WorkspaceKey::from(&workspace))
            {
                open_file_in_code(state, path, None)
            } else {
                Vec::new()
            }
        }
        Msg::SetGuideRailOpen(open) => {
            state.settings.guide_rail_open = open;
            save_settings_if_loaded(state)
        }
        Msg::SetCommentsPanelWidth(width) => {
            if state.settings.comments_panel_width == width {
                return Vec::new();
            }
            state.settings.comments_panel_width = width;
            save_settings_if_loaded(state)
        }
        Msg::SetSidebarWidth(width) => {
            let width = crate::domain::settings::PaneWidths::SIDEBAR.preference(width);
            if state.settings.sidebar_width == width {
                return Vec::new();
            }
            state.settings.sidebar_width = width;
            save_settings_if_loaded(state)
        }
        Msg::SetFilesWidth(width) => {
            let width = crate::domain::settings::PaneWidths::FILES.preference(width);
            if state.settings.files_width == width {
                return Vec::new();
            }
            state.settings.files_width = width;
            save_settings_if_loaded(state)
        }
        Msg::SetFileHidden { kind, hidden } => {
            let mut effects = Vec::new();
            if state.settings.files.hidden(kind) != hidden {
                let previous = state.settings.clone();
                state.settings.files.set(kind, hidden);
                effects.extend(apply_file_visibility_change(state, &previous));
            }
            effects.extend(save_settings_if_loaded(state));
            effects
        }
        Msg::SetApart(apart) => {
            let mut effects = Vec::new();
            if state.settings.set_apart != apart {
                let previous = state.settings.clone();
                state.settings.set_apart = apart;
                effects.extend(apply_file_visibility_change(state, &previous));
            }
            effects.extend(save_settings_if_loaded(state));
            effects
        }
        Msg::SetSimplifiedTests(enabled) => {
            let mut effects = Vec::new();
            if enabled != state.settings.simplified_tests {
                state.settings.simplified_tests = enabled;
                rebuild_rows(state);
            }
            effects.extend(save_settings_if_loaded(state));
            effects
        }
        Msg::SetTestBody(body) => {
            if body != state.settings.test_body {
                state.settings.test_body = body;
                rebuild_rows(state);
            }
            save_settings_if_loaded(state)
        }
        Msg::SetStripTestIndent(strip) => {
            state.settings.strip_test_indent = strip;
            save_settings_if_loaded(state)
        }
        Msg::SetHideEmpty(hide) => set_hide_empty(state, hide),
        Msg::SetGuideRules(text) => {
            guide_rules::set_general(state, text);
            Vec::new()
        }
        Msg::SaveGuideRules => guide_rules::save_general(state),
        Msg::SetRepoGuideRules(text) => {
            guide_rules::set_repo(state, text);
            Vec::new()
        }
        Msg::SaveRepoGuideRules => guide_rules::save_repo(state),
        Msg::SetGuideDays(days) => {
            let mut effects = guide_rules::set_days(state, days);
            if !effects.is_empty() {
                effects.extend(guide::settle_all(state));
            }
            effects
        }
        Msg::RepoGuideRulesSaved {
            repo,
            request,
            rules,
            result,
        } => {
            guide_rules::saved(state, repo, request, rules, result);
            Vec::new()
        }
        Msg::GuideRulesLoaded { repo, result } => {
            guide_rules::loaded(state, repo, result);
            Vec::new()
        }
        Msg::SetFilter(filter) => {
            if let Some(open) = state.open.as_mut()
                && open.filter != filter
            {
                open.filter = filter;
                rebuild_tree(state);
            }
            Vec::new()
        }
        Msg::ToggleDir(path) => {
            if let Some(open) = state.open.as_mut() {
                toggle_set(&mut open.collapsed_dirs, path);
            }
            rebuild_tree(state);
            Vec::new()
        }
        Msg::ClickFile {
            file,
            shift,
            toggle,
        } => {
            click_file(state, file, shift, toggle);
            Vec::new()
        }
        Msg::ExpandContext(click) => {
            resolve_fold(state, &click).map_or_else(Vec::new, |row| expand_context(state, row))
        }
        Msg::ExpandSeen(click) => {
            resolve_fold(state, &click).map_or_else(Vec::new, |row| expand_seen(state, row))
        }
        Msg::OutlineLoaded {
            request,
            file,
            outline,
        } => {
            state.outline_reads.remove(&request);
            let mut effects = Vec::new();
            if state.settings.simplified_tests
                && let Some(open) = &mut state.open
                && open.outlines.pending.get(&file) == Some(&request)
            {
                open.outlines.pending.remove(&file);
                open.outlines.loaded.insert(file, outline);
                let reveal = open
                    .outlines
                    .pending_reveal
                    .take_if(|(index, _, _)| *index == file);
                rebuild_rows(state);
                if let Some((_, pending, scroll)) = reveal
                    && scroll == state.next_scroll
                    && let Route::Workspace {
                        name,
                        tab: Tab::Code,
                    } = state.route.clone()
                {
                    effects.extend(match pending {
                        PendingReveal::Comment(id) => reveal_any(state, &name, &id),
                        PendingReveal::Find(request) => {
                            let hit = state
                                .open
                                .as_ref()
                                .and_then(|open| open.find.as_ref())
                                .filter(|find| find.request == request)
                                .and_then(FindState::current_match)
                                .map(|(_, hit)| hit.clone());
                            hit.map_or_else(Vec::new, |hit| reveal_find_match(state, &hit))
                        }
                        PendingReveal::Move {
                            path,
                            side,
                            line,
                            destination,
                        } => reveal_move(state, &name, path, side, line, destination),
                        PendingReveal::Line { path, side, line } => {
                            reveal_line(state, path, side, line)
                        }
                    });
                }
            }
            effects
        }
        Msg::ContextLoaded {
            request,
            file,
            result,
        } => context_loaded(state, request, file, result),
        Msg::SortTests(sort) => {
            state.tests.sort = sort;
            rebuild_rows(state);
            Vec::new()
        }
        Msg::ToggleTest(row) => {
            if let Some(workspace) = state.open.as_ref()
                && let Some(entry) = state
                    .workspaces
                    .iter()
                    .find(|e| e.workspace.name == workspace.name)
                && let Some(Row::Test { file, index, open }) = workspace.rows.rows.get(row)
                && let Some(outline) = workspace.rows.outlines.get(&file)
            {
                state
                    .tests
                    .open
                    .insert(outline.identity(&entry.workspace, index), !open);
                rebuild_rows(state);
            }
            Vec::new()
        }
        Msg::ToggleCollapsed(file) => {
            toggle_collapsed(state, file);
            Vec::new()
        }
        Msg::ShowLargeFile(file) => {
            show_large_file(state, file);
            Vec::new()
        }
        Msg::SetLargeDiffLines(lines) => {
            if state.settings.large_diff_lines != lines {
                state.settings.large_diff_lines = lines;
                rebuild_rows(state);
            }
            save_settings_if_loaded(state)
        }
        Msg::SetAllCollapsed {
            collapsed,
            from_row,
        } => {
            set_all_collapsed(state, collapsed, from_row);
            Vec::new()
        }
        Msg::ToggleSeen(file) => toggle_seen(state, file),
        Msg::ToggleSeenView(file) => {
            toggle_seen_view(state, file);
            Vec::new()
        }
        Msg::MarkSelectedSeen => mark_selected_seen(state),
        Msg::OpenNextPending => open_next_pending(state),
        Msg::MarkCompletedReview => mark_completed_review(state),
        Msg::OpenCompletedComments => open_completed_comments(state),
        Msg::OpenFooterWorkspace { project, workspace } => {
            open_footer_workspace(state, project, workspace)
        }
        Msg::NextChangedFile { from_row } => {
            let row = next_changed_file_row(state, from_row);
            set_scroll(state, row);
            Vec::new()
        }
        Msg::NextChange { from_row } => {
            let row = state
                .open
                .as_ref()
                .and_then(|open| open.rows.next_change(open.displayed_diff()?, from_row));
            set_scroll(state, row);
            Vec::new()
        }
        Msg::PrevChange { from_row } => {
            let row = state
                .open
                .as_ref()
                .and_then(|open| open.rows.prev_change(open.displayed_diff()?, from_row));
            set_scroll(state, row);
            Vec::new()
        }
        Msg::NextFile { from_row } => {
            let row = match &state.open {
                Some(open) if open.displayed_diff().is_some() => open
                    .rows
                    .file_at(from_row)
                    .and_then(|file| open.rows.next_file(file))
                    .and_then(|file| open.rows.row_of_file(file)),
                _ => None,
            };
            set_scroll(state, row);
            Vec::new()
        }
        Msg::PrevFile { from_row } => {
            let row = match &state.open {
                Some(open) if open.displayed_diff().is_some() => open
                    .rows
                    .file_at(from_row)
                    .and_then(|file| open.rows.prev_file(file))
                    .and_then(|file| open.rows.row_of_file(file)),
                _ => None,
            };
            set_scroll(state, row);
            Vec::new()
        }
        Msg::ScrollApplied(id) => {
            scroll_applied(state, id);
            Vec::new()
        }
        Msg::SetReviewed {
            workspace,
            reviewed,
        } => set_reviewed(state, workspace, reviewed, None),
        Msg::ToggleDisplayedReview => {
            let Some((workspace, head, reviewed)) = open_reviewed(state) else {
                return Vec::new();
            };
            set_reviewed(state, workspace, !reviewed, Some(head))
        }
        Msg::SetHidden { workspace, hidden } => set_hidden(state, workspace, hidden),
        Msg::AddFileDraft {
            id,
            workspace,
            base,
            head,
            path,
            body,
        } => add_draft(
            state,
            DraftInput {
                id,
                workspace,
                base,
                head,
                path,
                body,
                target: DraftTargetInput::File,
            },
        ),
        Msg::AddDraft {
            id,
            workspace,
            base,
            head,
            path,
            side,
            start,
            end,
            body,
        } => add_draft(
            state,
            DraftInput {
                id,
                workspace,
                base,
                head,
                path,
                body,
                target: DraftTargetInput::Lines { side, start, end },
            },
        ),
        Msg::EditDraft {
            workspace,
            id,
            body,
        } => edit_draft(state, workspace, id, body),
        Msg::AddReplyDraft {
            id,
            workspace,
            sent_id,
            body,
        } => add_reply_draft(state, id, workspace, sent_id, body),
        Msg::DeleteDraft { workspace, id } => delete_draft(state, workspace, id),
        Msg::UndoDraftDelete(token) => comment_editors::undo(state, token),
        Msg::DismissDraftUndo(token) | Msg::DraftUndoExpired(token) => {
            comment_editors::expire(state, token);
            Vec::new()
        }
        Msg::ScrollToDraft { workspace, id } => {
            scroll_to_draft(state, &workspace, &id);
            Vec::new()
        }
        Msg::RevealDraft { workspace, id } => reveal_draft(state, &workspace, &id),
        Msg::ResolveSentComment { workspace, id } => resolve_sent(state, &workspace, vec![id]),
        Msg::ParkReply { workspace, sent_id } => park_reply(state, &workspace, &sent_id),
        Msg::ResolveAllSent { workspace } => resolve_all_sent(state, &workspace),
        Msg::RevealSent { workspace, id } => reveal_sent(state, &workspace, &id),
        Msg::RevealMove {
            workspace,
            path,
            side,
            line,
            destination,
        } => reveal_move(state, &workspace, path, side, line, destination),
        Msg::ScrollToComposer {
            row,
            session,
            delta,
        } => {
            scroll_to_composer(state, row, session, delta);
            Vec::new()
        }
        Msg::SetComposerSession { session } => {
            set_composer_session(state, session, None);
            Vec::new()
        }
        Msg::SetLineComposerSession { session, lines } => {
            set_composer_session(state, Some(session), Some(lines));
            Vec::new()
        }
        Msg::SetReviewNote { workspace, note } => set_review_note(state, workspace, note),
        Msg::AddGuideDraft {
            id,
            workspace,
            point,
            title,
            body,
        } => add_draft(
            state,
            DraftInput {
                id,
                workspace,
                base: CommitId::new(""),
                head: CommitId::new(""),
                path: RepoPath::new(""),
                body,
                target: DraftTargetInput::Guide { point, title },
            },
        ),
        Msg::ShowHidden(show) => {
            state.show_hidden = show;
            Vec::new()
        }
        msg @ (Msg::AddGuideLineDraft { .. }
        | Msg::GuideLoaded { .. }
        | Msg::SelectStop(_)
        | Msg::NextStop
        | Msg::PrevStop
        | Msg::ReadStop { .. }
        | Msg::ReadAndNext
        | Msg::RequestGuide
        | Msg::IgnoreGuideNotice
        | Msg::GuideRequested { .. }
        | Msg::GuideCandidatesLoaded { .. }
        | Msg::GuideProgressLoaded { .. }
        | Msg::GuideSettled { .. }
        | Msg::GuidesSettled { .. }
        | Msg::CheckGuideExpiry { .. }
        | Msg::SetGuideCommand(_)) => guide::handle(state, msg),
        Msg::AnswersLoaded {
            request,
            repo_root,
            workspace,
            result,
        } => {
            answers_loaded(state, request, &repo_root, &workspace, result);
            Vec::new()
        }
        Msg::Palette(msg) => palette_update(state, msg),
        Msg::Find(msg) => find_update(state, msg),
        Msg::FindMatches { request, result } => find_matches(state, request, result),
        Msg::PaletteShortcutHandled(id) => {
            if state
                .palette_shortcut
                .as_ref()
                .is_some_and(|request| request.id == id)
            {
                state.palette_shortcut = None;
            }
            Vec::new()
        }
        Msg::Theme(msg) => theme::theme_update(state, msg),
        Msg::Saved(Ok(())) => Vec::new(),
        Msg::Saved(Err(_)) => {
            state.set_notice(NoticeKind::SaveFailure, "No se pudo guardar");
            Vec::new()
        }
        Msg::KeepEditing => {
            state.asks_before_closing = false;
            state.cancel_close_after_feedback();
            Vec::new()
        }
        Msg::DismissNotice => {
            state.notice = None;
            state.notice_parts.clear();
            Vec::new()
        }
        Msg::ProjectActionStarted => {
            let count = state.notice_parts.len();
            state
                .notice_parts
                .retain(|part| part.kind != NoticeKind::ProjectAction);
            if state.notice_parts.len() != count {
                state.sync_notice();
            }
            Vec::new()
        }
        Msg::ProjectActionFailed(text) => {
            state.set_notice(NoticeKind::ProjectAction, &text);
            Vec::new()
        }
    }
}

pub fn workspace_active(state: &AppState, name: &str) -> bool {
    matches!(&state.route, Route::Workspace { name: route, .. } if route == name)
}

/// With `hide_empty`, a workspace is listed only once a read says it has
/// changes, so a list never shows a row that its first read then removes.
pub fn workspace_visible(state: &AppState, root: &Path, entry: &WorkspaceEntry) -> bool {
    let hidden_by_review = !state.show_hidden && entry.review.hidden;
    let known_empty = state
        .known_stats(root, entry)
        .is_some_and(|stats| stats.files == 0);
    let hidden_by_stats =
        hides_by_stats(state, root, entry) && (known_empty || state.awaits_stats(root, entry));
    !hidden_by_review && !hidden_by_stats
}

/// Left out of the lists only until its stats arrive: whether it is shown is
/// not decided yet.
pub fn workspace_pending(state: &AppState, root: &Path, entry: &WorkspaceEntry) -> bool {
    let hidden_by_review = !state.show_hidden && entry.review.hidden;
    !hidden_by_review && hides_by_stats(state, root, entry) && state.awaits_stats(root, entry)
}

/// The sidebar's `workspace_pending`: a stacked row is listed by its stats
/// against its parent, so it waits for that read, not for its task stats.
pub fn sidebar_pending(
    state: &AppState,
    root: &Path,
    parents: &BTreeMap<String, WorkspaceParent>,
    entry: &WorkspaceEntry,
) -> bool {
    if !parents.contains_key(&entry.workspace.name) {
        return workspace_pending(state, root, entry);
    }
    let hidden_by_review = !state.show_hidden && entry.review.hidden;
    !hidden_by_review
        && hides_by_stats(state, root, entry)
        && state.awaits_parent_stats(root, &entry.workspace.name)
}

fn hides_by_stats(state: &AppState, root: &Path, entry: &WorkspaceEntry) -> bool {
    let active = state.repo.ready().is_some_and(|repo| repo.root == root)
        && workspace_active(state, &entry.workspace.name);
    entry.workspace.checkout_path().is_none() || (state.settings.hide_empty && !active)
}

fn start_repo_load(state: &mut AppState, cwd: PathBuf) -> Vec<Effect> {
    state.provisional_listing = None;
    state.parent_reads.supersede_open();
    state.record_repo_load_path(cwd.clone());
    state.review_load_mark = Some(state.next_review_edit);
    state.review_edits.clear();
    vec![Effect::LoadRepo { cwd }]
}

impl PendingReviewEdit {
    fn applies_to(&self, root: &Path, workspace: &Workspace) -> bool {
        self.workspace == workspace.name
            && match &self.edit {
                ReviewEdit::FeedbackSent(edit) => edit.applies_to(workspace),
                ReviewEdit::DraftRestored { identity, .. } => {
                    identity.root == root && identity.matches(workspace)
                }
                _ => true,
            }
    }
}

fn apply_review_edits(root: &Path, workspaces: &mut [WorkspaceEntry], edits: &[PendingReviewEdit]) {
    for pending in edits {
        let Some(entry) = workspaces
            .iter_mut()
            .find(|entry| pending.applies_to(root, &entry.workspace))
        else {
            continue;
        };
        if entry.review_error.is_some() {
            continue;
        }
        match &pending.edit {
            ReviewEdit::Reviewed(value) => entry.review.marked_reviewed_at(value.clone()),
            ReviewEdit::Hidden(hidden) => entry.review.hidden = *hidden,
            ReviewEdit::Seen { path, mark } => match mark {
                Some(mark) => {
                    entry.review.seen.insert(path.clone(), mark.clone());
                }
                None => {
                    entry.review.seen.remove(path);
                }
            },
            ReviewEdit::SeenOutside {
                path,
                content_fingerprint,
                fingerprint,
                mark,
            } => {
                if *mark {
                    entry
                        .review
                        .mark_seen_outside_values(path, *content_fingerprint);
                } else {
                    entry.review.unmark_seen_outside_values(
                        path,
                        *content_fingerprint,
                        *fingerprint,
                    );
                }
            }
            ReviewEdit::DraftAdded(comment) => {
                if let Some(existing) = entry
                    .review
                    .drafts
                    .iter_mut()
                    .find(|draft| draft.id.as_str() == comment.id.as_str())
                {
                    *existing = comment.clone();
                } else {
                    entry.review.drafts.push(comment.clone());
                }
            }
            ReviewEdit::DraftEdited { id, body } => {
                if let Some(draft) = entry
                    .review
                    .drafts
                    .iter_mut()
                    .find(|draft| draft.id.as_str() == id.as_str())
                {
                    draft.body = body.clone();
                }
            }
            ReviewEdit::DraftDeleted { id } => {
                entry
                    .review
                    .drafts
                    .retain(|draft| draft.id.as_str() != id.as_str());
            }
            ReviewEdit::DraftRestored { comment, index, .. } => {
                comment_editors::insert(&mut entry.review, comment, *index);
            }
            ReviewEdit::Note(note) => entry.review.note = note.clone(),
            ReviewEdit::FeedbackSent(edit) => edit.apply(&mut entry.review),
            ReviewEdit::SentResolved { ids } => entry.review.resolve_sent_comments(ids),
            ReviewEdit::ReadStop { id, fingerprint } => match fingerprint {
                Some(fingerprint) => entry.review.mark_stop_read(id, *fingerprint),
                None => entry.review.unmark_stop_read(id),
            },
            ReviewEdit::GuideRequest(request) => entry.review.guide_request = request.clone(),
            ReviewEdit::StaleGuideIgnored(guide) => {
                entry.review.ignored_stale_guide = Some(guide.clone());
            }
        }
    }
}

fn reconcile_review_edits(
    state: &AppState,
    workspaces: &mut [WorkspaceEntry],
    edits: &[PendingReviewEdit],
    repo: &Repo,
) -> Vec<Effect> {
    apply_review_edits(&repo.root, workspaces, edits);
    let mut effects = Vec::new();
    for entry in workspaces.iter() {
        if !edits
            .iter()
            .any(|edit| edit.applies_to(&repo.root, &entry.workspace))
            || entry.review_error.is_some()
        {
            continue;
        }
        let Some(previous) = state
            .workspaces
            .iter()
            .find(|previous| previous.workspace.name == entry.workspace.name)
            .map(|previous| &previous.review)
        else {
            continue;
        };
        if entry.review == *previous {
            continue;
        }
        effects.push(Effect::SaveReview {
            repo: repo.clone(),
            workspace: entry.workspace.name.clone(),
            review: entry.review.clone(),
        });
    }
    effects
}

fn reconcile_deliveries(state: &mut AppState, repo: &Repo) -> Vec<Effect> {
    let mut effects = Vec::new();
    for entry in &mut state.workspaces {
        if entry.review_error.is_some() {
            continue;
        }
        let identity = WorkspaceIdentity::new(&repo.root, &entry.workspace);
        let edits = state.deferred_deliveries.remove(&identity);
        let note = state
            .held_notes
            .remove(&(repo.root.clone(), entry.workspace.name.clone()));
        if edits.is_none() && note.is_none() {
            continue;
        }
        if let Some(note) = note {
            entry.review.note = note;
        }
        for edit in edits.into_iter().flatten() {
            match edit {
                DeferredDelivery::Feedback(edit) => edit.apply(&mut entry.review),
                DeferredDelivery::Guide(request) => entry.review.guide_request = request,
            }
        }
        effects.push(Effect::SaveReview {
            repo: repo.clone(),
            workspace: entry.workspace.name.clone(),
            review: entry.review.clone(),
        });
    }
    if !effects.is_empty() {
        rebuild_rows(state);
        rebuild_tree(state);
    }
    effects.extend(save_unreachable_replies(state, repo));
    effects
}

/// Makes a listed project live, the previous live project an overview.
fn live_listing_loaded(
    state: &mut AppState,
    repo: Repo,
    mut workspaces: Vec<WorkspaceEntry>,
) -> Vec<Effect> {
    projects::resolve_known_stats(state, &repo.root, &workspaces);
    let demoted = projects::retain_live(state, Some(&repo.root));
    let parents = projects::prepare_live_parents(state, &repo, &workspaces);
    let mut effects = repo_loaded(state, repo.clone(), &mut workspaces);
    effects.extend(projects::read_live_parent_stats(state, &repo));
    effects.extend(parents);
    if let Some(path) = state.repo_load_path.take() {
        effects.extend(state.resolve_live_project(path));
    }
    effects.extend(projects::repo_ready(state));
    effects.extend(demoted);
    effects.extend(checkout::resolve(state));
    effects
}

fn live_listing_failed(state: &mut AppState, text: String) -> Vec<Effect> {
    checkout::listing_failed(state, &text);
    state.reset_repo_reload();
    state.clear_pending_open();
    let effects = projects::retain_live(state, None);
    guide_rules::repo_failed(state);
    state.stats_requests.clear();
    state.repo = Load::Failed(text);
    state.set_notice(NoticeKind::RepoOpen, "No se pudo abrir el repositorio");
    effects
}

/// Reads the live listing again after a switch showed its overview's. Until
/// it confirms the overview's checkouts, nothing reads them.
fn revalidate_listing(state: &mut AppState, root: PathBuf) -> Vec<Effect> {
    let effects = start_repo_load(state, root.clone());
    state.provisional_listing = Some(root);
    effects
}

/// Applies the listing that revalidates a switch from the cache as a poll,
/// then reads the open checkout it confirmed. Another root, or no listing,
/// fails the switch as the waiting one fails, without reading anything.
fn confirm_provisional_listing(
    state: &mut AppState,
    result: Result<(Repo, Vec<WorkspaceEntry>), String>,
) -> Vec<Effect> {
    let expected = state.provisional_listing.clone();
    state.reset_repo_reload();
    let (repo, workspaces) = match result {
        Ok((repo, _)) if Some(&repo.root) != expected.as_ref() => {
            return provisional_listing_failed(state, "the project root changed".into());
        }
        Ok(listing) => listing,
        Err(text) => return provisional_listing_failed(state, text),
    };
    let mut effects = refresh_workspaces(state, &repo, workspaces).unwrap_or_default();
    effects.extend(read_confirmed_open(state));
    effects
}

fn provisional_listing_failed(state: &mut AppState, text: String) -> Vec<Effect> {
    let mut effects = reduce(state, Msg::GoHome);
    effects.extend(live_listing_failed(state, text));
    effects
}

/// Reads the open workspace with a new request, superseding any read of its
/// checkout issued before the listing confirmed it.
fn read_confirmed_open(state: &mut AppState) -> Vec<Effect> {
    let Route::Workspace { name, .. } = &state.route else {
        return Vec::new();
    };
    if state.recovery.contains(name) {
        return Vec::new();
    }
    let Some(workspace) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == *name)
        .map(|entry| entry.workspace.clone())
    else {
        return Vec::new();
    };
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    state.next_request += 1;
    let request = state.next_request;
    let Some(open) = state
        .open
        .as_mut()
        .filter(|open| open.name == workspace.name)
    else {
        return Vec::new();
    };
    open.request = request;
    let comparison = open
        .pending_comparison
        .clone()
        .unwrap_or_else(|| open.comparison.clone());
    vec![comparison_effect(comparison, request, repo, workspace)]
}

fn same_checkout(a: &Workspace, b: &Workspace) -> bool {
    workspace_location(a) == workspace_location(b)
}

fn order_live_workspaces(workspaces: &mut [WorkspaceEntry]) {
    workspaces.sort_by_key(|entry| {
        (
            entry.workspace.checkout_path().is_none(),
            entry.workspace.name == "default",
        )
    });
}

fn repo_loaded(
    state: &mut AppState,
    repo: Repo,
    workspaces: &mut Vec<WorkspaceEntry>,
) -> Vec<Effect> {
    let rule_effects = guide_rules::repo_loaded(state, &repo);
    let palette_selection = selected_palette(state);
    order_live_workspaces(workspaces);
    let previous_root = state
        .repo
        .ready()
        .map(|repo| repo.root.clone())
        .or_else(|| state.repo_root.clone());
    let same_repo = previous_root.as_ref() == Some(&repo.root);
    if same_repo {
        for entry in workspaces
            .iter_mut()
            .filter(|entry| entry.review_error.is_some())
        {
            if let Some(previous) = state
                .workspaces
                .iter()
                .find(|previous| same_checkout(&previous.workspace, &entry.workspace))
            {
                entry.review.clone_from(&previous.review);
            }
        }
    }
    let review_failed = workspaces.iter().any(|entry| entry.review_error.is_some());
    let retained = |name: &str| {
        same_repo
            && state.workspaces.iter().any(|previous| {
                previous.workspace.name == name
                    && workspaces
                        .iter()
                        .any(|loaded| same_checkout(&previous.workspace, &loaded.workspace))
            })
    };
    let retain_open = state.open.as_ref().is_some_and(|open| retained(&open.name));
    let active_invalid = matches!(&state.route, Route::Workspace { name, .. } if !retained(name));
    let retained_recovery: BTreeSet<String> = if same_repo {
        state
            .recovery
            .iter()
            .filter(|name| {
                state.workspaces.iter().any(|previous| {
                    &previous.workspace.name == *name
                        && workspaces
                            .iter()
                            .any(|loaded| same_checkout(&previous.workspace, &loaded.workspace))
                })
            })
            .cloned()
            .collect()
    } else {
        BTreeSet::new()
    };
    comment_editors::retain_checkout(state, &repo.root, workspaces);
    if !same_repo {
        // The departing project's open task waits under its root with the rest.
        remember_open(state);
    }
    // A reload keeps only a historical view's and retained recovery entries'
    // cached diffs. A switch keeps every other project's, and takes back the
    // arriving one's whose checkout and head this listing still shows.
    state.ready_cache.retain(|cached| {
        if cached.root != repo.root {
            return true;
        }
        if !same_repo {
            return workspaces
                .iter()
                .any(|entry| cached.shows(&entry.workspace));
        }
        retained_recovery.contains(&cached.name)
            || (retain_open
                && state.open.as_ref().is_some_and(|open| {
                    open.comparison != Comparison::Task && open.name == cached.name
                }))
    });
    state.stats_requests.clear();
    let mark = state.review_load_mark.take();
    let pending_edits = std::mem::take(&mut state.review_edits);
    let mut review_saves = if same_repo && let Some(mark) = mark {
        let edits: Vec<PendingReviewEdit> = pending_edits
            .into_iter()
            .filter(|edit| edit.seq > mark)
            .collect();
        reconcile_review_edits(state, workspaces, &edits, &repo)
    } else {
        Vec::new()
    };
    state.repo = Load::Ready(repo.clone());
    state.repo_root = Some(repo.root.clone());
    state.update_guide_listing(workspaces);
    if !same_repo {
        state.guide_settle.clear();
        state.guide_settle_retry = false;
        state.guide_gone_settle = None;
        state.guide_gone_retry = false;
        state.guide_watches.clear();
    }
    let old_open_review = state.open.as_ref().and_then(|open| {
        state
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == open.name)
            .map(|entry| entry.review.clone())
    });
    state.workspaces = std::mem::take(workspaces);
    review_saves.extend(reconcile_deliveries(state, &repo));
    state.recovery = retained_recovery;
    if same_repo {
        files::retain_browsers(state);
    } else {
        state.file_browsers.clear();
    }
    state.stack_refresh = None;

    if active_invalid {
        state.route = Route::Home;
    }
    let mut refresh = None;
    if retain_open {
        let open_name = state.open.as_ref().map(|open| open.name.clone());
        if let Some(name) = open_name {
            let loaded_workspace = state
                .workspaces
                .iter()
                .find(|entry| entry.workspace.name == name)
                .map(|entry| entry.workspace.clone());
            if let Some(workspace) = loaded_workspace {
                let recovering = state.recovery.contains(&name);
                state.next_request += 1;
                let request = state.next_request;
                let active = matches!(&state.route, Route::Workspace { name: route_name, .. } if route_name == &name);
                let comparison = state.open.as_ref().map_or(Comparison::Task, |open| {
                    open.pending_comparison
                        .clone()
                        .unwrap_or_else(|| open.comparison.clone())
                });
                if let Some(open) = state.open.as_mut() {
                    open.request = request;
                    if recovering {
                        open.pending_comparison = None;
                        if open.diff.ready().is_none() {
                            open.diff = Load::Failed("El workspace ya no está disponible".into());
                        }
                    }
                    if active && !recovering && !matches!(open.diff, Load::Ready(_)) {
                        open.diff = Load::Loading;
                    }
                }
                sync_open_displayed_head(state);
                rebuild_tree(state);
                if active && !recovering {
                    if let Some(open) = state.open.as_mut() {
                        open.pending_comparison = (comparison != Comparison::Task
                            || open.comparison != Comparison::Task)
                            .then(|| comparison.clone());
                    }
                    refresh = Some(comparison_effect(
                        comparison,
                        request,
                        repo.clone(),
                        workspace,
                    ));
                }
            } else {
                state.open = None;
            }
        }
    } else {
        state.open = None;
    }
    sync_open_displayed_head(state);
    let open_review_changed = state
        .open
        .as_ref()
        .map(|open| {
            let current = state
                .workspaces
                .iter()
                .find(|entry| entry.workspace.name == open.name)
                .map(|entry| &entry.review);
            old_open_review.as_ref() != current
        })
        .unwrap_or(false);
    if open_review_changed {
        rebuild_rows(state);
        rebuild_tree(state);
    }
    if review_failed {
        state.set_notice(NoticeKind::ReviewLoad, "No se pudo cargar la revisión");
    }
    refresh_palette_preserving(state, palette_selection);
    let mut effects = rule_effects;
    effects.extend(review_saves);
    for entry in &state.workspaces {
        if state.recovery.contains(&entry.workspace.name) {
            continue;
        }
        let workspace = entry.workspace.clone();
        state.next_stats += 1;
        let request = state.next_stats;
        state.stats_requests.insert(workspace.name.clone(), request);
        effects.push(Effect::LoadStats {
            repo: repo.clone(),
            workspace,
            request,
        });
    }
    let files_already_snapshotted = refresh.is_some();
    if let Some(effect) = refresh {
        effects.push(effect);
    }
    effects.extend(guide::settle_all(state));
    if matches!(
        &state.route,
        Route::Workspace {
            tab: Tab::Guide,
            ..
        }
    ) {
        effects.extend(guide::guide_load_effect(state, true));
    }
    if matches!(
        &state.route,
        Route::Workspace {
            tab: Tab::Files,
            ..
        }
    ) {
        let file_snapshot = if files_already_snapshotted {
            Snapshot::Skip
        } else {
            Snapshot::Refresh
        };
        effects.extend(files::reload_files(state, file_snapshot));
    }
    if let Some(effect) = state.request_answers_if_sent() {
        effects.push(effect);
    }
    effects
}

pub fn refresh_workspaces(
    state: &mut AppState,
    repo: &Repo,
    mut listed: Vec<WorkspaceEntry>,
) -> Option<Vec<Effect>> {
    if state.review_load_mark.is_some()
        || state
            .repo
            .ready()
            .is_none_or(|current| current.root != repo.root)
    {
        return None;
    }
    projects::resolve_known_stats(state, &repo.root, &listed);
    order_live_workspaces(&mut listed);

    comment_editors::retain_checkout(state, &repo.root, &listed);
    state.update_guide_listing(&listed);
    let mut effects: Vec<_> = guide::settle_gone_effect(state).into_iter().collect();
    let previous = &state.workspaces;
    let workspace_unavailable = |name: &str| {
        let Some(old) = previous.iter().find(|entry| entry.workspace.name == name) else {
            return !listed.iter().any(|entry| entry.workspace.name == name);
        };
        !listed
            .iter()
            .any(|entry| same_checkout(&entry.workspace, &old.workspace))
    };
    let active_invalid =
        matches!(&state.route, Route::Workspace { name, .. } if workspace_unavailable(name));
    let open_invalid = state
        .open
        .as_ref()
        .is_some_and(|open| workspace_unavailable(&open.name));
    let active_current_task = match (&state.route, state.open.as_ref()) {
        (Route::Workspace { name, .. }, Some(open))
            if !active_invalid && open.name == *name && open.comparison == Comparison::Task =>
        {
            Some(name.clone())
        }
        _ => None,
    };
    let retained_names: BTreeSet<String> = previous
        .iter()
        .filter(|old| {
            listed
                .iter()
                .any(|entry| same_checkout(&entry.workspace, &old.workspace))
        })
        .map(|old| old.workspace.name.clone())
        .collect();
    let parent_count = state.parents.len();
    effects.extend(projects::refresh_parent_graph(
        state,
        repo,
        &listed,
        &retained_names,
    ));
    let previous = &state.workspaces;
    let palette_selection = selected_palette(state);
    let mut merged = Vec::with_capacity(listed.len());
    let mut unchanged_stats = BTreeSet::new();
    let mut refresh_flags = Vec::with_capacity(listed.len());
    let mut owes_read = false;
    let mut repaired_open_review = false;
    for listed_entry in listed {
        let Some(old) = previous
            .iter()
            .find(|old| same_checkout(&old.workspace, &listed_entry.workspace))
        else {
            refresh_flags.push(true);
            merged.push(listed_entry);
            continue;
        };
        let heads_match = old.workspace.head.commit.checkout_id()
            == listed_entry.workspace.head.commit.checkout_id();
        let metadata_changed = !heads_match
            || old.workspace.is_default != listed_entry.workspace.is_default
            || old.workspace.head.change != listed_entry.workspace.head.change
            || old.workspace.head.description != listed_entry.workspace.head.description;
        // A checkout back from recovery lost its read there; background reads
        // drop failures, so only a tracked read can settle its stats.
        let unread = !old.stats.is_settled()
            && !state.recovery.contains(&old.workspace.name)
            && !state.stats_requests.contains_key(&old.workspace.name);
        owes_read |= unread;
        let mut workspace = listed_entry.workspace;
        if workspace.checkout_path().is_some() {
            if heads_match {
                workspace.head.commit = old.workspace.head.commit.clone();
            }
            if let Some(displayed) = displayed_open_head(state, &workspace.name) {
                workspace.head.commit = displayed;
            }
        }
        let repaired = old.review_error.is_some() && listed_entry.review_error.is_none();
        repaired_open_review |= repaired
            && state
                .open
                .as_ref()
                .is_some_and(|o| o.name == workspace.name);
        let entry = WorkspaceEntry {
            workspace,
            review: if repaired {
                listed_entry.review
            } else {
                old.review.clone()
            },
            review_error: listed_entry
                .review_error
                .map(|error| old.review_error.clone().unwrap_or(error)),
            threads: old.threads.clone(),
            stats: old.stats.clone(),
        };
        if !metadata_changed && !unread {
            unchanged_stats.insert(entry.workspace.name.clone());
        }
        refresh_flags.push(metadata_changed || unread);
        merged.push(entry);
    }
    // Equal entries can still owe a read: one back from recovery before any answered.
    if merged == *state.workspaces && !active_invalid && !open_invalid && !owes_read {
        files::retain_browsers(state);
        return (!effects.is_empty() || parent_count != state.parents.len()).then_some(effects);
    }
    if active_invalid {
        state.route = Route::Home;
        state.open = None;
    } else if open_invalid {
        state.open = None;
    }
    state
        .stats_requests
        .retain(|name, _| unchanged_stats.contains(name));
    for (entry, needs_stats) in merged.iter().zip(refresh_flags) {
        if !needs_stats || active_current_task.as_deref() == Some(entry.workspace.name.as_str()) {
            continue;
        }
        state.next_stats += 1;
        let request = state.next_stats;
        state
            .stats_requests
            .insert(entry.workspace.name.clone(), request);
        effects.push(Effect::LoadStats {
            repo: repo.clone(),
            workspace: entry.workspace.clone(),
            request,
        });
    }
    state.workspaces = merged;
    effects.extend(reconcile_deliveries(state, repo));
    if repaired_open_review {
        rebuild_rows(state);
        rebuild_tree(state);
    }
    effects.extend(projects::refresh_live_parent_stats(
        state,
        repo,
        &unchanged_stats,
    ));
    if files::retain_browsers(state) {
        effects.extend(files::reload_files(state, Snapshot::Skip));
    }
    let root = state.cache_root();
    state
        .ready_cache
        .retain(|cached| cached.root != root || retained_names.contains(&cached.name));
    refresh_palette_preserving(state, palette_selection);
    Some(effects)
}

fn restore_ready_task(state: &mut AppState, name: &str, request: u64) -> Option<Vec<Effect>> {
    // Reserve the destination before caching the departing task can evict it.
    // A listing newer than the cached read may show another head: never paint it.
    let destination = take_cached(state, name).filter(|cached| {
        state
            .workspaces
            .iter()
            .any(|entry| cached.shows(&entry.workspace))
    });
    if state.open.as_ref().is_some_and(|open| open.name != name) {
        leave_open(state);
    }
    let mut effects = Vec::new();
    if let Some(open) = state.open.as_mut()
        && open.name == name
        && open.comparison == Comparison::Task
        && open.diff.ready().is_some()
    {
        if let Some(cached) = destination {
            effects.extend(adopt_cached_open(state, cached, request));
        } else {
            open.request = request;
        }
    } else {
        let cached = destination?;
        restore_cached_open(state, cached, request);
    }
    Some(effects)
}

fn initial_comparison(parent: Option<&WorkspaceParent>) -> Comparison {
    parent.map_or(Comparison::Task, |parent| Comparison::Range {
        base: parent.tip.clone(),
        head: None,
    })
}

/// The comparison a bookmark level opens, if `bookmarks` still has it.
pub(crate) fn level_comparison(
    bookmarks: &WorkspaceBookmarks,
    commit: &CommitId,
) -> Option<Comparison> {
    let (base, head) = bookmarks.level_range(commit)?;
    Some(Comparison::Range {
        base: base.clone(),
        head: head.cloned(),
    })
}

impl AppState {
    fn request_answers_if_sent(&mut self) -> Option<Effect> {
        let Route::Workspace { name, .. } = &self.route else {
            return None;
        };
        let entry = self
            .workspaces
            .iter()
            .find(|entry| &entry.workspace.name == name)?;
        if entry.review.sent_comments.is_empty() || self.recovery.contains(name) {
            return None;
        }
        self.request_answers()
    }

    pub(super) fn request_answers(&mut self) -> Option<Effect> {
        let repo = self.repo.ready()?.clone();
        let Route::Workspace { name, .. } = &self.route else {
            return None;
        };
        if self.recovery.contains(name) {
            return None;
        }
        let entry = self
            .workspaces
            .iter()
            .find(|entry| &entry.workspace.name == name)?;
        let identity = WorkspaceIdentity::new(&repo.root, &entry.workspace);
        self.next_answer_request += 1;
        let request = self.next_answer_request;
        self.answer_requests.insert(identity, request);
        Some(Effect::LoadAnswers {
            request,
            repo,
            workspace: entry.workspace.clone(),
        })
    }

    pub(crate) fn answers_for(
        &self,
        root: &Path,
        workspace: &Workspace,
    ) -> Option<&BTreeMap<String, FeedbackAnswer>> {
        self.answers.get(&WorkspaceIdentity::new(root, workspace))
    }
}

fn answers_loaded(
    state: &mut AppState,
    request: u64,
    repo_root: &Path,
    workspace: &Workspace,
    result: Result<BTreeMap<String, FeedbackAnswer>, String>,
) -> bool {
    let Some(repo) = state.repo.ready() else {
        return false;
    };
    if repo.root != repo_root {
        return false;
    }
    let Route::Workspace { name, .. } = &state.route else {
        return false;
    };
    if name != &workspace.name {
        return false;
    }
    let Some(entry) = state.workspaces.iter().find(|entry| {
        entry.workspace.name == workspace.name
            && entry.workspace.path == workspace.path
            && entry.workspace.kind == workspace.kind
    }) else {
        return false;
    };
    let identity = WorkspaceIdentity::new(repo_root, &entry.workspace);
    if state.answer_requests.get(&identity) != Some(&request) {
        return false;
    }
    let Ok(answers) = result else {
        return false;
    };
    let unchanged = match state.answers.get(&identity) {
        Some(saved) => *saved == answers,
        None => answers.is_empty(),
    };
    if unchanged {
        return false;
    }
    if answers.is_empty() {
        state.answers.remove(&identity);
    } else {
        state.answers.insert(identity, answers);
    }
    state.feedback.changed();
    true
}

fn open_workspace(state: &mut AppState, name: String) -> Vec<Effect> {
    state.finish_pending_open(&name);
    let comparison = initial_comparison(state.parents.get(&name));
    open_workspace_with_comparison(state, name, comparison)
}

fn open_workspace_with_comparison(
    state: &mut AppState,
    name: String,
    comparison: Comparison,
) -> Vec<Effect> {
    let Some(workspace) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == name)
        .map(|entry| entry.workspace.clone())
    else {
        return Vec::new();
    };
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    state.next_request += 1;
    let request = state.next_request;
    // Another comparison of the same workspace is no visit's end: a patch that
    // is the same in both stays shown.
    let carried = state
        .open
        .as_mut()
        .filter(|open| open.name == name)
        .map(|open| std::mem::take(&mut open.shown_large))
        .unwrap_or_default();
    let mut restored_effects = Vec::new();
    if comparison == Comparison::Task {
        if let Some(effects) = restore_ready_task(state, &name, request) {
            restored_effects = effects;
        } else {
            state.open = Some(OpenWorkspace::new(name.clone(), request));
        }
    } else if !state.open.as_ref().is_some_and(|open| {
        open.name == name && open.comparison == comparison && open.diff.ready().is_some()
    }) {
        leave_open(state);
        state.open = Some(OpenWorkspace::new(name.clone(), request));
    }
    if let Some(open) = state.open.as_mut() {
        open.request = request;
        open.comparison = comparison.clone();
        open.pending_comparison = None;
        open.revisions = Load::Idle;
        open.revisions_request = None;
        open.stack = None;
    }
    if !carried.is_empty()
        && let Some(open) = state.open.as_mut()
        && open.name == name
    {
        open.shown_large = carried;
        rebuild_rows(state);
    }
    state.route = Route::Workspace {
        name,
        tab: Tab::Code,
    };
    sync_open_displayed_head(state);
    if state.recovery.contains(&workspace.name) {
        if let Some(open) = state.open.as_mut()
            && open.diff.ready().is_none()
        {
            open.diff = Load::Failed("El workspace ya no está disponible".into());
        }
        return restored_effects;
    }
    if state.provisional_listing.is_some() {
        return restored_effects;
    }
    let mut effects = restored_effects;
    effects.push(comparison_effect(comparison, request, repo, workspace));
    if let Some(effect) = state.request_answers_if_sent() {
        effects.push(effect);
    }
    effects
}

fn resume_repo_reload(state: &mut AppState, cwd: PathBuf) -> Vec<Effect> {
    if state.review_load_mark.is_none() {
        return Vec::new();
    }
    vec![Effect::LoadRepo { cwd }]
}

fn reload(state: &mut AppState) -> Vec<Effect> {
    if matches!(&state.route, Route::Workspace {name,..} if state.recovery.contains(name)) {
        state.abandon_repo_reload();
        return Vec::new();
    }
    if !matches!(state.repo, Load::Ready(_)) {
        if let Some(cwd) = state.repo_root.clone().or_else(|| state.cwd.clone()) {
            return start_repo_load(state, cwd);
        }
        state.abandon_repo_reload();
        return Vec::new();
    }
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let Route::Workspace { name, .. } = &state.route else {
        return start_repo_load(state, repo.root);
    };
    // The listing in flight confirms the open checkout, then reads it.
    if state.provisional_listing.is_some() {
        return Vec::new();
    }
    let name = name.clone();
    let Some(workspace) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == name)
        .map(|entry| entry.workspace.clone())
    else {
        state.abandon_repo_reload();
        return Vec::new();
    };
    if state.repo_reload_pending() {
        state.abandon_repo_reload();
    }
    let parents = projects::reload_live_parents(state, &repo);
    let current_name = state.open.as_ref().map(|open| open.name.clone());
    state.next_request += 1;
    let request = state.next_request;
    let active_comparison = if current_name.as_deref() == Some(name.as_str()) {
        state.open.as_mut().map(|open| {
            // A picker opened during this reload owns its own history request.
            // Invalidate the previous list here, before the two replies can race.
            open.stack = None;
            open.revisions = Load::Idle;
            open.revisions_request = None;
            open.comparison.clone()
        })
    } else {
        None
    };
    if let Some(comparison) = active_comparison.filter(|choice| !matches!(choice, Comparison::Task))
    {
        if let Some(open) = state.open.as_mut() {
            open.request = request;
            open.pending_comparison = Some(comparison.clone());
        }
        let mut effects = vec![comparison_effect(comparison, request, repo, workspace)];
        effects.extend(parents);
        if matches!(
            &state.route,
            Route::Workspace {
                tab: Tab::Files,
                ..
            }
        ) {
            effects.extend(files::reload_files(state, Snapshot::Skip));
        }
        return effects;
    }
    let mut effects = restore_ready_task(state, &name, request).unwrap_or_default();
    if state.open.as_ref().is_none_or(|open| open.name != name) {
        state.open = Some(OpenWorkspace::new(name, request));
    }
    if let Some(open) = state.open.as_mut() {
        open.comparison = Comparison::Task;
        open.pending_comparison = None;
        if open.diff.ready().is_none() {
            open.request = request;
            open.diff = Load::Loading;
        }
    }
    effects.push(Effect::LoadDiff {
        request,
        repo,
        workspace,
        snapshot: Snapshot::Refresh,
    });
    effects.extend(parents);
    if matches!(
        &state.route,
        Route::Workspace {
            tab: Tab::Files,
            ..
        }
    ) {
        effects.extend(files::reload_files(state, Snapshot::Skip));
    }
    effects
}

fn displayed_open_head(state: &AppState, workspace: &str) -> Option<CommitId> {
    if !matches!(&state.route, Route::Workspace { name, .. } if name == workspace) {
        return None;
    }
    let open = state.open.as_ref()?;
    if open.name != workspace || open.comparison != Comparison::Task {
        return None;
    }
    match &open.diff {
        Load::Ready(diff) => Some(diff.range.head.clone()),
        _ => None,
    }
}

fn sync_open_displayed_head(state: &mut AppState) {
    let Some(name) = state.open.as_ref().map(|open| open.name.clone()) else {
        return;
    };
    let Some(head) = displayed_open_head(state, &name) else {
        return;
    };
    if let Some(entry) = state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == name && entry.workspace.checkout_path().is_some())
    {
        entry.workspace.head.commit = head;
    }
}

/// Every completed read that sets a live entry's stats goes through here, so
/// the remembered stats carry the head of the diff that produced them, not
/// the head shown for the open diff.
fn set_read_stats(state: &mut AppState, name: &str, shown_head: CommitId, diff: &Diff) -> bool {
    if !show_diff_stats(state, name, shown_head, diff) {
        return false;
    }
    let root = state.repo.ready().map(|repo| repo.root.clone());
    if let Some((root, entry)) = root.zip(
        state
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == name),
    ) {
        state.last_stats.record(
            &root,
            &entry.workspace,
            &diff.range.head,
            DiffStats::of(diff),
        );
    }
    true
}

/// Restoring a cached diff shows its stats without remembering them: it is
/// not a new read, so it must not undo a failed read's invalidation.
fn show_diff_stats(state: &mut AppState, name: &str, shown_head: CommitId, diff: &Diff) -> bool {
    let Some(entry) = state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == name)
    else {
        return false;
    };
    if entry.workspace.checkout_path().is_some() {
        entry.workspace.head.commit = shown_head;
    } else if diff.range.head != entry.workspace.head.commit {
        return false;
    }
    entry.stats = Load::Ready(DiffStats::of(diff));
    true
}

fn stats_loaded(
    state: &mut AppState,
    workspace: String,
    request: u64,
    result: Result<Diff, String>,
) -> Vec<Effect> {
    if !state.needs_stats(&workspace, request) {
        return Vec::new();
    }
    state.stats_requests.remove(&workspace);
    let loaded = result.is_ok();
    match result {
        Ok(diff) => {
            let shown_head =
                displayed_open_head(state, &workspace).unwrap_or_else(|| diff.range.head.clone());
            if !set_read_stats(state, &workspace, shown_head, &diff) {
                return Vec::new();
            }
            let key = state.cache_key(&workspace);
            if let Some(scope) = state.workspace_scope(&workspace) {
                state
                    .comment_buffers
                    .refresh_diff(&scope, &Comparison::Task, &diff);
            }
            let review = workspace_review(&state.workspaces, &workspace);
            if let Some(cached) = state
                .ready_cache
                .iter_mut()
                .find(|item| item.root == key.0 && item.name == workspace)
            {
                // A skipped snapshot's commit id already names the patch.
                if cached.diff.range != diff.range {
                    let view = cached.view.take().map(|view| {
                        remap_task_view(&cached.diff, &diff, review, &state.settings, view)
                    });
                    *cached = CachedWorkspace::new(key, workspace.clone(), Arc::new(diff), view);
                }
            } else if !state.open.as_ref().is_some_and(|open| {
                open.name == workspace
                    && open.comparison == Comparison::Task
                    && open.diff.ready().is_some_and(|ready| **ready == diff)
            }) {
                // Home can retain the ready task across a reload even after clearing the cache.
                state.ready_cache.push_back(CachedWorkspace::new(
                    key,
                    workspace.clone(),
                    Arc::new(diff),
                    None,
                ));
            }
            trim_cache(state);
        }
        Err(text) => {
            let root = state.repo.ready().map(|repo| repo.root.clone());
            if let Some(entry) = state
                .workspaces
                .iter_mut()
                .find(|entry| entry.workspace.name == workspace)
            {
                entry.stats = Load::Failed(text);
                if let Some(root) = root {
                    state.last_stats.forget_workspace(&root, &entry.workspace);
                }
            }
        }
    }
    refresh_palette(state);
    let mut effects = Vec::new();
    if loaded && let Some(effect) = guide::settle_effect(state, &workspace) {
        effects.push(effect);
    }
    effects
}

fn list_revisions(state: &mut AppState) -> Vec<Effect> {
    if matches!(&state.route, Route::Workspace {name,..} if state.recovery.contains(name)) {
        return Vec::new();
    }
    let active = matches!(
        &state.route,
        Route::Workspace { name, .. }
            if state.open.as_ref().is_some_and(|open| &open.name == name)
    );
    if !active {
        return Vec::new();
    }
    let Some(name) = state.open.as_ref().map(|open| open.name.clone()) else {
        return Vec::new();
    };
    let Some(workspace) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == name)
        .map(|entry| entry.workspace.clone())
    else {
        return Vec::new();
    };
    state.next_request += 1;
    let request = state.next_request;
    if let Some(open) = state.open.as_mut() {
        open.revisions_request = Some(request);
        open.revisions = Load::Loading;
    }
    vec![Effect::LoadRevisions { workspace, request }]
}

fn revisions_loaded(
    state: &mut AppState,
    request: u64,
    result: Result<Vec<HistoryCommit>, String>,
) {
    let active = matches!(
        &state.route,
        Route::Workspace { name, .. }
            if state.open.as_ref().is_some_and(|open| &open.name == name)
    );
    if !active {
        return;
    }
    let failed = {
        let Some(open) = state.open.as_mut() else {
            return;
        };
        if open.revisions_request != Some(request) {
            return;
        }
        open.revisions_request = None;
        match result {
            Ok(revisions) => {
                open.revisions = Load::Ready(revisions);
                false
            }
            Err(text) => {
                open.revisions = Load::Failed(text);
                true
            }
        }
    };
    if failed {
        state.set_notice(
            NoticeKind::Comparison,
            "No se pudo cargar el historial de revisiones",
        );
    }
}

/// The repo and checkout of the workspace on screen, when a comparison can
/// replace its diff in place.
fn shown_checkout(state: &AppState) -> Option<(Repo, Workspace)> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    if state.recovery.contains(name) || state.open.as_ref()?.name != *name {
        return None;
    }
    let repo = state.repo.ready()?.clone();
    let workspace = state
        .workspaces
        .iter()
        .find(|entry| &entry.workspace.name == name)?
        .workspace
        .clone();
    Some((repo, workspace))
}

fn select_comparison(state: &mut AppState, comparison: Comparison) -> Vec<Effect> {
    let Some((repo, workspace)) = shown_checkout(state) else {
        return Vec::new();
    };
    let name = workspace.name.clone();
    if !comparison_available(state, &name, &comparison) {
        let text = match &comparison {
            Comparison::Task => "No se pudo cargar la comparación",
            Comparison::SinceReview { mark, .. } => since_unavailable(*mark),
            Comparison::Range { .. } => "El intervalo seleccionado no está disponible",
        };
        state.set_notice(NoticeKind::Comparison, text);
        return Vec::new();
    }
    request_comparison(state, repo, workspace, comparison)
}

/// Reads `comparison` for the workspace on screen, whose diff stays until
/// the new one is accepted.
fn request_comparison(
    state: &mut AppState,
    repo: Repo,
    workspace: Workspace,
    comparison: Comparison,
) -> Vec<Effect> {
    state.next_request += 1;
    let request = state.next_request;
    let effect = comparison_effect(comparison.clone(), request, repo, workspace);
    if let Some(open) = state.open.as_mut() {
        open.request = request;
        open.pending_comparison = Some(comparison);
    }
    vec![effect]
}

/// Moves the workspace on screen to `comparison` through the same pending
/// read as a choice in the stack popover. `None` when `workspace` is not the
/// one on screen.
fn select_shown_comparison(
    state: &mut AppState,
    workspace: &str,
    comparison: Comparison,
) -> Option<Vec<Effect>> {
    let (repo, shown) = shown_checkout(state).filter(|(_, shown)| shown.name == workspace)?;
    Some(request_comparison(state, repo, shown, comparison))
}

fn comparison_available(state: &AppState, name: &str, comparison: &Comparison) -> bool {
    match comparison {
        Comparison::Task => true,
        Comparison::SinceReview { .. } => {
            since_comparison(state, name).is_some_and(|since| since.choice() == *comparison)
        }
        Comparison::Range { base, head } => {
            let Some(open) = state.open.as_ref().filter(|open| open.name == name) else {
                return false;
            };
            let listed = |id: &CommitId| {
                state
                    .parents
                    .get(name)
                    .is_some_and(|parent| &parent.tip == id)
                    || open
                        .revisions
                        .ready()
                        .is_some_and(|revs| revs.iter().any(|rev| &rev.commit == id))
                    || open
                        .stack
                        .as_ref()
                        .is_some_and(|stack| stack.levels.iter().any(|level| &level.commit == id))
            };
            listed(base) && head.as_ref().is_none_or(listed)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SinceComparison {
    base: CommitId,
    mark: ReviewMark,
    pub label: &'static str,
    pub hint: String,
}

impl SinceComparison {
    pub fn choice(&self) -> Comparison {
        Comparison::SinceReview {
            base: self.base.clone(),
            mark: self.mark,
        }
    }

    pub fn is_shown(&self, open: &OpenWorkspace) -> bool {
        matches!(open.comparison, Comparison::SinceReview { .. })
            && open
                .diff
                .ready()
                .is_some_and(|diff| diff.range.base == self.base)
    }
}

pub fn since_comparison(state: &AppState, name: &str) -> Option<SinceComparison> {
    let (base, mark) = workspace_review(&state.workspaces, name)?.since_base()?;
    let hint = base.as_str().chars().take(8).collect();
    Some(SinceComparison {
        base,
        mark,
        label: since_label(mark),
        hint,
    })
}

pub fn shown_since_label(state: &AppState) -> Option<&'static str> {
    let open = state.open.as_ref()?;
    if !matches!(open.comparison, Comparison::SinceReview { .. }) {
        return None;
    }
    let base = &open.diff.ready()?.range.base;
    let review = workspace_review(&state.workspaces, &open.name)?;
    let mark = match (
        review.reviewed_at.as_ref() == Some(base),
        review.feedback_sent_at.as_ref() == Some(base),
    ) {
        (true, true) => review.last_mark.or(Some(ReviewMark::Reviewed)),
        (true, false) => Some(ReviewMark::Reviewed),
        (false, true) => Some(ReviewMark::Feedback),
        (false, false) => None,
    };
    Some(mark.map_or("Desde una revisión anterior", since_label))
}

fn since_label(mark: ReviewMark) -> &'static str {
    match mark {
        ReviewMark::Reviewed => "Desde mi última revisión",
        ReviewMark::Feedback => "Desde el último feedback",
    }
}

fn since_unavailable(mark: ReviewMark) -> &'static str {
    match mark {
        ReviewMark::Reviewed => "La última revisión no está disponible para comparar",
        ReviewMark::Feedback => "El último feedback no está disponible para comparar",
    }
}

fn since_load_failed(mark: ReviewMark) -> &'static str {
    match mark {
        ReviewMark::Reviewed => {
            "No se pudo comparar con la última revisión. Comprueba que la base siga disponible."
        }
        ReviewMark::Feedback => {
            "No se pudo comparar con el último feedback. Comprueba que la base siga disponible."
        }
    }
}

fn comparison_effect(
    comparison: Comparison,
    request: u64,
    repo: Repo,
    workspace: Workspace,
) -> Effect {
    match comparison {
        Comparison::Task => Effect::LoadDiff {
            request,
            repo,
            workspace,
            snapshot: Snapshot::Refresh,
        },
        Comparison::SinceReview { base, .. } => Effect::LoadComparison {
            request,
            repo,
            workspace,
            base,
            head: None,
            snapshot: Snapshot::Refresh,
        },
        Comparison::Range { base, head } => Effect::LoadComparison {
            request,
            repo,
            workspace,
            base,
            head,
            snapshot: Snapshot::Refresh,
        },
    }
}

fn active_request(state: &AppState, request: u64) -> bool {
    let Route::Workspace { name, .. } = &state.route else {
        return false;
    };
    state
        .open
        .as_ref()
        .is_some_and(|open| &open.name == name && open.request == request)
}

/// Starts the task read of `workspace` of another project, whose overview
/// lists it unstacked, alongside the switch to it.
pub(super) fn prefetch_task(state: &mut AppState, repo: &Repo, workspace: &Workspace) -> Effect {
    state.next_request += 1;
    let request = state.next_request;
    state.prefetch = Some(Prefetch {
        root: repo.root.clone(),
        workspace: workspace.clone(),
        request: Some(request),
    });
    Effect::LoadDiff {
        request,
        repo: repo.clone(),
        workspace: workspace.clone(),
        snapshot: Snapshot::Refresh,
    }
}

/// A prefetched task is shown only if the project's listing shows the same
/// checkout at the same head. Before the listing arrives it waits in the
/// cache, which the listing filters the same way.
fn prefetch_loaded(state: &mut AppState, result: Result<Diff, String>) -> Vec<Effect> {
    let Some(mut prefetch) = state.prefetch.take() else {
        return Vec::new();
    };
    let Ok(diff) = result else {
        return Vec::new();
    };
    prefetch.request = None;
    let cached = CachedWorkspace::new(
        (
            prefetch.root.clone(),
            prefetch.workspace.path.clone(),
            prefetch.workspace.kind,
        ),
        prefetch.workspace.name.clone(),
        Arc::new(diff),
        None,
    );
    // Once the project is live, any diff the open or the cache holds for
    // this workspace was read after the prefetch started, so it wins.
    if state.repo_root.as_ref() == Some(&prefetch.root) {
        if !state
            .workspaces
            .iter()
            .any(|entry| cached.shows(&entry.workspace))
            || state.cached(&cached.name).is_some()
        {
            return Vec::new();
        }
        if let Some(open) = state.open.as_ref().filter(|open| open.name == cached.name) {
            if open.comparison != Comparison::Task
                || open.pending_comparison.is_some()
                || open.displayed_diff().is_some()
            {
                return Vec::new();
            }
            let request = open.request;
            let diff = Arc::unwrap_or_clone(cached.diff);
            return diff_loaded(state, request, Ok(diff));
        }
    }
    let replaced = state
        .ready_cache
        .iter()
        .position(|entry| entry.root == cached.root && entry.name == cached.name);
    // An entry from an earlier visit to the same checkout keeps its view.
    let cached = match replaced.and_then(|index| state.ready_cache.remove(index)) {
        Some(old)
            if old.path == cached.path && old.kind == cached.kind && old.diff == cached.diff =>
        {
            old
        }
        Some(old) if old.path == cached.path && old.kind == cached.kind => {
            let review = (state.repo_root.as_ref() == Some(&cached.root))
                .then(|| workspace_review(&state.workspaces, &cached.name))
                .flatten();
            let view = old.view.map(|view| {
                remap_task_view(&old.diff, &cached.diff, review, &state.settings, view)
            });
            CachedWorkspace::new(
                (cached.root, cached.path, cached.kind),
                cached.name,
                cached.diff,
                view,
            )
        }
        _ => cached,
    };
    state.ready_cache.push_back(cached);
    if state.pending_open.is_some() {
        state.prefetch = Some(prefetch);
    }
    trim_cache(state);
    Vec::new()
}

fn stack_fits(open: &OpenWorkspace, stack: &Stack) -> bool {
    open.comparison != Comparison::Task
        || open
            .diff
            .ready()
            .is_some_and(|diff| stack.matches_task(&diff.range))
}

fn accept_stack(open: &OpenWorkspace, stack: Option<Stack>) -> Option<Stack> {
    stack.filter(|stack| stack_fits(open, stack))
}

pub fn arm_open_stack(state: &mut AppState, request: u64) {
    let Some(open) = state.open.as_mut() else {
        return;
    };
    if open.request == request {
        open.stack_request = Some(request);
    }
}

fn diff_loaded(state: &mut AppState, request: u64, result: Result<Diff, String>) -> Vec<Effect> {
    if state
        .prefetch
        .as_ref()
        .is_some_and(|prefetch| prefetch.request == Some(request))
    {
        return prefetch_loaded(state, result);
    }
    if !active_request(state, request) {
        return Vec::new();
    }
    let Some(open) = state.open.as_ref() else {
        return Vec::new();
    };
    match result {
        Ok(diff) => {
            let choice = open.pending_comparison.as_ref().unwrap_or(&open.comparison);
            let switching = choice != &open.comparison;
            let same_checkout = open.stack.as_ref().is_some_and(|stack| match choice {
                Comparison::Task => stack.matches_task(&diff.range),
                Comparison::Range { head: Some(_), .. } => true,
                _ => stack.checkout.as_str() == diff.range.head.checkout_id(),
            });
            let mut effects = match choice.clone() {
                Comparison::Task => accept_task_diff(state, diff),
                comparison => accept_comparison_diff(state, diff, comparison),
            };
            // Choosing a fixed range doesn't move the checkout. Avoid hiding
            // and rebuilding its header control on every comparison.
            if switching && same_checkout {
                return effects;
            }
            let Some(open) = state.open.as_mut() else {
                return effects;
            };
            if open.stack_request == Some(request) {
                if let Some(pending) = open.pending_stack.take() {
                    let accepted = accept_stack(open, pending);
                    open.stack = accepted;
                }
            } else {
                open.stack = None;
                open.pending_stack = None;
                if let Some(entry) = state
                    .workspaces
                    .iter()
                    .find(|e| e.workspace.name == open.name)
                {
                    let known = state
                        .workspaces
                        .iter()
                        .map(|entry| entry.workspace.clone())
                        .collect();
                    effects.push(Effect::LoadStack {
                        workspace: entry.workspace.clone(),
                        request,
                        known,
                    });
                }
            }
            effects
        }
        Err(text) => {
            let pending = state
                .open
                .as_mut()
                .and_then(|open| open.pending_comparison.take());
            if pending.is_some() {
                if let Some(open) = state.open.as_mut()
                    && !matches!(open.diff, Load::Ready(_))
                {
                    open.diff = Load::Failed(text);
                }
                let message = match pending {
                    Some(Comparison::SinceReview { mark, .. }) => since_load_failed(mark),
                    _ => "No se pudo cargar la comparación",
                };
                state.set_notice(NoticeKind::Comparison, message);
            } else {
                if let Some(open) = state.open.as_mut()
                    && !matches!(open.diff, Load::Ready(_))
                {
                    open.diff = Load::Failed(text);
                }
                state.set_notice(NoticeKind::DiffLoad, "No se pudo cargar el diff");
            }
            Vec::new()
        }
    }
}

fn accept_task_diff(state: &mut AppState, diff: Diff) -> Vec<Effect> {
    let Some(name) = state.open.as_ref().map(|open| open.name.clone()) else {
        return Vec::new();
    };
    let palette_selection = selected_palette(state);
    let mut cached_find = None;
    if let Some(cached) = take_cached(state, &name)
        && let Some(open) = &mut state.open
        && open.comparison != Comparison::Task
    {
        cached_find = open.find.take().map(|find| (find, open.find_version));
        let request = open.request;
        restore_cached_open(state, cached, request);
    }
    state.stats_requests.remove(&name);
    let comparison_changed = state
        .open
        .as_ref()
        .is_some_and(|open| open.comparison != Comparison::Task);
    if let Some(open) = state.open.as_mut() {
        open.comparison = Comparison::Task;
        open.pending_comparison = None;
    }
    set_read_stats(state, &name, diff.range.head.clone(), &diff);
    let mut effects = install_open_diff(state, diff, palette_selection, comparison_changed);
    if let Some((find, version)) = cached_find
        && let Some(open) = &mut state.open
    {
        open.find = Some(find);
        open.find_version = version;
        effects.extend(find_reissue(state, false));
    }
    effects.extend(guide::settle_effect(state, &name));
    effects
}

fn accept_comparison_diff(state: &mut AppState, diff: Diff, comparison: Comparison) -> Vec<Effect> {
    let palette_selection = selected_palette(state);
    let comparison_changed = state
        .open
        .as_ref()
        .is_some_and(|open| open.comparison != comparison);
    let preserve_task = state.open.as_ref().is_some_and(|open| {
        open.comparison == Comparison::Task && matches!(open.diff, Load::Ready(_))
    });
    if preserve_task {
        remember_open(state);
    }
    if let Some(open) = state.open.as_mut() {
        open.comparison = comparison;
        open.pending_comparison = None;
    }
    install_open_diff(state, diff, palette_selection, comparison_changed)
}

struct FoldState<'a> {
    previous_diff: Option<&'a Diff>,
    previous: &'a BTreeSet<RepoPath>,
    task: bool,
    preview_chosen: Option<&'a BTreeSet<RepoPath>>,
}

fn folds_for(
    state: FoldState<'_>,
    review: Option<&WorkspaceReview>,
    settings: &Settings,
    diff: &Diff,
) -> BTreeSet<RepoPath> {
    let previous_files: BTreeMap<_, _> = state
        .previous_diff
        .into_iter()
        .flat_map(|diff| diff.files.iter().map(|file| (&file.path, file)))
        .collect();
    diff.files
        .iter()
        .filter(|file| {
            if let Some(previous) = previous_files.get(&file.path) {
                let changed = !same_file_content(previous, file);
                let had_been_seen =
                    state.task && review.is_some_and(|review| review.seen.contains_key(&file.path));
                return state.previous.contains(&file.path) && !(changed && had_been_seen);
            }
            if state
                .preview_chosen
                .is_some_and(|chosen| chosen.contains(&file.path))
            {
                return state.previous.contains(&file.path);
            }
            let seen = review.is_some_and(|review| review.is_seen_in(file, state.task));
            let changed_since_seen = state.task
                && !seen
                && review.is_some_and(|review| review.seen.contains_key(&file.path));
            (settings.rule_for(file.path.as_str()) == FileRule::Fold && !changed_since_seen)
                || (state.previous_diff.is_none() && seen)
        })
        .map(|file| file.path.clone())
        .collect()
}

fn same_file_content(previous: &FileDiff, current: &FileDiff) -> bool {
    previous.content_fingerprint == current.content_fingerprint
        && previous.facts_fingerprint() == current.facts_fingerprint()
}

fn folds_for_open(
    open: &OpenWorkspace,
    previous_diff: Option<&Diff>,
    workspaces: &[WorkspaceEntry],
    settings: &Settings,
    diff: &Diff,
) -> BTreeSet<RepoPath> {
    let review = workspace_review(workspaces, &open.name);
    folds_for(
        FoldState {
            previous_diff,
            previous: &open.collapsed,
            task: open.comparison == Comparison::Task,
            preview_chosen: open.preview.as_ref().map(|preview| &preview.chosen_folds),
        },
        review,
        settings,
        diff,
    )
}

fn install_open_diff(
    state: &mut AppState,
    diff: Diff,
    palette_selection: Option<PaletteSelection>,
    comparison_changed: bool,
) -> Vec<Effect> {
    let Some(open) = state.open.as_ref() else {
        return Vec::new();
    };
    let name = open.name.clone();
    if let Some(scope) = state.workspace_scope(&name) {
        state
            .comment_buffers
            .refresh_diff(&scope, &open.comparison, &diff);
    }
    let prepared = crate::app::palette::prepare_files(&diff);
    if let Some(open) = state.open.as_mut() {
        open.palette_files = prepared;
        // Only a fresh read moves the patch on: a cached diff shown while it
        // loads must not end a reveal the fresh one still matches.
        if !open.shown_large.is_empty() {
            prune_shown_large(&mut open.shown_large, &diff);
        }
    }
    let old_diff = match state.open.as_ref().map(|open| &open.diff) {
        Some(Load::Ready(old)) => Some(Arc::clone(old)),
        _ => None,
    };
    if old_diff.as_ref().is_some_and(|old| old.range != diff.range)
        && let Some(open) = state.open.as_mut()
    {
        open.scroll_to = None;
    }
    if let Some(old) = &old_diff
        && old.files.eq(&diff.files)
    {
        let range_changed = old.range != diff.range;
        if comparison_changed || range_changed {
            let measured = diff_bytes(&diff);
            let diff_arc = Arc::new(diff);
            if let Some(open) = state.open.as_mut() {
                open.pending_context.clear();
                if range_changed {
                    open.outlines.refresh(old, &diff_arc);
                    open.diff = Load::Ready(diff_arc);
                    open.diff_bytes = measured;
                    open.expanded_bytes = 0;
                }
            }
            // Even equal patches can have different context, line targets and in-flight work.
            rebuild_with_context(state, BTreeMap::new());
            if comparison_changed {
                rebuild_tree(state);
            }
        }
        refresh_palette_preserving(state, palette_selection);
        return if range_changed || comparison_changed {
            find_reissue(state, false)
        } else {
            Vec::new()
        };
    }
    if let Some(open) = &mut state.open
        && open.preview.is_some()
    {
        open.scroll_to = None;
    }
    let file_count = diff.files.len();
    if let Some(old) = &old_diff {
        let new_indices: BTreeMap<&str, usize> = diff
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| (file.path.as_str(), index))
            .collect();
        if let Some(open) = state.open.as_mut() {
            open.selected = open
                .selected
                .iter()
                .filter_map(|&index| {
                    let path = old.files.get(index)?.path.as_str();
                    new_indices.get(path).copied()
                })
                .collect();
            open.select_anchor = open.select_anchor.and_then(|index| {
                let path = old.files.get(index)?.path.as_str();
                new_indices.get(path).copied()
            });
        }
    } else if let Some(open) = state.open.as_mut() {
        open.selected.retain(|&index| index < file_count);
        open.select_anchor = open.select_anchor.filter(|&index| index < file_count);
    }
    let settings = state.settings.clone();
    if let Some(open) = state.open.as_mut() {
        retain_visible_indices(open, &settings, &diff);
        open.collapsed = folds_for_open(
            open,
            old_diff.as_deref(),
            &state.workspaces,
            &settings,
            &diff,
        );
    }
    let measured = diff_bytes(&diff);
    let detail = DiffDetail::analyze(&diff);
    let diff_arc = Arc::new(diff);

    let tree = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == name)
        .map(|entry| {
            let open = state.open.as_ref().expect("open workspace");
            Arc::new(file_tree_filtered_seen(
                &diff_arc,
                &entry.review,
                open.comparison == Comparison::Task,
                &open.filter,
                &open.collapsed_dirs,
                |file| !settings.hides_file(file.path.as_str()),
            ))
        });
    let open = state.open.as_mut().expect("open workspace");
    open.diff = Load::Ready(Arc::clone(&diff_arc));
    open.detail = detail;
    open.diff_bytes = measured;
    open.expanded_bytes = 0;
    open.pending_context.clear();
    if let Some(old) = &old_diff {
        open.outlines.refresh(old, &diff_arc);
    } else {
        open.outlines = Outlines::default();
    }
    open.composer_scroll = None;
    retain_seen_reveals(open, old_diff.as_deref(), &diff_arc);
    open.seen_show_all
        .retain(|path| diff_arc.files.iter().any(|file| &file.path == path));
    if let Some(tree) = tree {
        open.tree = tree;
    }
    rebuild_with_context(state, BTreeMap::new());
    refresh_palette_preserving(state, palette_selection);
    find_reissue(state, false)
}

fn leave_open(state: &mut AppState) {
    let mut revealed = false;
    if let Some(open) = state.open.as_mut() {
        close_find(open);
        open.scroll_to = None;
        open.composer_scroll = None;
        open.composer_session = None;
        let composing = open.composer_lines.take().is_some();
        revealed = !open.shown_large.is_empty() || composing;
        open.shown_large.clear();
    }
    // Home keeps the workspace open behind it: its rows must hold the files back too.
    if revealed {
        rebuild_rows(state);
    }
    remember_open(state);
}

fn remember_open(state: &mut AppState) {
    let Some((name, diff, view, measured_diff, measured_expanded)) =
        state.open.as_ref().and_then(|open| {
            if open.comparison != Comparison::Task {
                return None;
            }
            let Load::Ready(diff) = &open.diff else {
                return None;
            };
            Some((
                open.name.clone(),
                Arc::clone(diff),
                CachedView {
                    expanded: open.rows.expanded.as_ref().clone(),
                    revealed_test_gaps: open.outlines.revealed.clone(),
                    filter: open.filter.clone(),
                    collapsed: open.collapsed.clone(),
                    collapsed_dirs: open.collapsed_dirs.clone(),
                    selected: open.selected.clone(),
                    select_anchor: open.select_anchor,
                    guide_stop: open.guide_stop.clone(),
                },
                open.diff_bytes,
                open.expanded_bytes,
            ))
        })
    else {
        return;
    };
    let (diff, view, measured_diff, measured_expanded) = match take_cached(state, &name) {
        Some(cached) if cached.diff != diff => {
            let review = workspace_review(&state.workspaces, &name);
            let view = remap_task_view(&diff, &cached.diff, review, &state.settings, view);
            (cached.diff, view, cached.diff_bytes, 0)
        }
        _ => (diff, view, measured_diff, measured_expanded),
    };
    show_diff_stats(state, &name, diff.range.head.clone(), &diff);
    let (root, path, kind) = state.cache_key(&name);
    state.ready_cache.push_back(CachedWorkspace {
        root,
        path,
        kind,
        name,
        diff,
        diff_bytes: measured_diff,
        expanded_bytes: measured_expanded,
        view_overhead_bytes: view_overhead_bytes(&view),
        view: Some(view),
    });
    trim_cache(state);
}

fn take_cached(state: &mut AppState, name: &str) -> Option<CachedWorkspace> {
    let root = state.repo_root.clone()?;
    state.take_cached_of(&root, name)
}

fn adopt_cached_open(state: &mut AppState, cached: CachedWorkspace, request: u64) -> Vec<Effect> {
    let CachedWorkspace {
        name,
        diff,
        diff_bytes,
        ..
    } = cached;
    let detail = DiffDetail::analyze(&diff);
    let mut cleared_expanded = false;
    let review = workspace_review(&state.workspaces, &name);
    if let Some(open) = state.open.as_mut()
        && let Some(old) = open.diff.ready().cloned()
        && old != diff
    {
        let view = remap_task_view(
            &old,
            &diff,
            review,
            &state.settings,
            CachedView {
                expanded: open.rows.expanded.as_ref().clone(),
                revealed_test_gaps: RevealedTestGaps::new(),
                filter: open.filter.clone(),
                collapsed: open.collapsed.clone(),
                collapsed_dirs: open.collapsed_dirs.clone(),
                selected: open.selected.clone(),
                select_anchor: open.select_anchor,
                guide_stop: open.guide_stop.clone(),
            },
        );
        retain_seen_reveals(open, Some(&old), &diff);
        open.pending_context.clear();
        open.outlines = Outlines::default();
        open.composer_scroll = None;
        open.filter = view.filter;
        open.collapsed = view.collapsed;
        open.collapsed_dirs = view.collapsed_dirs;
        open.selected = view.selected;
        open.select_anchor = view.select_anchor;
        open.guide_stop = view.guide_stop;
        cleared_expanded = true;
    }
    if let Some(open) = state.open.as_mut() {
        open.request = request;
        open.diff = Load::Ready(Arc::clone(&diff));
        open.detail = detail;
        open.diff_bytes = diff_bytes;
        if cleared_expanded {
            open.expanded_bytes = 0;
        }
    }
    show_diff_stats(state, &name, diff.range.head.clone(), &diff);
    prune_hidden_selection(state);
    if cleared_expanded {
        rebuild_with_context(state, BTreeMap::new());
    } else {
        rebuild_rows(state);
    }
    rebuild_tree(state);
    find_reissue(state, false)
}

fn restore_cached_open(state: &mut AppState, cached: CachedWorkspace, request: u64) {
    let fresh = cached.view.is_none();
    let view = cached.view.unwrap_or_default();
    let file_count = cached.diff.files.len();
    let mut open = OpenWorkspace::new(cached.name, request);
    if let Some(previous) = state
        .open
        .as_mut()
        .filter(|previous| previous.name == open.name)
    {
        open.revisions = std::mem::replace(&mut previous.revisions, Load::Idle);
        open.revisions_request = previous.revisions_request.take();
        open.stack = previous.stack.take();
        open.shown_large = std::mem::take(&mut previous.shown_large);
    }
    open.collapsed = if fresh {
        folds_for_open(
            &open,
            None,
            &state.workspaces,
            &state.settings,
            &cached.diff,
        )
    } else {
        view.collapsed
    };
    open.diff = Load::Ready(Arc::clone(&cached.diff));
    open.detail = DiffDetail::analyze(&cached.diff);
    open.diff_bytes = cached.diff_bytes;
    open.expanded_bytes = cached.expanded_bytes;
    open.filter = view.filter;
    open.collapsed_dirs = view.collapsed_dirs;
    open.selected = view
        .selected
        .into_iter()
        .filter(|&index| index < file_count)
        .collect();
    open.select_anchor = view.select_anchor.filter(|&index| index < file_count);
    open.guide_stop = view.guide_stop;
    open.outlines.revealed = view.revealed_test_gaps;
    state.open = Some(open);
    prune_hidden_selection(state);
    rebuild_with_context(state, view.expanded);
    rebuild_tree(state);
}

/// A reveal is for one patch: once the diff moves on, it never comes back.
fn prune_shown_large(shown: &mut BTreeMap<RepoPath, u64>, diff: &Diff) {
    let current: BTreeMap<&RepoPath, u64> = diff
        .files
        .iter()
        .map(|file| (&file.path, file.fingerprint))
        .collect();
    shown.retain(|path, fingerprint| current.get(path) == Some(fingerprint));
}

fn workspace_review<'a>(
    workspaces: &'a [WorkspaceEntry],
    name: &str,
) -> Option<&'a WorkspaceReview> {
    workspaces
        .iter()
        .find(|entry| entry.workspace.name == name)
        .map(|entry| &entry.review)
}

fn retain_seen_reveals(open: &mut OpenWorkspace, old: Option<&Diff>, new: &Diff) {
    open.seen_revealed.retain(|path, _| {
        let previous = old.and_then(|diff| diff.files.iter().find(|file| &file.path == path));
        let current = new.files.iter().find(|file| &file.path == path);
        previous
            .zip(current)
            .is_some_and(|(previous, current)| same_file_content(previous, current))
    });
}

fn remap_task_view(
    old: &Diff,
    new: &Diff,
    review: Option<&WorkspaceReview>,
    settings: &Settings,
    mut view: CachedView,
) -> CachedView {
    view.collapsed = folds_for(
        FoldState {
            previous_diff: Some(old),
            previous: &view.collapsed,
            task: true,
            preview_chosen: None,
        },
        review,
        settings,
        new,
    );
    view.expanded.clear();
    view.revealed_test_gaps.clear();
    let new_indices: BTreeMap<&str, usize> = new
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| (file.path.as_str(), index))
        .collect();
    view.selected = view
        .selected
        .into_iter()
        .filter_map(|index| {
            let path = old.files.get(index)?.path.as_str();
            new_indices.get(path).copied()
        })
        .collect();
    view.select_anchor = view.select_anchor.and_then(|index| {
        let path = old.files.get(index)?.path.as_str();
        new_indices.get(path).copied()
    });
    view
}

fn visible_index(open: &OpenWorkspace, settings: &Settings, index: usize) -> bool {
    let Load::Ready(diff) = &open.diff else {
        return false;
    };
    diff.files
        .get(index)
        .is_some_and(|file| !settings.hides_file(file.path.as_str()))
}

fn click_file(state: &mut AppState, file: usize, shift: bool, toggle: bool) {
    let AppState {
        open,
        settings,
        next_scroll,
        ..
    } = state;
    let Some(open) = open.as_mut() else {
        return;
    };
    if open.diff.is_loading() {
        let row = open.rows.row_of_file(file);
        set_scroll(state, row);
        return;
    }
    if !visible_index(open, settings, file) {
        return;
    }
    if toggle {
        if !open.selected.remove(&file) {
            open.selected.insert(file);
        }
        open.select_anchor = Some(file);
        return;
    }
    if shift {
        let visible: Vec<_> = open
            .tree
            .iter()
            .filter_map(|row| match row.kind {
                TreeKind::File { file, .. } => Some(file),
                TreeKind::Dir { .. } => None,
            })
            .collect();
        let Some(end) = visible.iter().position(|&index| index == file) else {
            return;
        };
        if let Some(start) = visible
            .iter()
            .position(|&index| Some(index) == open.select_anchor)
        {
            open.selected = visible[start.min(end)..=start.max(end)]
                .iter()
                .copied()
                .collect();
            return;
        }
        open.selected = BTreeSet::from([file]);
        open.select_anchor = Some(file);
        return;
    }
    open.selected = BTreeSet::from([file]);
    open.select_anchor = Some(file);
    if let Some(row) = open.rows.row_of_file(file) {
        *next_scroll += 1;
        open.composer_scroll = None;
        clear_find_jump(open);
        open.scroll_to = Some(ScrollRequest {
            id: *next_scroll,
            row,
            align: ScrollAlign::Start,
            delta: None,
        });
    }
}

fn request_outlines(state: &mut AppState, effects: &mut Vec<Effect>) {
    let Some(open) = state.open.as_mut() else {
        return;
    };
    if !matches!(&state.route, Route::Workspace { name, tab: Tab::Code } if name == &open.name) {
        open.outlines.pending_reveal = None;
    }
    if !state.settings.simplified_tests || state.recovery.contains(&open.name) {
        open.outlines.pending.clear();
        open.outlines.pending_reveal = None;
        open.outlines.needed.clear();
        return;
    }
    if state.provisional_listing.is_some() || open.outlines.needed.is_empty() {
        return;
    }
    let Some(diff) = open.diff.ready() else {
        return;
    };
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|e| e.workspace.name == open.name)
    else {
        return;
    };
    const MAX_READS: usize = 4;
    let count = (MAX_READS - state.outline_reads.len()).min(open.outlines.needed.len());
    for file in open.outlines.needed.drain(..count) {
        state.next_request += 1;
        let request = state.next_request;
        state.outline_reads.insert(request);
        open.outlines.pending.insert(file, request);
        effects.push(Effect::LoadContext {
            request,
            workspace: entry.workspace.clone(),
            diff: diff.clone(),
            file,
            gap: 0,
            whole: true,
            previous: None,
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldClick {
    pub row: usize,
    pub identity: FoldId,
}

impl AppState {
    pub fn fold_at(&self, row: usize) -> Option<FoldClick> {
        let open = self.open.as_ref()?;
        let identity = open
            .rows
            .fold_id(open.displayed_diff()?, open.rows.rows.get(row)?)?;
        Some(FoldClick { row, identity })
    }
}

fn resolve_fold(state: &AppState, click: &FoldClick) -> Option<usize> {
    let open = state.open.as_ref()?;
    open.rows
        .row_of_fold(open.diff.ready()?, &click.identity, click.row)
}

fn expand_context(state: &mut AppState, row: usize) -> Vec<Effect> {
    let Route::Workspace { name, .. } = &state.route else {
        return Vec::new();
    };
    let Some(open) = state.open.as_mut().filter(|open| &open.name == name) else {
        return Vec::new();
    };
    let Some(diff) = open.diff.ready() else {
        return Vec::new();
    };
    let recovered = state.recovery.contains(name);
    if let Some(Row::Fold { file, run }) = open.rows.rows.get(row) {
        let Some(parts) = open.rows.fold(run).map(|run| run.parts.clone()) else {
            return Vec::new();
        };
        let mut gaps = Vec::new();
        let mut tests = Vec::new();
        let mut tail = false;
        for part in parts {
            match part {
                FoldPart::Hunk { hunk } => {
                    if let Some(displayed) = open.rows.file(diff, file)
                        && context::gap_before(displayed, hunk).is_some()
                    {
                        gaps.push(hunk);
                    }
                }
                FoldPart::TestGap { hunk, start, end } => {
                    tests.push((hunk, start..end));
                }
                FoldPart::SeenGap { .. } => {}
                FoldPart::Tail => tail = true,
            }
        }
        if !tests.is_empty() {
            for (hunk, range) in tests {
                open.outlines
                    .revealed
                    .entry((file, hunk))
                    .or_default()
                    .push(range);
            }
            rebuild_rows(state);
            return Vec::new();
        }
        if tail && let Some(original) = diff.files.get(file) {
            gaps.push(original.hunks.len());
        }
        if gaps.is_empty() {
            return Vec::new();
        }
        if recovered || open.pending_context.contains_key(&file) {
            return Vec::new();
        }
        let Some(entry) = state
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == open.name)
        else {
            return Vec::new();
        };
        let workspace = entry.workspace.clone();
        state.next_request += 1;
        let request = state.next_request;
        open.pending_context.insert(file, request);
        let previous = open.rows.expanded.get(&file).cloned();
        if gaps.len() == 1 {
            return vec![Effect::LoadContext {
                request,
                workspace,
                diff: Arc::clone(diff),
                file,
                gap: gaps[0],
                whole: false,
                previous,
            }];
        }
        return vec![Effect::LoadContextGaps {
            request,
            workspace,
            diff: Arc::clone(diff),
            file,
            gaps,
            previous,
        }];
    }
    let (file, gap) = match open.rows.rows.get(row) {
        Some(Row::HunkHeader { file, hunk }) => {
            let Some(displayed) = open.rows.file(diff, file) else {
                return Vec::new();
            };
            if context::gap_before(displayed, hunk).is_none() {
                return Vec::new();
            }
            (file, hunk)
        }
        Some(Row::Tail { file }) => (
            file,
            match diff.files.get(file) {
                Some(file) => file.hunks.len(),
                None => return Vec::new(),
            },
        ),
        Some(Row::TestGap {
            file,
            hunk,
            start,
            end,
        }) => {
            let (file, hunk, range) = (file, hunk, start..end);
            open.outlines
                .revealed
                .entry((file, hunk))
                .or_default()
                .push(range);
            rebuild_rows(state);
            return Vec::new();
        }
        _ => return Vec::new(),
    };
    if recovered || open.pending_context.contains_key(&file) {
        return Vec::new();
    }
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == open.name)
    else {
        return Vec::new();
    };
    let workspace = entry.workspace.clone();
    state.next_request += 1;
    let request = state.next_request;
    open.pending_context.insert(file, request);
    vec![Effect::LoadContext {
        request,
        workspace,
        diff: Arc::clone(diff),
        file,
        gap,
        whole: false,
        previous: open.rows.expanded.get(&file).cloned(),
    }]
}

fn expand_seen(state: &mut AppState, row: usize) -> Vec<Effect> {
    let Route::Workspace { name, .. } = &state.route else {
        return Vec::new();
    };
    let Some(open) = state.open.as_mut().filter(|open| &open.name == name) else {
        return Vec::new();
    };
    let Some(diff) = open.diff.ready() else {
        return Vec::new();
    };
    let keys: Vec<_> = open
        .rows
        .seen_gap_keys(diff, row)
        .into_iter()
        .map(|(path, key)| (path.clone(), key))
        .collect();
    if keys.is_empty() {
        return Vec::new();
    }
    for (path, key) in keys {
        open.seen_revealed.entry(path).or_default().insert(key);
    }
    rebuild_rows(state);
    Vec::new()
}
fn context_loaded(
    state: &mut AppState,
    request: u64,
    file: usize,
    result: Result<ExpandedFile, String>,
) -> Vec<Effect> {
    let Some(open) = &mut state.open else {
        return Vec::new();
    };
    if open.pending_context.get(&file) != Some(&request) {
        return Vec::new();
    }
    open.pending_context.remove(&file);
    let Ok(projection) = result else {
        state.set_notice(
            NoticeKind::ContextLoad,
            "No se pudo cargar el contexto del archivo",
        );
        return Vec::new();
    };
    let mut expanded = open.rows.expanded.as_ref().clone();
    expanded.insert(file, projection);
    let measured = match &open.diff {
        Load::Ready(diff) => expanded_bytes(&expanded, diff),
        _ => 0,
    };
    if let Some(open) = state.open.as_mut() {
        open.expanded_bytes = measured;
    }
    if state
        .notice_parts
        .iter()
        .any(|part| part.kind == NoticeKind::ContextLoad)
    {
        state
            .notice_parts
            .retain(|part| part.kind != NoticeKind::ContextLoad);
        state.sync_notice();
    }
    rebuild_with_context(state, expanded);
    find_reissue(state, false)
}

fn toggle_collapsed(state: &mut AppState, file_index: usize) {
    let path = {
        let Some(open) = state.open.as_ref() else {
            return;
        };
        let Some(diff) = open.displayed_diff().cloned() else {
            return;
        };
        let Some(file) = diff.files.get(file_index) else {
            return;
        };
        if state.settings.hides_file(file.path.as_str()) {
            return;
        }
        file.path.clone()
    };
    if let Some(open) = state.open.as_mut() {
        if let Some(preview) = &mut open.preview {
            preview.chosen_folds.insert(path.clone());
        }
        toggle_set(&mut open.collapsed, path);
    }
    rebuild_rows(state);
}

fn show_large_file(state: &mut AppState, file_index: usize) {
    let Some(open) = state.open.as_mut() else {
        return;
    };
    let Some(diff) = open.displayed_diff().cloned() else {
        return;
    };
    let Some(file) = diff.files.get(file_index) else {
        return;
    };
    open.shown_large.insert(file.path.clone(), file.fingerprint);
    rebuild_rows(state);
}

fn set_all_collapsed(state: &mut AppState, collapsed: bool, from_row: Option<usize>) {
    let AppState { open, settings, .. } = &mut *state;
    let Some(open) = open.as_mut() else {
        return;
    };
    let Some(diff) = open.displayed_diff().cloned() else {
        return;
    };
    let reading = from_row.and_then(|row| open.rows.file_at(row));
    let visible = diff
        .files
        .iter()
        .filter(|file| !settings.hides_file(file.path.as_str()));
    for file in visible {
        if let Some(preview) = &mut open.preview {
            preview.chosen_folds.insert(file.path.clone());
        }
        if collapsed {
            open.collapsed.insert(file.path.clone());
        } else {
            open.collapsed.remove(&file.path);
        }
    }
    rebuild_rows(state);
    let row = state
        .open
        .as_ref()
        .and_then(|open| open.rows.row_of_file(reading?));
    set_scroll(state, row);
}

fn record_review_edit(state: &mut AppState, workspace: &str, edit: ReviewEdit) {
    if state.review_load_mark.is_none() {
        return;
    }
    state.next_review_edit += 1;
    state.review_edits.push(PendingReviewEdit {
        seq: state.next_review_edit,
        workspace: workspace.to_string(),
        edit,
    });
}

pub(super) fn has_changed_since_seen(state: &AppState) -> bool {
    let Some(open) = state.open.as_ref() else {
        return false;
    };
    if open.comparison != Comparison::Task || open.diff.ready().is_none() {
        return false;
    }
    let Some(diff) = open.displayed_diff() else {
        return false;
    };
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == open.name)
    else {
        return false;
    };
    open.rows.ordered_files().iter().any(|&index| {
        diff.files
            .get(index)
            .is_some_and(|file| entry.review.was_seen_and_changed(file))
    })
}

pub(super) fn next_changed_file_row(state: &AppState, from_row: usize) -> Option<usize> {
    let open = state.open.as_ref()?;
    if open.comparison != Comparison::Task || open.diff.ready().is_none() {
        return None;
    }
    let diff = open.displayed_diff()?;
    let entry = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == open.name)?;
    let files = open.rows.ordered_files();
    if files.is_empty() {
        return None;
    }
    let current = open
        .rows
        .file_at(from_row)
        .and_then(|file| files.iter().position(|&index| index == file));
    let (start, offsets): (usize, Box<dyn Iterator<Item = usize>>) = match current {
        Some(position) => (position, Box::new(1..=files.len())),
        None => (0, Box::new(0..files.len())),
    };
    for offset in offsets {
        let index = files[(start + offset) % files.len()];
        if diff
            .files
            .get(index)
            .is_some_and(|file| entry.review.was_seen_and_changed(file))
        {
            return open.rows.row_of_file(index);
        }
    }
    None
}

fn toggle_seen_view(state: &mut AppState, file_index: usize) {
    let Some(open) = state.open.as_ref() else {
        return;
    };
    let Some(diff) = open.diff.ready() else {
        return;
    };
    let Some(file) = diff.files.get(file_index) else {
        return;
    };
    if !open
        .rows
        .seen
        .get(&file_index)
        .is_some_and(|info| info.can_toggle)
    {
        return;
    }
    let path = file.path.clone();
    let Some(open) = state.open.as_mut() else {
        return;
    };
    if open.seen_show_all.remove(&path) {
        open.seen_revealed.remove(&path);
    } else {
        open.seen_show_all.insert(path);
    }
    rebuild_rows(state);
}

fn toggle_seen(state: &mut AppState, file_index: usize) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let (workspace, review, edit) = {
        let AppState {
            open,
            workspaces,
            settings,
            ..
        } = state;
        let Some(open) = open.as_mut() else {
            return Vec::new();
        };
        let Load::Ready(diff) = &open.diff else {
            return Vec::new();
        };
        let Some(file) = diff.files.get(file_index) else {
            return Vec::new();
        };
        if settings.hides_file(file.path.as_str()) {
            return Vec::new();
        }
        let path = file.path.clone();
        let comparison = open.comparison.clone();
        let task = comparison == Comparison::Task;
        let Some(entry) = workspaces
            .iter_mut()
            .find(|entry| entry.workspace.name == open.name)
        else {
            return Vec::new();
        };
        if entry.review_error.is_some() {
            return Vec::new();
        }
        let seen = entry.review.is_seen_in(file, task);
        let edit = if seen {
            open.collapsed.remove(&path);
            if task {
                entry.review.unmark_seen(&path);
                ReviewEdit::Seen { path, mark: None }
            } else {
                entry.review.unmark_seen_outside(file);
                ReviewEdit::SeenOutside {
                    path,
                    content_fingerprint: file.content_fingerprint,
                    fingerprint: file.fingerprint,
                    mark: false,
                }
            }
        } else {
            open.collapsed.insert(path.clone());
            if task {
                let mark = SeenMark::of(file);
                entry.review.seen.insert(path.clone(), mark.clone());
                ReviewEdit::Seen {
                    path,
                    mark: Some(mark),
                }
            } else {
                entry.review.mark_seen_outside(file);
                ReviewEdit::SeenOutside {
                    path,
                    content_fingerprint: file.content_fingerprint,
                    fingerprint: file.fingerprint,
                    mark: true,
                }
            }
        };
        (open.name.clone(), entry.review.clone(), edit)
    };
    record_review_edit(state, &workspace, edit);
    rebuild_rows(state);
    rebuild_tree(state);
    vec![Effect::SaveReview {
        repo,
        workspace,
        review,
    }]
}

fn mark_selected_seen(state: &mut AppState) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let (workspace, review, edits) = {
        let AppState {
            open,
            workspaces,
            settings,
            ..
        } = state;
        let Some(open) = open.as_mut() else {
            return Vec::new();
        };
        if open.selected.is_empty() {
            return Vec::new();
        }
        let Load::Ready(diff) = &open.diff else {
            return Vec::new();
        };
        let comparison = open.comparison.clone();
        let task = comparison == Comparison::Task;
        let Some(entry) = workspaces
            .iter_mut()
            .find(|entry| entry.workspace.name == open.name)
        else {
            return Vec::new();
        };
        if entry.review_error.is_some() {
            return Vec::new();
        }
        let mut marked = false;
        let mut edits = Vec::new();
        for &index in &open.selected {
            if let Some(file) = diff.files.get(index)
                && !settings.hides_file(file.path.as_str())
            {
                if task {
                    let mark = SeenMark::of(file);
                    entry.review.seen.insert(file.path.clone(), mark.clone());
                    edits.push(ReviewEdit::Seen {
                        path: file.path.clone(),
                        mark: Some(mark),
                    });
                } else {
                    entry.review.mark_seen_outside(file);
                    edits.push(ReviewEdit::SeenOutside {
                        path: file.path.clone(),
                        content_fingerprint: file.content_fingerprint,
                        fingerprint: file.fingerprint,
                        mark: true,
                    });
                }
                open.collapsed.insert(file.path.clone());
                marked = true;
            }
        }
        if !marked {
            return Vec::new();
        }
        (open.name.clone(), entry.review.clone(), edits)
    };
    for edit in edits {
        record_review_edit(state, &workspace, edit);
    }
    rebuild_rows(state);
    rebuild_tree(state);
    vec![Effect::SaveReview {
        repo,
        workspace,
        review,
    }]
}

fn reveal_draft(state: &mut AppState, workspace: &str, id: &str) -> Vec<Effect> {
    if !matches!(&state.route, Route::Workspace { name, .. } if name == workspace) {
        return Vec::new();
    }
    let Some(draft) = crate::app::view::drafts(state)
        .into_iter()
        .find(|draft| draft.id == id)
    else {
        return Vec::new();
    };
    let point = draft.point;
    let line = draft.side.zip(draft.start).filter(|_| !draft.outdated);
    let path = (point.is_none()).then_some(draft.path.as_str());
    reveal_at(
        state,
        workspace,
        point,
        path,
        line,
        draft.side.is_some(),
        PendingReveal::Comment(id.to_owned()),
    )
}

fn reveal_move(
    state: &mut AppState,
    workspace: &str,
    path: RepoPath,
    side: Side,
    line: u32,
    destination: (RepoPath, Side, u32),
) -> Vec<Effect> {
    if !matches!(&state.route, Route::Workspace { name, .. } if name == workspace) {
        return Vec::new();
    }
    let Some(target) = state
        .open
        .as_ref()
        .filter(|open| open.name == workspace)
        .and_then(|open| {
            let detail = open.displayed_detail()?;
            let target = detail.file_for_path(path.as_str())?.move_link(side, line)?;
            (target.path == destination.0
                && target.side == destination.1
                && target.line == destination.2)
                .then(|| target.clone())
        })
    else {
        return Vec::new();
    };
    reveal_at(
        state,
        workspace,
        None,
        Some(target.path.as_str()),
        Some((target.side, target.line)),
        true,
        PendingReveal::Move {
            path,
            side,
            line,
            destination,
        },
    )
}

fn reveal_line(state: &mut AppState, path: RepoPath, side: Side, line: u32) -> Vec<Effect> {
    let Some(workspace) = state.open.as_ref().map(|open| open.name.clone()) else {
        return Vec::new();
    };
    reveal_at(
        state,
        &workspace,
        None,
        Some(path.clone().as_str()),
        Some((side, line)),
        true,
        PendingReveal::Line { path, side, line },
    )
}

fn reveal_sent(state: &mut AppState, workspace: &str, id: &str) -> Vec<Effect> {
    if !matches!(&state.route, Route::Workspace { name, .. } if name == workspace) {
        return Vec::new();
    }
    let Some(sent) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == workspace)
        .and_then(|entry| entry.review.sent_comments.iter().find(|sent| sent.id == id))
        .cloned()
    else {
        return Vec::new();
    };
    let target = &sent.comment.target;
    let point = match target {
        Target::Guide { point, .. } => Some(point.clone()),
        _ => None,
    };
    let path = match target {
        Target::Lines(anchor) => Some(anchor.path.as_str()),
        Target::File(path) => Some(path.as_str()),
        Target::Guide { .. } => None,
    };
    let line = match target {
        Target::Lines(anchor) => crate::app::view::sent_line(state, workspace, anchor),
        _ => None,
    };
    reveal_at(
        state,
        workspace,
        point,
        path,
        line,
        matches!(target, Target::Lines(_)),
        PendingReveal::Comment(id.to_owned()),
    )
}

fn reveal_any(state: &mut AppState, workspace: &str, id: &str) -> Vec<Effect> {
    let has_draft = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == workspace)
        .is_some_and(|entry| entry.review.drafts.iter().any(|draft| draft.id == id));
    if has_draft {
        reveal_draft(state, workspace, id)
    } else {
        reveal_sent(state, workspace, id)
    }
}

fn reveal_at(
    state: &mut AppState,
    workspace: &str,
    point: Option<String>,
    path: Option<&str>,
    line: Option<(Side, u32)>,
    waiting_side: bool,
    pending: PendingReveal,
) -> Vec<Effect> {
    if let Some(open) = &mut state.open {
        open.outlines.pending_reveal = None;
    }
    if let Some(point) = point {
        return guide::reveal_point(state, point);
    }
    let Some(path) = path else {
        return Vec::new();
    };
    let Some(file) = crate::app::view::reveal_file(state, workspace, path) else {
        return Vec::new();
    };
    if let Some((side, number)) = line {
        open_line(state, file, side, number);
    }
    let effects = update(state, Msg::SetTab(Tab::Code));
    let row = line
        .and_then(|(side, line)| {
            crate::app::view::composer_row(
                state,
                crate::app::view::ComposerAnchor {
                    workspace,
                    base: None,
                    head: None,
                    path,
                    side,
                    line,
                    outdated: false,
                    draft_id: None,
                },
            )
        })
        .or_else(|| state.open.as_ref()?.rows.row_of_file(file));
    set_scroll(state, row);
    if let Some(open) = &mut state.open
        && open.rows.waiting_for(file)
        && waiting_side
    {
        open.outlines.pending_reveal = Some((file, pending, state.next_scroll));
    }
    effects
}

fn open_line(state: &mut AppState, file: usize, side: Side, number: u32) {
    let Some(open) = state.open.as_mut() else {
        return;
    };
    let Some(target) = open.displayed_diff().and_then(|diff| diff.files.get(file)) else {
        return;
    };
    let path = target.path.clone();
    let held = held_back(target, state.settings.large_diff_lines, &open.shown_large)
        .then_some(target.fingerprint);
    open.collapsed.remove(&path);
    if let Some(fingerprint) = held {
        open.shown_large.insert(path.clone(), fingerprint);
    }
    if state.settings.simplified_tests
        && let Some(Some(outline)) = open.outlines.loaded.get(&file)
        && let Some(entry) = state
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == open.name)
    {
        let key = (0..outline.tests.len())
            .find(|&index| outline.covers(index, side, number..=number))
            .and_then(|index| outline.tests[index].key.clone());
        state
            .tests
            .open
            .insert((WorkspaceKey::from(&entry.workspace), path, key), true);
        open.outlines.line_reveal = Some((file, side, number));
    }
    rebuild_rows(state);
    open_seen_gap_hiding(state, file, side, number);
}

fn open_seen_gap_hiding(state: &mut AppState, file: usize, side: Side, number: u32) {
    let Some(open) = state.open.as_mut() else {
        return;
    };
    let Some(diff) = open.diff.ready() else {
        return;
    };
    if !open.rows.seen.contains_key(&file) {
        return;
    }
    let Some((path, key)) = open.rows.seen_gap_hiding(diff, file, side, number) else {
        return;
    };
    if let Some(key) = key {
        open.seen_revealed
            .entry(path.clone())
            .or_default()
            .insert(key);
    } else {
        open.seen_show_all.insert(path.clone());
    }
    rebuild_rows(state);
}

fn resolve_sent(state: &mut AppState, workspace: &str, ids: Vec<String>) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let (identity, removed) = {
        let Some(entry) = state
            .workspaces
            .iter_mut()
            .find(|entry| entry.workspace.name == workspace)
        else {
            return Vec::new();
        };
        if entry.review_error.is_some() {
            return Vec::new();
        }
        let identity = WorkspaceIdentity::new(&repo.root, &entry.workspace);
        let before = entry.review.sent_comments.len();
        let mut removed = Vec::new();
        entry.review.sent_comments.retain(|sent| {
            if ids.iter().any(|id| id == &sent.id) {
                removed.push(sent.clone());
                false
            } else {
                true
            }
        });
        if entry.review.sent_comments.len() == before {
            return Vec::new();
        }
        (identity, removed)
    };
    let drafts = take_parked_replies(state, workspace, &removed);
    let ids = removed.iter().map(|sent| sent.id.clone()).collect();
    state
        .resolved_sent_comments
        .entry(identity)
        .or_default()
        .extend(removed.into_iter().map(|sent| (sent.id.clone(), sent)));
    record_review_edit(state, workspace, ReviewEdit::SentResolved { ids });
    save_with_drafts(state, repo, workspace, drafts)
}

/// Text the reviewer left in a closed reply editor, as one draft per comment.
/// Only for comments leaving the review: their card is the way back to the editor.
/// Text already saved as a follow-up is dropped, not saved twice.
fn take_parked_replies(
    state: &mut AppState,
    workspace: &str,
    resolved: &[SentComment],
) -> Vec<Comment> {
    let Some(scope) = state.workspace_scope(workspace) else {
        return Vec::new();
    };
    let mut drafts = Vec::new();
    for sent in resolved {
        let Some(text) = state
            .comment_buffers
            .take(&scope, &format!("diff:reply:{}", sent.id))
        else {
            continue;
        };
        let body = text.trim();
        let saved = state.workspaces.iter().any(|entry| {
            entry.workspace.name == workspace
                && entry.review.drafts.iter().any(|draft| {
                    draft.reply_to.as_deref() == Some(sent.id.as_str()) && draft.body == body
                })
        });
        if body.is_empty() || saved {
            continue;
        }
        drafts.push(Comment {
            id: reply_draft_id(state, &sent.id),
            target: sent.comment.target.clone(),
            body: body.to_owned(),
            reply_to: Some(sent.id.clone()),
            made_at: sent.comment.made_at.clone(),
        });
    }
    drafts
}

/// Not the id of a draft, of one «Deshacer» can bring back, or of a sent comment,
/// whose receipt id derives from it.
fn reply_draft_id(state: &AppState, sent_id: &str) -> String {
    let mut id = format!("reply-{sent_id}");
    while comment_editors::undo_holds(state, &id)
        || state.workspaces.iter().any(|entry| {
            let review = &entry.review;
            review.drafts.iter().any(|draft| draft.id == id)
                || review
                    .sent_comments
                    .iter()
                    .any(|sent| sent.comment.id == id)
        })
    {
        id.push('+');
    }
    id
}

fn save_with_drafts(
    state: &mut AppState,
    repo: Repo,
    workspace: &str,
    drafts: Vec<Comment>,
) -> Vec<Effect> {
    let Some(entry) = state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == workspace)
    else {
        return Vec::new();
    };
    entry.review.drafts.extend(drafts.iter().cloned());
    let review = entry.review.clone();
    if !drafts.is_empty() {
        rebuild_draft_rows(state, workspace, drafts.iter().map(|draft| &draft.target));
    }
    for draft in drafts {
        record_review_edit(state, workspace, ReviewEdit::DraftAdded(draft));
    }
    vec![Effect::SaveReview {
        repo,
        workspace: workspace.to_owned(),
        review,
    }]
}

/// The reply editor closed with text in it. While its comment is under «Enviados»
/// the text waits there; once resolved, nothing would lead back to it. An unreadable
/// review keeps the text waiting until `save_unreachable_replies`.
fn park_reply(state: &mut AppState, workspace: &str, sent_id: &str) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == workspace && entry.review_error.is_none())
    else {
        return Vec::new();
    };
    let Some(sent) = state
        .resolved_sent_comments
        .get(&WorkspaceIdentity::new(&repo.root, &entry.workspace))
        .and_then(|resolved| resolved.get(sent_id))
        .cloned()
    else {
        return Vec::new();
    };
    let drafts = take_parked_replies(state, workspace, &[sent]);
    if drafts.is_empty() {
        return Vec::new();
    }
    save_with_drafts(state, repo, workspace, drafts)
}

/// Replies closed while the review could not be read, once it can.
fn save_unreachable_replies(state: &mut AppState, repo: &Repo) -> Vec<Effect> {
    let unreachable: Vec<(String, Vec<SentComment>)> = state
        .workspaces
        .iter()
        .filter(|entry| entry.review_error.is_none())
        .filter_map(|entry| {
            let resolved = state
                .resolved_sent_comments
                .get(&WorkspaceIdentity::new(&repo.root, &entry.workspace))?;
            let gone = resolved
                .values()
                .filter(|sent| {
                    !entry
                        .review
                        .sent_comments
                        .iter()
                        .any(|kept| kept.id == sent.id)
                })
                .cloned()
                .collect();
            Some((entry.workspace.name.clone(), gone))
        })
        .collect();
    let mut effects = Vec::new();
    for (workspace, gone) in unreachable {
        let drafts = take_parked_replies(state, &workspace, &gone);
        if !drafts.is_empty() {
            effects.extend(save_with_drafts(state, repo.clone(), &workspace, drafts));
        }
    }
    effects
}

fn resolve_all_sent(state: &mut AppState, workspace: &str) -> Vec<Effect> {
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == workspace)
    else {
        return Vec::new();
    };
    if entry.review_error.is_some() {
        return Vec::new();
    }
    let ids: Vec<String> = entry
        .review
        .sent_comments
        .iter()
        .map(|sent| sent.id.clone())
        .collect();
    if ids.is_empty() {
        return Vec::new();
    }
    resolve_sent(state, workspace, ids)
}

fn scroll_to_draft(state: &mut AppState, workspace: &str, id: &str) {
    if !matches!(state.route, Route::Workspace { tab: Tab::Code, .. }) {
        return;
    }
    let Some(row) = crate::app::view::draft_row(state, workspace, id) else {
        return;
    };
    let Some(session) = state.open.as_ref().and_then(|open| open.composer_session) else {
        return;
    };
    scroll_composer(state, row, session, None);
}

fn set_composer_session(state: &mut AppState, session: Option<u64>, lines: Option<ComposerLines>) {
    let test_body = state.settings.test_body;
    let Some(open) = state.open.as_mut() else {
        return;
    };
    open.composer_session = session;
    open.expire_composer_scroll();
    if open.composer_lines == lines {
        return;
    }
    let previous = std::mem::replace(&mut open.composer_lines, lines);
    let paths: BTreeSet<RepoPath> = previous
        .iter()
        .chain(&open.composer_lines)
        .map(|target| target.path.clone())
        .collect();
    let folds = paths.iter().any(|path| file_has_folds(open, path));
    let outline = test_body == TestBody::Changes
        && previous.iter().chain(&open.composer_lines).any(|target| {
            open.diff
                .ready()
                .is_some_and(|diff| diff.range == target.range)
                && open
                    .rows
                    .outlines
                    .values()
                    .any(|outline| outline.source.path == target.path)
        });
    if folds || outline {
        rebuild_rows(state);
    }
}

fn scroll_to_composer(state: &mut AppState, row: usize, session: u64, delta: f64) {
    scroll_composer(state, row, session, Some(delta));
}

fn scroll_composer(state: &mut AppState, row: usize, session: u64, delta: Option<f64>) {
    if !matches!(state.route, Route::Workspace { tab: Tab::Code, .. })
        || delta.is_some_and(|delta| !delta.is_finite())
    {
        return;
    }
    let AppState {
        open, next_scroll, ..
    } = state;
    let Some(open) = open.as_mut() else {
        return;
    };
    if open.composer_session != Some(session) || row >= open.rows.rows.len() {
        return;
    }
    open.clear_composer_scroll();
    clear_find_jump(open);
    *next_scroll += 1;
    let id = *next_scroll;
    open.composer_scroll = Some(ComposerScroll {
        request: id,
        session,
        rows_generation: open.rows_generation,
    });
    open.scroll_to = Some(ScrollRequest {
        id,
        row,
        align: if delta.is_some() {
            ScrollAlign::Nearest
        } else {
            ScrollAlign::Start
        },
        delta,
    });
}

fn set_scroll(state: &mut AppState, row: Option<usize>) {
    let Some(row) = row else {
        return;
    };
    let AppState {
        open, next_scroll, ..
    } = state;
    let Some(open) = open.as_mut() else {
        return;
    };
    open.composer_scroll = None;
    clear_find_jump(open);
    *next_scroll += 1;
    open.scroll_to = Some(ScrollRequest {
        id: *next_scroll,
        row,
        align: ScrollAlign::Start,
        delta: None,
    });
}

fn scroll_applied(state: &mut AppState, id: u64) {
    let Some(open) = state.open.as_mut() else {
        return;
    };
    if let Some(find) = open.find.as_mut() {
        find.jump.take_if(|(request, _)| *request == id);
    }
    if open.scroll_to.is_some_and(|request| request.id == id) {
        open.scroll_to = None;
        if open
            .composer_scroll
            .is_some_and(|composer| composer.request == id)
        {
            open.composer_scroll = None;
        }
    }
}

fn open_next_pending(state: &mut AppState) -> Vec<Effect> {
    if state.pending_open.is_some() {
        return Vec::new();
    }
    match crate::app::view::next_pending_workspace(state) {
        Some(pending) => open_pending(state, pending.project, pending.name),
        None => {
            state.set_notice(NoticeKind::NextPending, "No queda nada por revisar");
            Vec::new()
        }
    }
}

fn open_pending(state: &mut AppState, project: PathBuf, workspace: String) -> Vec<Effect> {
    checkout::cancel(state);
    projects::update(state, Msg::OpenProjectWorkspace { project, workspace })
}

fn open_footer_workspace(state: &mut AppState, project: PathBuf, workspace: String) -> Vec<Effect> {
    if state.pending_open.is_some()
        || !crate::app::view::tree_footer(state)
            .and_then(|footer| footer.target)
            .is_some_and(|target| target.project == project && target.name == workspace)
    {
        return Vec::new();
    }
    open_pending(state, project, workspace)
}

fn mark_completed_review(state: &mut AppState) -> Vec<Effect> {
    if !crate::app::view::tree_footer(state)
        .is_some_and(|footer| footer.kind == crate::app::view::TreeFooterKind::MarkReviewed)
    {
        return Vec::new();
    }
    match open_reviewed(state) {
        Some((workspace, head, false)) => set_reviewed(state, workspace, true, Some(head)),
        _ => Vec::new(),
    }
}

fn open_completed_comments(state: &mut AppState) -> Vec<Effect> {
    if crate::app::view::tree_footer(state)
        .is_some_and(|footer| footer.kind == crate::app::view::TreeFooterKind::ReviewComments)
    {
        return feedback::show_panel(state);
    }
    Vec::new()
}

fn set_reviewed(
    state: &mut AppState,
    workspace: String,
    reviewed: bool,
    displayed: Option<CommitId>,
) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let (review, edit) = {
        let AppState { workspaces, .. } = state;
        let Some(entry) = workspaces
            .iter_mut()
            .find(|entry| entry.workspace.name == workspace)
        else {
            return Vec::new();
        };
        if entry.review_error.is_some() {
            return Vec::new();
        }
        let head = displayed.unwrap_or_else(|| entry.workspace.head.commit.clone());
        let edit = if reviewed {
            entry.review.mark_reviewed(&head);
            ReviewEdit::Reviewed(Some(head.clone()))
        } else {
            entry.review.unmark_reviewed();
            ReviewEdit::Reviewed(None)
        };
        (entry.review.clone(), edit)
    };
    record_review_edit(state, &workspace, edit);
    let mut effects = vec![Effect::SaveReview {
        repo: repo.clone(),
        workspace: workspace.clone(),
        review,
    }];
    effects.extend(guide::settle_effect(state, &workspace));
    effects
}

fn set_hidden(state: &mut AppState, workspace: String, hidden: bool) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let (leaving, review) = {
        let AppState {
            workspaces, route, ..
        } = state;
        let Some(entry) = workspaces
            .iter_mut()
            .find(|entry| entry.workspace.name == workspace)
        else {
            return Vec::new();
        };
        if entry.review_error.is_some() {
            return Vec::new();
        }
        entry.review.hidden = hidden;
        let leaving =
            hidden && matches!(route, Route::Workspace { name, .. } if name == &workspace);
        if leaving {
            *route = Route::Home;
        }
        (leaving, entry.review.clone())
    };
    record_review_edit(state, &workspace, ReviewEdit::Hidden(hidden));
    if leaving {
        leave_open(state);
    }
    vec![Effect::SaveReview {
        repo,
        workspace,
        review,
    }]
}

fn reject_add_draft(state: &mut AppState, text: &str) -> Vec<Effect> {
    state.set_notice(NoticeKind::DraftRejected, text);
    Vec::new()
}

fn make_line_anchor(
    file: &FileDiff,
    path: RepoPath,
    side: Side,
    start: u32,
    end: u32,
) -> Option<Anchor> {
    let mut text = anchor_text(file, side, start, end)?.into_iter();
    Some(Anchor {
        path,
        side,
        start,
        end,
        excerpt: text.next().expect("nonempty anchor"),
        following_lines: text.collect(),
        context_base: None,
        old_path: if side == Side::Old && file.status == FileStatus::Renamed {
            file.old_path.clone()
        } else {
            None
        },
    })
}

fn side_number(line: &Line, side: Side) -> Option<u32> {
    match (side, line.kind) {
        (Side::Old, LineKind::Added) | (Side::New, LineKind::Removed) => None,
        (Side::Old, _) => line.old_no,
        (Side::New, _) => line.new_no,
    }
}

fn anchor_text(file: &FileDiff, side: Side, start: u32, end: u32) -> Option<Vec<String>> {
    if start == 0 || start > end {
        return None;
    }
    let span = u64::from(end) - u64::from(start) + 1;
    for hunk in &file.hunks {
        let lines: Vec<&Line> = hunk
            .lines
            .iter()
            .filter(|line| side_number(line, side).is_some())
            .collect();
        if (lines.len() as u64) < span {
            continue;
        }
        let span = span as usize;
        let Some(index) = lines
            .iter()
            .position(|line| side_number(line, side) == Some(start))
        else {
            continue;
        };
        if lines.len() - index < span {
            continue;
        }
        let contiguous = (0..span).all(|offset| {
            let expected = start + offset as u32;
            side_number(lines[index + offset], side) == Some(expected)
        });
        if contiguous {
            return Some(
                lines[index..index + span]
                    .iter()
                    .map(|line| line.text.to_string())
                    .collect(),
            );
        }
    }
    None
}

enum DraftTargetInput {
    File,
    Lines { side: Side, start: u32, end: u32 },
    Guide { point: String, title: String },
}

struct DraftInput {
    id: String,
    workspace: String,
    base: CommitId,
    head: CommitId,
    path: RepoPath,
    body: String,
    target: DraftTargetInput,
}

fn add_draft(state: &mut AppState, draft: DraftInput) -> Vec<Effect> {
    const EMPTY_BODY: &str = "El comentario no puede estar vacío";
    const FAILED: &str = "No se pudo añadir el borrador";
    let DraftInput {
        id,
        workspace,
        base,
        head,
        path,
        body,
        target,
    } = draft;
    let stale_target = match &target {
        DraftTargetInput::File => "El diff ha cambiado. Vuelve a seleccionar el archivo.",
        DraftTargetInput::Lines { .. } => "El diff ha cambiado; vuelve a seleccionar las líneas",
        DraftTargetInput::Guide { .. } => "La guía ha cambiado; vuelve a intentarlo",
    };
    let body = body.trim().to_string();
    if body.is_empty() {
        return reject_add_draft(state, EMPTY_BODY);
    }
    if id.trim().is_empty() {
        return reject_add_draft(state, FAILED);
    }
    let duplicate = state
        .workspaces
        .iter()
        .any(|entry| entry.review.drafts.iter().any(|draft| draft.id == id));
    if duplicate {
        return reject_add_draft(state, FAILED);
    }
    let Some(repo) = state.repo.ready().cloned() else {
        return reject_add_draft(state, FAILED);
    };
    let target_result: Result<(Target, CommitId), &'static str> = (|| {
        let active = matches!(
            &state.route,
            Route::Workspace { name, .. } if name == &workspace
        );
        if !active {
            return Err(stale_target);
        }
        let Some(open) = state.open.as_ref().filter(|open| open.name == workspace) else {
            return Err(stale_target);
        };
        let Some(diff) = open.diff.ready() else {
            return Err(stale_target);
        };
        let Some(entry) = state
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == workspace)
        else {
            return Err(stale_target);
        };
        if entry.review_error.is_some() {
            return Err(FAILED);
        }
        if let DraftTargetInput::Guide { point, title } = &target {
            if point.trim().is_empty() || title.trim().is_empty() {
                return Err(stale_target);
            }
            return Ok((
                Target::Guide {
                    point: point.clone(),
                    title: title.clone(),
                },
                diff.range.head.clone(),
            ));
        }
        let task = matches!(open.comparison, Comparison::Task);
        if diff.range.head != head {
            return Err(stale_target);
        }
        if task && entry.workspace.head.commit != head {
            return Err(stale_target);
        }
        if diff.range.base != base {
            return Err(stale_target);
        }
        let Some(index) = diff.files.iter().position(|file| file.path == path) else {
            return Err(stale_target);
        };
        let Some(file) = open.anchor_file(index) else {
            return Err(stale_target);
        };
        match target {
            DraftTargetInput::File => Ok((Target::File(path), head)),
            DraftTargetInput::Lines { side, start, end } => {
                let Some(mut anchor) = make_line_anchor(file, path, side, start, end) else {
                    return Err(stale_target);
                };
                let patch = &diff.files[index];
                if side == Side::Old
                    || (!std::ptr::eq(patch, file)
                        && file_lines(Some(patch)).state(&anchor).is_none())
                {
                    anchor.context_base = Some(base);
                }
                Ok((Target::Lines(anchor), head))
            }
            DraftTargetInput::Guide { .. } => Err(stale_target),
        }
    })();
    let (target, made_at) = match target_result {
        Ok(result) => result,
        Err(text) => return reject_add_draft(state, text),
    };
    let comment = Comment {
        id,
        target,
        body,
        reply_to: None,
        made_at,
    };
    let Some(entry) = state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == workspace)
    else {
        return Vec::new();
    };
    entry.review.drafts.push(comment.clone());
    let review = entry.review.clone();
    rebuild_draft_rows(state, &workspace, [&comment.target]);
    record_review_edit(state, &workspace, ReviewEdit::DraftAdded(comment));
    vec![Effect::SaveReview {
        repo,
        workspace,
        review,
    }]
}

fn add_reply_draft(
    state: &mut AppState,
    id: String,
    workspace: String,
    sent_id: String,
    body: String,
) -> Vec<Effect> {
    const EMPTY_BODY: &str = "El comentario no puede estar vacío";
    const FAILED: &str = "No se pudo añadir el borrador";
    const GONE: &str = "El comentario enviado ya no está en la revisión";
    let body = body.trim().to_string();
    if body.is_empty() {
        return reject_add_draft(state, EMPTY_BODY);
    }
    if id.trim().is_empty() {
        return reject_add_draft(state, FAILED);
    }
    let duplicate = state
        .workspaces
        .iter()
        .any(|entry| entry.review.drafts.iter().any(|draft| draft.id == id));
    if duplicate {
        return reject_add_draft(state, FAILED);
    }
    let Some(repo) = state.repo.ready().cloned() else {
        return reject_add_draft(state, FAILED);
    };
    if !matches!(&state.route, Route::Workspace { name, .. } if name == &workspace) {
        return reject_add_draft(state, FAILED);
    }
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == workspace)
    else {
        return reject_add_draft(state, FAILED);
    };
    if entry.review_error.is_some() {
        return reject_add_draft(state, FAILED);
    }
    let identity = WorkspaceIdentity::new(&repo.root, &entry.workspace);
    let Some(sent) = entry
        .review
        .sent_comments
        .iter()
        .find(|sent| sent.id == sent_id)
        .cloned()
        .or_else(|| {
            state
                .resolved_sent_comments
                .get(&identity)
                .and_then(|resolved| resolved.get(&sent_id))
                .cloned()
        })
    else {
        return reject_add_draft(state, GONE);
    };
    let comment = Comment {
        id,
        target: sent.comment.target.clone(),
        body,
        reply_to: Some(sent_id),
        made_at: sent.comment.made_at.clone(),
    };
    let Some(entry) = state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == workspace)
    else {
        return Vec::new();
    };
    entry.review.drafts.push(comment.clone());
    let review = entry.review.clone();
    rebuild_draft_rows(state, &workspace, [&comment.target]);
    record_review_edit(state, &workspace, ReviewEdit::DraftAdded(comment));
    vec![Effect::SaveReview {
        repo,
        workspace,
        review,
    }]
}

fn edit_draft(state: &mut AppState, workspace: String, id: String, body: String) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let body = body.trim().to_string();
    if body.is_empty() {
        return Vec::new();
    }
    let Some(entry) = state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == workspace)
    else {
        return Vec::new();
    };
    if entry.review_error.is_some() {
        return Vec::new();
    }
    let (edit, new_target) = if let Some(draft) =
        entry.review.drafts.iter_mut().find(|draft| draft.id == id)
    {
        draft.body = body.clone();
        (ReviewEdit::DraftEdited { id, body }, None)
    } else {
        let editor_open = state
            .open
            .as_ref()
            .is_some_and(|open| open.name == workspace && open.composer_session.is_some());
        if !editor_open {
            return Vec::new();
        }
        let Some(mut draft) = state
            .feedback
            .take_sent_draft(&repo, &entry.workspace, &id, &body)
        else {
            return Vec::new();
        };
        draft.body = body;
        entry.review.drafts.push(draft.clone());
        let target = draft.target.clone();
        (ReviewEdit::DraftAdded(draft), Some(target))
    };
    let review = entry.review.clone();
    if let Some(target) = &new_target {
        rebuild_draft_rows(state, &workspace, [target]);
    }
    record_review_edit(state, &workspace, edit);
    vec![Effect::SaveReview {
        repo,
        workspace,
        review,
    }]
}

fn set_review_note(state: &mut AppState, workspace: String, note: String) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let review = {
        let Some(entry) = state
            .workspaces
            .iter_mut()
            .find(|entry| entry.workspace.name == workspace)
        else {
            return Vec::new();
        };
        if entry.review.note == note {
            return Vec::new();
        }
        entry.review.note = note.clone();
        let file = (repo.root.clone(), workspace.clone());
        if entry.review_error.is_some() {
            state.held_notes.insert(file, note);
            return Vec::new();
        }
        state.held_notes.remove(&file);
        entry.review.clone()
    };
    record_review_edit(state, &workspace, ReviewEdit::Note(note));
    vec![Effect::SaveReview {
        repo,
        workspace,
        review,
    }]
}

fn delete_draft(state: &mut AppState, workspace: String, id: String) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let (review, removed, index, identity) = {
        let Some(entry) = state
            .workspaces
            .iter_mut()
            .find(|entry| entry.workspace.name == workspace)
        else {
            return Vec::new();
        };
        if entry.review_error.is_some() {
            return Vec::new();
        }
        let Some(index) = entry
            .review
            .drafts
            .iter()
            .position(|draft| draft.id.as_str() == id.as_str())
        else {
            return Vec::new();
        };
        let removed = entry.review.drafts.remove(index);
        (
            entry.review.clone(),
            removed,
            index,
            WorkspaceIdentity::new(&repo.root, &entry.workspace),
        )
    };
    rebuild_draft_rows(state, &workspace, [&removed.target]);
    state
        .deleted_draft_ids
        .entry(identity.clone())
        .or_default()
        .insert(id.clone());
    record_review_edit(state, &workspace, ReviewEdit::DraftDeleted { id });
    let expire = comment_editors::offer_undo(state, identity, removed, index);
    vec![
        Effect::SaveReview {
            repo,
            workspace,
            review,
        },
        expire,
    ]
}

fn close_find(open: &mut OpenWorkspace) {
    if open.find.take().is_some() {
        open.find_version = open.find_version.wrapping_add(1);
        if matches!(
            open.outlines.pending_reveal,
            Some((_, PendingReveal::Find(_), _))
        ) {
            open.outlines.pending_reveal = None;
        }
    }
}

fn clear_find_jump(open: &mut OpenWorkspace) {
    if let Some(find) = &mut open.find {
        find.jump = None;
    }
}

fn set_find_jump(state: &mut AppState, hit: FindMatch) {
    let Some(open) = &mut state.open else {
        return;
    };
    if let Some(find) = &mut open.find {
        state.next_scroll += 1;
        find.jump = Some((state.next_scroll, hit));
        open.composer_scroll = None;
        open.scroll_to = None;
    }
}

fn find_update(state: &mut AppState, msg: FindMsg) -> Vec<Effect> {
    let Route::Workspace { tab: Tab::Code, .. } = state.route else {
        return Vec::new();
    };
    let Some(open) = state.open.as_mut() else {
        return Vec::new();
    };
    match msg {
        FindMsg::Open if !open.rows.rows.is_empty() => {
            state.next_find += 1;
            if let Some(find) = open.find.as_mut() {
                find.focus_token = state.next_find;
                find.select_all = true;
            } else {
                open.find = Some(FindState {
                    focus_token: state.next_find,
                    ..FindState::default()
                });
            }
            open.find_version = open.find_version.wrapping_add(1);
        }
        FindMsg::Close => close_find(open),
        FindMsg::Query(query) => {
            if let Some(find) = open.find.as_mut()
                && find.query != query
            {
                find.query = query;
                if find.query.is_empty() {
                    find.anchor = None;
                }
                return find_reissue(state, true);
            }
        }
        FindMsg::Next => return find_step(state, 1),
        FindMsg::Prev => return find_step(state, -1),
        FindMsg::Open => {}
    }
    Vec::new()
}

fn find_reissue(state: &mut AppState, typing: bool) -> Vec<Effect> {
    let Some(open) = state.open.as_mut() else {
        return Vec::new();
    };
    if open.find.is_none() {
        return Vec::new();
    }
    let start = find_start(open, state.palette_diff_row);
    let diff = open.displayed_diff().cloned();
    let Some(find) = open.find.as_mut() else {
        return Vec::new();
    };
    find.result = None;
    open.find_version = open.find_version.wrapping_add(1);
    find.jump = None;
    find.current = None;
    find.shown = false;
    find.pending = false;
    let Some(diff) = diff.filter(|_| !find.query.is_empty()) else {
        return Vec::new();
    };
    state.next_find += 1;
    find.request = state.next_find;
    find.pending = true;
    find.typing = typing;
    vec![Effect::FindMatches {
        request: find.request,
        query: find.query.clone(),
        source: Arc::new(FindSource {
            diff,
            order: open.rows.file_indices.clone(),
            expanded: open.rows.expanded.clone(),
            start,
            anchor: find.anchor.clone(),
        }),
    }]
}

fn find_start(open: &OpenWorkspace, row: usize) -> FindStart {
    let Some((diff, entry)) = open.displayed_diff().zip(open.rows.rows.get(row)) else {
        return FindStart::First;
    };
    let from = |file, hunk, line| {
        open.rows
            .file(diff, file)
            .and_then(|shown| shown.hunks.get(hunk))
            .and_then(|hunk: &crate::domain::diff::Hunk| hunk.lines.get(line))
            .and_then(address)
            .map_or(FindStart::File(file), |(side, number)| {
                FindStart::Line(file, side, number)
            })
    };
    match entry {
        Row::Line { file, hunk, line } => from(file, hunk, line),
        Row::SplitLine {
            file,
            hunk,
            left,
            right,
        } => from(file, hunk, left.or(right).unwrap_or(0)),
        Row::SeenGap {
            file, hunk, start, ..
        }
        | Row::TestGap {
            file, hunk, start, ..
        } => from(file, hunk, start),
        Row::HunkHeader { file, hunk } => from(file, hunk, 0),
        Row::Fold { file, run } => {
            let first = open.rows.rows.fold(run).and_then(|run| run.parts.first());
            match first {
                Some(&FoldPart::Hunk { hunk }) => from(file, hunk, 0),
                Some(
                    &FoldPart::TestGap { hunk, start, .. } | &FoldPart::SeenGap { hunk, start, .. },
                ) => from(file, hunk, start),
                Some(FoldPart::Tail) | None => FindStart::AfterFile(file),
            }
        }
        Row::Test { file, index, .. } => from(file, index, 0),
        Row::Tail { file }
        | Row::Note {
            file,
            note: FileNote::Binary | FileNote::ModeOnly | FileNote::RenamedOnly | FileNote::Empty,
        } => FindStart::AfterFile(file),
        Row::FileHeader { file } | Row::TestHeader { file, .. } | Row::Note { file, .. } => {
            FindStart::File(file)
        }
    }
}

pub(crate) fn visible_find_row(open: &OpenWorkspace, hit: &FindMatch) -> Option<usize> {
    if open.rows.outlines.contains_key(&hit.file) {
        open.rows.find_outline_row(hit.file, hit.side, hit.number)
    } else {
        open.rows
            .row_for_patch_offset(hit.file, hit.offset, hit.side)
    }
}

fn select_find_match(open: &mut OpenWorkspace, index: usize) -> Option<FindMatch> {
    let find = open.find.as_ref()?;
    let hit = find.result.as_ref()?.matches.get(index)?.clone();
    let anchor = hit.anchor(open.displayed_diff()?, &open.rows.expanded);
    let find = open.find.as_mut()?;
    find.current = Some(index);
    find.jump = None;
    find.anchor = Some(anchor);
    open.find_version = open.find_version.wrapping_add(1);
    Some(hit)
}

fn find_matches(state: &mut AppState, request: u64, outcome: FindOutcome) -> Vec<Effect> {
    let Some(open) = state.open.as_mut() else {
        return Vec::new();
    };
    let Some(find) = open
        .find
        .as_mut()
        .filter(|find| find.pending && find.request == request)
    else {
        return Vec::new();
    };
    let typing = find.typing;
    let current = outcome.current;
    find.pending = false;
    find.result = Some(Arc::new(outcome));
    if let Some(hit) = current.and_then(|index| select_find_match(open, index)) {
        let row = visible_find_row(open, &hit);
        if let Some(find) = &mut open.find {
            find.shown = row.is_some();
        }
        if typing && row.is_some() {
            set_find_jump(state, hit);
        }
    } else if let Some(find) = &mut open.find {
        find.anchor = None;
        open.find_version = open.find_version.wrapping_add(1);
    }
    Vec::new()
}

fn find_step(state: &mut AppState, delta: isize) -> Vec<Effect> {
    let Some(open) = state.open.as_mut() else {
        return Vec::new();
    };
    let Some(find) = open.find.as_ref() else {
        return Vec::new();
    };
    let Some((current, _)) = find.current_match() else {
        return Vec::new();
    };
    let len = find
        .result
        .as_ref()
        .map_or(0, |result| result.matches.len());
    let index = if find.shown {
        (current as isize + delta).rem_euclid(len as isize) as usize
    } else {
        current
    };
    let Some(hit) = select_find_match(open, index) else {
        return Vec::new();
    };
    reveal_find_match(state, &hit)
}

fn reveal_find_match(state: &mut AppState, hit: &FindMatch) -> Vec<Effect> {
    let Some(open) = state.open.as_ref() else {
        return Vec::new();
    };
    let mut row = visible_find_row(open, hit);
    if row.is_none() {
        open_line(state, hit.file, hit.side, hit.number);
        row = state
            .open
            .as_ref()
            .and_then(|open| visible_find_row(open, hit));
    }
    if row.is_some() {
        if let Some(find) = state.open.as_mut().and_then(|open| open.find.as_mut()) {
            find.shown = true;
        }
        set_find_jump(state, hit.clone());
    } else if let Some(open) = state.open.as_mut()
        && open.rows.waiting_for(hit.file)
        && let Some(find) = open.find.as_ref()
    {
        open.outlines.pending_reveal = Some((
            hit.file,
            PendingReveal::Find(find.request),
            state.next_scroll,
        ));
    }
    Vec::new()
}

fn palette_update(state: &mut AppState, msg: PaletteMsg) -> Vec<Effect> {
    match msg {
        PaletteMsg::Open => {
            let items = palette::items(state, "");
            state.palette = Some(PaletteState {
                query: String::new(),
                selected: 0,
                items,
            });
            Vec::new()
        }
        PaletteMsg::Close => {
            state.palette = None;
            Vec::new()
        }
        PaletteMsg::Query(query) => {
            if state.palette.is_none() {
                return Vec::new();
            }
            let items = palette::items(state, &query);
            if let Some(palette) = state.palette.as_mut() {
                palette.query = query;
                palette.selected = 0;
                palette.items = items;
            }
            Vec::new()
        }
        PaletteMsg::Move(delta) => {
            let Some(palette) = state.palette.as_mut() else {
                return Vec::new();
            };
            let len = palette.items.len() as i64;
            if len == 0 {
                return Vec::new();
            }
            palette.selected =
                (palette.selected as i64 + i64::from(delta)).rem_euclid(len) as usize;
            Vec::new()
        }
        PaletteMsg::Confirm => {
            let Some(palette) = state.palette.take() else {
                return Vec::new();
            };
            let Some(item) = palette.items.get(palette.selected) else {
                return Vec::new();
            };
            match item.command.clone() {
                Command::OpenWorkspace(name) => update(state, Msg::OpenWorkspace(name)),
                Command::OpenProjectWorkspace { project, workspace } => {
                    update(state, Msg::OpenProjectWorkspace { project, workspace })
                }
                Command::JumpToFile(file) => {
                    update(state, Msg::SetTab(Tab::Code));
                    update(
                        state,
                        Msg::ClickFile {
                            file,
                            shift: false,
                            toggle: false,
                        },
                    )
                }
                Command::GoHome => update(state, Msg::GoHome),
                Command::Reload => update(state, Msg::Reload),
                Command::SetTab(tab) => update(state, Msg::SetTab(tab)),
                Command::SetLayout(layout) => update(state, Msg::SetLayout(layout)),
                Command::Shortcut { surface, action } => {
                    if let Some(request) = super::shortcuts::Request::issue(
                        state,
                        state.next_request + 1,
                        surface,
                        action,
                    ) {
                        state.next_request += 1;
                        state.palette_shortcut = Some(request);
                    } else {
                        let items = palette::items(state, &palette.query);
                        state.palette = Some(PaletteState {
                            items,
                            selected: 0,
                            ..palette
                        });
                    }
                    Vec::new()
                }
                Command::SetWrapCode(wrap) => update(state, Msg::SetWrapCode(wrap)),
                Command::UpdateGuide => update(state, Msg::RequestGuide),
                Command::SetTheme(theme) => update(state, Msg::SetTheme(theme)),
                Command::MarkSelectedSeen => update(state, Msg::MarkSelectedSeen),
                Command::ShowHidden(show) => update(state, Msg::ShowHidden(show)),
                Command::ToggleReviewed => update(state, Msg::ToggleDisplayedReview),
                Command::SendFeedback => update(state, Msg::Feedback(FeedbackMsg::Open)),
                Command::OpenGuideStop { workspace, stop } => {
                    let mut effects = Vec::new();
                    let active =
                        matches!(&state.route, Route::Workspace { name, .. } if name == &workspace);
                    if !active {
                        effects.extend(update(state, Msg::OpenWorkspace(workspace)));
                    }
                    effects.extend(update(state, Msg::SetTab(Tab::Guide)));
                    effects.extend(update(state, Msg::SelectStop(stop)));
                    effects
                }
            }
        }
    }
}

enum PaletteSelection {
    Empty,
    Key(palette::PaletteKey),
    Lost,
}

fn selected_palette(state: &AppState) -> Option<PaletteSelection> {
    let palette = state.palette.as_ref()?;
    let Some(item) = palette.items.get(palette.selected) else {
        return Some(PaletteSelection::Empty);
    };
    Some(match palette::item_key(state, item) {
        Some(key) => PaletteSelection::Key(key),
        None => PaletteSelection::Lost,
    })
}

fn refresh_palette(state: &mut AppState) {
    let selection = selected_palette(state);
    refresh_palette_preserving(state, selection);
}

fn refresh_palette_preserving(state: &mut AppState, selection: Option<PaletteSelection>) {
    let Some(selection) = selection else {
        return;
    };
    let Some(palette) = state.palette.as_ref() else {
        return;
    };
    let query = palette.query.clone();
    let items = match &selection {
        PaletteSelection::Key(key) => palette::items_keeping(state, &query, key),
        PaletteSelection::Empty | PaletteSelection::Lost => palette::items(state, &query),
    };
    let selected = match selection {
        PaletteSelection::Empty => 0,
        PaletteSelection::Lost => {
            state.palette = None;
            return;
        }
        PaletteSelection::Key(key) => {
            let Some(index) = items
                .iter()
                .position(|item| palette::item_key(state, item).as_ref() == Some(&key))
            else {
                state.palette = None;
                return;
            };
            index
        }
    };
    if let Some(palette) = state.palette.as_mut() {
        palette.items = items;
        palette.selected = selected;
    }
}

pub(super) fn open_reviewed(state: &AppState) -> Option<(String, CommitId, bool)> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    let entry = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == *name)?;
    if entry.review_error.is_some() {
        return None;
    }
    let open = state.open.as_ref().filter(|open| open.name == *name)?;
    let head = &open.diff.ready()?.range.head;
    Some((
        name.clone(),
        head.clone(),
        entry.review.status(head) == ReviewStatus::Reviewed,
    ))
}

fn file_has_folds(open: &OpenWorkspace, path: &RepoPath) -> bool {
    let Some(diff) = open.displayed_diff() else {
        return false;
    };
    let Some(index) = diff.files.iter().position(|file| &file.path == path) else {
        return false;
    };
    open.rows
        .seen
        .get(&index)
        .is_some_and(|info| info.can_toggle && !info.show_all)
}

fn draft_target_path(target: &Target) -> Option<&RepoPath> {
    match target {
        Target::Lines(anchor) => Some(&anchor.path),
        Target::File(path) => Some(path),
        Target::Guide { .. } => None,
    }
}

fn rebuild_draft_rows<'a>(
    state: &mut AppState,
    workspace: &str,
    targets: impl IntoIterator<Item = &'a Target>,
) {
    let paths: BTreeSet<RepoPath> = targets
        .into_iter()
        .filter_map(draft_target_path)
        .cloned()
        .collect();
    if state.open.as_ref().is_some_and(|open| {
        open.name == workspace && paths.iter().any(|path| file_has_folds(open, path))
    }) {
        rebuild_rows(state);
        return;
    }
    let Some(open) = state
        .open
        .as_mut()
        .filter(|open| open.name == workspace && !open.rows.outlines.is_empty())
    else {
        return;
    };
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|e| e.workspace.name == workspace)
    else {
        return;
    };
    let files: BTreeSet<_> = paths
        .iter()
        .filter_map(|path| {
            open.rows
                .outlines
                .iter()
                .find_map(|(&file, outline)| (&outline.verified.file.path == path).then_some(file))
        })
        .collect();
    if files.is_empty() {
        return;
    }
    let view = OutlineView {
        workspace: &entry.workspace,
        outlines: &mut open.outlines,
        session: &state.tests,
        drafts: &entry.review.drafts,
        test_body: state.settings.test_body,
        composer: open.composer_lines.as_ref().filter(|target| {
            open.diff
                .ready()
                .is_some_and(|diff| diff.range == target.range)
        }),
    };
    let mut rows = open.rows.as_ref().clone();
    for file in files {
        rows.rebuild_outline(file, state.settings.layout, &view);
    }
    install_rows(state, Arc::new(rows));
}

fn install_rows(state: &mut AppState, rows: Arc<DiffRows>) {
    if let Some(open) = &mut state.open {
        open.replace_rows(rows);
    }
    diff_map::refresh(state);
}

fn rebuild_rows(state: &mut AppState) {
    if let Some(open) = &state.open {
        rebuild_with_context(state, open.rows.expanded.clone());
    }
}

fn rebuild_with_context(
    state: &mut AppState,
    expanded: impl Into<Arc<BTreeMap<usize, ExpandedFile>>>,
) {
    let AppState {
        open,
        settings,
        tests,
        recovery,
        workspaces,
        ..
    } = state;
    let layout = settings.layout;
    if let Some(open) = open.as_mut()
        && let Some(diff) = open.displayed_diff().cloned()
    {
        open.outlines.needed.clear();
        let workspace_name = open.name.clone();
        let entry = workspaces
            .iter()
            .find(|e| e.workspace.name == workspace_name);
        let shown_large = &open.shown_large;
        let composer = open
            .composer_lines
            .as_ref()
            .filter(|target| diff.range == target.range);
        let task = open.comparison == Comparison::Task;
        let ready = open.diff.ready().is_some();
        let seen = entry.filter(|_| ready && task).map(|entry| SeenView {
            review: &entry.review,
            composer,
            revealed: &open.seen_revealed,
            show_all: &open.seen_show_all,
            cache: &mut open.seen_cache,
        });
        let outline = entry
            .filter(|_| ready && settings.simplified_tests && !recovery.contains(&workspace_name))
            .map(|entry| OutlineView {
                workspace: &entry.workspace,
                outlines: &mut open.outlines,
                session: tests,
                drafts: &entry.review.drafts,
                test_body: settings.test_body,
                composer,
            });
        let rows = Arc::new(DiffRows::with_context(
            &diff,
            layout,
            &open.collapsed,
            |file| !settings.hides_file(file.path.as_str()),
            |file| held_back(file, settings.large_diff_lines, shown_large),
            expanded,
            ContextViews { outline, seen },
        ));
        install_rows(state, rows);
    }
}

fn rebuild_tree(state: &mut AppState) {
    let AppState {
        open,
        workspaces,
        settings,
        ..
    } = state;
    let Some(open) = open.as_mut() else {
        return;
    };
    let Some(diff) = open.displayed_diff() else {
        return;
    };
    let Some(entry) = workspaces
        .iter()
        .find(|entry| entry.workspace.name == open.name)
    else {
        return;
    };
    let empty = WorkspaceReview::default();
    let review = if open.diff.ready().is_some() {
        &entry.review
    } else {
        &empty
    };
    open.tree = Arc::new(file_tree_filtered_seen(
        diff,
        review,
        open.comparison == Comparison::Task,
        &open.filter,
        &open.collapsed_dirs,
        |file| !settings.hides_file(file.path.as_str()),
    ));
}

fn retain_visible_indices(open: &mut OpenWorkspace, settings: &Settings, diff: &Diff) {
    let visible = |index: usize| {
        diff.files
            .get(index)
            .is_some_and(|file| !settings.hides_file(file.path.as_str()))
    };
    open.selected.retain(|&index| visible(index));
    open.select_anchor = open.select_anchor.filter(|&index| visible(index));
}

fn prune_hidden_selection(state: &mut AppState) {
    let AppState { open, settings, .. } = state;
    let Some(open) = open.as_mut() else {
        return;
    };
    let Load::Ready(diff) = &open.diff else {
        return;
    };
    let diff = Arc::clone(diff);
    retain_visible_indices(open, settings, diff.as_ref());
}

fn collapse_folded(state: &mut AppState, previous: &Settings) {
    let matches = |file: &FileDiff| {
        state.settings.rule_for(file.path.as_str()) == FileRule::Fold
            && previous.rule_for(file.path.as_str()) != FileRule::Fold
    };
    if let Some(open) = state.open.as_mut()
        && let Load::Ready(diff) = &open.diff
    {
        let paths: Vec<RepoPath> = diff
            .files
            .iter()
            .filter(|file| matches(file))
            .map(|file| file.path.clone())
            .collect();
        open.collapsed.extend(paths);
    }
    for cached in &mut state.ready_cache {
        let paths: Vec<RepoPath> = cached
            .diff
            .files
            .iter()
            .filter(|file| matches(file))
            .map(|file| file.path.clone())
            .collect();
        if let Some(view) = cached.view.as_mut() {
            view.collapsed.extend(paths);
        }
    }
}

fn set_hide_empty(state: &mut AppState, hide: bool) -> Vec<Effect> {
    if state.settings.hide_empty != hide {
        state.settings.hide_empty = hide;
        refresh_palette(state);
    }
    save_settings_if_loaded(state)
}

fn apply_file_visibility_change(state: &mut AppState, previous: &Settings) -> Vec<Effect> {
    let before = state
        .open
        .as_ref()
        .filter(|open| open.find.is_some())
        .map(|open| open.rows.file_indices.clone());
    if !state.settings.set_apart {
        collapse_folded(state, previous);
    }
    prune_hidden_selection(state);
    rebuild_rows(state);
    rebuild_tree(state);
    refresh_palette(state);
    if before
        .zip(state.open.as_ref())
        .is_some_and(|(before, open)| before != open.rows.file_indices)
    {
        find_reissue(state, false)
    } else {
        Vec::new()
    }
}

fn open_file_in_code(
    state: &mut AppState,
    path: RepoPath,
    view: Option<MarkdownView>,
) -> Vec<Effect> {
    let Route::Workspace { tab, .. } = &mut state.route else {
        return Vec::new();
    };
    if *tab != Tab::Files {
        *tab = Tab::Files;
        if let Some(open) = state.open.as_mut() {
            open.clear_composer_scroll();
        }
    }
    files::open_in_code(state, path, view)
}

fn save_settings_if_loaded(state: &AppState) -> Vec<Effect> {
    if state.settings_load.ready().is_some() {
        vec![Effect::SaveSettings(state.settings.clone())]
    } else {
        Vec::new()
    }
}

fn toggle_set(set: &mut BTreeSet<RepoPath>, path: RepoPath) {
    if !set.remove(&path) {
        set.insert(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::diff::{LineText, parse_git_patch};
    use crate::domain::workspace::DiffRange;

    fn diff_with(files: Vec<FileDiff>) -> Diff {
        Diff {
            range: DiffRange {
                base: CommitId::new("base"),
                head: CommitId::new("head"),
            },
            files,
        }
    }

    #[test]
    fn shared_line_storage_is_counted_once_per_backing_allocation() {
        let mut patch =
            String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,64 +1,64 @@\n");
        for index in 0..64 {
            patch.push_str(&format!("-old line number {index:02} with content\n"));
        }
        for index in 0..64 {
            patch.push_str(&format!("+new line number {index:02} with content\n"));
        }
        let shared = diff_with(parse_git_patch(&patch).expect("patch"));
        let mut separate = shared.clone();
        for hunk in &mut separate.files[0].hunks {
            for line in &mut hunk.lines {
                line.text = LineText::from(line.text.as_str().to_string());
            }
        }
        assert!(diff_bytes(&shared) < diff_bytes(&separate));
    }

    #[test]
    fn expanded_context_bytes_do_not_recount_base_patch_backing() {
        let long = "x".repeat(100_000);
        let patch = format!(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -5,1 +5,1 @@\n-old {long}\n+new {long}\n"
        );
        let base = diff_with(parse_git_patch(&patch).expect("patch"));
        let source = format!("1\n2\n3\n4\nold {long}\n");
        let expanded = context::expand(&base.files[0], 0, &source).expect("expanded");
        let mut map = BTreeMap::new();
        map.insert(0, expanded);
        let added = expanded_bytes(&map, &base);
        let base_bytes = diff_bytes(&base);
        assert!(base_bytes >= long.len() * 2);
        assert!(added < 10_000, "expanded added {added} bytes");
    }
}
