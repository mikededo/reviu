use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use reviu_core::app::state::{Load, Msg, Ports};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::guide::Guide;
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::settings::Settings;
use reviu_core::domain::workspace::{ChangeId, CommitId, DiffRange, Repo, Revision, Workspace};
use reviu_core::ports::{
    ConfigStore, GuideStore, PortError, ReviewStore, SettingsStore, Snapshot, Threads, Vcs,
};
use zgx_script::ScriptHost;
use zgx_script::testing::TestApp;

use super::{Desktop, NoAnswers, NoPullRequests, NoThreads, install};

const FIXTURE: &str = r#"
local store = ui.shared("app.model", nil :: any)
local model = ui.computed(function(): any
	return store:get()
end)

local function dispatch(kind: string, value: any)
	ui.invoke("app.dispatch", { kind = kind, value = value })
end

local function home(): string
	local out = {}
	for _, card in model:get().home.cards do
		table.insert(out, card.repo .. "/" .. card.name .. ":" .. card.status)
	end
	return table.concat(out, ",")
end

return ui.column {
	w_full = true,
	h_full = true,
	items = "start",
	ui.row {
		ui.button { id = "open-a", "open", on_click = function() dispatch("open_workspace", "a") end },
		ui.button { id = "reload", "reload", on_click = function() dispatch("reload") end },
		ui.button { id = "review-on", "on", on_click = function() dispatch("set_reviewed", { workspace = "a", reviewed = true }) end },
		ui.button { id = "theme-dark", "dark", on_click = function() dispatch("set_theme", "dark") end },
		ui.button { id = "switch-from-home", "switch", on_click = function() ui.call("project.switch", "/work/other") end },
	},
	ui.text { id = "route", function() return model:get().route end },
	ui.text { id = "repo_state", function() return model:get().repo_state end },
	ui.text { id = "theme_choice", function() return model:get().theme_choice end },
	ui.text { id = "notice", function() return tostring(model:get().notice or "") end },
	ui.text { id = "workspace_key", function() return model:get().code.workspace_key end },
	ui.text { id = "home", home },
}
"#;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "reviu-project-tests-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn workspace(name: &str, head: &str) -> Workspace {
    workspace_at(name, head, &format!("/repo/{name}"))
}

fn workspace_at(name: &str, head: &str, path: &str) -> Workspace {
    Workspace {
        name: name.to_string(),
        path: PathBuf::from(path),
        head: Revision {
            commit: CommitId::new(head),
            change: ChangeId::new(format!("change-{name}")),
            description: format!("{name} description"),
        },
        is_default: false,
        kind: Default::default(),
        active_at: None,
    }
}

fn diff_of(path: &str, head: &str) -> Diff {
    let patch = format!(
        "diff --git a/{path} b/{path}\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/{path}\n\
@@ -0,0 +1 @@\n\
+x\n"
    );
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new(head),
        },
        files: parse_git_patch(&patch).expect("fixture patch parses"),
    }
}

struct ListingGate {
    entered: Mutex<mpsc::Sender<()>>,
    release: Mutex<mpsc::Receiver<()>>,
}

struct RecordingVcs {
    prefix: &'static str,
    repo: Repo,
    workspaces: Vec<Workspace>,
    events: Arc<Mutex<Vec<String>>>,
    fail_repo: AtomicBool,
    listing_gate: Mutex<Option<ListingGate>>,
    diff_gate: Mutex<Option<(ListingGate, Diff)>>,
}

impl RecordingVcs {
    fn new(
        prefix: &'static str,
        repo: Repo,
        workspaces: Vec<Workspace>,
        events: Arc<Mutex<Vec<String>>>,
    ) -> Self {
        Self {
            prefix,
            repo,
            workspaces,
            events,
            fail_repo: AtomicBool::new(false),
            listing_gate: Mutex::new(None),
            diff_gate: Mutex::new(None),
        }
    }

    fn fail_repo(&self, fail: bool) {
        self.fail_repo.store(fail, Ordering::SeqCst);
    }

    fn gate_next_listing(&self, entered: mpsc::Sender<()>, release: mpsc::Receiver<()>) {
        *self.listing_gate.lock().expect("listing gate lock") = Some(ListingGate {
            entered: Mutex::new(entered),
            release: Mutex::new(release),
        });
    }

    fn gate_next_diff(&self, head: &str) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered, started) = mpsc::channel();
        let (resume, release) = mpsc::channel();
        *self.diff_gate.lock().expect("diff gate lock") = Some((
            ListingGate {
                entered: Mutex::new(entered),
                release: Mutex::new(release),
            },
            diff_of("a.rs", head),
        ));
        (started, resume)
    }

    fn record(&self, event: String) {
        self.events
            .lock()
            .expect("events lock")
            .push(format!("{}:{event}", self.prefix));
    }
}

impl Vcs for RecordingVcs {
    fn repo(&self, cwd: &Path) -> Result<Repo, PortError> {
        self.record(format!("repo:{}", cwd.display()));
        if self.fail_repo.load(Ordering::SeqCst) {
            return Err(PortError::Io(std::io::Error::other("repo listing failed")));
        }
        Ok(self.repo.clone())
    }

    fn workspaces(&self, _repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        self.record("workspaces".to_string());
        let gate = self.listing_gate.lock().expect("listing gate lock").take();
        if let Some(gate) = gate {
            gate.entered
                .lock()
                .expect("listing gate entered")
                .send(())
                .expect("signal listing start");
            gate.release
                .lock()
                .expect("listing gate release")
                .recv()
                .expect("wait for listing release");
        }
        Ok(self.workspaces.clone())
    }

    fn diff(&self, _repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError> {
        self.record(format!("diff:{}:{snapshot:?}", ws.name));
        let gate = self.diff_gate.lock().expect("diff gate lock").take();
        if let Some((gate, diff)) = gate {
            gate.entered
                .lock()
                .expect("diff gate entered")
                .send(())
                .expect("signal diff start");
            gate.release
                .lock()
                .expect("diff gate release")
                .recv()
                .expect("wait for diff release");
            return Ok(diff);
        }
        Ok(diff_of("a.rs", ws.head.commit.as_str()))
    }
}

struct SaveGate {
    started: Mutex<mpsc::Sender<()>>,
    release: Mutex<mpsc::Receiver<()>>,
}

struct ReviewLoadGate {
    entered: Mutex<mpsc::Sender<()>>,
    release: Mutex<mpsc::Receiver<()>>,
}

struct FakeReviews {
    initial: WorkspaceReview,
    stored: Mutex<HashMap<(PathBuf, String), WorkspaceReview>>,
    events: Arc<Mutex<Vec<String>>>,
    saved: Mutex<Vec<(PathBuf, String, bool, String)>>,
    gate: Option<SaveGate>,
    first: AtomicBool,
    gate_skip: AtomicUsize,
    load_gate: Mutex<Option<ReviewLoadGate>>,
    fail_load: AtomicBool,
    fail_save: AtomicBool,
}

impl FakeReviews {
    fn new(load: WorkspaceReview, events: Arc<Mutex<Vec<String>>>, gate: Option<SaveGate>) -> Self {
        Self {
            initial: load,
            stored: Mutex::new(HashMap::new()),
            events,
            saved: Mutex::new(Vec::new()),
            gate,
            first: AtomicBool::new(true),
            gate_skip: AtomicUsize::new(0),
            load_gate: Mutex::new(None),
            fail_load: AtomicBool::new(false),
            fail_save: AtomicBool::new(false),
        }
    }

    fn skip_gated_saves(&self, count: usize) {
        self.gate_skip.store(count, Ordering::SeqCst);
    }

    fn gate_next_load(&self, entered: mpsc::Sender<()>, release: mpsc::Receiver<()>) {
        *self.load_gate.lock().expect("load gate lock") = Some(ReviewLoadGate {
            entered: Mutex::new(entered),
            release: Mutex::new(release),
        });
    }
}

impl ReviewStore for FakeReviews {
    fn load(&self, repo: &Repo, workspace: &str) -> Result<WorkspaceReview, PortError> {
        self.events
            .lock()
            .expect("events lock")
            .push(format!("review.load:{workspace}"));
        if self.fail_load.load(Ordering::SeqCst) {
            return Err(PortError::Io(std::io::Error::other("review load failed")));
        }
        let snapshot = self
            .stored
            .lock()
            .expect("stored lock")
            .get(&(repo.root.clone(), workspace.to_string()))
            .cloned()
            .unwrap_or_else(|| self.initial.clone());
        let gate = self.load_gate.lock().expect("load gate lock").take();
        if let Some(gate) = gate {
            gate.entered
                .lock()
                .expect("load gate entered")
                .send(())
                .expect("signal review load start");
            gate.release
                .lock()
                .expect("load gate release")
                .recv()
                .expect("wait for review load release");
        }
        Ok(snapshot)
    }

    fn save(
        &self,
        repo: &Repo,
        workspace: &str,
        review: &WorkspaceReview,
    ) -> Result<(), PortError> {
        if let Some(gate) = &self.gate
            && if self.gate_skip.load(Ordering::SeqCst) > 0 {
                self.gate_skip.fetch_sub(1, Ordering::SeqCst);
                false
            } else {
                self.first.swap(false, Ordering::SeqCst)
            }
        {
            gate.started
                .lock()
                .expect("started lock")
                .send(())
                .expect("signal save start");
            gate.release
                .lock()
                .expect("release lock")
                .recv()
                .expect("wait for save release");
        }
        if self.fail_save.load(Ordering::SeqCst) {
            self.events
                .lock()
                .expect("events lock")
                .push(format!("review.save.failed:{workspace}"));
            return Err(PortError::Io(std::io::Error::other("review save failed")));
        }
        self.stored
            .lock()
            .expect("stored lock")
            .insert((repo.root.clone(), workspace.to_string()), review.clone());
        self.saved.lock().expect("saved lock").push((
            repo.root.clone(),
            workspace.to_string(),
            review.reviewed_at.is_some(),
            review.note.clone(),
        ));
        self.events.lock().expect("events lock").push(format!(
            "review.save:{workspace}:{}",
            review.reviewed_at.is_some()
        ));
        Ok(())
    }
}

#[derive(Default)]
struct RecordingSettings {
    initial: Settings,
}

impl SettingsStore for RecordingSettings {
    fn load(&self) -> Result<Settings, PortError> {
        Ok(self.initial.clone())
    }

    fn save(&self, _settings: &Settings) -> Result<(), PortError> {
        Ok(())
    }

    fn guide_rules(&self, _repo: &Repo) -> Result<String, PortError> {
        Ok(String::new())
    }

    fn save_guide_rules(&self, _repo: &Repo, _rules: &str) -> Result<(), PortError> {
        Ok(())
    }
}

struct FakeGuides;

impl GuideStore for FakeGuides {
    fn load(&self, _repo: &Repo, _workspace: &str) -> Result<Option<Guide>, PortError> {
        Ok(None)
    }

    fn save(&self, _repo: &Repo, _workspace: &str, _guide: &Guide) -> Result<(), PortError> {
        Ok(())
    }

    fn images_dir(&self, _repo: &Repo, _workspace: &str) -> PathBuf {
        PathBuf::new()
    }

    fn settle(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _reviewed_head: Option<&reviu_core::domain::workspace::CommitId>,
        _days: u32,
        _verify: &dyn Fn(&reviu_core::domain::workspace::CommitId) -> Result<bool, PortError>,
    ) -> Result<bool, PortError> {
        Ok(false)
    }

    fn settle_gone(
        &self,
        _repo: &Repo,
        _live: &[String],
        _days: u32,
        _verify: &dyn Fn() -> Result<Vec<String>, PortError>,
    ) -> Result<(), PortError> {
        Ok(())
    }
}
fn mount(
    vcs: Arc<dyn Vcs>,
    reviews: Arc<FakeReviews>,
    settings: Arc<RecordingSettings>,
    cwd: &Path,
) -> (Rc<Desktop>, TestApp) {
    mount_with_config(
        vcs,
        reviews,
        settings,
        cwd,
        Arc::new(crate::project::MemoryConfig::default()),
    )
}

fn mount_with_config(
    vcs: Arc<dyn Vcs>,
    reviews: Arc<FakeReviews>,
    settings: Arc<RecordingSettings>,
    cwd: &Path,
    config: Arc<dyn ConfigStore>,
) -> (Rc<Desktop>, TestApp) {
    let slot: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::new(RefCell::new(None));
    let set = slot.clone();
    let ports = Ports {
        vcs,
        reviews: reviews as Arc<dyn ReviewStore>,
        guides: Arc::new(FakeGuides) as Arc<dyn GuideStore>,
        answers: Arc::new(NoAnswers),
        threads: Arc::new(NoThreads) as Arc<dyn Threads>,
        pull_requests: Arc::new(NoPullRequests),
        settings: settings as Arc<dyn SettingsStore>,
        config,
        launcher: Arc::new(crate::project::MacLauncher),
        vcs_for: Arc::new(crate::repository::PathVcs::default()),
    };
    let cwd = cwd.to_path_buf();
    let app = TestApp::new(move |runtime| {
        let host = ScriptHost::inline(runtime, "fixture", FIXTURE);
        let desktop = install(&host, runtime, ports, cwd, || false);
        crate::project::install_switch(&host, Rc::downgrade(&desktop));
        *set.borrow_mut() = Some(desktop);
        host
    });
    let desktop = slot.borrow().clone().expect("desktop installed");
    app.executor.borrow_mut().spawn(desktop.clone().run());
    desktop.start();
    app.frames(1);
    (desktop, app)
}

fn wait_text(app: &mut TestApp, id: &str, expected: &str) {
    let ok = app.wait_until(|app| app.text(id) == expected);
    assert!(ok, "`{id}` was {:?}, expected {expected:?}", app.text(id));
}

fn wait_contains(app: &mut TestApp, id: &str, needle: &str) {
    let ok = app.wait_until(|app| app.text(id).contains(needle));
    assert!(
        ok,
        "`{id}` was {:?}, expected to contain {needle:?}",
        app.text(id)
    );
}

fn wait_event_count(events: &Arc<Mutex<Vec<String>>>, event: &str, count: usize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let seen = events
            .lock()
            .expect("events lock")
            .iter()
            .filter(|entry| entry.as_str() == event)
            .count();
        if seen >= count {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "event {event:?} appeared {seen} times, expected {count}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn start_switch_with(
    app: &TestApp,
    desktop: &Rc<Desktop>,
    cwd: PathBuf,
    vcs: Arc<dyn Vcs>,
) -> Rc<RefCell<Option<Result<bool, String>>>> {
    let done = Rc::new(RefCell::new(None));
    let mut receiver = desktop.switch_project_with_vcs(cwd, vcs);
    let slot = done.clone();
    app.executor.borrow_mut().spawn(async move {
        *slot.borrow_mut() = Some(
            receiver
                .recv()
                .await
                .unwrap_or_else(|| Err("switch reply was lost".to_string())),
        );
    });
    done
}

fn wait_switch(
    app: &mut TestApp,
    done: &Rc<RefCell<Option<Result<bool, String>>>>,
) -> Result<bool, String> {
    let settled = app.wait_until(|_| done.borrow().is_some());
    assert!(settled, "project switch did not settle");
    done.borrow().clone().expect("switch result")
}

#[test]
fn a_failed_sidebar_switch_clears_the_intent_without_leaving_the_live_workspace() {
    let dir = TempDir::new();
    let target = dir.path.join("missing");
    let config = reviu_store::FileConfigStore::new(dir.path.join("config.toml"));
    config.add_project(&target).unwrap();
    let old_root = dir.path.join("live");
    let events = Arc::new(Mutex::new(Vec::new()));
    let old_vcs = Arc::new(RecordingVcs::new(
        "live",
        Repo {
            root: old_root.clone(),
            name: "live".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let reviews = Arc::new(FakeReviews::new(WorkspaceReview::default(), events, None));
    let (desktop, mut app) = mount_with_config(
        old_vcs,
        reviews,
        Arc::new(RecordingSettings::default()),
        &old_root,
        Arc::new(config),
    );
    wait_text(&mut app, "repo_state", "ready");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .projects
            .iter()
            .any(|slot| slot.path == target)
    }));
    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    desktop.dispatch(zgx_script::Value::record([
        ("kind", zgx_script::Value::from("open_project_workspace")),
        (
            "value",
            zgx_script::Value::record([
                ("project", zgx_script::Value::from(target.to_str().unwrap())),
                ("workspace", zgx_script::Value::from("a")),
            ]),
        ),
    ]));
    assert_eq!(
        desktop.state.borrow().pending_open,
        Some((target, "a".into()))
    );
    wait_text(&mut app, "notice", "No se pudo abrir el proyecto");
    let state = desktop.state.borrow();
    assert!(state.pending_open.is_none());
    assert_eq!(state.repo.ready().unwrap().root, old_root);
    assert!(
        matches!(state.route, reviu_core::app::state::Route::Workspace { ref name, .. } if name == "a")
    );
}

#[test]
fn sidebar_switch_is_dropped_while_home_is_opening_a_project() {
    // A level row's click switches projects as a workspace row's does.
    let row = |project: PathBuf| Msg::OpenProjectWorkspace {
        project,
        workspace: "sidebar".into(),
    };
    let level = |project: PathBuf| Msg::OpenBookmarkLevel {
        project,
        workspace: "sidebar".into(),
        commit: CommitId::new("level"),
    };
    for click in [row, level] {
        let dir = TempDir::new();
        let sidebar_root = dir.path.join("sidebar");
        let config = reviu_store::FileConfigStore::new(dir.path.join("config.toml"));
        config.add_project(&sidebar_root).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let root = PathBuf::from("/work/repo");
        let live_vcs = Arc::new(RecordingVcs::new(
            "live",
            Repo {
                root: root.clone(),
                name: "live".into(),
            },
            vec![workspace("a", "head")],
            events.clone(),
        ));
        let reviews = Arc::new(FakeReviews::new(
            WorkspaceReview::default(),
            events.clone(),
            None,
        ));
        let (desktop, mut app) =
            mount_with_config(live_vcs, reviews, Arc::default(), &root, Arc::new(config));
        assert!(app.wait_until(|_| {
            let state = desktop.state.borrow();
            state.repo.ready().is_some()
                && state.projects.iter().any(|slot| slot.path == sidebar_root)
        }));
        let home_root = PathBuf::from("/work/other");
        let home_vcs = Arc::new(RecordingVcs::new(
            "home",
            Repo {
                root: home_root.clone(),
                name: "home".into(),
            },
            vec![workspace("other", "home-head")],
            events,
        ));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        home_vcs.gate_next_listing(started_tx, release_rx);
        desktop
            .overview_reads
            .borrow_mut()
            .adapters
            .insert(home_root.clone(), home_vcs);
        app.click("switch-from-home");
        assert!(app.wait_until(|_| started_rx.try_recv().is_ok()));

        desktop.apply(click(sidebar_root));
        assert!(desktop.state.borrow().pending_open.is_none());
        wait_text(
            &mut app,
            "notice",
            "Espera a que termine de abrirse el proyecto",
        );
        release_tx.send(()).unwrap();
        assert!(app.wait_until(|_| {
            desktop
                .state
                .borrow()
                .repo
                .ready()
                .is_some_and(|repo| repo.root == home_root)
        }));
        wait_text(&mut app, "route", "home");
    }
}

#[test]
fn a_b_a_switch_drops_a_reply_from_the_previous_overview_of_b() {
    let dir = TempDir::new();
    let a = dir.path.join("a");
    let b = dir.path.join("b");
    let config = reviu_store::FileConfigStore::new(dir.path.join("config.toml"));
    config.add_project(&b).unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let a_vcs = Arc::new(RecordingVcs::new(
        "a",
        Repo {
            root: a.clone(),
            name: "a".into(),
        },
        vec![workspace("task", "a-head")],
        events.clone(),
    ));
    let b_vcs = Arc::new(RecordingVcs::new(
        "b",
        Repo {
            root: b.clone(),
            name: "b".into(),
        },
        vec![workspace("task", "b-head")],
        events.clone(),
    ));
    let reviews = Arc::new(FakeReviews::new(WorkspaceReview::default(), events, None));
    let (desktop, mut app) =
        mount_with_config(a_vcs.clone(), reviews, Arc::default(), &a, Arc::new(config));
    assert!(app.wait_until(|_| {
        let state = desktop.state.borrow();
        state.repo.ready().is_some()
            && state
                .projects
                .iter()
                .any(|slot| slot.path == b && matches!(slot.overview, Load::Failed(_)))
    }));

    desktop
        .overview_reads
        .borrow_mut()
        .adapters
        .insert(b.clone(), b_vcs.clone());
    let (old_started, old_resume) = b_vcs.gate_next_diff("old-b-overview");
    desktop.apply(Msg::Reload);
    assert!(app.wait_until(|_| old_started.try_recv().is_ok()));
    let (live_started, live_resume) = b_vcs.gate_next_diff("old-b-live");
    let to_b = start_switch_with(&app, &desktop, b.clone(), b_vcs.clone());
    assert_eq!(wait_switch(&mut app, &to_b), Ok(true));
    assert!(app.wait_until(|_| live_started.try_recv().is_ok()));

    let (fresh_started, fresh_resume) = b_vcs.gate_next_diff("fresh-b-overview");
    let to_a = start_switch_with(&app, &desktop, a.clone(), a_vcs);
    assert_eq!(wait_switch(&mut app, &to_a), Ok(true));
    let b_entry = || {
        let state = desktop.state.borrow();
        state
            .projects
            .iter()
            .find(|slot| slot.path == b)
            .unwrap()
            .overview
            .ready()
            .unwrap()
            .workspaces[0]
            .clone()
    };
    old_resume.send(()).unwrap();
    assert!(app.wait_until(|_| fresh_started.try_recv().is_ok()));
    assert!(
        b_entry().stats.is_loading(),
        "accepted the old B overview reply while waiting for the fresh one"
    );
    live_resume.send(()).unwrap();
    fresh_resume.send(()).unwrap();
    assert!(app.wait_until(|_| b_entry().stats.ready().is_some()));
    assert_eq!(
        b_entry().workspace.head.commit,
        CommitId::new("fresh-b-overview")
    );
}

#[test]
fn a_sidebar_switch_reads_the_clicked_task_with_the_target_vcs_before_the_listing() {
    let dir = TempDir::new();
    let a = dir.path.join("a");
    let b = dir.path.join("b");
    let config = reviu_store::FileConfigStore::new(dir.path.join("config.toml"));
    config.add_project(&b).unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let a_vcs = Arc::new(RecordingVcs::new(
        "a",
        Repo {
            root: a.clone(),
            name: "a".into(),
        },
        vec![workspace("task", "a-head")],
        events.clone(),
    ));
    let b_vcs = Arc::new(RecordingVcs::new(
        "b",
        Repo {
            root: b.clone(),
            name: "b".into(),
        },
        vec![workspace_at("task", "b-head", "/b/task")],
        events.clone(),
    ));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let (desktop, mut app) =
        mount_with_config(a_vcs, reviews, Arc::default(), &a, Arc::new(config));
    assert!(app.wait_until(|_| desktop.state.borrow().repo.ready().is_some()));
    desktop
        .overview_reads
        .borrow_mut()
        .adapters
        .insert(b.clone(), b_vcs.clone());
    desktop.apply(Msg::Reload);
    assert!(app.wait_until(|_| {
        let state = desktop.state.borrow();
        let fanout = desktop.stats_fanout.borrow();
        !state.repo_reload_pending()
            && fanout.active == 0
            && fanout.pending.is_empty()
            && state.projects.iter().any(|slot| {
                slot.path == b
                    && slot
                        .overview
                        .ready()
                        .is_some_and(|overview| overview.repo.root == b)
            })
    }));
    let (listing_started, listing_rx) = mpsc::channel();
    let (release_listing, release_rx) = mpsc::channel();
    b_vcs.gate_next_listing(listing_started, release_rx);
    events.lock().unwrap().clear();

    desktop.apply(Msg::OpenProjectWorkspace {
        project: b.clone(),
        workspace: "task".into(),
    });
    assert!(app.wait_until(|_| listing_rx.try_recv().is_ok()));
    assert!(app.wait_until(|_| {
        events
            .lock()
            .unwrap()
            .iter()
            .any(|event| event == "b:diff:task:Refresh")
    }));
    {
        let recorded = events.lock().unwrap();
        assert!(
            !recorded.iter().any(|event| event.starts_with("a:diff")),
            "the live project's VCS read another project's checkout: {recorded:?}"
        );
    }
    release_listing.send(()).unwrap();

    assert!(app.wait_until(|_| {
        let state = desktop.state.borrow();
        state.open.as_ref().is_some_and(|open| {
            open.name == "task"
                && open
                    .diff
                    .ready()
                    .is_some_and(|diff| diff.range.head == CommitId::new("b-head"))
        })
    }));
}

fn open_at(desktop: &Desktop, head: &str) -> bool {
    let state = desktop.state.borrow();
    state.open.as_ref().is_some_and(|open| {
        open.name == "task"
            && open
                .diff
                .ready()
                .is_some_and(|diff| diff.range.head == CommitId::new(head))
    })
}

struct CachedSwitch {
    _dir: TempDir,
    desktop: Rc<Desktop>,
    app: TestApp,
    a: PathBuf,
    events: Arc<Mutex<Vec<String>>>,
    release_listing: mpsc::Sender<()>,
}

/// Opens `task` of `a` from the task cache while `b` is live, holding the
/// listing that revalidates it until `release_listing`.
fn switch_from_cache_with_held_listing() -> CachedSwitch {
    let dir = TempDir::new();
    let a = dir.path.join("a");
    let b = dir.path.join("b");
    let config = reviu_store::FileConfigStore::new(dir.path.join("config.toml"));
    config.add_project(&a).unwrap();
    config.add_project(&b).unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let a_vcs = Arc::new(RecordingVcs::new(
        "a",
        Repo {
            root: a.clone(),
            name: "a".into(),
        },
        vec![workspace_at("task", "a-head", "/a/task")],
        events.clone(),
    ));
    let b_vcs = Arc::new(RecordingVcs::new(
        "b",
        Repo {
            root: b.clone(),
            name: "b".into(),
        },
        vec![workspace_at("task", "b-head", "/b/task")],
        events.clone(),
    ));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let (desktop, mut app) =
        mount_with_config(a_vcs.clone(), reviews, Arc::default(), &a, Arc::new(config));
    assert!(app.wait_until(|_| desktop.state.borrow().repo.ready().is_some()));
    desktop.apply(Msg::OpenWorkspace("task".into()));
    assert!(app.wait_until(|_| open_at(&desktop, "a-head")));
    desktop
        .overview_reads
        .borrow_mut()
        .adapters
        .insert(b.clone(), b_vcs.clone());
    desktop.apply(Msg::Reload);
    assert!(app.wait_until(|_| {
        desktop.state.borrow().projects.iter().any(|slot| {
            slot.path == b
                && slot
                    .overview
                    .ready()
                    .is_some_and(|overview| overview.repo.root == b)
        })
    }));
    desktop.apply(Msg::OpenProjectWorkspace {
        project: b.clone(),
        workspace: "task".into(),
    });
    assert!(
        app.wait_until(|_| open_at(&desktop, "b-head") && desktop.diff_started.get().is_none())
    );
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .projects
            .iter()
            .any(|slot| slot.path == a && slot.overview.ready().is_some())
    }));
    let (listing_started, listing_rx) = mpsc::channel();
    let (release_listing, release_rx) = mpsc::channel();
    a_vcs.gate_next_listing(listing_started, release_rx);
    events.lock().unwrap().clear();

    desktop.apply(Msg::OpenProjectWorkspace {
        project: a.clone(),
        workspace: "task".into(),
    });

    assert!(
        open_at(&desktop, "a-head"),
        "the cached task shows in the click"
    );
    assert!(desktop.state.borrow().listing_is_provisional(&a));
    assert_eq!(desktop.live_project_root(), Some(a.clone()));
    assert!(app.wait_until(|_| listing_rx.try_recv().is_ok()));
    CachedSwitch {
        _dir: dir,
        desktop,
        app,
        a,
        events,
        release_listing,
    }
}

#[test]
fn a_cached_task_of_another_project_shows_in_the_click_and_revalidates_with_its_vcs() {
    let CachedSwitch {
        _dir,
        desktop,
        mut app,
        a,
        events,
        release_listing,
    } = switch_from_cache_with_held_listing();
    let diffs = || {
        events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.contains(":diff:") && event.ends_with(":Refresh"))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(
        diffs().is_empty(),
        "the checkout was read before its listing confirmed it"
    );

    release_listing.send(()).unwrap();

    assert!(app.wait_until(|_| !desktop.state.borrow().listing_is_provisional(&a)));
    assert!(app.wait_until(|_| !diffs().is_empty()));
    assert_eq!(
        diffs(),
        vec!["a:diff:task:Refresh"],
        "the task revalidates with the cached project's VCS"
    );
    assert!(open_at(&desktop, "a-head"));
    assert!(matches!(
        &desktop.state.borrow().route,
        reviu_core::app::state::Route::Workspace { name, .. } if name == "task"
    ));
}

#[test]
fn a_cached_switch_listed_under_another_root_never_hands_it_the_live_adapter() {
    let CachedSwitch {
        _dir,
        desktop,
        a,
        release_listing,
        ..
    } = switch_from_cache_with_held_listing();
    let other = a.with_file_name("other");

    desktop.apply(Msg::RepoLoaded(Ok((
        Repo {
            root: other.clone(),
            name: "other".into(),
        },
        Vec::new(),
    ))));
    release_listing.send(()).unwrap();

    assert_eq!(desktop.live_project_root(), None);
    assert!(
        !desktop
            .overview_reads
            .borrow()
            .adapters
            .contains_key(&other)
    );
}

#[test]
fn switching_project_waits_for_pending_saves_then_loads_with_new_vcs() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        Some(SaveGate {
            started: Mutex::new(started_tx),
            release: Mutex::new(release_rx),
        }),
    ));
    let settings = Arc::new(RecordingSettings::default());
    let old_root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: old_root.clone(),
            name: "old".to_string(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));

    let (desktop, mut app) = mount(old_vcs, reviews.clone(), settings, &old_root);
    wait_text(&mut app, "repo_state", "ready");
    wait_contains(&mut app, "home", "a:unreviewed");
    assert!(app.wait_until(|_| matches!(
        desktop.state.borrow().settings_load,
        reviu_core::app::state::Load::Ready(())
    )));

    app.click("theme-dark");
    wait_text(&mut app, "theme_choice", "dark");

    app.click("review-on");
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("pending review save starts");

    let new_vcs = Arc::new(RecordingVcs::new(
        "new",
        Repo {
            root: PathBuf::from("/work/other"),
            name: "other".to_string(),
        },
        vec![workspace("n", "n-head")],
        events.clone(),
    ));
    let done = start_switch_with(&app, &desktop, PathBuf::from("/work/other"), new_vcs);

    std::thread::sleep(Duration::from_millis(50));
    assert!(
        !events
            .lock()
            .expect("events lock")
            .iter()
            .any(|event| event.starts_with("new:repo")),
        "project load started before the pending save finished"
    );

    release_tx.send(()).expect("release pending save");
    let result = wait_switch(&mut app, &done);
    assert_eq!(result, Ok(true));

    wait_text(&mut app, "repo_state", "ready");
    wait_text(&mut app, "route", "home");
    wait_text(&mut app, "theme_choice", "dark");
    wait_contains(&mut app, "home", "n:unreviewed");
    assert!(
        !app.text("home").contains("other/a:"),
        "the old project's workspaces leaked into the new one: {}",
        app.text("home")
    );

    let saved = reviews.saved.lock().expect("saved lock").clone();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].0, old_root);
    assert_eq!(saved[0].1, "a");
    assert!(saved[0].2);

    let events = events.lock().expect("events lock").clone();
    let save = events
        .iter()
        .position(|event| event.as_str() == "review.save:a:true")
        .expect("review save recorded");
    let new_repo = events
        .iter()
        .position(|event| event.as_str() == "new:repo:/work/other")
        .expect("new project loaded");
    assert!(
        save < new_repo,
        "project load must wait for pending saves: {events:?}"
    );
}

#[test]
fn failed_project_switch_keeps_current_project_and_open_workspace() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let settings = Arc::new(RecordingSettings::default());
    let root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".to_string(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));

    let (desktop, mut app) = mount(old_vcs, reviews.clone(), settings, &root);
    wait_text(&mut app, "repo_state", "ready");
    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    assert!(
        app.wait_until(|_| {
            events
                .lock()
                .expect("events lock")
                .iter()
                .any(|event| event.as_str() == "old:diff:a:Refresh")
        }),
        "old workspace diff did not load"
    );
    app.click("review-on");
    wait_contains(&mut app, "home", "a:reviewed");
    assert!(app.wait_until(|_| reviews.saved.lock().expect("saved lock").len() == 1));

    let non_repo = TempDir::new();
    let done = Rc::new(RefCell::new(None));
    let mut receiver = desktop.switch_project(non_repo.path.to_path_buf());
    let slot = done.clone();
    app.executor.borrow_mut().spawn(async move {
        *slot.borrow_mut() = Some(
            receiver
                .recv()
                .await
                .unwrap_or_else(|| Err("switch reply was lost".to_string())),
        );
    });

    let result = wait_switch(&mut app, &done);
    assert!(
        result.is_err(),
        "non-repository switch succeeded: {result:?}"
    );
    app.frames(1);
    assert_eq!(app.text("route"), "workspace");
    assert_eq!(app.text("repo_state"), "ready");
    assert!(app.text("home").contains("a:reviewed"));

    let old_diffs = events
        .lock()
        .expect("events lock")
        .iter()
        .filter(|event| event.as_str() == "old:diff:a:Refresh")
        .count();
    app.click("reload");
    assert!(
        app.wait_until(|app| {
            events
                .lock()
                .expect("events lock")
                .iter()
                .filter(|event| event.as_str() == "old:diff:a:Refresh")
                .count()
                > old_diffs
                && app.text("repo_state") == "ready"
        }),
        "current project's Vcs stopped serving the open workspace"
    );
    assert_eq!(app.text("route"), "workspace");
    assert!(app.text("home").contains("a:reviewed"));
    assert_eq!(reviews.saved.lock().expect("saved lock").len(), 1);
}

#[test]
fn switching_to_same_repo_goes_home_without_overwriting_review() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let settings = Arc::new(RecordingSettings::default());
    let root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".to_string(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));

    let (desktop, mut app) = mount(old_vcs, reviews.clone(), settings, &root);
    wait_text(&mut app, "repo_state", "ready");
    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    app.click("review-on");
    wait_contains(&mut app, "home", "a:reviewed");
    assert!(app.wait_until(|_| reviews.saved.lock().expect("saved lock").len() == 1));

    let original_ports = desktop.ports.borrow().clone();
    let selected = root.join("subdir");
    let new_vcs = Arc::new(RecordingVcs::new(
        "new",
        Repo {
            root: root.clone(),
            name: "old".to_string(),
        },
        vec![workspace("other", "other-head")],
        events.clone(),
    ));
    let done = start_switch_with(&app, &desktop, selected.clone(), new_vcs);
    let result = wait_switch(&mut app, &done);
    assert_eq!(result, Ok(true));

    assert_eq!(app.text("route"), "home");
    assert_eq!(app.text("repo_state"), "ready");
    assert!(app.text("home").contains("a:reviewed"));
    assert!(!app.text("home").contains("/other:"));
    assert!(Arc::ptr_eq(&original_ports, &desktop.ports.borrow()));
    let expected = format!("new:repo:{}", selected.display());
    assert!(
        events
            .lock()
            .expect("events lock")
            .iter()
            .any(|event| event.as_str() == expected.as_str()),
        "selected folder did not choose a fresh Vcs"
    );
}

#[test]
fn failed_draft_save_keeps_the_project_open_until_a_successful_retry() {
    use reviu_core::app::state::Msg;
    use reviu_core::domain::review::{Comment, Target};
    use reviu_core::domain::workspace::RepoPath;

    let events = Arc::new(Mutex::new(Vec::new()));
    let review = WorkspaceReview {
        drafts: vec![Comment {
            id: "local".into(),
            body: "before".into(),
            target: Target::File(RepoPath::new("a.rs")),
            reply_to: None,
            made_at: CommitId::new("a-head"),
        }],
        ..Default::default()
    };
    let reviews = Arc::new(FakeReviews::new(review, events.clone(), None));
    let project = |name: &'static str| {
        Arc::new(RecordingVcs::new(
            name,
            Repo {
                root: PathBuf::from("/work").join(name),
                name: name.into(),
            },
            vec![workspace("a", "a-head")],
            events.clone(),
        ))
    };
    let (desktop, mut app) = mount(
        project("old"),
        reviews.clone(),
        Arc::default(),
        Path::new("/work/old"),
    );
    wait_text(&mut app, "repo_state", "ready");
    let edit = Msg::EditDraft {
        workspace: "a".into(),
        id: "local".into(),
        body: "keep me".into(),
    };
    reviews.fail_save.store(true, Ordering::SeqCst);
    desktop.apply(edit.clone());
    let done = start_switch_with(&app, &desktop, "/work/new".into(), project("new"));
    assert!(wait_switch(&mut app, &done).is_err());
    wait_text(&mut app, "notice", "No se pudo guardar");
    assert_eq!(
        desktop.state.borrow().workspaces[0].review.drafts[0].body,
        "keep me"
    );
    assert_eq!(
        desktop
            .state
            .borrow()
            .repo
            .ready()
            .expect("old project")
            .name,
        "old"
    );

    let repo_reads = || {
        events
            .lock()
            .expect("events lock")
            .iter()
            .filter(|event| event.starts_with("old:repo:"))
            .count()
    };
    let before = repo_reads();
    app.click("reload");
    wait_text(
        &mut app,
        "notice",
        "Hay cambios de la revisión pendientes de guardar",
    );
    // A recovery save could finish while an old copy is being read.
    assert_eq!(
        repo_reads(),
        before,
        "must reject reload before reading stale data"
    );
    assert_eq!(
        desktop.state.borrow().workspaces[0].review.drafts[0].body,
        "keep me"
    );

    reviews.fail_save.store(false, Ordering::SeqCst);
    desktop.apply(edit);
    let done = start_switch_with(&app, &desktop, "/work/new".into(), project("new"));
    assert_eq!(wait_switch(&mut app, &done), Ok(true));
    assert_eq!(
        desktop
            .state
            .borrow()
            .repo
            .ready()
            .expect("new project")
            .name,
        "new"
    );
}

#[test]
fn failed_note_save_keeps_the_note_across_reload_and_project_switch() {
    use super::UNSAVED_FEEDBACK;
    use reviu_core::app::state::Msg;

    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let project = |name: &'static str| {
        Arc::new(RecordingVcs::new(
            name,
            Repo {
                root: PathBuf::from("/work").join(name),
                name: name.into(),
            },
            vec![workspace("a", "a-head")],
            events.clone(),
        ))
    };
    let (desktop, mut app) = mount(
        project("old"),
        reviews.clone(),
        Arc::default(),
        Path::new("/work/old"),
    );
    wait_text(&mut app, "repo_state", "ready");

    reviews.fail_save.store(true, Ordering::SeqCst);
    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "Keep me".into(),
    });
    wait_text(&mut app, "notice", "No se pudo guardar");
    app.click("reload");
    wait_text(
        &mut app,
        "notice",
        "Hay cambios de la revisión pendientes de guardar",
    );
    let switch = start_switch_with(&app, &desktop, "/work/new".into(), project("new"));
    assert_eq!(wait_switch(&mut app, &switch), Err(UNSAVED_FEEDBACK.into()));
    assert_eq!(desktop.state.borrow().workspaces[0].review.note, "Keep me");

    reviews.fail_save.store(false, Ordering::SeqCst);
    let switch = start_switch_with(&app, &desktop, "/work/new".into(), project("new"));
    assert_eq!(wait_switch(&mut app, &switch), Ok(true));
    let saved = reviews.saved.lock().expect("saved lock").clone();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].0, PathBuf::from("/work/old"));
    assert_eq!(saved[0].1, "a");
    assert_eq!(saved[0].3, "Keep me");
}

#[test]
fn a_failed_reviewed_mark_holds_the_project_until_the_write_is_retried() {
    use super::UNSAVED_FEEDBACK;
    use reviu_core::app::state::Msg;

    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let project = |name: &'static str| {
        Arc::new(RecordingVcs::new(
            name,
            Repo {
                root: PathBuf::from("/work").join(name),
                name: name.into(),
            },
            vec![workspace("a", "a-head")],
            events.clone(),
        ))
    };
    let (desktop, mut app) = mount(
        project("old"),
        reviews.clone(),
        Arc::default(),
        Path::new("/work/old"),
    );
    wait_text(&mut app, "repo_state", "ready");
    reviews.fail_save.store(true, Ordering::SeqCst);
    desktop.apply(Msg::SetReviewed {
        workspace: "a".into(),
        reviewed: true,
    });
    wait_text(&mut app, "notice", "No se pudo guardar");
    let switch = start_switch_with(&app, &desktop, "/work/new".into(), project("new"));
    assert_eq!(wait_switch(&mut app, &switch), Err(UNSAVED_FEEDBACK.into()));
    assert_eq!(
        desktop.state.borrow().workspaces[0].review.reviewed_at,
        Some(CommitId::new("a-head"))
    );
    reviews.fail_save.store(false, Ordering::SeqCst);
    let switch = start_switch_with(&app, &desktop, "/work/new".into(), project("new"));
    assert_eq!(wait_switch(&mut app, &switch), Ok(true));
    assert_eq!(reviews.saved.lock().unwrap().len(), 1);
}

#[test]
fn home_reload_retries_failed_note_and_waits_for_save_before_reading() {
    use reviu_core::app::state::Msg;

    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let root = PathBuf::from("/work/repo");
    let vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let (desktop, mut app) = mount(vcs, reviews.clone(), Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    reviews.fail_save.store(true, Ordering::SeqCst);
    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "Keep me".into(),
    });
    wait_text(&mut app, "notice", "No se pudo guardar");
    let repo_reads = || {
        events
            .lock()
            .expect("events lock")
            .iter()
            .filter(|event| event.as_str() == "old:repo:/work/repo")
            .count()
    };
    let before = repo_reads();
    reviews.fail_save.store(false, Ordering::SeqCst);
    app.click("reload");
    assert!(
        app.wait_until(|app| {
            repo_reads() > before
                && app.text("repo_state") == "ready"
                && !reviews.saved.lock().expect("saved lock").is_empty()
        }),
        "home reload did not retry the failed note and continue"
    );
    let saved = reviews.saved.lock().expect("saved lock").clone();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].0, root);
    assert_eq!(saved[0].1, "a");
    assert_eq!(saved[0].3, "Keep me");
    let log = events.lock().expect("events lock").clone();
    let save = log
        .iter()
        .position(|event| event.as_str() == "review.save:a:false")
        .expect("retry save recorded");
    let reload = log
        .iter()
        .rposition(|event| event.as_str() == "old:repo:/work/repo")
        .expect("reload repo read recorded");
    assert!(
        save < reload,
        "reload must wait for the retried save: {log:?}"
    );
}

#[test]
fn home_reload_keeps_composer_checkout_until_the_composer_closes() {
    use reviu_core::app::state::Msg;
    use zgx_script::{PathKey, Value};

    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let (desktop, mut app) = mount(old_vcs, reviews, Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    assert!(app.wait_until(|_| {
        events
            .lock()
            .expect("events lock")
            .iter()
            .any(|event| event.as_str() == "old:diff:a:Refresh")
    }));
    let key = crate::model::workspace_key(&desktop.state.borrow());
    let set_composing = |open: bool| {
        let next = desktop
            .composing
            .get()
            .set_path(&[PathKey::Key(key.as_str().into())], Value::Bool(open))
            .expect("composing flag");
        desktop.composing.set(next);
    };
    set_composing(true);
    desktop.apply(Msg::GoHome);

    let new_vcs = Arc::new(RecordingVcs::new(
        "new",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![
            workspace_at("a", "a-head", "/repo/replacement"),
            workspace("b", "b-head"),
        ],
        events,
    ));
    let ports = desktop.ports.borrow().clone();
    desktop.ports.replace(Arc::new(Ports {
        vcs: new_vcs,
        ..ports.as_ref().clone()
    }));
    app.click("reload");
    assert!(
        app.wait_until(|_| {
            let state = desktop.state.borrow();
            state
                .workspaces
                .iter()
                .any(|entry| entry.workspace.name == "b")
                && state.workspaces.iter().any(|entry| {
                    entry.workspace.name == "a" && entry.workspace.path == Path::new("/repo/a")
                })
        }),
        "reload did not retain the composer checkout"
    );

    set_composing(false);
    app.click("reload");
    assert!(
        app.wait_until(|_| {
            desktop.state.borrow().workspaces.iter().any(|entry| {
                entry.workspace.name == "a"
                    && entry.workspace.path == Path::new("/repo/replacement")
            })
        }),
        "reload did not replace the checkout after the composer closed"
    );
}

#[test]
fn replaced_checkout_gets_its_own_workspace_and_reading_keys() {
    use reviu_core::app::state::Msg;
    use zgx_script::{PathKey, Value};

    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let (desktop, mut app) = mount(old_vcs, reviews, Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    assert!(app.wait_until(|_| {
        events
            .lock()
            .expect("events lock")
            .iter()
            .any(|event| event.as_str() == "old:diff:a:Refresh")
    }));
    let (workspace_key, old_reading) = {
        let state = desktop.state.borrow();
        (
            crate::model::workspace_key(&state),
            crate::model::reading_key(&state),
        )
    };
    let positions = desktop
        .reading_rows
        .get()
        .set_path(&[PathKey::Key(old_reading.as_str().into())], Value::Num(3.))
        .expect("reading position");
    desktop.reading_rows.set(positions);
    desktop.apply(Msg::GoHome);

    let new_vcs = Arc::new(RecordingVcs::new(
        "new",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace_at("a", "a-head", "/repo/replacement")],
        events,
    ));
    let ports = desktop.ports.borrow().clone();
    desktop.ports.replace(Arc::new(Ports {
        vcs: new_vcs,
        ..ports.as_ref().clone()
    }));
    app.click("reload");
    assert!(
        app.wait_until(|_| {
            desktop.state.borrow().workspaces.iter().any(|entry| {
                entry.workspace.name == "a"
                    && entry.workspace.path == Path::new("/repo/replacement")
            })
        }),
        "reload did not replace the checkout"
    );
    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    let state = desktop.state.borrow();
    let new_reading = crate::model::reading_key(&state);
    assert_ne!(crate::model::workspace_key(&state), workspace_key);
    assert_ne!(new_reading, old_reading);
    assert!(
        desktop.reading_rows.get().field(&new_reading).is_none(),
        "replaced checkout inherited the old reading position"
    );
}

#[test]
fn a_project_switch_waits_for_a_pending_review_mark_and_keeps_it_on_failure() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        Some(SaveGate {
            started: Mutex::new(started_tx),
            release: Mutex::new(release_rx),
        }),
    ));
    reviews.fail_save.store(true, Ordering::SeqCst);
    let settings = Arc::new(RecordingSettings::default());
    let old_root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: old_root.clone(),
            name: "old".to_string(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));

    let (desktop, mut app) = mount(old_vcs, reviews.clone(), settings, &old_root);
    wait_text(&mut app, "repo_state", "ready");
    app.click("review-on");
    started_rx
        .recv()
        .expect("pending failing review save starts");

    let new_vcs = Arc::new(RecordingVcs::new(
        "new",
        Repo {
            root: PathBuf::from("/work/other"),
            name: "other".to_string(),
        },
        vec![workspace("n", "n-head")],
        events.clone(),
    ));
    let done = start_switch_with(&app, &desktop, PathBuf::from("/work/other"), new_vcs);
    app.frames(1);
    assert!(
        done.borrow().is_none(),
        "switch finished while the save was blocked"
    );
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .all(|event| !event.starts_with("new:repo")),
        "project load started while the save was blocked"
    );
    release_tx.send(()).expect("release failing save");

    let result = wait_switch(&mut app, &done);
    assert_eq!(result, Err(super::UNSAVED_FEEDBACK.into()));
    wait_text(&mut app, "repo_state", "ready");
    wait_text(&mut app, "route", "home");
    wait_text(&mut app, "notice", "No se pudo guardar");
    wait_contains(&mut app, "home", "a:reviewed");
    assert!(reviews.saved.lock().expect("saved lock").is_empty());
    let events = events.lock().unwrap();
    let failed = events
        .iter()
        .position(|event| event == "review.save.failed:a")
        .unwrap();
    let read = events
        .iter()
        .position(|event| event == "new:repo:/work/other")
        .unwrap();
    assert!(failed < read, "{events:?}");
}

#[test]
fn failed_pending_save_and_new_review_failure_are_both_visible() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        Some(SaveGate {
            started: Mutex::new(started_tx),
            release: Mutex::new(release_rx),
        }),
    ));
    reviews.fail_save.store(true, Ordering::SeqCst);
    let settings = Arc::new(RecordingSettings::default());
    let old_root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: old_root.clone(),
            name: "old".to_string(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));

    let (desktop, mut app) = mount(old_vcs, reviews.clone(), settings, &old_root);
    wait_text(&mut app, "repo_state", "ready");
    app.click("review-on");
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("pending failing review save starts");
    reviews.fail_load.store(true, Ordering::SeqCst);

    let new_vcs = Arc::new(RecordingVcs::new(
        "new",
        Repo {
            root: PathBuf::from("/work/other"),
            name: "other".to_string(),
        },
        vec![workspace("n", "n-head")],
        events.clone(),
    ));
    let done = start_switch_with(
        &app,
        &desktop,
        PathBuf::from("/work/other"),
        new_vcs.clone(),
    );
    release_tx.send(()).expect("release failing save");

    assert_eq!(
        wait_switch(&mut app, &done),
        Err(super::UNSAVED_FEEDBACK.into())
    );
    reviews.fail_save.store(false, Ordering::SeqCst);
    let done = start_switch_with(&app, &desktop, PathBuf::from("/work/other"), new_vcs);
    assert_eq!(wait_switch(&mut app, &done), Ok(true));
    wait_text(&mut app, "repo_state", "ready");
    wait_text(&mut app, "route", "home");
    let both_visible = app.wait_until(|app| {
        let notice = app.text("notice");
        notice.contains("No se pudo guardar") && notice.contains("No se pudo cargar la revisión")
    });
    assert!(
        both_visible,
        "notice lost an error: {:?}",
        app.text("notice")
    );
    wait_contains(&mut app, "home", "n:unreviewed");
    assert_eq!(reviews.saved.lock().expect("saved lock").len(), 1);

    reviews.fail_load.store(false, Ordering::SeqCst);
    let third_vcs = Arc::new(RecordingVcs::new(
        "third",
        Repo {
            root: PathBuf::from("/work/third"),
            name: "third".to_string(),
        },
        vec![workspace("t", "t-head")],
        events,
    ));
    let done = start_switch_with(&app, &desktop, PathBuf::from("/work/third"), third_vcs);
    let result = wait_switch(&mut app, &done);
    assert_eq!(result, Ok(true));
    wait_text(&mut app, "repo_state", "ready");
    wait_text(&mut app, "notice", "No se pudo guardar");
    wait_contains(&mut app, "home", "t:unreviewed");
}

#[test]
fn project_switch_clears_stale_project_notice() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    reviews.fail_load.store(true, Ordering::SeqCst);
    let settings = Arc::new(RecordingSettings::default());
    let old_root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: old_root.clone(),
            name: "old".to_string(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));

    let (desktop, mut app) = mount(old_vcs, reviews.clone(), settings, &old_root);
    wait_text(&mut app, "repo_state", "ready");
    wait_text(&mut app, "notice", "No se pudo cargar la revisión");

    reviews.fail_load.store(false, Ordering::SeqCst);
    let new_vcs = Arc::new(RecordingVcs::new(
        "new",
        Repo {
            root: PathBuf::from("/work/other"),
            name: "other".to_string(),
        },
        vec![workspace("n", "n-head")],
        events.clone(),
    ));
    let done = start_switch_with(&app, &desktop, PathBuf::from("/work/other"), new_vcs);
    let result = wait_switch(&mut app, &done);
    assert_eq!(result, Ok(true));

    wait_text(&mut app, "repo_state", "ready");
    wait_text(&mut app, "route", "home");
    wait_text(&mut app, "notice", "");
    wait_contains(&mut app, "home", "n:unreviewed");
}

#[test]
fn workspace_key_is_scoped_by_repo_root_for_same_workspace_name() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let settings = Arc::new(RecordingSettings::default());
    let old_root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: old_root.clone(),
            name: "old".to_string(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));

    let (desktop, mut app) = mount(old_vcs, reviews, settings, &old_root);
    wait_text(&mut app, "repo_state", "ready");
    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    assert!(app.wait_until(|app| !app.text("workspace_key").is_empty()));
    let old_key = app.text("workspace_key");

    let new_vcs = Arc::new(RecordingVcs::new(
        "new",
        Repo {
            root: PathBuf::from("/work/other"),
            name: "other".to_string(),
        },
        vec![workspace("a", "a-head")],
        events,
    ));
    let done = start_switch_with(&app, &desktop, PathBuf::from("/work/other"), new_vcs);
    let result = wait_switch(&mut app, &done);
    assert_eq!(result, Ok(true));

    wait_text(&mut app, "route", "home");
    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    assert!(
        app.wait_until(|app| {
            let key = app.text("workspace_key");
            !key.is_empty() && key != old_key
        }),
        "workspace key did not change across projects: old={old_key:?}, new={:?}",
        app.text("workspace_key")
    );
}

#[test]
fn home_reload_guard_uses_the_retained_repo_after_a_listing_failure() {
    use reviu_core::app::state::Msg;
    use zgx_script::{PathKey, Value};

    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let (desktop, mut app) = mount(old_vcs, reviews, Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    assert!(app.wait_until(|_| {
        events
            .lock()
            .expect("events lock")
            .iter()
            .any(|event| event.as_str() == "old:diff:a:Refresh")
    }));
    let key = crate::model::workspace_key(&desktop.state.borrow());
    let set_composing = |open: bool| {
        let next = desktop
            .composing
            .get()
            .set_path(&[PathKey::Key(key.as_str().into())], Value::Bool(open))
            .expect("composing flag");
        desktop.composing.set(next);
    };
    set_composing(true);
    desktop.apply(Msg::GoHome);

    let replacement_vcs = Arc::new(RecordingVcs::new(
        "replacement",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![
            workspace_at("a", "a-head", "/repo/replacement"),
            workspace("b", "b-head"),
        ],
        events.clone(),
    ));
    let ports = desktop.ports.borrow().clone();
    desktop.ports.replace(Arc::new(Ports {
        vcs: replacement_vcs.clone(),
        ..ports.as_ref().clone()
    }));
    replacement_vcs.fail_repo(true);
    app.click("reload");
    wait_text(&mut app, "notice", "No se pudo abrir el repositorio");
    assert!(desktop.state.borrow().workspaces.iter().any(|entry| {
        entry.workspace.name == "a" && entry.workspace.path == Path::new("/repo/a")
    }));

    replacement_vcs.fail_repo(false);
    app.click("reload");
    assert!(
        app.wait_until(|_| {
            let state = desktop.state.borrow();
            state
                .workspaces
                .iter()
                .any(|entry| entry.workspace.name == "b")
                && state.workspaces.iter().any(|entry| {
                    entry.workspace.name == "a" && entry.workspace.path == Path::new("/repo/a")
                })
        }),
        "reload after a listing failure did not retain the composer checkout"
    );
}

#[test]
fn blocked_reload_resumes_its_repository_request_after_opening_a_workspace() {
    use reviu_core::app::state::{Msg, Route, Tab};

    let events = Arc::new(Mutex::new(Vec::new()));
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        Some(SaveGate {
            started: Mutex::new(started_tx),
            release: Mutex::new(release_rx),
        }),
    ));
    reviews.skip_gated_saves(2);
    let root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let (desktop, mut app) = mount(old_vcs, reviews.clone(), Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    reviews.fail_save.store(true, Ordering::SeqCst);
    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "Keep me".into(),
    });
    wait_event_count(&events, "review.save.failed:a", 1);
    assert!(
        app.wait_until(|_| desktop.feedback_write_state().1),
        "the failed review write was not recorded before the reload"
    );

    let reload_vcs = Arc::new(RecordingVcs::new(
        "reload",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head"), workspace("b", "b-head")],
        events.clone(),
    ));
    let ports = desktop.ports.borrow().clone();
    desktop.ports.replace(Arc::new(Ports {
        vcs: reload_vcs,
        ..ports.as_ref().clone()
    }));
    desktop.apply(Msg::Reload);
    desktop.apply(Msg::OpenWorkspace("a".into()));
    wait_event_count(&events, "review.save.failed:a", 2);
    reviews.fail_save.store(false, Ordering::SeqCst);
    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "Keep me too".into(),
    });
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("replacement save reaches the gate");
    app.frames(4);
    {
        let state = desktop.state.borrow();
        assert!(
            state.repo_reload_pending(),
            "a pending replacement save cleared the reload mark"
        );
        assert!(state.background_listing().is_none());
    }
    assert_ne!(
        app.text("notice"),
        "Hay cambios de la revisión pendientes de guardar"
    );
    release_tx.send(()).expect("release replacement save");
    assert!(
        app.wait_until(|_| {
            let state = desktop.state.borrow();
            state
                .workspaces
                .iter()
                .any(|entry| entry.workspace.name == "b")
        }),
        "blocked reload did not resume its repository request"
    );
    let state = desktop.state.borrow();
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".into(),
            tab: Tab::Code,
        }
    );
    assert!(
        state.background_listing().is_some(),
        "the repository reload mark stayed set and blocked discovery"
    );
}

#[test]
fn home_reload_waits_for_feedback_edits_queued_during_the_barrier() {
    use reviu_core::app::state::Msg;

    let events = Arc::new(Mutex::new(Vec::new()));
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        Some(SaveGate {
            started: Mutex::new(started_tx),
            release: Mutex::new(release_rx),
        }),
    ));
    let root = PathBuf::from("/work/repo");
    let vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let (desktop, mut app) = mount(vcs, reviews, Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    let repo_reads = || {
        events
            .lock()
            .expect("events lock")
            .iter()
            .filter(|event| event.as_str() == "old:repo:/work/repo")
            .count()
    };
    let before = repo_reads();
    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "first".into(),
    });
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("first save holds the worker");
    desktop.apply(Msg::Reload);
    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "second".into(),
    });
    release_tx.send(()).expect("release first save");
    assert!(
        app.wait_until(|_| repo_reads() > before),
        "home reload did not read after the queued feedback save"
    );
    let log = events.lock().expect("events lock").clone();
    let saves: Vec<_> = log
        .iter()
        .enumerate()
        .filter(|(_, event)| event.as_str() == "review.save:a:false")
        .map(|(index, _)| index)
        .collect();
    assert_eq!(saves.len(), 2, "expected both feedback saves: {log:?}");
    let read = log
        .iter()
        .rposition(|event| event.as_str() == "old:repo:/work/repo")
        .expect("repository read recorded");
    assert!(
        saves[1] < read,
        "repository read started before the queued feedback save finished: {log:?}"
    );
}

#[test]
fn palette_reload_advances_the_generation_before_reading() {
    use reviu_core::app::palette::{Command as PaletteCommand, PaletteMsg};
    use reviu_core::app::state::{Load, Msg, WorkspaceEntry};

    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview {
            note: "Current".into(),
            ..WorkspaceReview::default()
        },
        events.clone(),
        None,
    ));
    let root = PathBuf::from("/work/repo");
    let vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events,
    ));
    let (desktop, mut app) = mount(vcs, reviews, Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    let generation = desktop.repo_generation.load(Ordering::SeqCst);
    desktop.apply(Msg::Palette(PaletteMsg::Open));
    let selected = desktop
        .state
        .borrow()
        .palette
        .as_ref()
        .expect("palette opened")
        .items
        .iter()
        .position(|item| matches!(item.command, PaletteCommand::Reload))
        .expect("reload action");
    desktop
        .state
        .borrow_mut()
        .palette
        .as_mut()
        .expect("palette opened")
        .selected = selected;
    desktop.apply(Msg::Palette(PaletteMsg::Confirm));
    assert_eq!(
        desktop.repo_generation.load(Ordering::SeqCst),
        generation + 1
    );
    let stale = WorkspaceEntry {
        workspace: workspace("a", "a-head"),
        review: WorkspaceReview {
            note: "Stale".into(),
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    desktop.apply_reply(super::Reply::Repo {
        generation,
        msg: Msg::RepoLoaded(Ok((
            Repo {
                root: root.clone(),
                name: "old".into(),
            },
            vec![stale],
        ))),
        cwd: root.clone(),
        write_seq: 0,
    });
    assert!(app.wait_until(|_| { desktop.state.borrow().repo.ready().is_some() }));
    let note = desktop.state.borrow().workspaces[0].review.note.clone();
    assert_eq!(note, "Current");
}

#[test]
fn project_switch_while_reload_is_blocked_leaves_no_mark_or_stale_resumption() {
    use reviu_core::app::state::Msg;

    let events = Arc::new(Mutex::new(Vec::new()));
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        Some(SaveGate {
            started: Mutex::new(started_tx),
            release: Mutex::new(release_rx),
        }),
    ));
    let old_root = PathBuf::from("/work/old");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: old_root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let (desktop, mut app) = mount(old_vcs, reviews.clone(), Arc::default(), &old_root);
    wait_text(&mut app, "repo_state", "ready");
    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "Keep me".into(),
    });
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("pending save holds the worker");
    desktop.apply(Msg::Reload);
    let new_vcs = Arc::new(RecordingVcs::new(
        "new",
        Repo {
            root: PathBuf::from("/work/new"),
            name: "new".into(),
        },
        vec![workspace("n", "n-head")],
        events.clone(),
    ));
    let done = start_switch_with(&app, &desktop, "/work/new".into(), new_vcs);
    release_tx.send(()).expect("release pending save");
    assert_eq!(wait_switch(&mut app, &done), Ok(true));
    wait_text(&mut app, "repo_state", "ready");
    let log = events.lock().expect("events lock").clone();
    assert_eq!(
        log.iter()
            .filter(|event| event.as_str() == "old:repo:/work/old")
            .count(),
        1,
        "the abandoned reload read the old repository: {log:?}"
    );
    let state = desktop.state.borrow();
    assert_eq!(
        state.repo.ready().expect("new project").root,
        PathBuf::from("/work/new")
    );
    assert!(
        state
            .workspaces
            .iter()
            .any(|entry| entry.workspace.name == "n")
    );
    assert!(
        state
            .workspaces
            .iter()
            .all(|entry| entry.workspace.name != "a")
    );
    assert!(!state.repo_reload_pending());
    assert!(state.background_listing().is_some());
}

#[test]
fn reload_rereads_when_feedback_is_saved_during_the_listing() {
    use reviu_core::app::state::Msg;

    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let (desktop, mut app) = mount(old_vcs.clone(), reviews.clone(), Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    let workspaces_read = || {
        events
            .lock()
            .expect("events lock")
            .iter()
            .filter(|event| event.as_str() == "old:workspaces")
            .count()
    };
    let before = workspaces_read();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    old_vcs.gate_next_listing(entered_tx, release_rx);
    desktop.apply(Msg::Reload);
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("reload listing reaches the gate");
    desktop.apply(Msg::OpenWorkspace("a".into()));
    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "Keep me".into(),
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while reviews.saved.lock().expect("saved lock").is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the feedback save did not finish during the listing"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    release_tx.send(()).expect("release listing");
    assert!(
        app.wait_until(|_| workspaces_read() > before + 1),
        "the stale listing was applied instead of triggering a reread"
    );
    assert_eq!(desktop.state.borrow().workspaces[0].review.note, "Keep me");
}

#[test]
fn shutdown_during_a_gated_listing_returns_without_waiting_for_it() {
    use reviu_core::app::state::Msg;

    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events,
    ));
    let (desktop, mut app) = mount(old_vcs.clone(), reviews, Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "before shutdown".into(),
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while desktop.has_unsaved_feedback() {
        assert!(
            std::time::Instant::now() < deadline,
            "the save worker did not become idle before reload"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    old_vcs.gate_next_listing(entered_tx, release_rx);
    desktop.apply(Msg::Reload);
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("reload listing reaches the gate");
    let worker = desktop.begin_shutdown();
    let (done_tx, done_rx) = mpsc::channel();
    let helper = std::thread::spawn(move || {
        if let Some(worker) = worker {
            worker.finish();
        }
        let _ = done_tx.send(());
    });
    if done_rx.recv_timeout(Duration::from_secs(1)).is_err() {
        let _ = release_tx.send(());
        let _ = done_rx.recv_timeout(Duration::from_secs(2));
        panic!("shutdown waited for the gated listing");
    }
    release_tx.send(()).expect("release listing");
    helper.join().expect("shutdown helper joins");
}

#[test]
fn same_root_picker_after_a_listing_error_uses_the_recovery_guard() {
    use reviu_core::app::state::Msg;
    use zgx_script::{PathKey, Value};

    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let (desktop, mut app) = mount(old_vcs.clone(), reviews, Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    assert!(app.wait_until(|_| {
        events
            .lock()
            .expect("events lock")
            .iter()
            .any(|event| event.as_str() == "old:diff:a:Refresh")
    }));
    let key = crate::model::workspace_key(&desktop.state.borrow());
    let next = desktop
        .composing
        .get()
        .set_path(&[PathKey::Key(key.as_str().into())], Value::Bool(true))
        .expect("composing flag");
    desktop.composing.set(next);
    desktop.apply(Msg::GoHome);
    old_vcs.fail_repo(true);
    app.click("reload");
    wait_text(&mut app, "notice", "No se pudo abrir el repositorio");

    let picker_vcs = Arc::new(RecordingVcs::new(
        "picker",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![
            workspace_at("a", "a-head", "/repo/replacement"),
            workspace("b", "b-head"),
        ],
        events,
    ));
    let done = start_switch_with(&app, &desktop, root.clone(), picker_vcs);
    assert_eq!(wait_switch(&mut app, &done), Ok(true));
    wait_text(&mut app, "repo_state", "ready");
    let state = desktop.state.borrow();
    assert!(state.workspaces.iter().any(|entry| {
        entry.workspace.name == "a" && entry.workspace.path == Path::new("/repo/a")
    }));
    assert!(
        state
            .workspaces
            .iter()
            .all(|entry| entry.workspace.path != Path::new("/repo/replacement"))
    );
    assert!(
        state
            .workspaces
            .iter()
            .any(|entry| entry.workspace.name == "b")
    );
}

#[test]
fn failed_switch_during_startup_restarts_the_current_repository_load() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        events.clone(),
        None,
    ));
    let root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    old_vcs.gate_next_listing(entered_tx, release_rx);
    let (desktop, mut app) = mount(old_vcs.clone(), reviews, Arc::default(), &root);
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("startup listing reaches the gate");
    let bad_vcs = Arc::new(RecordingVcs::new(
        "bad",
        Repo {
            root: PathBuf::from("/bad"),
            name: "bad".into(),
        },
        Vec::new(),
        events.clone(),
    ));
    bad_vcs.fail_repo(true);
    let done = start_switch_with(&app, &desktop, PathBuf::from("/bad"), bad_vcs);
    assert!(wait_switch(&mut app, &done).is_err());
    release_tx.send(()).expect("release startup listing");
    wait_text(&mut app, "repo_state", "ready");
    assert!(
        events
            .lock()
            .expect("events lock")
            .iter()
            .filter(|event| event.as_str() == "old:workspaces")
            .count()
            >= 2
    );
}

#[test]
fn same_root_picker_rereads_when_feedback_is_saved_while_loading() {
    use reviu_core::app::state::Msg;

    let events = Arc::new(Mutex::new(Vec::new()));
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview {
            note: "old".into(),
            ..WorkspaceReview::default()
        },
        events.clone(),
        None,
    ));
    let root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let (desktop, mut app) = mount(old_vcs.clone(), reviews.clone(), Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    assert_eq!(desktop.state.borrow().workspaces[0].review.note, "old");
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    reviews.gate_next_load(entered_tx, release_rx);
    let picker_vcs = Arc::new(RecordingVcs::new(
        "picker",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let done = start_switch_with(&app, &desktop, root.clone(), picker_vcs);
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("picker read reaches the gate");
    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "new".into(),
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while reviews.saved.lock().expect("saved lock").is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the feedback save did not finish during the picker read"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    old_vcs.fail_repo(true);
    desktop.apply(Msg::Reload);
    wait_text(&mut app, "notice", "No se pudo abrir el repositorio");
    release_tx.send(()).expect("release picker read");
    assert_eq!(wait_switch(&mut app, &done), Ok(true));
    wait_text(&mut app, "repo_state", "ready");
    assert_eq!(desktop.state.borrow().workspaces[0].review.note, "new");
    assert!(
        events
            .lock()
            .expect("events lock")
            .iter()
            .filter(|event| event.as_str() == "review.load:a")
            .count()
            >= 3,
        "picker did not reread after the feedback save"
    );
    desktop.apply(Msg::SetReviewed {
        workspace: "a".into(),
        reviewed: true,
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let saved = reviews.saved.lock().expect("saved lock").clone();
        if saved.len() >= 2 {
            assert_eq!(saved.last().expect("saved").3, "new");
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the follow-up review save did not finish"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_listing_that_crosses_a_save_does_not_unlock_a_review_with_older_text() {
    use reviu_core::app::state::Msg;

    let events = Arc::new(Mutex::new(Vec::new()));
    let (started_tx, started_rx) = mpsc::channel();
    let (save_tx, save_rx) = mpsc::channel();
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview {
            note: "old".into(),
            ..WorkspaceReview::default()
        },
        events.clone(),
        Some(SaveGate {
            started: Mutex::new(started_tx),
            release: Mutex::new(save_rx),
        }),
    ));
    let root = PathBuf::from("/work/repo");
    let vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events,
    ));
    let (desktop, mut app) = mount(vcs, reviews.clone(), Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    let refresh = |app: &TestApp| {
        let done = Rc::new(std::cell::Cell::new(false));
        let (worker, finished) = (desktop.clone(), done.clone());
        app.executor.borrow_mut().spawn(async move {
            worker.refresh_once(0).await;
            finished.set(true);
        });
        done
    };
    let review = || {
        let state = desktop.state.borrow();
        let entry = &state.workspaces[0];
        (entry.review.note.clone(), entry.review_error.is_some())
    };

    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "new".into(),
    });
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the save starts");
    reviews.fail_load.store(true, Ordering::SeqCst);
    let done = refresh(&app);
    assert!(app.wait_until(|_| done.get()));
    assert_eq!(review(), ("new".into(), true));

    reviews.fail_load.store(false, Ordering::SeqCst);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    reviews.gate_next_load(entered_tx, release_rx);
    let done = refresh(&app);
    assert!(app.wait_until(|_| entered_rx.try_recv().is_ok()));
    save_tx.send(()).expect("release the save");
    assert!(app.wait_until(|_| !desktop.feedback_write_state().0));
    release_tx.send(()).expect("release the listing");
    assert!(app.wait_until(|_| done.get()));
    assert_eq!(review(), ("new".into(), true));

    let done = refresh(&app);
    assert!(app.wait_until(|_| done.get()));
    assert_eq!(review(), ("new".into(), false));
}

#[test]
fn picker_reply_waits_while_a_feedback_save_is_pending() {
    use reviu_core::app::state::Msg;

    let events = Arc::new(Mutex::new(Vec::new()));
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview {
            note: "old".into(),
            ..WorkspaceReview::default()
        },
        events.clone(),
        Some(SaveGate {
            started: Mutex::new(started_tx),
            release: Mutex::new(release_rx),
        }),
    ));
    let root = PathBuf::from("/work/repo");
    let old_vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let (desktop, mut app) = mount(old_vcs, reviews.clone(), Arc::default(), &root);
    wait_text(&mut app, "repo_state", "ready");
    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.diff.ready().is_some())
    }));
    let picker_vcs = Arc::new(RecordingVcs::new(
        "picker",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "a-head")],
        events.clone(),
    ));
    let done = start_switch_with(&app, &desktop, root.clone(), picker_vcs);
    let reply_pending = || {
        desktop
            .results
            .lock()
            .items
            .iter()
            .any(|reply| matches!(reply, super::Reply::Project { .. }))
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !reply_pending() {
        assert!(
            std::time::Instant::now() < deadline,
            "picker reply did not reach the queue"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "new".into(),
    });
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("feedback save reaches the gate");
    assert!(
        app.wait_until(|_| !reply_pending()),
        "picker reply stayed queued instead of waiting for the pending save"
    );
    assert_eq!(app.text("route"), "workspace");
    app.click("theme-dark");
    wait_text(&mut app, "theme_choice", "dark");
    assert_eq!(app.text("route"), "workspace");
    release_tx.send(()).expect("release feedback save");
    assert_eq!(wait_switch(&mut app, &done), Ok(true));
    wait_text(&mut app, "route", "home");
    assert_eq!(desktop.state.borrow().workspaces[0].review.note, "new");
    assert!(
        events
            .lock()
            .expect("events lock")
            .iter()
            .filter(|event| event.as_str() == "review.load:a")
            .count()
            >= 3,
        "picker did not reread after the pending feedback save"
    );
    assert_eq!(
        reviews
            .saved
            .lock()
            .expect("saved lock")
            .last()
            .expect("saved")
            .3,
        "new"
    );
}

#[path = "tests/refresh.rs"]
mod refresh;
