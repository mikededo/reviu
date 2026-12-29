use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::task::{Poll, Waker};
use std::thread::JoinHandle;

use reviu_core::app::context::ExpandedFile;
use reviu_core::app::diff_rows::{DiffRows, FoldId, Row, RowIndex};
use reviu_core::app::find::{FindMark, FindMsg};
use reviu_core::app::palette::PaletteMsg;
use reviu_core::app::state::feedback::{FeedbackEffect, FeedbackMsg};
use reviu_core::app::state::{
    AppState, CheckoutOutcome, CheckoutRequest, Comparison, DiffLayout, Effect, FilesMsg, Load,
    Msg, Ports, Route, Tab, ThemeChoice, ThemeMsg, ThemeSource, WorkspaceEntry, run_effect,
    run_effect_with_preview, update, workspace_identity,
};
use reviu_core::app::view;
use reviu_core::domain::config::LaunchApp;
use reviu_core::domain::diff::{Diff, LineKind};
use reviu_core::domain::files::{FileContent, relative_time};
use reviu_core::domain::markdown::MarkdownView;
use reviu_core::domain::names::NameAsk;
use reviu_core::domain::review::Side;
use reviu_core::domain::settings::{FileKind, TestBody};
use reviu_core::domain::theme::{Appearance, ThemeId};
use reviu_core::domain::workspace::{CommitId, Repo, RepoPath, Workspace};
use reviu_core::ports::{PortError, Vcs, VcsFor};
#[cfg(test)]
use reviu_core::ports::{ThreadInfo, Threads};
use zgx::reactive::Runtime;
use zgx::task::{LatestReceiver, LatestSender};
use zgx_script::{PathKey, ScriptHost, Shared, Value};

use crate::model;
use crate::syntax::{self, FileKey, HighlightedFile, RowSyntax, SyntaxCache};

pub(crate) const UNSAVED_FEEDBACK: &str = "unsaved feedback";
pub(crate) const UNSAVED_GUIDE_RULES: &str = "unsaved guide rules";
const DISPATCH_ACTION: &str = "app.dispatch";
const FILE_SYNTAX_WORKERS: usize = 2;
mod browser;
mod drafts;
mod feedback;
mod find;
mod images;
mod markdown;
mod names;
mod refresh;
mod update;
mod watch;

#[cfg(test)]
pub(crate) struct NoAnswers;

#[cfg(test)]
impl reviu_core::ports::AnswerStore for NoAnswers {}

#[cfg(test)]
pub(crate) use reviu_core::ports::NoPullRequests;

#[cfg(test)]
pub(crate) struct NoThreads;

#[cfg(test)]
impl Threads for NoThreads {
    fn for_workspace(
        &self,
        _workspace_path: &std::path::Path,
    ) -> Result<Vec<ThreadInfo>, PortError> {
        Ok(Vec::new())
    }

    fn candidates(
        &self,
        _repo: &reviu_core::domain::workspace::Repo,
        _workspace_path: &std::path::Path,
    ) -> Result<Vec<ThreadInfo>, PortError> {
        Ok(Vec::new())
    }

    fn send(&self, _thread_id: &str, _message: &str) -> Result<(), PortError> {
        Err(PortError::InvalidData("threads are unavailable".into()))
    }

    fn start(
        &self,
        _repo: &reviu_core::domain::workspace::Repo,
        _title: &str,
        _message: &str,
    ) -> Result<ThreadInfo, PortError> {
        Err(PortError::InvalidData("threads are unavailable".into()))
    }
}

pub(crate) fn install_selection(host: &ScriptHost, ui: &zgx::widgets::Ui) {
    let ui = ui.downgrade();
    host.function("selection.same_leaf_start", move |_| {
        let Some((a, b)) = ui.upgrade().and_then(|ui| ui.text_selection()) else {
            return Value::Nil;
        };
        if a.node == b.node {
            Value::Num(a.offset.min(b.offset) as f64)
        } else {
            Value::Nil
        }
    });
}

fn install_pane_widths(host: &ScriptHost) {
    host.function("pane.widths", |_| {
        use reviu_core::domain::settings::PaneWidths;
        let limits = |width: PaneWidths| {
            Value::record([
                ("min", Value::Num(f64::from(width.min))),
                ("max", Value::Num(f64::from(width.max))),
                ("compact", Value::Num(f64::from(width.compact))),
                ("regular", Value::Num(f64::from(width.regular))),
            ])
        };
        Value::record([
            ("sidebar", limits(PaneWidths::SIDEBAR)),
            ("files", limits(PaneWidths::FILES)),
        ])
    });
}

pub(crate) fn install(
    host: &ScriptHost,
    runtime: &Runtime,
    ports: Ports,
    cwd: PathBuf,
    system_dark: impl Fn() -> bool + 'static,
) -> Rc<Desktop> {
    let (touched, touches) = zgx::task::latest();
    let desktop = Rc::new(Desktop {
        runtime: runtime.clone(),
        state: RefCell::new(AppState::new()),
        guide_images: RefCell::new(images::GuideImages::new(host)),
        markdown: RefCell::new(markdown::Markdown::new(host)),
        diff_started: Cell::new(None),
        ports: RefCell::new(Arc::new(ports)),
        model: host.shared(model::MODEL_KEY, Value::Nil),
        model_publisher: RefCell::new(model::Publisher::default()),
        composing: host.shared(
            "comments.composing",
            Value::record(std::iter::empty::<(&str, Value)>()),
        ),
        reading_anchors: RefCell::new(HashMap::new()),
        pending_reading: RefCell::new(None),
        reading_rows: host.shared(
            "diff.row_by_workspace_key",
            Value::record(std::iter::empty::<(&str, Value)>()),
        ),
        row_projection: host.shared(
            "diff.rows",
            Value::record(std::iter::empty::<(&str, Value)>()),
        ),
        rows_active: host.shared("diff.rows_active", Value::from("")),
        diff_map: host.shared(
            "diff.map",
            Value::record(std::iter::empty::<(&str, Value)>()),
        ),
        published_map: RefCell::new(None),
        #[cfg(test)]
        map_encodes: Cell::new(0),
        row_keys: RefCell::new(None),
        warm_row_keys: RefCell::new(HashMap::new()),
        next_row_key_id: Cell::new(0),
        #[cfg(test)]
        rows_keyed: Cell::new(0),
        #[cfg(test)]
        reads_pending: Arc::new(AtomicU64::new(0)),
        restore: host.shared(
            "diff.restore",
            Value::record([
                ("token", Value::Num(0.)),
                ("key", Value::from("")),
                ("row", Value::Num(0.)),
                ("keep_inset", Value::Bool(true)),
            ]),
        ),
        cwd,
        system_dark: Box::new(system_dark),
        results: Queue::new(),
        find_worker: find::FindWorker::default(),
        find_model: host.shared("diff.find.model", Value::Nil),
        find_scene: RefCell::default(),
        stats_fanout: RefCell::new(StatsFanout::default()),
        overview_reads: RefCell::new(OverviewReads::default()),
        repo_generation: Arc::new(AtomicU64::new(0)),
        project_generation: Cell::new(0),
        opening: Rc::default(),
        checkouts: RefCell::new(HashMap::new()),
        next_checkout: Cell::new(0),
        saver: RefCell::new(None),
        review_writes: Arc::new(Mutex::new(HashMap::new())),
        settings_writes: RefCell::default(),
        deliveries: RefCell::new(HashMap::new()),
        delivery_waiters: RefCell::new(Vec::new()),
        close_refused: Cell::new(feedback::CloseWarnings::default()),
        feedback_close_waiting: Cell::new(false),
        guide_rules_close_waiting: Cell::new(None),
        close_discards_text: Cell::new(false),
        unsaved_text: host.shared("app.unsaved_text", Value::Bool(false)),
        settings_open: host.shared("app.settings_open", Value::Bool(false)),
        request_close: RefCell::new(None),
        update_checks: Default::default(),
        feedback_seq: Arc::new(AtomicU64::new(0)),
        shutting_down: Cell::new(false),
        touched,
        touches: Cell::new(Some(touches)),
        workspace_watch: RefCell::new(None),
        defer_publish: Cell::new(false),
        publish_pending: Cell::new(false),
        started: Cell::new(false),
        code_version: Cell::new(0),
        rows_version: Cell::new(0),
        restore_token: Cell::new(0),
        code_presentation: RefCell::new(None),
        syntax: RefCell::new(SyntaxCache::default()),
        syntax_in_flight: RefCell::new(HashMap::new()),
        syntax_queue: RefCell::new(VecDeque::new()),
        hot_files: RefCell::new(Vec::new()),
        syntax_generation: Cell::new(0),
        syntax_open: RefCell::new(None),
        syntax_jobs: Cell::new(0),
        syntax_version: Cell::new(0),
        syntax_signal: host.shared(syntax::VERSION_KEY, Value::Num(0.)),
        file_syntax: RefCell::new(SyntaxCache::for_files()),
        file_syntax_pending: Cell::new(None),
        file_syntax_in_flight: RefCell::new(HashMap::new()),
        file_syntax_jobs: Cell::new(0),
        blame_version: Cell::new(0),
        blame_signal: host.shared("app.files.blame.version", Value::Num(0.)),
        longest_lines: RefCell::default(),
        names: names::Host::new(host),
    });
    // Settings pick the theme of the first frame, so they are applied before
    // the script mounts rather than after an async read; reading them takes
    // well under a millisecond. `Started` then leaves them alone.
    let settings = run_effect(&desktop.ports.borrow(), Effect::LoadSettings);
    desktop.apply(settings);
    desktop.publish();
    // The desktop keeps the host to hand it images: the host must not keep the desktop.
    let call = |run: fn(&Desktop, Value) -> Value| {
        let desktop = Rc::downgrade(&desktop);
        move |arg| {
            desktop
                .upgrade()
                .map_or(Value::Nil, |desktop| run(&desktop, arg))
        }
    };
    let dispatch = call(|desktop, arg| {
        desktop.dispatch(arg);
        Value::Nil
    });
    host.action(DISPATCH_ACTION, move |arg| {
        dispatch(arg);
    });
    install_pane_widths(host);
    host.function("diff.row", call(Desktop::row));
    host.function("names.pointer", call(Desktop::name_pointer));
    host.function("names.clear_pointer", call(Desktop::name_clear_pointer));
    host.function("names.cursor", call(Desktop::name_cursor));
    host.function("names.paint", call(Desktop::name_paint));
    host.function("names.place", call(Desktop::name_place));
    host.function("names.site", call(Desktop::name_site));
    host.function("names.line", call(Desktop::name_line));
    host.function("diff.find", call(Desktop::find_marks));
    host.function("diff.find.row", call(Desktop::find_jump_row));
    host.function("diff.find.box", call(find::match_box));
    host.function("files.line", call(Desktop::files_line));
    host.function("files.blame", call(Desktop::files_blame));
    markdown::register(host, &desktop, &call);
    let weak = Rc::downgrade(&desktop);
    host.async_action("pull_request.open", move |arg| {
        let url = weak
            .upgrade()
            .and_then(|desktop| desktop.pull_request_link(&arg));
        async move {
            if let Some(url) = url {
                browser::open(url).await;
            }
            Ok(Value::Nil)
        }
    });
    host.function("guide.syntax", |arg| guide_syntax(&arg));
    host.function("draft.trim", |body| {
        Value::from(as_text(&body).unwrap_or_default().trim())
    });
    host.function("draft.buffer", call(drafts::buffer));
    host.function(
        "shortcut.current",
        call(|desktop, value| {
            let state = desktop.state.borrow();
            let current = state.palette_shortcut.as_ref().is_some_and(|request| {
                let row = value.field("reading_row").and_then(one_based_index);
                Some(request.id) == value.field("id").and_then(as_u64)
                    && request.applies(
                        &state,
                        row.unwrap_or_else(|| desktop.palette_diff_row(&state)),
                    )
            });
            Value::Bool(current)
        }),
    );
    host.function("shortcut.resolve", |value| {
        shortcut_action(&value).map_or(Value::Nil, Value::from)
    });
    host.function("diff.target", call(drafts::target));
    host.function("diff.comment_end", call(drafts::comment_end));
    host.function("diff.composer_row", call(drafts::composer_row));
    host.function("diff.composer_layout", drafts::composer_layout);
    host.function("diff.composer_reveal_delta", drafts::composer_reveal_delta);
    host.function("draft.new_id", |_| Value::from(drafts::new_id().as_str()));
    host.function("draft.new_session", |_| {
        Value::Num(drafts::new_session() as f64)
    });
    desktop
}

pub(crate) struct Desktop {
    runtime: Runtime,
    guide_images: RefCell<images::GuideImages>,
    markdown: RefCell<markdown::Markdown>,
    diff_started: Cell<Option<u64>>,
    state: RefCell<AppState>,
    ports: RefCell<Arc<Ports>>,
    model: Shared,
    model_publisher: RefCell<model::Publisher>,
    composing: Shared,
    reading_anchors: RefCell<HashMap<String, (RepoPath, usize)>>,
    pending_reading: RefCell<Option<reviu_core::app::diff_rows::SourceAnchor>>,
    reading_rows: Shared,
    row_projection: Shared,
    rows_active: Shared,
    diff_map: Shared,
    published_map: RefCell<Option<Arc<reviu_core::app::diff_map::DiffMap>>>,
    #[cfg(test)]
    map_encodes: Cell<usize>,
    row_keys: RefCell<Option<RowKeys>>,
    warm_row_keys: RefCell<HashMap<String, RowKeys>>,
    next_row_key_id: Cell<u64>,
    #[cfg(test)]
    rows_keyed: Cell<u64>,
    #[cfg(test)]
    reads_pending: Arc<AtomicU64>,
    restore: Shared,
    restore_token: Cell<u64>,
    cwd: PathBuf,
    system_dark: Box<dyn Fn() -> bool>,
    results: Arc<Queue<Reply>>,
    find_worker: find::FindWorker,
    find_model: Shared,
    find_scene: RefCell<Option<find::FindScene>>,
    stats_fanout: RefCell<StatsFanout>,
    overview_reads: RefCell<OverviewReads>,
    repo_generation: Arc<AtomicU64>,
    project_generation: Cell<u64>,
    opening: Rc<Cell<bool>>,
    checkouts: RefCell<HashMap<u64, LatestSender<CheckoutOutcome>>>,
    next_checkout: Cell<u64>,
    saver: RefCell<Option<SaveWorker>>,
    review_writes: Arc<ReviewWrites>,
    settings_writes: RefCell<SettingsWrites>,
    deliveries: RefCell<HashMap<u64, JoinHandle<Msg>>>,
    delivery_waiters: RefCell<Vec<Reply>>,
    close_refused: Cell<feedback::CloseWarnings>,
    feedback_close_waiting: Cell<bool>,
    guide_rules_close_waiting: Cell<Option<bool>>,
    close_discards_text: Cell<bool>,
    unsaved_text: Shared,
    settings_open: Shared,
    request_close: RefCell<Option<Box<dyn Fn()>>>,
    update_checks: crate::update::CheckSchedule,
    feedback_seq: Arc<AtomicU64>,
    shutting_down: Cell<bool>,
    touched: LatestSender<()>,
    touches: Cell<Option<LatestReceiver<()>>>,
    workspace_watch: RefCell<Option<watch::WorkspaceWatch>>,
    defer_publish: Cell<bool>,
    publish_pending: Cell<bool>,
    started: Cell<bool>,
    code_version: Cell<u64>,
    rows_version: Cell<u64>,
    code_presentation: RefCell<Option<CodePresentation>>,
    syntax: RefCell<SyntaxCache>,
    syntax_in_flight: RefCell<HashMap<FileKey, (u64, u64)>>,
    syntax_queue: RefCell<VecDeque<QueuedSyntax>>,
    hot_files: RefCell<Vec<usize>>,
    syntax_generation: Cell<u64>,
    syntax_open: RefCell<Option<(String, Arc<DiffRows>)>>,
    syntax_jobs: Cell<u64>,
    syntax_version: Cell<u64>,
    syntax_signal: Shared,
    file_syntax: RefCell<SyntaxCache>,
    file_syntax_pending: Cell<Option<QueuedFileSyntax>>,
    file_syntax_in_flight: RefCell<HashMap<FileKey, u64>>,
    file_syntax_jobs: Cell<u64>,
    pub(crate) blame_version: Cell<u64>,
    blame_signal: Shared,
    names: names::Host,
    longest_lines: RefCell<LongestLines>,
}

/// Measured once per file: every row on screen asks for it.
#[derive(Default)]
struct LongestLines {
    rows: Weak<DiffRows>,
    columns: HashMap<usize, usize>,
}

#[derive(Default)]
struct RowIdsHasher(u64);

impl RowIdsHasher {
    fn mix(&mut self, value: u64) {
        let mut hash = if self.0 == 0 {
            0xcbf2_9ce4_8422_2325
        } else {
            self.0
        };
        hash ^= value;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        self.0 = hash;
    }
}

impl std::hash::Hasher for RowIdsHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.mix(u64::from_le_bytes(word));
        }
    }

    fn write_u8(&mut self, value: u8) {
        self.mix(u64::from(value));
    }

    fn write_u32(&mut self, value: u32) {
        self.mix(u64::from(value));
    }

    fn write_u64(&mut self, value: u64) {
        self.mix(value);
    }

    fn write_usize(&mut self, value: usize) {
        self.mix(value as u64);
    }
}

#[derive(PartialEq, Eq, Hash)]
enum RowIdentity {
    Patch(Row, u64, u64, Option<usize>, u64),
    Fold(FoldId, Option<usize>),
    TestHeader(RepoPath),
    Test(RepoPath, Option<Box<reviu_core::app::test_outline::Key>>),
}

type RowKeyIds =
    HashMap<(u64, RowIdentity), (u64, u64), std::hash::BuildHasherDefault<RowIdsHasher>>;

struct CodePresentation {
    workspace: String,
    reading_key: String,
    comparison: Comparison,
    rows: Arc<DiffRows>,
    diff: Option<Arc<Diff>>,
    selected: BTreeSet<usize>,
}

struct RowKeys {
    reading_key: String,
    token: u64,
    diff: Weak<Diff>,
    rows: RowIndex,
    expansions: Vec<(usize, u64)>,
    entry: Value,
    ids: RowKeyIds,
}

impl RowKeys {
    fn matches(
        &self,
        open: &reviu_core::app::state::OpenWorkspace,
        token: u64,
        expansions: &[(usize, u64)],
    ) -> bool {
        self.token == token
            && self.rows == open.rows.rows
            && self.expansions == expansions
            && self.diff.upgrade().is_some_and(|diff| {
                open.displayed_diff()
                    .is_some_and(|current| Arc::ptr_eq(&diff, current))
            })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WriteStatus {
    Pending,
    Saved,
    Failed,
}

type ReviewWrites = Mutex<HashMap<(PathBuf, String), TrackedReviewWrite>>;
type SettingsWrites = HashMap<Option<PathBuf>, (Effect, Arc<Mutex<WriteStatus>>)>;

struct TrackedReviewWrite {
    status: Arc<Mutex<WriteStatus>>,
    retry: Option<Effect>,
}

enum WorkerJob {
    Effect(Arc<Ports>, Box<Effect>, Option<Arc<Mutex<WriteStatus>>>),
    Barrier(mpsc::Sender<()>),
}

struct SaveWorker {
    sender: mpsc::Sender<WorkerJob>,
    thread: JoinHandle<()>,
}

const STATS_FANOUT_WORKERS: usize = 4;

#[derive(Default)]
struct StatsFanout {
    pending: VecDeque<(Effect, StatsOwner)>,
    active: usize,
}

enum StatsOwner {
    Live(PathBuf),
    Parent(PathBuf),
    Overview { path: PathBuf, ticket: u64 },
}

#[derive(Default)]
struct OverviewReads {
    next: u64,
    listings: HashMap<PathBuf, u64>,
    stats: HashMap<PathBuf, u64>,
    adapters: HashMap<PathBuf, Arc<dyn Vcs>>,
}

impl OverviewReads {
    fn issue_listing(&mut self, key: PathBuf) -> u64 {
        self.next += 1;
        self.stats.remove(&key);
        self.listings.insert(key, self.next);
        self.next
    }

    fn issue_stats(&mut self, root: PathBuf) -> u64 {
        self.next += 1;
        self.stats.insert(root, self.next);
        self.next
    }

    fn forget(&mut self, key: &Path) {
        self.listings.remove(key);
        self.stats.remove(key);
        self.adapters.remove(key);
    }
}

struct SelectedVcs(Arc<dyn Vcs>);

impl VcsFor for SelectedVcs {
    fn vcs(&self, _path: &Path) -> Arc<dyn Vcs> {
        self.0.clone()
    }
}

struct ProjectReply {
    sender: LatestSender<Result<bool, String>>,
    workspace_root: Option<PathBuf>,
}

impl Desktop {
    pub(crate) fn start(&self) {
        if self.started.replace(true) {
            return;
        }
        self.apply(Msg::Started {
            cwd: self.cwd.clone(),
        });
    }

    pub(crate) fn begin_interactive_open(&self) -> Option<crate::project::OpeningGuard> {
        let guard = crate::project::OpeningGuard::acquire(self.opening.clone())?;
        let outcomes = {
            let mut state = self.state.borrow_mut();
            state.clear_pending_open();
            state.take_checkout_outcomes()
        };
        self.settle_checkouts(outcomes);
        Some(guard)
    }

    pub(crate) fn handoff_reporter(&self) -> impl Fn(Result<PathBuf, PortError>) + Send + use<> {
        let results = self.results.clone();
        move |result| {
            let msg = match result {
                Ok(repo_root) => Msg::Feedback(FeedbackMsg::HandoffRecorded(repo_root)),
                Err(error) => {
                    eprintln!("reviu: cannot save handoff: {error}");
                    Msg::Saved(Err(error.to_string()))
                }
            };
            results.push(Reply::Msg(msg));
        }
    }
    pub(crate) fn switch_project(&self, cwd: PathBuf) -> LatestReceiver<Result<bool, String>> {
        let vcs = self.project_vcs(&cwd);
        self.begin_project_switch(cwd, vcs, None)
    }

    pub(crate) fn switch_picked_project(
        &self,
        cwd: PathBuf,
    ) -> LatestReceiver<Result<bool, String>> {
        let vcs = self.ports.borrow().vcs_for.vcs(&cwd);
        self.begin_project_switch(cwd, vcs, None)
    }

    fn project_vcs(&self, key: &Path) -> Arc<dyn Vcs> {
        self.overview_reads
            .borrow()
            .adapters
            .get(key)
            .cloned()
            .unwrap_or_else(|| self.ports.borrow().vcs_for.vcs(key))
    }

    fn project_ports(&self, vcs: Arc<dyn Vcs>) -> Arc<Ports> {
        Arc::new(Ports {
            vcs_for: Arc::new(SelectedVcs(vcs)),
            ..self.ports.borrow().as_ref().clone()
        })
    }

    #[cfg(test)]
    pub(crate) fn switch_project_with_vcs(
        &self,
        cwd: PathBuf,
        vcs: Arc<dyn Vcs>,
    ) -> LatestReceiver<Result<bool, String>> {
        self.begin_project_switch(cwd, vcs, None)
    }

    fn switch_to_workspace(&self, cwd: PathBuf) {
        let root = self
            .state
            .borrow()
            .pending_open
            .as_ref()
            .map(|(root, _)| root.clone());
        if let Some(root) = root {
            let vcs = self.project_vcs(&cwd);
            if !self.switch_from_cache(root.clone(), cwd.clone(), &vcs) {
                self.begin_project_switch(cwd, vcs, Some(root));
            }
        }
    }

    /// Shows a cached task of another project in this frame: the project goes
    /// live on its overview's listing and the core asks for the real one.
    /// Unsaved feedback keeps the switch on the path that waits for it.
    fn switch_from_cache(&self, root: PathBuf, cwd: PathBuf, vcs: &Arc<dyn Vcs>) -> bool {
        if !self.state.borrow().can_switch_from_cache()
            || self.state.borrow().has_unsaved_repo_guide_rules()
            || self.has_unsaved_feedback()
        {
            return false;
        }
        // Supersede a switch still reading, as a new one would.
        self.project_generation
            .set(self.project_generation.get().saturating_add(1));
        self.repo_generation.fetch_add(1, Ordering::SeqCst);
        self.retry_failed_feedback();
        let ports = Arc::new(Ports {
            vcs: vcs.clone(),
            ..self.ports.borrow().as_ref().clone()
        });
        self.ports.replace(ports);
        self.forget_live_reads(&root, vcs);
        let outcomes = {
            let mut state = self.state.borrow_mut();
            state.reset_repo_reload();
            state.record_repo_load_path(cwd);
            state.clear_stale_project_notice();
            state.take_checkout_outcomes()
        };
        self.settle_checkouts(outcomes);
        self.apply(Msg::SwitchFromCache { project: root });
        true
    }

    fn provisional_live_listing(&self) -> bool {
        self.live_project_root()
            .is_some_and(|root| self.state.borrow().listing_is_provisional(&root))
    }

    /// Drops the reads a new live project makes stale: the previous live
    /// project's queued stats and the overview reads of `root`.
    fn forget_live_reads(&self, root: &Path, vcs: &Arc<dyn Vcs>) {
        self.stats_fanout
            .borrow_mut()
            .pending
            .retain(|(_, owner)| !matches!(owner, StatsOwner::Live(_)));
        let mut reads = self.overview_reads.borrow_mut();
        reads.listings.remove(root);
        reads.stats.remove(root);
        reads.adapters.insert(root.to_path_buf(), vcs.clone());
    }

    fn begin_project_switch(
        &self,
        cwd: PathBuf,
        vcs: Arc<dyn Vcs>,
        workspace_root: Option<PathBuf>,
    ) -> LatestReceiver<Result<bool, String>> {
        let (sender, receiver) = zgx::task::latest::<Result<bool, String>>();
        let mut state = self.state.borrow_mut();
        if workspace_root.is_none() {
            state.clear_pending_open();
        }
        state.reset_repo_reload();
        let outcomes = state.take_checkout_outcomes();
        drop(state);
        self.settle_checkouts(outcomes);
        self.repo_generation.fetch_add(1, Ordering::SeqCst);
        self.retry_failed_feedback();
        self.apply(Msg::SaveRepoGuideRules);
        let generation = self.project_generation.get().saturating_add(1);
        self.project_generation.set(generation);
        let candidate = Arc::new(Ports {
            vcs,
            ..self.ports.borrow().as_ref().clone()
        });
        self.read_project(
            generation,
            candidate,
            cwd,
            ProjectReply {
                sender,
                workspace_root,
            },
        );
        receiver
    }

    fn read_project(&self, generation: u64, ports: Arc<Ports>, cwd: PathBuf, reply: ProjectReply) {
        if self.project_superseded(generation, &reply) {
            let _ = reply
                .sender
                .send(Err("the project switch was superseded".to_string()));
            return;
        }
        if !self.deliveries.borrow().is_empty() {
            self.wait_for_save_barrier(move || Reply::ProjectReady {
                generation,
                ports,
                cwd,
                reply,
            });
            return;
        }
        let write_seq = self.feedback_seq.load(Ordering::SeqCst);
        let barrier = self.save_barrier();
        let results = self.results.clone();
        std::thread::spawn(move || {
            if let Some(done) = barrier {
                let _ = done.recv();
            }
            let msg = run_effect(&ports, Effect::LoadRepo { cwd: cwd.clone() });
            results.push(Reply::Project {
                generation,
                ports,
                msg,
                reply,
                cwd,
                write_seq,
            });
        });
    }

    pub(crate) async fn run(self: Rc<Self>) {
        loop {
            let reply = self.results.recv().await;
            // Effects that finished while the UI was busy share one publish.
            let mut batch = vec![reply];
            while let Some(next) = self.results.try_pop() {
                batch.push(next);
            }
            self.defer_publish.set(true);
            for reply in batch {
                self.apply_reply(reply);
            }
            self.defer_publish.set(false);
            self.publish_names();
            if self.publish_pending.replace(false) {
                self.publish();
            }
        }
    }

    fn apply_reply(&self, reply: Reply) {
        match reply {
            Reply::Msg(msg) => self.apply(msg),
            Reply::UpdateBuildFinished(succeeded) => self.finish_update_build(succeeded),
            Reply::GuideImages => self.guide_images.borrow_mut().queue_ready(),
            Reply::Markdown(done) => self.complete_markdown(done),
            Reply::Stats { owner, msg } => {
                self.stats_fanout.borrow_mut().active -= 1;
                if self.accepts_stats(&owner) {
                    self.apply(msg);
                } else {
                    self.pump_stats_fanout();
                }
            }
            Reply::Overview { ticket, msg, vcs } => {
                if let Msg::OverviewLoaded { path, result } = &msg {
                    let mut reads = self.overview_reads.borrow_mut();
                    if reads.listings.get(path) != Some(&ticket) {
                        return;
                    }
                    reads.listings.remove(path);
                    if let Ok((repo, _)) = result
                        && self.state.borrow().overview_root_matches(path, &repo.root)
                    {
                        reads.adapters.entry(repo.root.clone()).or_insert(vcs);
                    }
                    drop(reads);
                    self.apply(msg);
                }
            }
            Reply::Repo {
                generation,
                msg,
                cwd,
                write_seq,
            } => {
                if generation != self.repo_generation.load(Ordering::SeqCst)
                    || !self.state.borrow().repo_reload_pending()
                {
                    return;
                }
                let (pending, failed) = self.feedback_write_state();
                if pending {
                    self.wait_for_save_barrier(move || Reply::Repo {
                        generation,
                        msg,
                        cwd,
                        write_seq,
                    });
                    return;
                }
                if failed && self.unlocked_feedback_write_failed() {
                    self.cancel_reload_for_failed_feedback();
                    return;
                }
                if self.feedback_seq.load(Ordering::SeqCst) != write_seq {
                    self.apply(Msg::ResumeRepoReload { cwd });
                    return;
                }
                let msg = self.guard_reload_listing(msg);
                self.apply(msg);
            }
            Reply::ReloadReady {
                generation,
                ports,
                cwd,
            } => self.advance_reload(generation, ports, cwd),
            Reply::ProjectReady {
                generation,
                ports,
                cwd,
                reply,
            } => self.read_project(generation, ports, cwd, reply),
            Reply::FeedbackReady(request) => self.complete_delivery(request),
            Reply::FeedbackCloseReady => self.close_after_feedback_save(),
            Reply::Project {
                generation,
                ports,
                msg,
                reply,
                cwd,
                write_seq,
            } => self.continue_project(generation, ports, msg, reply, cwd, write_seq),
            Reply::Syntax(completion) => self.complete_syntax(completion),
            Reply::FileSyntax(completion) => self.complete_file_syntax(completion),
        }
    }

    fn continue_project(
        &self,
        generation: u64,
        ports: Arc<Ports>,
        msg: Msg,
        reply: ProjectReply,
        cwd: PathBuf,
        write_seq: u64,
    ) {
        if self.project_superseded(generation, &reply) {
            let _ = reply
                .sender
                .send(Err("the project switch was superseded".to_string()));
            return;
        }
        let (pending, failed) = self.feedback_write_state();
        if pending || self.state.borrow().repo_guide_rules_saving() {
            self.wait_for_save_barrier(move || Reply::Project {
                generation,
                ports,
                msg,
                reply,
                cwd,
                write_seq,
            });
            return;
        }
        if !failed && self.feedback_seq.load(Ordering::SeqCst) != write_seq {
            self.read_project(generation, ports, cwd, reply);
            return;
        }
        let result = if failed {
            Err(UNSAVED_FEEDBACK.into())
        } else if self.state.borrow().has_unsaved_repo_guide_rules() {
            Err(UNSAVED_GUIDE_RULES.into())
        } else {
            self.finish_project(ports, msg, cwd, reply.workspace_root.as_deref())
        };
        if result.is_err() {
            self.restart_load_after_failed_switch();
            if let Some(path) = reply.workspace_root {
                self.apply(Msg::ProjectSwitchFailed(path));
            }
        }
        let _ = reply.sender.send(result);
    }

    fn project_superseded(&self, generation: u64, reply: &ProjectReply) -> bool {
        if generation != self.project_generation.get() || self.shutting_down.get() {
            return true;
        }
        let abandoned = reply.workspace_root.as_ref().is_some_and(|expected| {
            self.state
                .borrow()
                .pending_open
                .as_ref()
                .is_none_or(|(path, _)| path != expected)
        });
        if abandoned {
            self.restart_load_after_failed_switch();
        }
        abandoned
    }

    fn finish_project(
        &self,
        ports: Arc<Ports>,
        msg: Msg,
        cwd: PathBuf,
        expected_root: Option<&Path>,
    ) -> Result<bool, String> {
        let (repo, workspaces) = match msg {
            Msg::RepoLoaded(Ok(value)) => value,
            Msg::RepoLoaded(Err(error)) => return Err(error),
            _ => return Err("unexpected project load result".to_string()),
        };
        if expected_root.is_some_and(|root| root != repo.root) {
            return Err("the project root changed".to_string());
        }
        let same_ready_repo = self
            .state
            .borrow()
            .repo
            .ready()
            .is_some_and(|current| current.root == repo.root);
        if same_ready_repo {
            // A linked Git worktree and a colocated jj workspace can share a root.
            // Keep the adapter that produced the retained workspace list.
            let effects = self.state.borrow_mut().resolve_live_project(cwd);
            self.apply(Msg::GoHome);
            self.spawn_effects(effects);
        } else {
            if self.has_unsaved_feedback() {
                return Err(UNSAVED_FEEDBACK.into());
            }
            self.ports.replace(ports);
            self.repo_generation.fetch_add(1, Ordering::SeqCst);
            let cleared = {
                let mut state = self.state.borrow_mut();
                state.record_repo_load_path(cwd);
                state.clear_stale_project_notice()
            };
            if cleared {
                self.publish();
            }
            let msg = self.guard_reload_listing(Msg::RepoLoaded(Ok((repo, workspaces))));
            self.apply(msg);
        }
        Ok(true)
    }

    fn restart_load_after_failed_switch(&self) {
        let pending = matches!(self.state.borrow().repo, Load::Idle | Load::Loading);
        if pending {
            self.apply(Msg::Reload);
        }
    }

    fn pull_request_link(&self, arg: &Value) -> Option<String> {
        let view = reviu_core::app::pull_request::dialog(&self.state.borrow())?;
        let index = || usize::try_from(arg.field("index").and_then(as_u64)?).ok();
        match as_text(arg.field("kind")?)? {
            "pull_request" => view.url,
            "check" => {
                let (index, checks) = (index()?, view.checks?);
                let mut rows = checks.open.into_iter().chain(checks.passed);
                rows.find(|row| row.index == index)?.url
            }
            "issue" => view.issues?.rows.into_iter().nth(index()?)?.url,
            _ => None,
        }
    }

    fn dispatch(&self, arg: Value) {
        match arg.field("kind").and_then(as_text) {
            Some("palette_click") => return self.click_palette_item(&arg),
            Some("names_ask") => return self.ask_name(&arg),
            Some("install_update") => return self.apply(Msg::UpdateRequested),
            Some("update_details") => return self.open_update_details(),
            Some("open_pull_request") => {
                return self.apply(Msg::OpenPullRequest(unix_now()));
            }
            Some("keep_editing") => return self.keep_editing(),
            Some("close_anyway") => return self.close_anyway(),
            Some("open_update_log") => return self.open_update_log(),
            Some("restart_for_update") => {
                let discard = matches!(arg.field("value"), Some(Value::Bool(true)));
                return self.request_update_restart(discard);
            }
            _ => {}
        }
        let msg = {
            let state = self.state.borrow();
            parse_dispatch(&arg, &state)
        };
        if let Some(msg) = msg {
            self.apply_at(msg, arg.field("reading_row").and_then(one_based_index));
        }
    }

    fn click_palette_item(&self, arg: &Value) {
        let delta = {
            let state = self.state.borrow();
            parse_palette_click(&state, arg)
        };
        let Some(delta) = delta else {
            return;
        };
        let row = arg.field("reading_row").and_then(one_based_index);
        self.apply_at(Msg::Palette(PaletteMsg::Move(delta)), row);
        self.apply_at(Msg::Palette(PaletteMsg::Confirm), row);
    }

    fn row(&self, arg: Value) -> Value {
        let Some(index) = one_based_index(&arg) else {
            return Value::Nil;
        };
        let state = self.state.borrow();
        let Some(row) = state
            .open
            .as_ref()
            .and_then(|open| open.rows.rows.get(index))
        else {
            return Value::Nil;
        };
        self.note_hot(row_file(&row));
        let syntax = self.row_syntax(&state, row);
        let across = self.row_across(&state, row);
        let across = across
            .as_ref()
            .map(|(path, columns)| (path.as_str(), *columns));
        view::row_view_of(&state, row).map_or(Value::Nil, |view| {
            model::row_view_value(
                &view,
                syntax.as_ref(),
                index + 1,
                across,
                state.fold_at(index).as_ref().map(|click| &click.identity),
            )
        })
    }

    fn find_jump_row(&self, arg: Value) -> Value {
        as_u64(&arg)
            .and_then(|id| view::find_jump_row(&self.state.borrow(), id))
            .map_or(Value::Nil, |row| Value::Num((row + 1) as f64))
    }

    fn find_marks(&self, arg: Value) -> Value {
        let Some(index) = one_based_index(&arg) else {
            return Value::Nil;
        };
        let state = self.state.borrow();
        let Some(marks) = view::find_row_marks(&state, index) else {
            return Value::Nil;
        };
        Value::record([
            ("unified", find_marks_value(&marks.unified)),
            ("left", find_marks_value(&marks.left)),
            ("right", find_marks_value(&marks.right)),
        ])
    }

    fn files_line(&self, arg: Value) -> Value {
        let Some(path) = arg.field("path").and_then(as_text) else {
            return Value::Nil;
        };
        let Some(line_index) = arg.field("line").and_then(one_based_index) else {
            return Value::Nil;
        };
        let source = {
            let state = self.state.borrow();
            let Some(browser) = state.file_browser() else {
                return Value::Nil;
            };
            let Some(tab) = browser.tabs.iter().find(|tab| tab.path.as_str() == path) else {
                return Value::Nil;
            };
            let Load::Ready(content) = &tab.content else {
                return Value::Nil;
            };
            Arc::clone(content)
        };
        self.file_line_value(path, line_index, source)
    }

    fn file_line_value(&self, path: &str, line_index: usize, source: Arc<FileContent>) -> Value {
        let (line_text, key) = {
            let FileContent::Text(text) = source.as_ref() else {
                return Value::Nil;
            };
            let Some(line) = text.line(line_index) else {
                return Value::Nil;
            };
            let key = FileKey::from_text(path, text.fingerprint());
            if let Some(entry) = self.file_syntax.borrow_mut().get(&key) {
                let spans = entry.line_spans(line_index);
                return Value::record([
                    ("text", Value::from(line)),
                    ("spans", model::spans_value(Some(spans))),
                ]);
            }
            if self.file_syntax_in_flight.borrow().contains_key(&key) {
                return Value::record([("text", Value::from(line)), ("spans", Value::Nil)]);
            }
            (line.to_string(), key)
        };
        self.schedule_file_highlight(key, source);
        Value::record([
            ("text", Value::from(line_text.as_str())),
            ("spans", Value::Nil),
        ])
    }

    fn files_blame(&self, arg: Value) -> Value {
        let Some(path) = arg.field("path").and_then(as_text) else {
            return Value::Nil;
        };
        let Some(line_index) = arg.field("line").and_then(one_based_index) else {
            return Value::Nil;
        };
        let state = self.state.borrow();
        let Some(browser) = state.file_browser() else {
            return Value::Nil;
        };
        let Some(tab) = browser.tabs.iter().find(|tab| tab.path.as_str() == path) else {
            return Value::Nil;
        };
        let Load::Ready(blame) = &tab.blame else {
            return Value::Nil;
        };
        let Some(line) = blame.line(line_index) else {
            return Value::Nil;
        };
        if line.commit.is_none() {
            return Value::record([
                ("author", Value::from("")),
                ("when", Value::from("")),
                ("summary", Value::from("")),
                ("uncommitted", Value::Bool(true)),
            ]);
        }
        let when = line
            .time
            .map(|time| relative_time(time, unix_now()))
            .unwrap_or_default();
        Value::record([
            ("author", Value::from(line.author.as_str())),
            ("when", Value::from(when.as_str())),
            ("summary", Value::from(line.summary.as_str())),
            ("uncommitted", Value::Bool(false)),
        ])
    }

    fn schedule_file_highlight(&self, key: FileKey, source: Arc<FileContent>) {
        self.file_syntax_pending
            .set(Some(QueuedFileSyntax { key, source }));
        self.pump_file_syntax();
    }

    fn pump_file_syntax(&self) {
        if self.file_syntax_in_flight.borrow().len() >= FILE_SYNTAX_WORKERS {
            return;
        }
        let Some(QueuedFileSyntax { key, source }) = self.file_syntax_pending.take() else {
            return;
        };
        let job = self.file_syntax_jobs.get().saturating_add(1);
        self.file_syntax_jobs.set(job);
        self.file_syntax_in_flight
            .borrow_mut()
            .insert(key.clone(), job);
        let results = self.results.clone();
        std::thread::spawn(move || {
            let highlighted = match source.as_ref() {
                FileContent::Text(text) => syntax::highlight_text(&key.path, text.as_str()),
                _ => HighlightedFile::Plain,
            };
            results.push(Reply::FileSyntax(FileSyntaxCompletion {
                key,
                job,
                highlighted,
            }));
        });
    }

    fn complete_file_syntax(&self, completion: FileSyntaxCompletion) {
        {
            let mut in_flight = self.file_syntax_in_flight.borrow_mut();
            if in_flight.get(&completion.key) != Some(&completion.job) {
                return;
            }
            in_flight.remove(&completion.key);
        }
        self.file_syntax
            .borrow_mut()
            .insert(completion.key, completion.highlighted);
        self.pump_file_syntax();
        let version = self.syntax_version.get().saturating_add(1);
        self.syntax_version.set(version);
        let _ = self.syntax_signal.set(Value::Num(version as f64));
    }

    /// The file of a line that does not wrap, and the length of its longest line.
    fn row_across(&self, state: &AppState, row: Row) -> Option<(RepoPath, usize)> {
        if state.settings.wrap_code {
            return None;
        }
        let (Row::Line { file: index, .. } | Row::SplitLine { file: index, .. }) = row else {
            return None;
        };
        let open = state.open.as_ref()?;
        let file = open.rows.file(open.displayed_diff()?, index)?;
        let mut cache = self.longest_lines.borrow_mut();
        if !cache
            .rows
            .upgrade()
            .is_some_and(|rows| Arc::ptr_eq(&rows, &open.rows))
        {
            *cache = LongestLines {
                rows: Arc::downgrade(&open.rows),
                columns: HashMap::new(),
            };
        }
        let columns = *cache
            .columns
            .entry(index)
            .or_insert_with(|| view::longest_line(file));
        Some((file.path.clone(), columns))
    }

    fn row_syntax(&self, state: &AppState, row: Row) -> Option<RowSyntax> {
        let open = state.open.as_ref()?;
        let diff = open.displayed_diff()?;
        let file = match row {
            Row::Line { file, .. } | Row::SplitLine { file, .. } => file,
            _ => return None,
        };
        let HighlightedFile::Highlighted(highlight) =
            self.highlight_for(diff, file, open.rows.projection(file))?
        else {
            return Some(RowSyntax::default());
        };
        match open.rows.source_row(row) {
            Row::Line { file, hunk, line } => {
                let file = open
                    .rows
                    .projection(file)
                    .map(|p| p.file.as_ref())
                    .or_else(|| diff.files.get(file))?;
                let removed = file
                    .hunks
                    .get(hunk)
                    .and_then(|hunk| hunk.lines.get(line))
                    .is_some_and(|line| matches!(line.kind, LineKind::Removed));
                let spans = if removed {
                    highlight.old_spans(hunk, line)
                } else {
                    highlight.new_spans(hunk, line)
                };
                Some(RowSyntax {
                    line: spans.to_vec(),
                    ..RowSyntax::default()
                })
            }
            Row::SplitLine {
                hunk, left, right, ..
            } => Some(RowSyntax {
                left: left.map_or_else(Vec::new, |line| highlight.old_spans(hunk, line).to_vec()),
                right: right.map_or_else(Vec::new, |line| highlight.new_spans(hunk, line).to_vec()),
                ..RowSyntax::default()
            }),
            Row::Tail { .. }
            | Row::FileHeader { .. }
            | Row::Test { .. }
            | Row::TestHeader { .. }
            | Row::HunkHeader { .. }
            | Row::TestGap { .. }
            | Row::SeenGap { .. }
            | Row::Fold { .. }
            | Row::Note { .. } => None,
        }
    }

    fn highlight_for(
        &self,
        diff: &Arc<Diff>,
        file_index: usize,
        expanded: Option<&ExpandedFile>,
    ) -> Option<HighlightedFile> {
        let file = diff.files.get(file_index)?;
        if file.binary {
            return None;
        }
        let mut key = FileKey::from_file(file);
        if let Some(expanded) = expanded {
            key.fingerprint = expanded.syntax_key;
        }
        let cached = self.syntax.borrow_mut().get(&key);
        if let Some(entry) = cached {
            return Some(entry);
        }
        self.schedule_highlight(key, Arc::clone(diff), file_index, expanded.cloned());
        None
    }

    fn schedule_highlight(
        &self,
        key: FileKey,
        diff: Arc<Diff>,
        file_index: usize,
        expanded: Option<ExpandedFile>,
    ) {
        const MAX_IN_FLIGHT: usize = 2;
        let generation = self.syntax_generation.get();
        {
            let in_flight = self.syntax_in_flight.borrow();
            if in_flight.contains_key(&key) {
                return;
            }
            if in_flight.len() >= MAX_IN_FLIGHT {
                let mut queue = self.syntax_queue.borrow_mut();
                if let Some(existing) = queue.iter_mut().find(|job| job.key == key) {
                    *existing = QueuedSyntax {
                        key,
                        diff,
                        file_index,
                        expanded,
                        generation,
                    };
                } else {
                    queue.push_back(QueuedSyntax {
                        key,
                        diff,
                        file_index,
                        expanded,
                        generation,
                    });
                }
                return;
            }
        }
        self.start_highlight(key, diff, file_index, expanded, generation);
    }

    fn start_highlight(
        &self,
        key: FileKey,
        diff: Arc<Diff>,
        file_index: usize,
        expanded: Option<ExpandedFile>,
        generation: u64,
    ) {
        let job = self.syntax_jobs.get().saturating_add(1);
        self.syntax_jobs.set(job);
        self.syntax_in_flight
            .borrow_mut()
            .insert(key.clone(), (job, generation));
        let results = self.results.clone();
        std::thread::spawn(move || {
            let highlighted = expanded
                .as_ref()
                .map(|value| value.file.as_ref())
                .or_else(|| diff.files.get(file_index))
                .map_or(HighlightedFile::Plain, syntax::highlight_file);
            results.push(Reply::Syntax(SyntaxCompletion {
                key,
                generation,
                job,
                highlighted,
            }));
        });
    }

    fn note_hot(&self, file: usize) {
        let mut hot = self.hot_files.borrow_mut();
        if let Some(index) = hot.iter().position(|seen| *seen == file) {
            hot.remove(index);
        }
        hot.push(file);
        if hot.len() > 16 {
            hot.remove(0);
        }
    }

    fn pump_syntax(&self) {
        const MAX_IN_FLIGHT: usize = 2;
        loop {
            if self.syntax_in_flight.borrow().len() >= MAX_IN_FLIGHT {
                return;
            }
            let generation = self.syntax_generation.get();
            let next = {
                let mut queue = self.syntax_queue.borrow_mut();
                let hot = self.hot_files.borrow();
                let index = queue
                    .iter()
                    .rposition(|job| job.generation == generation && hot.contains(&job.file_index));
                match index {
                    Some(index) => queue.remove(index),
                    None => queue.pop_front(),
                }
            };
            let Some(next) = next else {
                return;
            };
            if next.generation != generation
                || self.syntax_in_flight.borrow().contains_key(&next.key)
            {
                continue;
            }
            self.start_highlight(
                next.key,
                next.diff,
                next.file_index,
                next.expanded,
                next.generation,
            );
        }
    }

    fn complete_syntax(&self, completion: SyntaxCompletion) {
        {
            let mut in_flight = self.syntax_in_flight.borrow_mut();
            if in_flight.get(&completion.key) != Some(&(completion.job, completion.generation)) {
                return;
            }
            in_flight.remove(&completion.key);
        }
        self.pump_syntax();
        self.syntax
            .borrow_mut()
            .insert(completion.key, completion.highlighted);
        let version = self.syntax_version.get().saturating_add(1);
        self.syntax_version.set(version);
        let _ = self.syntax_signal.set(Value::Num(version as f64));
    }

    fn row_token(state: &AppState, reading_key: &str) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        reading_key.hash(&mut hash);
        if let Some(open) = state.open.as_ref() {
            let layout = match state.settings.layout {
                DiffLayout::Unified => "unified",
                DiffLayout::Split => "split",
            };
            layout.hash(&mut hash);
            if let Some(diff) = open.displayed_diff() {
                diff.range.base.hash(&mut hash);
                diff.range.head.hash(&mut hash);
            }
            match &open.comparison {
                Comparison::Task => 0u8.hash(&mut hash),
                Comparison::SinceReview { base, .. } => {
                    1u8.hash(&mut hash);
                    base.hash(&mut hash);
                }
                Comparison::Range { base, head } => {
                    2u8.hash(&mut hash);
                    base.hash(&mut hash);
                    head.as_ref().map(|id| id.as_str()).hash(&mut hash);
                }
            }
        }
        hash.finish()
    }

    fn row_expansions(open: &reviu_core::app::state::OpenWorkspace) -> Vec<(usize, u64)> {
        open.rows.projection_keys().collect()
    }

    fn build_row_keys(
        &self,
        state: &AppState,
        reading_key: &str,
        token: u64,
        previous: Option<RowKeyIds>,
    ) -> RowKeys {
        let open = state.open.as_ref().expect("open workspace");
        let diff = open.displayed_diff();
        let files = diff.map_or(0, |diff| diff.files.len());
        let mut fingerprints = vec![0u64; files];
        if let Some(diff) = diff {
            for (index, file) in diff.files.iter().enumerate() {
                fingerprints[index] = file.fingerprint;
            }
        }
        let expansions = Self::row_expansions(open);
        let mut expansion_by_file = vec![0u64; files];
        for &(file, syntax_key) in &expansions {
            if let Some(slot) = expansion_by_file.get_mut(file) {
                *slot = syntax_key;
            }
        }
        let generation = self.code_version.get();
        let mut ids = previous.unwrap_or_default();
        let mut next_id = self.next_row_key_id.get();
        let rows_len = open.rows.rows.len();
        let mut keys = Vec::with_capacity(rows_len);
        let mut section = None;
        for row in &open.rows.rows {
            let file = row_file(&row);
            // A shared context line can appear under two renamed tests.
            match row {
                Row::FileHeader { .. } => section = None,
                Row::Test { index, .. } => section = Some(index),
                _ => {}
            }
            let fingerprint = fingerprints.get(file).copied().unwrap_or(0);
            let expansion = if matches!(row, Row::FileHeader { .. }) {
                0
            } else {
                expansion_by_file.get(file).copied().unwrap_or(0)
            };
            let fold = diff.and_then(|diff| open.rows.fold_id(diff, row));
            let identity = match (row, diff.and_then(|diff| diff.files.get(file))) {
                _ if fold.is_some() => RowIdentity::Fold(fold.expect("fold identity"), section),
                (Row::TestHeader { .. }, Some(source)) => {
                    RowIdentity::TestHeader(source.path.clone())
                }
                (Row::Test { index, .. }, Some(source)) => RowIdentity::Test(
                    source.path.clone(),
                    open.rows.test_key(file, index).cloned().map(Box::new),
                ),
                _ => RowIdentity::Patch(
                    open.rows.source_row(row),
                    fingerprint,
                    expansion,
                    section,
                    reviu_core::app::view::row_detail_key(state, row),
                ),
            };
            let entry = (token, identity);
            let id = if let Some((id, used)) = ids.get_mut(&entry) {
                *used = generation;
                *id
            } else {
                next_id = next_id.saturating_add(1);
                ids.insert(entry, (next_id, generation));
                next_id
            };
            keys.push(Value::Num(id as f64));
        }
        ids.retain(|_, (_, used)| *used == generation);
        if ids.capacity() > ids.len().saturating_mul(2).max(64) {
            ids.shrink_to_fit();
        }
        self.next_row_key_id.set(next_id);
        #[cfg(test)]
        self.rows_keyed
            .set(self.rows_keyed.get().saturating_add(rows_len as u64));
        let entry = Value::record([
            ("count", Value::Num(keys.len() as f64)),
            ("keys", Value::List(keys.into())),
        ]);
        RowKeys {
            reading_key: reading_key.to_string(),
            token,
            diff: diff.map_or_else(Weak::new, Arc::downgrade),
            rows: open.rows.rows.clone(),
            expansions,
            entry,
            ids,
        }
    }

    fn refresh_row_projection(&self, state: &AppState) {
        let open = state
            .open
            .as_ref()
            .filter(|_| matches!(state.route, Route::Workspace { .. }));
        let Some(open) = open else {
            *self.row_keys.borrow_mut() = None;
            self.warm_row_keys.borrow_mut().clear();
            let _ = self
                .row_projection
                .set(Value::record(std::iter::empty::<(&str, Value)>()));
            let _ = self.rows_active.set(Value::from(""));
            return;
        };
        let reading_key = model::reading_key(state);
        let _ = self.rows_active.set(Value::from(reading_key.as_str()));
        let token = Self::row_token(state, &reading_key);
        let expansions = Self::row_expansions(open);
        let active_old = self.row_keys.borrow_mut().take();
        let mut removed_keys = self.prune_dead_row_keys();
        let mut warm = self.warm_row_keys.borrow_mut();
        let cached = warm
            .remove(&reading_key)
            .filter(|entry| entry.matches(open, token, &expansions));
        let mut changed_entry = false;
        let next = if let Some(entry) = cached {
            if let Some(old) = active_old {
                if old.reading_key != reading_key && old.diff.upgrade().is_some() {
                    warm.insert(old.reading_key.clone(), old);
                } else if old.reading_key != reading_key {
                    removed_keys.push(old.reading_key);
                }
            }
            entry
        } else {
            let reuse = match active_old {
                Some(old) if old.reading_key == reading_key && old.token == token => Some(old.ids),
                Some(old) => {
                    if old.reading_key != reading_key {
                        if old.diff.upgrade().is_some() {
                            warm.insert(old.reading_key.clone(), old);
                        } else {
                            removed_keys.push(old.reading_key);
                        }
                    }
                    None
                }
                None => None,
            };
            changed_entry = true;
            self.build_row_keys(state, &reading_key, token, reuse)
        };
        drop(warm);
        let entry = next.entry.clone();
        *self.row_keys.borrow_mut() = Some(next);
        if changed_entry || !removed_keys.is_empty() {
            let mut map = self.row_projection.get();
            for key in removed_keys {
                if let Ok(next) = map.set_path(&[PathKey::Key(key.into())], Value::Nil) {
                    map = next;
                }
            }
            if changed_entry
                && let Ok(next) = map.set_path(&[PathKey::Key(reading_key.as_str().into())], entry)
            {
                map = next;
            }
            let _ = self.row_projection.set(map);
        }
    }

    /// Forget warm keys whose diff the core cache no longer holds. A
    /// background read can replace an inactive workspace's patch while the
    /// open rows stay the same, so this runs on every publish.
    fn prune_dead_row_keys(&self) -> Vec<String> {
        let mut removed = Vec::new();
        self.warm_row_keys.borrow_mut().retain(|key, entry| {
            let live = entry.diff.upgrade().is_some();
            if !live {
                removed.push(key.clone());
            }
            live
        });
        removed
    }

    fn release_dead_row_keys(&self) {
        let removed = self.prune_dead_row_keys();
        if removed.is_empty() {
            return;
        }
        let mut map = self.row_projection.get();
        for key in removed {
            if let Ok(next) = map.set_path(&[PathKey::Key(key.into())], Value::Nil) {
                map = next;
            }
        }
        let _ = self.row_projection.set(map);
    }

    fn sync_code_version(&self, state: &AppState) {
        self.release_dead_row_keys();
        let mut previous = self.code_presentation.borrow_mut();
        let open = state.open.as_ref();
        let reading_key = model::reading_key(state);
        let rows_changed = match (previous.as_ref(), open) {
            (None, None) => return,
            (Some(last), Some(open))
                if last.workspace == open.name
                    && last.reading_key == reading_key
                    && Arc::ptr_eq(&last.rows, &open.rows) =>
            {
                if last.selected == open.selected {
                    return;
                }
                false
            }
            _ => true,
        };
        // Selection is published with the tree. Bumping the row version here
        // made every mounted diff row call back into the host.
        if rows_changed {
            let version = self.code_version.get().saturating_add(1);
            self.code_version.set(version);
            self.remap_reading_position(previous.as_ref(), state, &reading_key);
            self.refresh_row_projection(state);
            self.rows_version.set(version);
        }
        *previous = open.map(|open| CodePresentation {
            workspace: open.name.clone(),
            reading_key: reading_key.clone(),
            comparison: open.comparison.clone(),
            rows: open.rows.clone(),
            diff: open.displayed_diff().cloned(),
            selected: open.selected.clone(),
        });
    }

    fn remap_reading_position(
        &self,
        previous: Option<&CodePresentation>,
        state: &AppState,
        reading_key: &str,
    ) {
        let mut pending = self.pending_reading.take();
        let (Some(before), Some(open)) = (previous, state.open.as_ref()) else {
            return;
        };
        if before.workspace != open.name {
            return;
        }
        let (Some(before_diff), Some(diff)) = (before.diff.as_ref(), open.displayed_diff()) else {
            return;
        };
        let old_key = before.reading_key.as_str();
        if old_key.is_empty() || reading_key.is_empty() {
            return;
        }
        let same_view = old_key == reading_key;
        if !same_view && before.comparison != open.comparison {
            return;
        }
        let positions = self.reading_rows.get();
        let Some(old_row) = positions.field(old_key).and_then(one_based_index) else {
            return;
        };
        let restored =
            open.rows
                .restore_reading(&before.rows, before_diff, diff, old_row, &mut pending);
        self.pending_reading.replace(pending);
        let mut updated = positions;
        if old_key != reading_key
            && let Ok(next) = updated.set_path(&[PathKey::Key(old_key.into())], Value::Nil)
        {
            updated = next;
        }
        let value = restored
            .as_ref()
            .map_or(Value::Nil, |restored| Value::Num((restored.row + 1) as f64));
        let Ok(next) = updated.set_path(&[PathKey::Key(reading_key.into())], value) else {
            return;
        };
        self.reading_rows.set(next);
        if !same_view {
            return;
        }
        let Some(restored) = restored else {
            return;
        };
        let token = self.restore_token.get().saturating_add(1);
        self.restore_token.set(token);
        let _ = self.restore.set(Value::record([
            ("token", Value::Num(token as f64)),
            ("key", Value::from(reading_key)),
            ("row", Value::Num((restored.row + 1) as f64)),
            ("keep_inset", Value::Bool(restored.keep_inset)),
        ]));
    }

    fn palette_diff_row(&self, state: &AppState) -> usize {
        self.reading_rows
            .get()
            .field(&model::reading_key(state))
            .and_then(one_based_index)
            .unwrap_or(0)
    }

    fn reduce_at_reading_row<R>(
        &self,
        state: &mut AppState,
        msg: Msg,
        row: Option<usize>,
        reduce: impl FnOnce(&mut AppState, Msg) -> R,
    ) -> R {
        if matches!(msg, Msg::Palette(_) | Msg::Find(_))
            || state.open.as_ref().is_some_and(|open| open.find.is_some())
        {
            state.palette_diff_row = row.unwrap_or_else(|| self.palette_diff_row(state));
        }
        reduce(state, msg)
    }

    pub(crate) fn apply(&self, msg: Msg) {
        self.apply_at(msg, None);
    }

    fn apply_at(&self, msg: Msg, reading_row: Option<usize>) {
        // Shared signals can dispatch back into the host before a write returns.
        self.runtime.batch(|| self.apply_message(msg, reading_row));
    }

    fn apply_message(&self, mut msg: Msg, reading_row: Option<usize>) {
        if let Msg::Names(message) = msg {
            if !self.shutting_down.get() {
                self.apply_names(*message);
            }
            return;
        }
        if self.shutting_down.get() && matches!(msg, Msg::Feedback(_)) {
            return;
        }
        if let Msg::DiffLoaded { request, .. } = &msg
            && self.diff_started.get() == Some(*request)
        {
            self.diff_started.set(None);
        }
        if self.opening.get()
            && let Msg::OpenProjectWorkspace { project, .. }
            | Msg::OpenBookmarkLevel { project, .. } = &msg
            && self
                .state
                .borrow()
                .repo
                .ready()
                .is_none_or(|repo| &repo.root != project)
        {
            self.state.borrow_mut().project_switch_busy();
            self.publish();
            return;
        }
        let guide_rules_saved = matches!(&msg, Msg::RepoGuideRulesSaved { .. });
        let blame_bumped = matches!(&msg, Msg::Files(FilesMsg::Blamed { .. }))
            || matches!(&msg, Msg::Files(FilesMsg::Read { request, .. }) if *request != 0);
        let forgotten = if let Msg::ForgetProject(root) = &msg {
            Some(root.clone())
        } else {
            None
        };
        if let Msg::RepoLoaded(result) = &msg {
            match result {
                // The switch from the cache already dropped them, and queued
                // the stats this listing only revalidates.
                Ok((repo, _)) if self.state.borrow().listing_is_provisional(&repo.root) => {}
                // Another root fails a switch from the cache: its adapter
                // never takes over that root.
                Ok((repo, _)) if !self.provisional_live_listing() => {
                    let vcs = self.ports.borrow().vcs.clone();
                    self.forget_live_reads(&repo.root, &vcs);
                }
                _ => self
                    .stats_fanout
                    .borrow_mut()
                    .pending
                    .retain(|(_, owner)| !matches!(owner, StatsOwner::Live(_))),
            }
        }
        let (effects, outcomes) = {
            let mut state = self.state.borrow_mut();
            let previous = state.route.clone();
            let root_changed = matches!(&msg, Msg::RepoLoaded(Ok((repo, _))) if !state.retains_repo_root(&repo.root));
            let historical = state
                .open
                .as_ref()
                .filter(|open| open.comparison != Comparison::Task)
                .map(|_| model::reading_key(&state));
            let task = if historical.is_none() && matches!(previous, Route::Workspace { .. }) {
                self.current_anchor(&state)
            } else {
                None
            };
            let repaired = match &mut msg {
                Msg::RepoLoaded(Ok((repo, entries))) => {
                    self.merge_repaired_reviews(&state, repo, entries)
                }
                _ => BTreeSet::new(),
            };
            let had_names = state.name_reading().is_some();
            let mut effects = self.reduce_at_reading_row(&mut state, msg, reading_row, update);
            self.names.searches.reconcile_trees(&state);
            if had_names && state.name_reading().is_none() {
                self.names.dirty.set(true);
            }
            extend_repaired_review_saves(&state, repaired, &mut effects);
            if let Some((key, anchor)) = task
                && key != model::reading_key(&state)
            {
                self.reading_anchors.borrow_mut().insert(key, anchor);
            }
            self.restore_task_anchor(&state);
            // The task keeps its expanded rows in the cache. A historical
            // projection only lasts while that comparison stays open.
            if let Some(key) = historical
                && !key.is_empty()
                && key != model::reading_key(&state)
                && let Ok(rows) = self
                    .reading_rows
                    .get()
                    .set_path(&[PathKey::Key(key.into())], Value::Nil)
            {
                self.reading_rows.set(rows);
            }
            let workspace_changed = match (&previous, &state.route) {
                (Route::Home, Route::Home) => false,
                (Route::Workspace { name: from, .. }, Route::Workspace { name: to, .. }) => {
                    from != to
                }
                _ => true,
            };
            if workspace_changed || root_changed {
                self.diff_started.set(None);
            }
            (effects, state.take_checkout_outcomes())
        };
        if let Some(root) = forgotten
            && effects
                .iter()
                .any(|effect| matches!(effect, Effect::RemoveProject(_)))
        {
            self.overview_reads.borrow_mut().forget(&root);
        }
        self.settle_checkouts(outcomes);
        self.publish_names();
        self.publish();
        if blame_bumped {
            let version = self.blame_version.get().saturating_add(1);
            self.blame_version.set(version);
            let _ = self.blame_signal.set(Value::Num(version as f64));
        }
        self.spawn_effects(effects);
        self.await_feedback_close();
        if guide_rules_saved {
            self.close_after_guide_rules_save();
        }
    }

    pub(crate) fn live_project_root(&self) -> Option<PathBuf> {
        self.state
            .borrow()
            .repo
            .ready()
            .map(|repo| repo.root.clone())
    }

    pub(crate) fn open_checkout(
        &self,
        path: PathBuf,
        tab: Tab,
        fresh_parents: bool,
    ) -> LatestReceiver<CheckoutOutcome> {
        let (sender, receiver) = zgx::task::latest();
        let id = self.next_checkout.get().saturating_add(1);
        self.next_checkout.set(id);
        self.checkouts.borrow_mut().insert(id, sender);
        self.apply(Msg::OpenCheckout(CheckoutRequest {
            id,
            path,
            tab,
            fresh_parents,
        }));
        receiver
    }

    fn settle_checkouts(&self, outcomes: Vec<(u64, CheckoutOutcome)>) {
        for (id, outcome) in outcomes {
            if let Some(waiter) = self.checkouts.borrow_mut().remove(&id) {
                waiter.send(outcome);
            }
        }
    }

    fn sync_syntax_generation(&self, state: &AppState) {
        let current = state
            .open
            .as_ref()
            .map(|open| (open.name.clone(), open.rows.clone()));
        let changed = {
            let previous = self.syntax_open.borrow();
            match (previous.as_ref(), current.as_ref()) {
                (None, None) => false,
                (Some((name, rows)), Some((next_name, next_rows))) => {
                    name != next_name || !Arc::ptr_eq(rows, next_rows)
                }
                _ => true,
            }
        };
        if changed {
            *self.syntax_open.borrow_mut() = current;
            self.syntax_generation
                .set(self.syntax_generation.get().saturating_add(1));
            self.syntax_in_flight.borrow_mut().clear();
            self.syntax_queue.borrow_mut().clear();
        }
    }

    fn publish(&self) {
        if self.defer_publish.get() {
            self.publish_pending.set(true);
            return;
        }
        self.runtime.batch(|| self.publish_model());
    }

    fn publish_diff_map(&self, state: &AppState) {
        let map = reviu_core::app::diff_map::diff_map(state);
        let mut published = self.published_map.borrow_mut();
        match (published.as_ref(), map.as_ref()) {
            (None, None) => return,
            (Some(old), Some(new)) if Arc::ptr_eq(old, new) => return,
            _ => {}
        }
        #[cfg(test)]
        self.map_encodes.set(self.map_encodes.get() + 1);
        let value = model::map_value(map.as_deref(), state);
        *published = map;
        let _ = self.diff_map.set(value);
    }

    fn publish_model(&self) {
        let system_dark = (self.system_dark)();
        let images_dir = {
            let state = self.state.borrow();
            state.repo.ready().and_then(|repo| {
                let Route::Workspace { name, .. } = &state.route else {
                    return None;
                };
                Some(self.ports.borrow().guides.images_dir(repo, name))
            })
        };
        let results = Arc::clone(&self.results);
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || results.push(Reply::GuideImages));
        self.guide_images
            .borrow_mut()
            .queue(&self.state.borrow(), images_dir.as_deref(), &wake);
        let value = {
            let state = self.state.borrow();
            self.sync_syntax_generation(&state);
            self.sync_code_version(&state);
            self.publish_diff_map(&state);
            self.model_publisher.borrow_mut().publish(
                &state,
                system_dark,
                self.code_version.get(),
                self.rows_version.get(),
                images_dir.as_deref(),
            )
        };
        let find = model::find_value(&self.state.borrow());
        let _ = self.find_model.set(find);
        if let Some(value) = value {
            let _ = self.model.set(value);
            self.model
                .with_untracked(|published| self.model_publisher.borrow_mut().adopt(published));
        }
    }

    fn spawn_effects(&self, effects: Vec<Effect>) {
        self.find_worker.retain(
            self.state
                .borrow()
                .open
                .as_ref()
                .and_then(|open| open.find.as_ref())
                .filter(|find| find.pending)
                .map_or(0, |find| find.request),
        );
        let mut stats_tickets = HashMap::new();
        for effect in effects {
            if let Effect::Names(work) = effect {
                let vcs = self.ports.borrow().vcs.clone();
                self.names.searches.submit(*work, vcs, self.results.clone());
                continue;
            }
            if let Effect::FindMatches {
                request,
                query,
                source,
            } = effect
            {
                self.find_worker
                    .submit(request, query, source, self.results.clone());
                continue;
            }
            if let Effect::LoadUpdateDetails(target) = effect {
                self.load_update_details(target);
                continue;
            }
            if let Effect::InstallUpdate = effect {
                self.start_update_build();
                continue;
            }
            if let Effect::ExpireDraftUndo { token, delay } = effect {
                let results = self.results.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(delay);
                    results.push(Reply::Msg(Msg::DraftUndoExpired(token)));
                });
                continue;
            }
            if let Effect::RefreshPullRequest { request, delay } = effect {
                let results = self.results.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(delay);
                    let now = unix_now();
                    results.push(Reply::Msg(Msg::PullRequestDue { request, now }));
                });
                continue;
            }
            if let Effect::Feedback(FeedbackEffect::Send { request, .. }) = &effect {
                self.deliver_feedback(*request, effect);
                continue;
            }
            if let Effect::LoadDiff { request, .. } | Effect::LoadComparison { request, .. } =
                &effect
            {
                self.diff_started.set(Some(*request));
            }
            if let Effect::SwitchProject { path } = effect {
                self.switch_to_workspace(path);
                continue;
            }
            if is_save(&effect) {
                let error = "the save worker is not running".to_string();
                let failed = match &effect {
                    Effect::AddProject(_) | Effect::RemoveProject(_) => {
                        Msg::ConfigWritten(Err(error))
                    }
                    Effect::SeedProjects(_) => Msg::ProjectsSeeded(Err(error)),
                    Effect::SaveGuideRules {
                        repo,
                        request,
                        rules,
                    } => Msg::RepoGuideRulesSaved {
                        repo: repo.clone(),
                        request: *request,
                        rules: rules.clone(),
                        result: Err(error),
                    },
                    _ => Msg::Saved(Err(error)),
                };
                if !self.enqueue_save(effect) {
                    self.results.push(Reply::Msg(failed));
                }
                continue;
            }
            if let Effect::LoadOverview { path } = &effect {
                self.read_overview(path.clone(), effect);
                continue;
            }
            let stats_owner = match &effect {
                Effect::LoadParentStats { repo, .. } | Effect::LoadLevelStats { repo, .. } => {
                    Some(StatsOwner::Parent(repo.root.clone()))
                }
                Effect::LoadStats { repo, .. } => Some(StatsOwner::Live(repo.root.clone())),
                Effect::LoadOverviewStats { path, .. } => {
                    let ticket = *stats_tickets.entry(path.clone()).or_insert_with(|| {
                        self.overview_reads.borrow_mut().issue_stats(path.clone())
                    });
                    Some(StatsOwner::Overview {
                        path: path.clone(),
                        ticket,
                    })
                }
                _ => None,
            };
            if let Some(owner) = stats_owner {
                self.stats_fanout
                    .borrow_mut()
                    .pending
                    .push_back((effect, owner));
                continue;
            }
            let prefetch = match &effect {
                Effect::LoadDiff { request, .. } => self
                    .state
                    .borrow()
                    .prefetch_project(*request)
                    .map(Path::to_path_buf),
                _ => None,
            };
            let ports = match (&effect, prefetch) {
                (_, Some(key)) => Arc::new(Ports {
                    vcs: self.project_vcs(&key),
                    ..self.ports.borrow().as_ref().clone()
                }),
                (Effect::LoadParents { path, .. }, None) => {
                    self.project_ports(self.project_vcs(path))
                }
                _ => self.ports.borrow().clone(),
            };
            let results = self.results.clone();
            if let Effect::LoadRepo { cwd } = &effect {
                let cwd = cwd.clone();
                self.retry_failed_feedback();
                let generation = self.repo_generation.fetch_add(1, Ordering::SeqCst) + 1;
                if !self.deliveries.borrow().is_empty() {
                    self.wait_for_save_barrier(move || Reply::ReloadReady {
                        generation,
                        ports,
                        cwd,
                    });
                    continue;
                }
                let writes = Arc::clone(&self.review_writes);
                let generations = Arc::clone(&self.repo_generation);
                let feedback_seq = Arc::clone(&self.feedback_seq);
                let mut sender = self
                    .saver
                    .borrow()
                    .as_ref()
                    .map(|worker| worker.sender.clone());
                let mut barrier = self.save_barrier();
                let results = self.results.clone();
                std::thread::spawn(move || {
                    loop {
                        if let Some(done) = barrier.take() {
                            let _ = done.recv();
                        }
                        if generations.load(Ordering::SeqCst) != generation {
                            return;
                        }
                        let write_seq = feedback_seq.load(Ordering::SeqCst);
                        let (pending, failed) = feedback_write_state_of(&writes);
                        if pending {
                            let Some(worker) = &sender else {
                                results.push(Reply::ReloadReady {
                                    generation,
                                    ports,
                                    cwd,
                                });
                                return;
                            };
                            let (done_tx, done_rx) = mpsc::channel();
                            if worker.send(WorkerJob::Barrier(done_tx)).is_err() {
                                results.push(Reply::ReloadReady {
                                    generation,
                                    ports,
                                    cwd,
                                });
                                return;
                            }
                            barrier = Some(done_rx);
                            continue;
                        }
                        if failed {
                            results.push(Reply::ReloadReady {
                                generation,
                                ports,
                                cwd,
                            });
                            return;
                        }
                        drop(sender.take());
                        let msg = run_effect(&ports, effect);
                        results.push(Reply::Repo {
                            generation,
                            msg,
                            cwd,
                            write_seq,
                        });
                        return;
                    }
                });
                continue;
            }
            if let Effect::LoadDiff {
                request,
                workspace,
                snapshot: reviu_core::ports::Snapshot::Refresh,
                ..
            } = &effect
            {
                let known = self
                    .state
                    .borrow()
                    .workspaces
                    .iter()
                    .map(|entry| entry.workspace.clone())
                    .collect();
                reviu_core::app::state::arm_open_stack(&mut self.state.borrow_mut(), *request);
                let stack_effect = Effect::LoadStack {
                    workspace: workspace.clone(),
                    request: *request,
                    known,
                };
                let stack_ports = Arc::clone(&ports);
                let stack_results = Arc::clone(&results);
                std::thread::spawn(move || {
                    let msg = run_effect(&stack_ports, stack_effect);
                    stack_results.push(Reply::Msg(msg));
                });
            }
            let preview = match &effect {
                Effect::LoadDiff { request, .. } | Effect::LoadComparison { request, .. } => {
                    self.state.borrow().wants_diff_preview(*request)
                }
                _ => false,
            };
            #[cfg(test)]
            let reads = {
                self.reads_pending.fetch_add(1, Ordering::SeqCst);
                Arc::clone(&self.reads_pending)
            };
            std::thread::spawn(move || {
                let msg = if preview {
                    run_effect_with_preview(
                        &ports,
                        effect,
                        Some(&mut |msg| results.push(Reply::Msg(msg))),
                    )
                } else {
                    run_effect(&ports, effect)
                };
                results.push(Reply::Msg(msg));
                #[cfg(test)]
                reads.fetch_sub(1, Ordering::SeqCst);
            });
        }
        self.pump_stats_fanout();
    }

    fn read_overview(&self, path: PathBuf, effect: Effect) {
        let vcs = self.project_vcs(&path);
        let ports = self.project_ports(vcs.clone());
        let ticket = self.overview_reads.borrow_mut().issue_listing(path);
        let results = self.results.clone();
        let barrier = self.save_barrier();
        std::thread::spawn(move || {
            if let Some(done) = barrier {
                let _ = done.recv();
            }
            results.push(Reply::Overview {
                ticket,
                msg: run_effect(&ports, effect),
                vcs,
            });
        });
    }

    fn pump_stats_fanout(&self) {
        if self.shutting_down.get() {
            self.stats_fanout.borrow_mut().pending.clear();
            return;
        }
        while let Some((effect, owner)) = self.take_stats_job() {
            let ports = match &owner {
                StatsOwner::Live(_) => self.ports.borrow().clone(),
                StatsOwner::Overview { path, .. } | StatsOwner::Parent(path) => {
                    self.project_ports(self.project_vcs(path))
                }
            };
            let results = self.results.clone();
            std::thread::spawn(move || {
                let msg = run_effect(&ports, effect);
                results.push(Reply::Stats { owner, msg });
            });
        }
    }

    fn accepts_stats(&self, owner: &StatsOwner) -> bool {
        match owner {
            StatsOwner::Live(path) => self
                .state
                .borrow()
                .repo
                .ready()
                .is_some_and(|repo| &repo.root == path),
            StatsOwner::Parent(_) => true,
            StatsOwner::Overview { path, ticket } => {
                self.overview_reads.borrow().stats.get(path) == Some(ticket)
            }
        }
    }

    fn take_stats_job(&self) -> Option<(Effect, StatsOwner)> {
        let mut fanout = self.stats_fanout.borrow_mut();
        if fanout.active >= STATS_FANOUT_WORKERS {
            return None;
        }
        while let Some((effect, owner)) = fanout.pending.pop_front() {
            if !self.accepts_stats(&owner) {
                continue;
            }
            if let Effect::LoadStats {
                workspace, request, ..
            } = &effect
                && !self.state.borrow().needs_stats(&workspace.name, *request)
            {
                continue;
            }
            if let Effect::LoadParentStats {
                repo,
                workspace,
                request,
                ..
            } = &effect
                && !self
                    .state
                    .borrow()
                    .needs_parent_stats(&repo.root, &workspace.name, *request)
            {
                continue;
            }
            if let Effect::LoadLevelStats {
                repo,
                base,
                head,
                request,
                ..
            } = &effect
                && !self
                    .state
                    .borrow()
                    .needs_level_stats(&repo.root, base, head, *request)
            {
                continue;
            }
            fanout.active += 1;
            return Some((effect, owner));
        }
        None
    }

    fn advance_reload(&self, generation: u64, ports: Arc<Ports>, cwd: PathBuf) {
        if generation != self.repo_generation.load(Ordering::SeqCst)
            || !self.state.borrow().repo_reload_pending()
        {
            return;
        }
        let write_seq = self.feedback_seq.load(Ordering::SeqCst);
        let (pending, failed) = self.feedback_write_state();
        if pending {
            self.wait_for_save_barrier(move || Reply::ReloadReady {
                generation,
                ports,
                cwd,
            });
            return;
        }
        if failed && self.unlocked_feedback_write_failed() {
            self.cancel_reload_for_failed_feedback();
            return;
        }
        let results = self.results.clone();
        std::thread::spawn(move || {
            let msg = run_effect(&ports, Effect::LoadRepo { cwd: cwd.clone() });
            results.push(Reply::Repo {
                generation,
                msg,
                cwd,
                write_seq,
            });
        });
    }

    fn wait_for_save_barrier(&self, reply: impl FnOnce() -> Reply + Send + 'static) {
        if !self.deliveries.borrow().is_empty() {
            self.delivery_waiters.borrow_mut().push(reply());
            return;
        }
        let barrier = self.save_barrier();
        let results = self.results.clone();
        std::thread::spawn(move || {
            if let Some(done) = barrier {
                let _ = done.recv();
            }
            results.push(reply());
        });
    }

    fn cancel_reload_for_failed_feedback(&self) {
        let outcomes = {
            let mut state = self.state.borrow_mut();
            state.cancel_reload_for_pending_feedback();
            state.take_checkout_outcomes()
        };
        self.settle_checkouts(outcomes);
        self.publish();
    }

    fn feedback_write_state(&self) -> (bool, bool) {
        let (pending, failed) = feedback_write_state_of(&self.review_writes);
        (pending || !self.deliveries.borrow().is_empty(), failed)
    }

    fn unlocked_feedback_write_failed(&self) -> bool {
        let state = self.state.borrow();
        lock(&self.review_writes)
            .iter()
            .any(|((root, name), write)| {
                *lock(&write.status) == WriteStatus::Failed && !state.review_is_locked(root, name)
            })
    }

    fn merge_repaired_reviews(
        &self,
        state: &AppState,
        repo: &Repo,
        entries: &mut [WorkspaceEntry],
    ) -> BTreeSet<String> {
        let writes = lock(&self.review_writes);
        state.merge_repaired_reviews(repo, entries, |name| {
            writes
                .get(&(repo.root.clone(), name.to_owned()))
                .is_some_and(|write| *lock(&write.status) != WriteStatus::Saved)
        })
    }

    fn has_unsaved_feedback(&self) -> bool {
        let (pending, failed) = self.feedback_write_state();
        pending || failed || self.state.borrow().has_deferred_deliveries()
    }

    fn retry_failed_feedback(&self) {
        let retries = {
            let state = self.state.borrow();
            let writes = lock(&self.review_writes);
            let mut failed = BTreeSet::new();
            let mut retries = Vec::new();
            for ((root, name), write) in writes.iter() {
                if *lock(&write.status) != WriteStatus::Failed || state.review_is_locked(root, name)
                {
                    continue;
                }
                if let Some(retry) = &write.retry {
                    retries.push(retry.clone());
                } else if state.retains_repo_root(root) {
                    failed.insert(name.clone());
                }
            }
            retries.extend(state.failed_feedback_retries(&failed));
            retries
        };
        self.spawn_effects(retries);
    }

    fn guard_reload_listing(&self, msg: Msg) -> Msg {
        let Msg::RepoLoaded(Ok((repo, mut entries))) = msg else {
            return msg;
        };
        let mut state = self.state.borrow_mut();
        if !state.retains_repo_root(&repo.root) {
            return Msg::RepoLoaded(Ok((repo, entries)));
        }
        state.retain_compositions(&mut entries, |workspace| {
            self.protects_workspace(&repo.root, workspace)
        });
        Msg::RepoLoaded(Ok((repo, entries)))
    }

    pub(super) fn protects_workspace(&self, root: &Path, workspace: &Workspace) -> bool {
        let key = workspace_identity(root, workspace);
        self.composing.get().field(&key).and_then(as_bool) == Some(true)
            || lock(&self.review_writes)
                .get(&(root.to_path_buf(), workspace.name.clone()))
                .is_some_and(|write| *lock(&write.status) != WriteStatus::Saved)
    }

    fn enqueue_save(&self, effect: Effect) -> bool {
        if self.shutting_down.get() {
            return false;
        }
        let mut slot = self.saver.borrow_mut();
        let worker = slot.get_or_insert_with(|| self.start_saver());
        // Each write replaces a full review. An older success must never acknowledge
        // a newer edit, including one made while another project was loading.
        let mut writes = lock(&self.review_writes);
        let review = match &effect {
            Effect::SaveReview {
                repo, workspace, ..
            } => Some((
                repo,
                workspace,
                (!self.state.borrow().retains_repo_root(&repo.root)).then(|| effect.clone()),
            )),
            Effect::SaveGuideRequest {
                repo, workspace, ..
            } => Some((repo, workspace, Some(effect.clone()))),
            _ => None,
        };
        let review_write = review.is_some();
        let write_status = review.map(|(repo, workspace, retry)| {
            let key = (repo.root.clone(), workspace.clone());
            let status = Arc::new(Mutex::new(WriteStatus::Pending));
            writes.insert(
                key,
                TrackedReviewWrite {
                    status: Arc::clone(&status),
                    retry,
                },
            );
            status
        });
        let write_status = write_status.or_else(|| self.track_settings_write(&effect));
        let sent = worker
            .sender
            .send(WorkerJob::Effect(
                self.ports.borrow().clone(),
                Box::new(effect),
                write_status.clone(),
            ))
            .is_ok();
        if !sent && let Some(status) = write_status {
            *lock(&status) = WriteStatus::Failed;
        } else if sent && review_write {
            self.feedback_seq.fetch_add(1, Ordering::SeqCst);
        }
        sent
    }

    fn save_barrier(&self) -> Option<mpsc::Receiver<()>> {
        let slot = self.saver.borrow();
        let worker = slot.as_ref()?;
        let (done_tx, done_rx) = mpsc::channel();
        worker
            .sender
            .send(WorkerJob::Barrier(done_tx))
            .is_ok()
            .then_some(done_rx)
    }

    fn start_saver(&self) -> SaveWorker {
        let (sender, receiver) = mpsc::channel::<WorkerJob>();
        let results = self.results.clone();
        let thread = std::thread::spawn(move || {
            let mut buffer = VecDeque::new();
            loop {
                let job = if let Some(job) = buffer.pop_front() {
                    job
                } else {
                    match receiver.recv() {
                        Ok(job) => job,
                        Err(_) => return,
                    }
                };
                match job {
                    WorkerJob::Effect(ports, mut effect, status) => {
                        let mut statuses = vec![status];
                        if let Effect::SaveReview {
                            repo,
                            workspace,
                            review,
                        } = effect.as_mut()
                        {
                            loop {
                                let Some(next) =
                                    buffer.pop_front().or_else(|| receiver.try_recv().ok())
                                else {
                                    break;
                                };
                                match next {
                                    WorkerJob::Effect(next_ports, next_effect, next_status) => {
                                        if let Effect::SaveReview {
                                            repo: next_repo,
                                            workspace: next_workspace,
                                            review: next_review,
                                        } = *next_effect
                                        {
                                            if next_repo.root == repo.root
                                                && next_workspace == *workspace
                                            {
                                                *review = next_review;
                                                statuses.push(next_status);
                                                continue;
                                            }
                                            buffer.push_back(WorkerJob::Effect(
                                                next_ports,
                                                Box::new(Effect::SaveReview {
                                                    repo: next_repo,
                                                    workspace: next_workspace,
                                                    review: next_review,
                                                }),
                                                next_status,
                                            ));
                                        } else {
                                            buffer.push_back(WorkerJob::Effect(
                                                next_ports,
                                                next_effect,
                                                next_status,
                                            ));
                                        }
                                        break;
                                    }
                                    other => {
                                        buffer.push_back(other);
                                        break;
                                    }
                                }
                            }
                        }
                        let msg = run_effect(&ports, *effect);
                        let rules_saved =
                            matches!(msg, Msg::RepoGuideRulesSaved { result: Ok(()), .. });
                        let saved = rules_saved
                            || matches!(msg, Msg::Saved(Ok(())) | Msg::ConfigWritten(Ok(())));
                        for status in statuses.into_iter().flatten() {
                            *lock(&status) = if saved {
                                WriteStatus::Saved
                            } else {
                                WriteStatus::Failed
                            };
                        }
                        if !saved || rules_saved {
                            results.push(Reply::Msg(msg));
                        }
                    }
                    WorkerJob::Barrier(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
        SaveWorker { sender, thread }
    }

    fn begin_shutdown(&self) -> Option<SaveWorker> {
        if self.shutting_down.get() {
            return None;
        }
        self.drain_deliveries();
        self.shutting_down.set(true);
        self.names.searches.stop();
        self.names.searches.clear_trees();
        self.delivery_waiters.borrow_mut().clear();
        self.stats_fanout.borrow_mut().pending.clear();
        self.saver.borrow_mut().take()
    }

    pub(crate) fn shutdown(&self) {
        if let Some(worker) = self.begin_shutdown() {
            worker.finish();
        }
    }
}

impl SaveWorker {
    fn finish(self) {
        let SaveWorker { sender, thread } = self;
        drop(sender);
        let _ = thread.join();
    }
}

struct QueuedSyntax {
    key: FileKey,
    diff: Arc<Diff>,
    file_index: usize,
    expanded: Option<ExpandedFile>,
    generation: u64,
}

struct SyntaxCompletion {
    key: FileKey,
    generation: u64,
    job: u64,
    highlighted: HighlightedFile,
}

struct QueuedFileSyntax {
    key: FileKey,
    source: Arc<FileContent>,
}

struct FileSyntaxCompletion {
    key: FileKey,
    job: u64,
    highlighted: HighlightedFile,
}

enum Reply {
    Msg(Msg),
    UpdateBuildFinished(bool),
    GuideImages,
    Markdown(markdown::Finished),
    Stats {
        owner: StatsOwner,
        msg: Msg,
    },
    Overview {
        ticket: u64,
        msg: Msg,
        vcs: Arc<dyn Vcs>,
    },
    Repo {
        generation: u64,
        msg: Msg,
        cwd: PathBuf,
        write_seq: u64,
    },
    Project {
        generation: u64,
        ports: Arc<Ports>,
        msg: Msg,
        reply: ProjectReply,
        cwd: PathBuf,
        write_seq: u64,
    },
    ReloadReady {
        generation: u64,
        ports: Arc<Ports>,
        cwd: PathBuf,
    },
    ProjectReady {
        generation: u64,
        ports: Arc<Ports>,
        cwd: PathBuf,
        reply: ProjectReply,
    },
    FeedbackReady(u64),
    FeedbackCloseReady,
    Syntax(SyntaxCompletion),
    FileSyntax(FileSyntaxCompletion),
}

fn is_save(effect: &Effect) -> bool {
    matches!(
        effect,
        Effect::SaveSettings(_)
            | Effect::AddProject(_)
            | Effect::RemoveProject(_)
            | Effect::SeedProjects(_)
            | Effect::SaveReview { .. }
            | Effect::SaveGuideRequest { .. }
            | Effect::SaveGuideRules { .. }
    )
}

fn find_marks_value(marks: &[FindMark]) -> Value {
    if marks.is_empty() {
        return Value::Nil;
    }
    Value::List(
        marks
            .iter()
            .map(|mark| {
                Value::record([
                    ("start", Value::Num(mark.start as f64)),
                    ("finish", Value::Num(mark.end as f64)),
                    ("current", Value::Bool(mark.current)),
                ])
            })
            .collect(),
    )
}

fn row_file(row: &Row) -> usize {
    match row {
        Row::FileHeader { file }
        | Row::Tail { file }
        | Row::Test { file, .. }
        | Row::TestHeader { file, .. }
        | Row::HunkHeader { file, .. }
        | Row::TestGap { file, .. }
        | Row::SeenGap { file, .. }
        | Row::Fold { file, .. }
        | Row::Line { file, .. }
        | Row::SplitLine { file, .. }
        | Row::Note { file, .. } => *file,
    }
}

fn parse_project_workspace(kind: &str, value: &Value) -> Option<Msg> {
    let project = PathBuf::from(as_text(value.field("project")?)?);
    let workspace = as_text(value.field("workspace")?)?.to_string();
    match kind {
        "open_project_workspace" => Some(Msg::OpenProjectWorkspace { project, workspace }),
        "toggle_stack" => Some(Msg::ToggleStack { project, workspace }),
        "toggle_levels" => Some(Msg::ToggleLevels { project, workspace }),
        "open_level" => Some(Msg::OpenBookmarkLevel {
            project,
            workspace,
            commit: CommitId::new(as_text(value.field("commit")?)?),
        }),
        "toggle_project_reviewed" => Some(Msg::ToggleProjectReviewed { project, workspace }),
        "toggle_project_hidden" => Some(Msg::ToggleProjectHidden { project, workspace }),
        "open_in" => {
            let app = match as_text(value.field("app")?)? {
                "editor" => LaunchApp::Editor,
                "terminal" => LaunchApp::Terminal,
                _ => return None,
            };
            Some(Msg::OpenIn {
                project,
                workspace,
                app,
            })
        }
        _ => None,
    }
}

fn parse_dispatch(arg: &Value, state: &AppState) -> Option<Msg> {
    let kind = as_text(arg.field("kind")?)?;
    let value = arg.field("value");
    match kind {
        "list_revisions" => Some(Msg::ListRevisions),
        "close_pull_request" => Some(Msg::ClosePullRequest),
        "select_comparison" => {
            let value = value?;
            let comparison = match as_text(value.field("kind")?)? {
                "task" => Comparison::Task,
                "since_review" => {
                    let name = &state.open.as_ref()?.name;
                    reviu_core::app::state::since_comparison(state, name)?.choice()
                }
                "range" => Comparison::Range {
                    base: CommitId::new(as_text(value.field("base")?)?),
                    head: match value.field("head") {
                        None | Some(Value::Nil) => None,
                        Some(id) => Some(CommitId::new(as_text(id)?)),
                    },
                },
                _ => return None,
            };
            Some(Msg::SelectComparison(comparison))
        }
        "open_workspace" => Some(Msg::OpenWorkspace(as_text(value?)?.to_string())),
        "forget_project" => Some(Msg::ForgetProject(PathBuf::from(as_text(value?)?))),
        "toggle_project" => Some(Msg::ToggleProject(PathBuf::from(as_text(value?)?))),
        "toggle_empty" => Some(Msg::ToggleEmpty(PathBuf::from(as_text(value?)?))),
        "open_project_workspace"
        | "toggle_project_reviewed"
        | "toggle_project_hidden"
        | "open_in"
        | "toggle_stack"
        | "toggle_levels"
        | "open_level" => parse_project_workspace(kind, value?),
        "go_home" => Some(Msg::GoHome),
        "reload" => Some(Msg::Reload),
        "set_theme" => Some(Msg::SetTheme(parse_theme(as_text(value?)?)?)),
        "set_tab" => Some(Msg::SetTab(parse_tab(as_text(value?)?)?)),
        "set_compact_headers" => Some(Msg::SetCompactHeaders(as_bool(value?)?)),
        "set_wrap_code" => Some(Msg::SetWrapCode(as_bool(value?)?)),
        "set_markdown_view" => Some(Msg::SetMarkdownView(MarkdownView::parse(as_text(value?)?)?)),
        "set_strip_test_indent" => Some(Msg::SetStripTestIndent(as_bool(value?)?)),
        "set_guide_rail_open" => Some(Msg::SetGuideRailOpen(as_bool(value?)?)),
        "set_comments_panel_width" => {
            let width = u32::try_from(as_index(value?)?).ok()?;
            Some(Msg::SetCommentsPanelWidth((width > 0).then_some(width)))
        }
        "set_sidebar_width" => {
            let width = u32::try_from(as_index(value?)?).ok()?;
            Some(Msg::SetSidebarWidth((width > 0).then_some(width)))
        }
        "set_files_width" => {
            let width = u32::try_from(as_index(value?)?).ok()?;
            Some(Msg::SetFilesWidth((width > 0).then_some(width)))
        }
        "set_apart" => Some(Msg::SetApart(as_bool(value?)?)),
        "set_simplified_tests" => Some(Msg::SetSimplifiedTests(as_bool(value?)?)),
        "set_test_body" => Some(Msg::SetTestBody(TestBody::parse(as_text(value?)?)?)),
        "set_file_hidden" => {
            let value = value?;
            let kind = match as_text(value.field("kind")?)? {
                "generated" => FileKind::Generated,
                "lockfiles" => FileKind::Lockfile,
                "vendored" => FileKind::Vendored,
                "agent_config" => FileKind::AgentConfig,
                "tests" => FileKind::Test,
                _ => return None,
            };
            Some(Msg::SetFileHidden {
                kind,
                hidden: as_bool(value.field("hidden")?)?,
            })
        }
        "set_hide_empty" => Some(Msg::SetHideEmpty(as_bool(value?)?)),
        "set_guide_rules" => Some(Msg::SetGuideRules(as_text(value?)?.to_string())),
        "save_guide_rules" => Some(Msg::SaveGuideRules),
        "set_repo_guide_rules" => Some(Msg::SetRepoGuideRules(as_text(value?)?.to_string())),
        "save_repo_guide_rules" => Some(Msg::SaveRepoGuideRules),
        "set_large_diff_lines" => {
            let lines = u32::try_from(as_u64(value?)?).ok()?;
            Some(Msg::SetLargeDiffLines(lines))
        }
        "set_guide_days" => {
            let days = u32::try_from(as_u64(value?)?).ok()?;
            Some(Msg::SetGuideDays(days))
        }
        "toggle_displayed_review" => Some(Msg::ToggleDisplayedReview),
        "set_reviewed" => {
            let value = value?;
            Some(Msg::SetReviewed {
                workspace: as_text(value.field("workspace")?)?.to_string(),
                reviewed: as_bool(value.field("reviewed")?)?,
            })
        }
        "set_hidden" => {
            let value = value?;
            Some(Msg::SetHidden {
                workspace: as_text(value.field("workspace")?)?.to_string(),
                hidden: as_bool(value.field("hidden")?)?,
            })
        }
        "show_hidden" => Some(Msg::ShowHidden(as_bool(value?)?)),
        "dismiss_notice" => Some(Msg::DismissNotice),
        "project_action_started" => Some(Msg::ProjectActionStarted),
        "project_action_failed" => Some(Msg::ProjectActionFailed(as_text(value?)?.to_owned())),
        "undo_draft_delete" => Some(Msg::UndoDraftDelete(as_u64(value?)?)),
        "dismiss_draft_undo" => Some(Msg::DismissDraftUndo(as_u64(value?)?)),
        "toggle_layout" => Some(Msg::ToggleLayout),
        "palette_shortcut_handled" => Some(Msg::PaletteShortcutHandled(as_u64(value?)?)),
        "palette_open" => Some(Msg::Palette(PaletteMsg::Open)),
        "palette_close" => Some(Msg::Palette(PaletteMsg::Close)),
        "palette_query" => Some(Msg::Palette(PaletteMsg::Query(
            as_text(value?)?.to_string(),
        ))),
        "palette_move" => Some(Msg::Palette(PaletteMsg::Move(as_i32(value?)?))),
        "palette_confirm" => Some(Msg::Palette(PaletteMsg::Confirm)),
        "names_move" => Some(Msg::Names(Box::new(
            reviu_core::app::state::names::Message::Move(as_i32(value?)?),
        ))),
        "names_select" => Some(Msg::Names(Box::new(
            reviu_core::app::state::names::Message::Select(one_based_index(value?)?),
        ))),
        "names_show" => Some(Msg::Names(Box::new(
            reviu_core::app::state::names::Message::Show(match as_text(value?)? {
                "definition" => NameAsk::Definition,
                "uses" => NameAsk::Uses,
                _ => return None,
            }),
        ))),
        "names_expand" => Some(Msg::Names(Box::new(
            reviu_core::app::state::names::Message::Expand,
        ))),
        "names_go" => Some(Msg::GoToNameSite),
        "names_escape" => Some(Msg::Names(Box::new(
            reviu_core::app::state::names::Message::Escape,
        ))),
        "find_open" => Some(Msg::Find(FindMsg::Open)),
        "find_close" => Some(Msg::Find(FindMsg::Close)),
        "find_query" => Some(Msg::Find(FindMsg::Query(as_text(value?)?.to_string()))),
        "find_next" => Some(Msg::Find(FindMsg::Next)),
        "find_prev" => Some(Msg::Find(FindMsg::Prev)),
        "files_filter" => Some(Msg::Files(FilesMsg::Filter(as_text(value?)?.to_string()))),
        "files_toggle_dir" => {
            let path = as_text(value?)?;
            if path.is_empty() {
                return None;
            }
            Some(Msg::Files(FilesMsg::ToggleDir(RepoPath::new(path))))
        }
        "files_open" => {
            let path = as_text(value?)?;
            if path.is_empty() {
                return None;
            }
            Some(Msg::Files(FilesMsg::Open(RepoPath::new(path))))
        }
        "open_markdown_formatted" => {
            let path = as_text(value?)?;
            if path.is_empty() {
                return None;
            }
            Some(Msg::OpenMarkdownFormatted(RepoPath::new(path)))
        }
        "files_close" => {
            let path = as_text(value?)?;
            if path.is_empty() {
                return None;
            }
            Some(Msg::Files(FilesMsg::Close(RepoPath::new(path))))
        }
        "files_step" => Some(Msg::Files(FilesMsg::Step(as_i32(value?)?))),
        "files_blame" => {
            let path = as_text(value?)?;
            if path.is_empty() {
                return None;
            }
            Some(Msg::Files(FilesMsg::Blame(RepoPath::new(path))))
        }
        "toggle_seen" => Some(Msg::ToggleSeen(file_arg(state, value?)?)),
        "toggle_seen_view" => Some(Msg::ToggleSeenView(file_arg(state, value?)?)),
        "next_changed_file" => Some(Msg::NextChangedFile {
            from_row: row_arg(state, value?)?,
        }),
        "toggle_collapsed" => Some(Msg::ToggleCollapsed(file_arg(state, value?)?)),
        "show_large_file" => Some(Msg::ShowLargeFile(file_arg(state, value?)?)),
        "set_all_collapsed" => {
            let value = value?;
            Some(Msg::SetAllCollapsed {
                collapsed: as_bool(value.field("collapsed")?)?,
                from_row: value.field("row").and_then(|row| row_arg(state, row)),
            })
        }
        "set_layout" => Some(Msg::SetLayout(parse_layout(as_text(value?)?)?)),
        "scroll_applied" => Some(Msg::ScrollApplied(as_u64(value?)?)),
        "open_next_pending" => Some(Msg::OpenNextPending),
        "mark_completed_review" => Some(Msg::MarkCompletedReview),
        "open_completed_comments" => Some(Msg::OpenCompletedComments),
        "open_footer_workspace" => {
            let target = value?;
            Some(Msg::OpenFooterWorkspace {
                project: PathBuf::from(as_text(target.field("project")?)?),
                workspace: as_text(target.field("workspace")?)?.to_owned(),
            })
        }
        "next_change" => Some(Msg::NextChange {
            from_row: row_arg(state, value?)?,
        }),
        "prev_change" => Some(Msg::PrevChange {
            from_row: row_arg(state, value?)?,
        }),
        "next_file" => Some(Msg::NextFile {
            from_row: row_arg(state, value?)?,
        }),
        "prev_file" => Some(Msg::PrevFile {
            from_row: row_arg(state, value?)?,
        }),
        "set_filter" => Some(Msg::SetFilter(as_text(value?)?.to_string())),
        "toggle_dir" => {
            let path = as_text(value?)?;
            if path.is_empty() {
                return None;
            }
            Some(Msg::ToggleDir(RepoPath::new(path)))
        }
        "toggle_test" => Some(Msg::ToggleTest(row_arg(state, value?)?)),
        "sort_tests" => {
            use reviu_core::app::test_outline::TestSort;
            Some(Msg::SortTests(match as_text(value?)? {
                "title" => TestSort::Title,
                "status" => TestSort::Status,
                _ => return None,
            }))
        }
        "expand_context" => Some(Msg::ExpandContext(parse_fold_click(value?)?)),
        "expand_seen" => Some(Msg::ExpandSeen(parse_fold_click(value?)?)),
        "click_file" => Some(parse_click_file(state, value?)?),
        "mark_selected_seen" => Some(Msg::MarkSelectedSeen),
        "add_draft" => drafts::parse_add_draft(state, value?),
        "add_file_draft" => drafts::parse_add_file_draft(state, value?),
        "add_reply_draft" => drafts::parse_add_reply_draft(state, value?),
        "edit_draft" => drafts::parse_edit_draft(state, value?),
        "scroll_to_draft" => drafts::parse_scroll_to_draft(state, value?),
        "reveal_draft" => drafts::parse_reveal_draft(state, value?),
        "park_reply" => drafts::parse_park_reply(state, value?),
        "resolve_sent_comment" => drafts::parse_resolve_sent_comment(state, value?),
        "resolve_all_sent" => drafts::parse_resolve_all_sent(state, value?),
        "reveal_sent_comment" => drafts::parse_reveal_sent(state, value?),
        "reveal_move" => parse_reveal_move(state, value?),
        "scroll_to_composer" => drafts::parse_scroll_to_composer(state, value?),
        "set_line_composer_session" => drafts::parse_line_composer_session(state, value?),
        "set_composer_session" => {
            let session = match value {
                None | Some(Value::Nil) => None,
                Some(value) => {
                    let session = as_u64(value)?;
                    if session == 0 { None } else { Some(session) }
                }
            };
            Some(Msg::SetComposerSession { session })
        }
        "delete_draft" => drafts::parse_delete_draft(state, value?),
        "set_review_note" => drafts::parse_set_review_note(state, value?),
        "select_stop" => Some(Msg::SelectStop(as_text(value?)?.to_string())),
        "next_stop" => Some(Msg::NextStop),
        "prev_stop" => Some(Msg::PrevStop),
        "read_stop" => parse_read_stop(value?),
        "read_and_next" => Some(Msg::ReadAndNext),
        "request_guide" if as_text(value?)? == model::workspace_key(state) => {
            Some(Msg::RequestGuide)
        }
        "ignore_guide_notice" if as_text(value?)? == model::workspace_key(state) => {
            Some(Msg::IgnoreGuideNotice)
        }
        "add_guide_draft" => drafts::parse_add_guide_draft(state, value?),
        "theme_create" => parse_theme_create(value?),
        "theme_edit" => Some(Msg::Theme(ThemeMsg::Edit(theme_id_arg(value?)?))),
        "theme_rename" => Some(Msg::Theme(ThemeMsg::Rename(as_text(value?)?.to_string()))),
        "theme_set_token" => {
            let value = value?;
            Some(Msg::Theme(ThemeMsg::SetToken {
                token: as_text(value.field("token")?)?.to_string(),
                value: as_text(value.field("value")?)?.to_string(),
            }))
        }
        "theme_reset_token" => Some(Msg::Theme(ThemeMsg::ResetToken(
            as_text(value?)?.to_string(),
        ))),
        "theme_filter" => Some(Msg::Theme(ThemeMsg::Filter(as_text(value?)?.to_string()))),
        "theme_save" => Some(Msg::Theme(ThemeMsg::Save)),
        "theme_discard" => Some(Msg::Theme(ThemeMsg::Discard)),
        "theme_delete" => Some(Msg::Theme(ThemeMsg::Delete(theme_id_arg(value?)?))),
        "theme_assign" => parse_theme_assign(value?),
        "theme_use_default" => Some(Msg::Theme(ThemeMsg::UseDefault)),
        _ => feedback::parse(kind, value),
    }
}

fn parse_theme_create(value: &Value) -> Option<Msg> {
    let source = match as_text(value.field("source")?)? {
        "base" => ThemeSource::Base(parse_appearance(as_text(value.field("base")?)?)?),
        "included" => ThemeSource::Included(theme_id_arg(value.field("id")?)?),
        "custom" => ThemeSource::Custom(theme_id_arg(value.field("id")?)?),
        _ => return None,
    };
    Some(Msg::Theme(ThemeMsg::Create(source)))
}

fn parse_theme_assign(value: &Value) -> Option<Msg> {
    let appearance = parse_appearance(as_text(value.field("base")?)?)?;
    let theme = match value.field("id") {
        None | Some(Value::Nil) => None,
        Some(id) => Some(theme_id_arg(id)?),
    };
    Some(Msg::Theme(ThemeMsg::Assign { appearance, theme }))
}

fn parse_appearance(value: &str) -> Option<Appearance> {
    match value {
        "dark" => Some(Appearance::Dark),
        "light" => Some(Appearance::Light),
        _ => None,
    }
}

fn theme_id_arg(value: &Value) -> Option<ThemeId> {
    let text = as_text(value)?.trim();
    (!text.is_empty()).then(|| ThemeId::new(text))
}

fn guide_syntax(arg: &Value) -> Value {
    let Some(path) = arg.field("path").and_then(as_text) else {
        return Value::Nil;
    };
    let Some(Value::List(lines)) = arg.field("lines") else {
        return Value::Nil;
    };
    let mut strings = Vec::with_capacity(lines.len());
    for line in lines.iter() {
        let Some(text) = as_text(line) else {
            return Value::Nil;
        };
        strings.push(text);
    }
    let Some(start) = arg.field("start").and_then(as_index) else {
        return Value::Nil;
    };
    let Ok(start) = u32::try_from(start) else {
        return Value::Nil;
    };
    if strings.is_empty() {
        return Value::List(Vec::new().into());
    }
    let source = strings.join("\n");
    let spans = syntax::highlight_snippet(path, &source, start);
    let rows: Vec<Value> = spans
        .iter()
        .map(|line| model::spans_value(Some(line)))
        .collect();
    Value::List(rows.into())
}

fn parse_read_stop(value: &Value) -> Option<Msg> {
    Some(Msg::ReadStop {
        id: as_text(value.field("id")?)?.to_string(),
        read: as_bool(value.field("read")?)?,
    })
}

fn parse_palette_click(state: &AppState, arg: &Value) -> Option<i32> {
    let index = as_index(arg.field("value")?)?;
    let palette = state.palette.as_ref()?;
    if index >= palette.items.len() {
        return None;
    }
    let delta = index as i64 - palette.selected as i64;
    i32::try_from(delta).ok()
}

fn parse_click_file(state: &AppState, value: &Value) -> Option<Msg> {
    Some(Msg::ClickFile {
        file: file_arg(state, value.field("file")?)?,
        shift: as_bool(value.field("shift")?)?,
        toggle: as_bool(value.field("toggle")?)?,
    })
}

fn file_arg(state: &AppState, value: &Value) -> Option<usize> {
    let file = as_index(value)?;
    let count = state.open.as_ref()?.displayed_diff()?.files.len();
    (file < count).then_some(file)
}

fn row_arg(state: &AppState, value: &Value) -> Option<usize> {
    let row = as_index(value)?;
    if row == 0 || row > view::row_count(state) {
        return None;
    }
    Some(row - 1)
}

fn parse_tab(value: &str) -> Option<Tab> {
    match value {
        "code" => Some(Tab::Code),
        "guide" => Some(Tab::Guide),
        "files" => Some(Tab::Files),
        _ => None,
    }
}

fn parse_layout(value: &str) -> Option<DiffLayout> {
    match value {
        "split" => Some(DiffLayout::Split),
        "unified" => Some(DiffLayout::Unified),
        _ => None,
    }
}

fn parse_fold_click(value: &Value) -> Option<reviu_core::app::state::FoldClick> {
    let row = one_based_index(value.field("row")?)?;
    let identity = value.field("identity")?;
    let path = as_text(identity.field("path")?).filter(|path| !path.is_empty())?;
    let side = match as_text(identity.field("side")?)? {
        "old" => Side::Old,
        "new" => Side::New,
        _ => return None,
    };
    let line = u32::try_from(as_u64(identity.field("line")?)?).ok()?;
    Some(reviu_core::app::state::FoldClick {
        row,
        identity: FoldId {
            path: RepoPath::new(path),
            side,
            line,
        },
    })
}

fn parse_move_position(value: &Value) -> Option<(RepoPath, Side, u32)> {
    let path = as_text(value.field("path")?).filter(|path| !path.is_empty())?;
    let side = match as_text(value.field("side")?)? {
        "old" => Side::Old,
        "new" => Side::New,
        _ => return None,
    };
    let line = u32::try_from(as_u64(value.field("line")?)?).ok()?;
    Some((RepoPath::new(path), side, line))
}

fn parse_reveal_move(state: &AppState, value: &Value) -> Option<Msg> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    let (path, side, line) = parse_move_position(value)?;
    Some(Msg::RevealMove {
        workspace: name.clone(),
        path,
        side,
        line,
        destination: parse_move_position(value.field("destination")?)?,
    })
}

fn parse_theme(value: &str) -> Option<ThemeChoice> {
    match value {
        "light" => Some(ThemeChoice::Light),
        "dark" => Some(ThemeChoice::Dark),
        "system" => Some(ThemeChoice::System),
        _ => None,
    }
}

fn shortcut_action(value: &Value) -> Option<&'static str> {
    use reviu_core::app::shortcuts::{Key, Surface, resolve};

    let surface = match as_text(value.field("surface")?)? {
        "workspace" => Surface::Workspace,
        "code" => Surface::Code,
        "code_tree" => Surface::CodeTree,
        "guide" => Surface::Guide,
        "files" => Surface::Files,
        "file_tree" => Surface::FileTree,
        "file_viewer" => Surface::FileViewer,
        _ => return None,
    };
    let flag = |name| value.field(name).and_then(as_bool).unwrap_or_default();
    resolve(
        surface,
        Key {
            key: as_text(value.field("key")?)?,
            shift: flag("shift"),
            repeat: flag("repeat"),
            editing: flag("editing"),
            modified: flag("modified"),
        },
    )
}

fn as_text(value: &Value) -> Option<&str> {
    match value {
        Value::Str(text) => Some(text.as_ref()),
        _ => None,
    }
}

fn as_bool(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        _ => None,
    }
}

fn as_index(value: &Value) -> Option<usize> {
    match value {
        Value::Num(number)
            if number.is_finite()
                && number.fract() == 0.0
                && *number >= 0.0
                && *number <= usize::MAX as f64 =>
        {
            Some(*number as usize)
        }
        _ => None,
    }
}

fn as_i32(value: &Value) -> Option<i32> {
    match value {
        Value::Num(number)
            if number.is_finite()
                && number.fract() == 0.0
                && *number >= f64::from(i32::MIN)
                && *number <= f64::from(i32::MAX) =>
        {
            Some(*number as i32)
        }
        _ => None,
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

fn as_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Num(number)
            if number.is_finite()
                && number.fract() == 0.0
                && *number >= 0.0
                && *number <= u64::MAX as f64 =>
        {
            Some(*number as u64)
        }
        _ => None,
    }
}

fn one_based_index(value: &Value) -> Option<usize> {
    as_index(value)?.checked_sub(1)
}

fn extend_repaired_review_saves(
    state: &AppState,
    mut repaired: BTreeSet<String>,
    effects: &mut Vec<Effect>,
) {
    for effect in effects.iter() {
        if let Effect::SaveReview { workspace, .. } = effect {
            repaired.remove(workspace);
        }
    }
    effects.extend(state.failed_feedback_retries(&repaired));
}

fn feedback_write_state_of(writes: &ReviewWrites) -> (bool, bool) {
    let mut writes = lock(writes);
    writes.retain(|_, write| *lock(&write.status) != WriteStatus::Saved);
    let mut pending = false;
    let mut failed = false;
    for write in writes.values() {
        match *lock(&write.status) {
            WriteStatus::Pending => pending = true,
            WriteStatus::Failed => failed = true,
            WriteStatus::Saved => {}
        }
    }
    (pending, failed)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct QueueState<T> {
    items: VecDeque<T>,
    waker: Option<Waker>,
}

struct Queue<T> {
    state: Mutex<QueueState<T>>,
}

impl<T> Queue<T> {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(QueueState {
                items: VecDeque::new(),
                waker: None,
            }),
        })
    }

    fn lock(&self) -> MutexGuard<'_, QueueState<T>> {
        lock(&self.state)
    }

    fn push(&self, item: T) {
        let waker = {
            let mut state = self.lock();
            state.items.push_back(item);
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn try_pop(&self) -> Option<T> {
        self.lock().items.pop_front()
    }

    async fn recv(&self) -> T {
        std::future::poll_fn(|cx| {
            let mut state = self.lock();
            if let Some(item) = state.items.pop_front() {
                return Poll::Ready(item);
            }
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        })
        .await
    }
}

#[cfg(test)]
mod project_tests;
#[cfg(test)]
mod reload_tests;
#[cfg(test)]
mod shutdown_tests;
#[cfg(test)]
mod tests;
