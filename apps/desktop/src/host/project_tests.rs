use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use reviu_core::app::state::Ports;
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::guide::Guide;
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::settings::Settings;
use reviu_core::domain::workspace::{ChangeId, CommitId, DiffRange, Repo, Revision, Workspace};
use reviu_core::ports::{
    GuideStore, PortError, ReviewStore, SettingsStore, Snapshot, Threads, Vcs,
};
use zgx_script::ScriptHost;
use zgx_script::testing::TestApp;

use super::{Desktop, NoThreads, install};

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
		table.insert(out, card.name .. ":" .. card.status)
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
    Workspace {
        name: name.to_string(),
        path: PathBuf::from(format!("/repo/{name}")),
        head: Revision {
            commit: CommitId::new(head),
            change: ChangeId::new(format!("change-{name}")),
            description: format!("{name} description"),
        },
        is_default: false,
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

struct RecordingVcs {
    prefix: &'static str,
    repo: Repo,
    workspaces: Vec<Workspace>,
    events: Arc<Mutex<Vec<String>>>,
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
        }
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
        Ok(self.repo.clone())
    }

    fn workspaces(&self, _repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        self.record("workspaces".to_string());
        Ok(self.workspaces.clone())
    }

    fn diff(&self, _repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError> {
        self.record(format!("diff:{}:{snapshot:?}", ws.name));
        Ok(diff_of("a.rs", ws.head.commit.as_str()))
    }
}

struct SaveGate {
    started: Mutex<mpsc::Sender<()>>,
    release: Mutex<mpsc::Receiver<()>>,
}

struct FakeReviews {
    load: WorkspaceReview,
    events: Arc<Mutex<Vec<String>>>,
    saved: Mutex<Vec<(PathBuf, String, bool)>>,
    gate: Option<SaveGate>,
    first: AtomicBool,
    fail_load: AtomicBool,
    fail_save: AtomicBool,
}

impl FakeReviews {
    fn new(load: WorkspaceReview, events: Arc<Mutex<Vec<String>>>, gate: Option<SaveGate>) -> Self {
        Self {
            load,
            events,
            saved: Mutex::new(Vec::new()),
            gate,
            first: AtomicBool::new(true),
            fail_load: AtomicBool::new(false),
            fail_save: AtomicBool::new(false),
        }
    }
}

impl ReviewStore for FakeReviews {
    fn load(&self, _repo: &Repo, workspace: &str) -> Result<WorkspaceReview, PortError> {
        self.events
            .lock()
            .expect("events lock")
            .push(format!("review.load:{workspace}"));
        if self.fail_load.load(Ordering::SeqCst) {
            return Err(PortError::Io(std::io::Error::other("review load failed")));
        }
        Ok(self.load.clone())
    }

    fn save(
        &self,
        repo: &Repo,
        workspace: &str,
        review: &WorkspaceReview,
    ) -> Result<(), PortError> {
        if let Some(gate) = &self.gate
            && self.first.swap(false, Ordering::SeqCst)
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
        self.saved.lock().expect("saved lock").push((
            repo.root.clone(),
            workspace.to_string(),
            review.reviewed_at.is_some(),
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
}

struct FakeGuides;

impl GuideStore for FakeGuides {
    fn latest(&self, _repo: &Repo, _workspace: &str) -> Result<Option<Guide>, PortError> {
        Ok(None)
    }

    fn path_for(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _head: &CommitId,
    ) -> Result<PathBuf, PortError> {
        Ok(PathBuf::new())
    }
}

fn mount(
    vcs: Arc<dyn Vcs>,
    reviews: Arc<FakeReviews>,
    settings: Arc<RecordingSettings>,
    cwd: &Path,
) -> (Rc<Desktop>, TestApp) {
    let slot: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::new(RefCell::new(None));
    let set = slot.clone();
    let ports = Ports {
        vcs,
        reviews: reviews as Arc<dyn ReviewStore>,
        guides: Arc::new(FakeGuides) as Arc<dyn GuideStore>,
        threads: Arc::new(NoThreads) as Arc<dyn Threads>,
        settings: settings as Arc<dyn SettingsStore>,
    };
    let cwd = cwd.to_path_buf();
    let app = TestApp::new(move |runtime| {
        let host = ScriptHost::inline(runtime, "fixture", FIXTURE);
        let desktop = install(&host, ports, cwd, || false);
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
    assert!(!app.text("home").contains("a:"));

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
    assert!(!app.text("home").contains("other"));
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
}

#[test]
fn failed_pending_save_notice_survives_project_switch() {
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
    release_tx.send(()).expect("release failing save");

    let result = wait_switch(&mut app, &done);
    assert_eq!(result, Ok(true));
    wait_text(&mut app, "repo_state", "ready");
    wait_text(&mut app, "route", "home");
    wait_text(&mut app, "notice", "No se pudo guardar");
    wait_contains(&mut app, "home", "n:unreviewed");
    assert!(reviews.saved.lock().expect("saved lock").is_empty());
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
    let done = start_switch_with(&app, &desktop, PathBuf::from("/work/other"), new_vcs);
    release_tx.send(()).expect("release failing save");

    let result = wait_switch(&mut app, &done);
    assert_eq!(result, Ok(true));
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
    assert!(reviews.saved.lock().expect("saved lock").is_empty());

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
        vec![workspace("a", "other-head")],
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
    let new_key = app.text("workspace_key");
    assert!(old_key.contains("/work/repo"), "old key: {old_key:?}");
    assert!(new_key.contains("/work/other"), "new key: {new_key:?}");
}

#[path = "tests/refresh.rs"]
mod refresh;
