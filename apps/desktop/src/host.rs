use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Poll, Waker};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use reviu_core::app::context::ExpandedFile;
use reviu_core::app::diff_rows::{DiffRows, Row};
use reviu_core::app::palette::PaletteMsg;
use reviu_core::app::state::{
    AppState, Comparison, DiffLayout, Effect, Msg, Ports, Route, Tab, ThemeChoice, run_effect,
    update,
};
use reviu_core::app::view;
use reviu_core::domain::diff::{Diff, LineKind};
use reviu_core::domain::workspace::{CommitId, RepoPath};
use reviu_core::ports::{PortError, ThreadInfo, Threads, Vcs};
use zgx::task::{LatestReceiver, LatestSender};
use zgx_script::{PathKey, ScriptHost, Shared, Value};

use crate::model;
use crate::performance::Performance;
use crate::syntax::{self, FileKey, HighlightedFile, RowSyntax, SyntaxCache};

pub(crate) const UNSAVED_FEEDBACK: &str = "unsaved feedback";
const DISPATCH_ACTION: &str = "app.dispatch";

mod drafts;
mod refresh;

pub(crate) struct NoThreads;

impl Threads for NoThreads {
    fn for_workspace(&self, _workspace_path: &Path) -> Result<Vec<ThreadInfo>, PortError> {
        Ok(Vec::new())
    }
}

pub(crate) fn install(
    host: &ScriptHost,
    ports: Ports,
    cwd: PathBuf,
    system_dark: impl Fn() -> bool + 'static,
) -> Rc<Desktop> {
    let desktop = Rc::new(Desktop {
        state: RefCell::new(AppState::new()),
        performance: Performance::new(host),
        diff_started: Cell::new(None),
        ports: RefCell::new(Arc::new(ports)),
        model: host.shared(model::MODEL_KEY, Value::Nil),
        model_publisher: RefCell::new(model::Publisher::default()),
        composing: host.shared(
            "comments.composing",
            Value::record(std::iter::empty::<(&str, Value)>()),
        ),
        reading_anchors: RefCell::new(HashMap::new()),
        reading_rows: host.shared(
            "diff.row_by_workspace_key",
            Value::record(std::iter::empty::<(&str, Value)>()),
        ),
        cwd,
        system_dark: Box::new(system_dark),
        results: Queue::new(),
        stats_fanout: RefCell::new(StatsFanout::default()),
        repo_generation: Cell::new(0),
        project_generation: Cell::new(0),
        saver: RefCell::new(None),
        review_writes: RefCell::new(HashMap::new()),
        shutting_down: Cell::new(false),
        started: Cell::new(false),
        code_version: Cell::new(0),
        rows_version: Cell::new(0),
        code_presentation: RefCell::new(None),
        syntax: RefCell::new(SyntaxCache::default()),
        syntax_in_flight: RefCell::new(HashMap::new()),
        syntax_generation: Cell::new(0),
        syntax_open: RefCell::new(None),
        syntax_jobs: Cell::new(0),
        syntax_version: Cell::new(0),
        syntax_signal: host.shared(syntax::VERSION_KEY, Value::Num(0.)),
    });
    desktop.publish();
    let dispatch = desktop.clone();
    host.action(DISPATCH_ACTION, move |arg| dispatch.dispatch(arg));
    let rows = desktop.clone();
    host.function("diff.row", move |arg| rows.row(arg));
    host.function("draft.trim", |body| {
        Value::from(as_text(&body).unwrap_or_default().trim())
    });
    let targets = desktop.clone();
    host.function("diff.target", move |arg| drafts::target(&targets, arg));
    desktop
}

pub(crate) struct Desktop {
    pub(crate) performance: Performance,
    diff_started: Cell<Option<(u64, Instant)>>,
    state: RefCell<AppState>,
    ports: RefCell<Arc<Ports>>,
    model: Shared,
    model_publisher: RefCell<model::Publisher>,
    composing: Shared,
    reading_rows: Shared,
    reading_anchors: RefCell<HashMap<String, (RepoPath, usize)>>,
    cwd: PathBuf,
    system_dark: Box<dyn Fn() -> bool>,
    results: Arc<Queue<Reply>>,
    stats_fanout: RefCell<StatsFanout>,
    repo_generation: Cell<u64>,
    project_generation: Cell<u64>,
    saver: RefCell<Option<SaveWorker>>,
    review_writes: RefCell<HashMap<String, Arc<Mutex<ReviewWrite>>>>,
    shutting_down: Cell<bool>,
    started: Cell<bool>,
    code_version: Cell<u64>,
    rows_version: Cell<u64>,
    code_presentation: RefCell<Option<CodePresentation>>,
    syntax: RefCell<SyntaxCache>,
    syntax_in_flight: RefCell<HashMap<FileKey, (u64, u64)>>,
    syntax_generation: Cell<u64>,
    syntax_open: RefCell<Option<(String, Arc<DiffRows>)>>,
    syntax_jobs: Cell<u64>,
    syntax_version: Cell<u64>,
    syntax_signal: Shared,
}

struct CodePresentation {
    workspace: String,
    rows: Arc<DiffRows>,
    selected: BTreeSet<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReviewWrite {
    Pending,
    Saved,
    Failed,
}

enum WorkerJob {
    Effect(Box<Effect>, Option<Arc<Mutex<ReviewWrite>>>),
    Barrier(mpsc::Sender<()>),
}

struct SaveWorker {
    sender: mpsc::Sender<WorkerJob>,
    thread: JoinHandle<()>,
}

const STATS_FANOUT_WORKERS: usize = 2;

#[derive(Default)]
struct StatsFanout {
    pending: VecDeque<Effect>,
    active: usize,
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

    pub(crate) fn switch_project(&self, cwd: PathBuf) -> LatestReceiver<Result<bool, String>> {
        let vcs = crate::repository::vcs(&cwd);
        self.switch_project_with_vcs(cwd, vcs)
    }

    pub(crate) fn switch_project_with_vcs(
        &self,
        cwd: PathBuf,
        vcs: Arc<dyn Vcs>,
    ) -> LatestReceiver<Result<bool, String>> {
        let (sender, receiver) = zgx::task::latest::<Result<bool, String>>();
        self.retry_failed_feedback();
        let generation = self.project_generation.get().saturating_add(1);
        self.project_generation.set(generation);
        let current = self.ports.borrow().clone();
        let candidate = Arc::new(Ports {
            vcs,
            reviews: current.reviews.clone(),
            guides: current.guides.clone(),
            threads: current.threads.clone(),
            settings: current.settings.clone(),
        });
        let barrier = self.save_barrier();
        let results = self.results.clone();
        std::thread::spawn(move || {
            if let Some(done) = barrier {
                let _ = done.recv();
            }
            let msg = run_effect(&candidate, Effect::LoadRepo { cwd });
            results.push(Reply::Project {
                generation,
                ports: candidate,
                msg,
                reply: sender,
            });
        });
        receiver
    }

    pub(crate) async fn run(self: Rc<Self>) {
        loop {
            let reply = self.results.recv().await;
            self.apply_reply(reply);
        }
    }

    fn apply_reply(&self, reply: Reply) {
        match reply {
            Reply::Msg(msg) => {
                if matches!(&msg, Msg::StatsLoaded { .. }) {
                    self.stats_fanout.borrow_mut().active -= 1;
                }
                self.apply(msg);
            }
            Reply::Repo { generation, msg } => {
                if generation == self.repo_generation.get() && !self.cancel_unsafe_reload() {
                    self.apply(msg);
                }
            }
            Reply::Project {
                generation,
                ports,
                msg,
                reply,
            } => {
                if generation == self.project_generation.get() && !self.shutting_down.get() {
                    self.finish_project(ports, msg, reply);
                } else {
                    let _ = reply.send(Err("the project switch was superseded".to_string()));
                }
            }
            Reply::Syntax(completion) => self.complete_syntax(completion),
        }
    }

    fn finish_project(
        &self,
        ports: Arc<Ports>,
        msg: Msg,
        reply: LatestSender<Result<bool, String>>,
    ) {
        match msg {
            Msg::RepoLoaded(Ok((repo, workspaces))) => {
                let same_repo = self
                    .state
                    .borrow()
                    .repo
                    .ready()
                    .is_some_and(|current| current.root == repo.root);
                if same_repo {
                    // A linked Git worktree and a colocated jj workspace can share a root.
                    // Keep the adapter that produced the retained workspace list.
                    self.apply(Msg::GoHome);
                } else {
                    if self.has_unsaved_feedback() {
                        let _ = reply.send(Err(UNSAVED_FEEDBACK.into()));
                        return;
                    }
                    self.ports.replace(ports);
                    self.repo_generation
                        .set(self.repo_generation.get().saturating_add(1));
                    let cleared = self.state.borrow_mut().clear_stale_project_notice();
                    if cleared {
                        self.publish();
                    }
                    self.apply(Msg::RepoLoaded(Ok((repo, workspaces))));
                }
                let _ = reply.send(Ok(true));
            }
            Msg::RepoLoaded(Err(error)) => {
                let _ = reply.send(Err(error));
            }
            _ => {
                let _ = reply.send(Err("unexpected project load result".to_string()));
            }
        }
    }

    fn dispatch(&self, arg: Value) {
        if arg.field("kind").and_then(as_text) == Some("palette_click") {
            self.click_palette_item(&arg);
            return;
        }
        let msg = {
            let state = self.state.borrow();
            parse_dispatch(&arg, &state)
        };
        if let Some(msg) = msg {
            self.apply(msg);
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
        self.apply(Msg::Palette(PaletteMsg::Move(delta)));
        self.apply(Msg::Palette(PaletteMsg::Confirm));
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
        let syntax = self.row_syntax(&state, row);
        view::row_view_of(&state, row).map_or(Value::Nil, |view| {
            model::row_view_value(&view, syntax.as_ref(), index + 1)
        })
    }

    fn row_syntax(&self, state: &AppState, row: Row) -> Option<RowSyntax> {
        let open = state.open.as_ref()?;
        let diff = open.diff.ready()?;
        let file = match row {
            Row::Line { file, .. } | Row::SplitLine { file, .. } => file,
            _ => return None,
        };
        let HighlightedFile::Highlighted(highlight) =
            self.highlight_for(diff, file, open.rows.expanded.get(&file))?
        else {
            return Some(RowSyntax::default());
        };
        match row {
            Row::Line { file, hunk, line } => {
                let file = open.rows.file(diff, file)?;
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
            | Row::HunkHeader { .. }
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
            if in_flight.contains_key(&key) || in_flight.len() >= MAX_IN_FLIGHT {
                return;
            }
        }
        let job = self.syntax_jobs.get().saturating_add(1);
        self.syntax_jobs.set(job);
        self.syntax_in_flight
            .borrow_mut()
            .insert(key.clone(), (job, generation));
        let results = self.results.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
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
                elapsed: started.elapsed(),
            }));
        });
    }

    fn complete_syntax(&self, completion: SyntaxCompletion) {
        {
            let mut in_flight = self.syntax_in_flight.borrow_mut();
            if in_flight.get(&completion.key) != Some(&(completion.job, completion.generation)) {
                return;
            }
            in_flight.remove(&completion.key);
        }
        if matches!(self.state.borrow().route, Route::Workspace { .. }) {
            self.performance.record_syntax(completion.elapsed);
        }
        self.syntax
            .borrow_mut()
            .insert(completion.key, completion.highlighted);
        let version = self.syntax_version.get().saturating_add(1);
        self.syntax_version.set(version);
        let _ = self.syntax_signal.set(Value::Num(version as f64));
    }

    fn sync_code_version(&self, state: &AppState) {
        let mut previous = self.code_presentation.borrow_mut();
        let rows_changed = match (previous.as_ref(), state.open.as_ref()) {
            (None, None) => return,
            (Some(last), Some(open))
                if last.workspace == open.name && Arc::ptr_eq(&last.rows, &open.rows) =>
            {
                if last.selected == open.selected {
                    return;
                }
                false
            }
            _ => true,
        };
        let version = self.code_version.get().saturating_add(1);
        self.code_version.set(version);
        if rows_changed {
            self.rows_version.set(version);
        }
        *previous = state.open.as_ref().map(|open| CodePresentation {
            workspace: open.name.clone(),
            rows: open.rows.clone(),
            selected: open.selected.clone(),
        });
    }

    fn apply(&self, msg: Msg) {
        if let Msg::DiffLoaded { request, result } = &msg
            && let Some((started_request, started)) = self.diff_started.get()
            && started_request == *request
        {
            self.diff_started.set(None);
            let state = self.state.borrow();
            if let (Ok(diff), Some(open)) = (result, &state.open)
                && open.request == *request
                && matches!(state.route, Route::Workspace { .. })
            {
                if open
                    .pending_comparison
                    .as_ref()
                    .is_some_and(|choice| choice != &open.comparison)
                    || open.diff.ready().is_none_or(|old| old.range != diff.range)
                {
                    self.performance.reset();
                }
                self.performance.record_diff(started.elapsed());
            }
        }
        let expanding = matches!(msg, Msg::ContextLoaded { result: Ok(_), .. });
        let feedback_edit = matches!(
            msg,
            Msg::AddDraft { .. }
                | Msg::AddFileDraft { .. }
                | Msg::EditDraft { .. }
                | Msg::DeleteDraft { .. }
                | Msg::SetReviewNote { .. }
                | Msg::ClearGuideResponse { .. }
        );
        if matches!(&msg, Msg::RepoLoaded(_)) {
            self.stats_fanout.borrow_mut().pending.clear();
        }
        let effects = {
            let mut state = self.state.borrow_mut();
            let previous = state.route.clone();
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
            let refreshed = matches!(&msg, Msg::DiffLoaded {request,result:Ok(_)}
                if state.open.as_ref().is_some_and(|open| open.request == *request && open.pending_comparison.is_none()));
            let effects = update(&mut state, msg);
            if let Some((key, anchor)) = task
                && (refreshed || key != model::reading_key(&state))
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
            if workspace_changed {
                self.performance.reset();
                self.diff_started.set(None);
            }
            if expanding {
                self.remap_reading_row(&state);
            }
            effects
        };
        self.publish();
        self.spawn_effects(effects, feedback_edit);
    }

    fn remap_reading_row(&self, state: &AppState) {
        let previous = self.code_presentation.borrow();
        let (Some(before), Some(open)) = (previous.as_ref(), state.open.as_ref()) else {
            return;
        };
        if before.workspace != open.name || Arc::ptr_eq(&before.rows, &open.rows) {
            return;
        }
        let key = model::reading_key(state);
        let positions = self.reading_rows.get();
        let Some(row) = positions.field(&key).and_then(one_based_index) else {
            return;
        };
        let Some(diff) = open.diff.ready() else {
            return;
        };
        if let Some(next) = open.rows.row_after_context(&before.rows, diff, row)
            && next != row
            && let Ok(updated) = positions.set_path(
                &[PathKey::Key(key.as_str().into())],
                Value::Num((next + 1) as f64),
            )
        {
            self.reading_rows.set(updated);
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
        }
    }

    fn publish(&self) {
        let system_dark = (self.system_dark)();
        let value = {
            let state = self.state.borrow();
            self.sync_code_version(&state);
            self.sync_syntax_generation(&state);
            self.model_publisher.borrow_mut().publish(
                &state,
                system_dark,
                self.code_version.get(),
                self.rows_version.get(),
            )
        };
        if let Some(value) = value {
            let _ = self.model.set(value);
            self.model
                .with_untracked(|published| self.model_publisher.borrow_mut().adopt(published));
        }
    }

    fn spawn_effects(&self, effects: Vec<Effect>, feedback_edit: bool) {
        for effect in effects {
            if let Effect::LoadDiff { request, .. } | Effect::LoadComparison { request, .. } =
                &effect
            {
                self.diff_started.set(Some((*request, Instant::now())));
            }
            if is_save(&effect) {
                if !self.enqueue_save(effect, feedback_edit) {
                    self.results.push(Reply::Msg(Msg::Saved(Err(
                        "the save worker is not running".to_string(),
                    ))));
                }
                continue;
            }
            if matches!(&effect, Effect::LoadStats { .. }) {
                self.stats_fanout.borrow_mut().pending.push_back(effect);
                continue;
            }
            let ports = self.ports.borrow().clone();
            let results = self.results.clone();
            if matches!(&effect, Effect::LoadRepo { .. }) {
                let generation = self.repo_generation.get() + 1;
                self.repo_generation.set(generation);
                // A retry can succeed while the old review is being read. Checking
                // only at delivery would then accept the stale review.
                if self.cancel_unsafe_reload() {
                    continue;
                }
                let barrier = self.save_barrier();
                std::thread::spawn(move || {
                    if let Some(done) = barrier {
                        let _ = done.recv();
                    }
                    let msg = run_effect(&ports, effect);
                    results.push(Reply::Repo { generation, msg });
                });
                continue;
            }
            std::thread::spawn(move || {
                let msg = run_effect(&ports, effect);
                results.push(Reply::Msg(msg));
            });
        }
        self.pump_stats_fanout();
    }

    fn pump_stats_fanout(&self) {
        if self.shutting_down.get() {
            self.stats_fanout.borrow_mut().pending.clear();
            return;
        }
        while let Some(effect) = self.take_stats_job() {
            let ports = self.ports.borrow().clone();
            let results = self.results.clone();
            std::thread::spawn(move || {
                let msg = run_effect(&ports, effect);
                results.push(Reply::Msg(msg));
            });
        }
    }

    fn take_stats_job(&self) -> Option<Effect> {
        let mut fanout = self.stats_fanout.borrow_mut();
        if fanout.active >= STATS_FANOUT_WORKERS {
            return None;
        }
        while let Some(effect) = fanout.pending.pop_front() {
            // A foreground open or a new listing can supersede a queued read.
            if let Effect::LoadStats {
                workspace, request, ..
            } = &effect
                && self.state.borrow().needs_stats(&workspace.name, *request)
            {
                fanout.active += 1;
                return Some(effect);
            }
        }
        None
    }

    fn cancel_unsafe_reload(&self) -> bool {
        if !self.has_unsaved_feedback() {
            return false;
        }
        self.state.borrow_mut().cancel_reload_for_pending_feedback();
        self.publish();
        true
    }

    fn has_unsaved_feedback(&self) -> bool {
        let mut writes = self.review_writes.borrow_mut();
        writes.retain(|_, status| *lock(status) != ReviewWrite::Saved);
        !writes.is_empty()
    }

    fn retry_failed_feedback(&self) {
        let retries: Vec<_> = {
            let state = self.state.borrow();
            let Some(repo) = state.repo.ready() else {
                return;
            };
            let writes = self.review_writes.borrow();
            state
                .workspaces
                .iter()
                .filter_map(|entry| {
                    let workspace = &entry.workspace.name;
                    let status = writes.get(workspace)?;
                    (*lock(status) == ReviewWrite::Failed).then(|| Effect::SaveReview {
                        repo: repo.clone(),
                        workspace: workspace.clone(),
                        review: entry.review.clone(),
                    })
                })
                .collect()
        };
        self.spawn_effects(retries, true);
    }

    fn enqueue_save(&self, effect: Effect, feedback_edit: bool) -> bool {
        if self.shutting_down.get() {
            return false;
        }
        let mut slot = self.saver.borrow_mut();
        let worker = slot.get_or_insert_with(|| self.start_saver());
        // Each write replaces a full review. An older success must never acknowledge
        // a newer edit, including one made while another project was loading.
        let mut writes = self.review_writes.borrow_mut();
        let saved = match &effect {
            Effect::SaveReview { workspace, .. }
                if feedback_edit
                    || writes
                        .get(workspace)
                        .is_some_and(|status| *lock(status) != ReviewWrite::Saved) =>
            {
                let status = Arc::new(Mutex::new(ReviewWrite::Pending));
                writes.insert(workspace.clone(), Arc::clone(&status));
                Some(status)
            }
            _ => None,
        };
        let sent = worker
            .sender
            .send(WorkerJob::Effect(Box::new(effect), saved.clone()))
            .is_ok();
        if !sent && let Some(status) = saved {
            *lock(&status) = ReviewWrite::Failed;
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
        let ports = self.ports.borrow().clone();
        let results = self.results.clone();
        let thread = std::thread::spawn(move || {
            for job in receiver {
                match job {
                    WorkerJob::Effect(effect, status) => {
                        let msg = run_effect(&ports, *effect);
                        let saved = matches!(msg, Msg::Saved(Ok(())));
                        if let Some(status) = status {
                            *lock(&status) = if saved {
                                ReviewWrite::Saved
                            } else {
                                ReviewWrite::Failed
                            };
                        }
                        if !saved {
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

    pub(crate) fn shutdown(&self) {
        if self.shutting_down.replace(true) {
            return;
        }
        self.stats_fanout.borrow_mut().pending.clear();
        let worker = self.saver.borrow_mut().take();
        if let Some(SaveWorker { sender, thread }) = worker {
            drop(sender);
            let _ = thread.join();
        }
    }
}

struct SyntaxCompletion {
    key: FileKey,
    generation: u64,
    job: u64,
    highlighted: HighlightedFile,
    elapsed: Duration,
}

enum Reply {
    Msg(Msg),
    Repo {
        generation: u64,
        msg: Msg,
    },
    Project {
        generation: u64,
        ports: Arc<Ports>,
        msg: Msg,
        reply: LatestSender<Result<bool, String>>,
    },
    Syntax(SyntaxCompletion),
}

fn is_save(effect: &Effect) -> bool {
    matches!(effect, Effect::SaveSettings(_) | Effect::SaveReview { .. })
}

fn parse_dispatch(arg: &Value, state: &AppState) -> Option<Msg> {
    let kind = as_text(arg.field("kind")?)?;
    let value = arg.field("value");
    match kind {
        "list_revisions" => Some(Msg::ListRevisions),
        "select_comparison" => {
            let value = value?;
            let comparison = match as_text(value.field("kind")?)? {
                "task" => Comparison::Task,
                "since_review" => {
                    let name = &state.open.as_ref()?.name;
                    let entry = state
                        .workspaces
                        .iter()
                        .find(|entry| &entry.workspace.name == name)?;
                    Comparison::SinceReview {
                        base: entry.review.reviewed_at.clone()?,
                    }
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
        "go_home" => Some(Msg::GoHome),
        "reload" => Some(Msg::Reload),
        "set_theme" => Some(Msg::SetTheme(parse_theme(as_text(value?)?)?)),
        "set_tab" => Some(Msg::SetTab(parse_tab(as_text(value?)?)?)),
        "set_compact_headers" => Some(Msg::SetCompactHeaders(as_bool(value?)?)),
        "set_hide_generated" => Some(Msg::SetHideGenerated(as_bool(value?)?)),
        "set_hide_lockfiles" => Some(Msg::SetHideLockfiles(as_bool(value?)?)),
        "set_hide_empty" => Some(Msg::SetHideEmpty(as_bool(value?)?)),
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
        "palette_open" => Some(Msg::Palette(PaletteMsg::Open)),
        "palette_close" => Some(Msg::Palette(PaletteMsg::Close)),
        "palette_query" => Some(Msg::Palette(PaletteMsg::Query(
            as_text(value?)?.to_string(),
        ))),
        "palette_move" => Some(Msg::Palette(PaletteMsg::Move(as_i32(value?)?))),
        "palette_confirm" => Some(Msg::Palette(PaletteMsg::Confirm)),
        "toggle_seen" => Some(Msg::ToggleSeen(file_arg(state, value?)?)),
        "toggle_collapsed" => Some(Msg::ToggleCollapsed(file_arg(state, value?)?)),
        "set_layout" => Some(Msg::SetLayout(parse_layout(as_text(value?)?)?)),
        "scroll_applied" => Some(Msg::ScrollApplied(as_u64(value?)?)),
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
        "expand_context" => Some(Msg::ExpandContext {
            row: row_arg(state, value?)?,
        }),
        "click_file" => Some(parse_click_file(state, value?)?),
        "mark_selected_seen" => Some(Msg::MarkSelectedSeen),
        "add_draft" => drafts::parse_add_draft(state, value?),
        "add_file_draft" => drafts::parse_add_file_draft(state, value?),
        "edit_draft" => drafts::parse_edit_draft(state, value?),
        "delete_draft" => drafts::parse_delete_draft(state, value?),
        "set_review_note" => drafts::parse_set_review_note(state, value?),
        "clear_guide_response" => drafts::parse_clear_guide_response(state, value?),
        _ => None,
    }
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
    let count = state.open.as_ref()?.diff.ready()?.files.len();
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

fn parse_theme(value: &str) -> Option<ThemeChoice> {
    match value {
        "light" => Some(ThemeChoice::Light),
        "dark" => Some(ThemeChoice::Dark),
        "system" => Some(ThemeChoice::System),
        _ => None,
    }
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
