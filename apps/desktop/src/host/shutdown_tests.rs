use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use reviu_core::app::state::{Msg, Ports, ThemeChoice};
use reviu_core::domain::diff::Diff;
use reviu_core::domain::guide::Guide;
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::settings::{DiffLayout, Settings};
use reviu_core::domain::workspace::{ChangeId, CommitId, DiffRange, Repo, Revision, Workspace};
use reviu_core::ports::{
    GuideStore, PortError, ReviewStore, SettingsStore, Snapshot, Threads, Vcs,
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
		table.insert(out, card.name .. ":" .. card.status)
	end
	return table.concat(out, ",")
end

return ui.column {
	w_full = true,
	h_full = true,
	items = "start",
	ui.row {
		ui.button { id = "review-on", "on", on_click = function() dispatch("set_reviewed", { workspace = "a", reviewed = true }) end },
		ui.button { id = "review-off", "off", on_click = function() dispatch("set_reviewed", { workspace = "a", reviewed = false }) end },
		ui.button { id = "theme-light", "light", on_click = function() dispatch("set_theme", "light") end },
	},
	ui.text { id = "repo_state", function() return model:get().repo_state end },
	ui.text { id = "theme", function() return model:get().theme end },
	ui.text { id = "home", home },
}
"#;

struct FakeVcs;

impl Vcs for FakeVcs {
    fn repo(&self, cwd: &Path) -> Result<Repo, PortError> {
        Ok(Repo {
            root: cwd.to_path_buf(),
            name: "reviu".to_string(),
        })
    }

    fn workspaces(&self, _repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        Ok(vec![Workspace {
            name: "a".to_string(),
            path: PathBuf::from("/repo/a"),
            head: Revision {
                commit: CommitId::new("a-head"),
                change: ChangeId::new("change-a"),
                description: "a description".to_string(),
            },
            is_default: false,
            kind: Default::default(),
            active_at: None,
        }])
    }

    fn diff(&self, _repo: &Repo, _ws: &Workspace, _snapshot: Snapshot) -> Result<Diff, PortError> {
        Ok(Diff {
            range: DiffRange {
                base: CommitId::new("aaaaaaaaaaaa1111"),
                head: CommitId::new("bbbbbbbbbbbb2222"),
            },
            files: Vec::new(),
        })
    }
}

struct SaveGate {
    started: Mutex<mpsc::Sender<()>>,
    release: Mutex<mpsc::Receiver<()>>,
}

struct FakeReviewStore {
    gate: Option<SaveGate>,
    first: AtomicBool,
    completed: Arc<Mutex<Vec<String>>>,
}

impl ReviewStore for FakeReviewStore {
    fn load(&self, _repo: &Repo, _workspace: &str) -> Result<WorkspaceReview, PortError> {
        Ok(WorkspaceReview::default())
    }

    fn save(
        &self,
        _repo: &Repo,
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
                .expect("signal first save");
            gate.release
                .lock()
                .expect("release lock")
                .recv()
                .expect("wait for release");
        }
        self.completed.lock().expect("completed lock").push(format!(
            "review:{workspace}:{}",
            review.reviewed_at.is_some()
        ));
        Ok(())
    }
}

struct FakeSettingsStore {
    completed: Arc<Mutex<Vec<String>>>,
}

impl SettingsStore for FakeSettingsStore {
    fn load(&self) -> Result<Settings, PortError> {
        Ok(Settings {
            theme: ThemeChoice::Dark,
            layout: DiffLayout::Unified,
            ..Settings::default()
        })
    }

    fn save(&self, settings: &Settings) -> Result<(), PortError> {
        let theme = match settings.theme {
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
            ThemeChoice::System => "system",
        };
        self.completed
            .lock()
            .expect("completed lock")
            .push(format!("settings:{theme}"));
        Ok(())
    }

    fn guide_rules(&self, _repo: &Repo) -> Result<String, PortError> {
        Ok(String::new())
    }

    fn save_guide_rules(&self, _repo: &Repo, _rules: &str) -> Result<(), PortError> {
        Ok(())
    }
}

struct FakeGuideStore;

impl GuideStore for FakeGuideStore {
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
fn mount(ports: Ports) -> (TestApp, Rc<Desktop>) {
    let slot: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::new(RefCell::new(None));
    let set = slot.clone();
    let app = TestApp::new(move |runtime| {
        let host = ScriptHost::inline(runtime, "fixture", FIXTURE);
        let desktop = install(&host, runtime, ports, PathBuf::from("/work/repo"), || false);
        *set.borrow_mut() = Some(desktop);
        host
    });
    let desktop = slot.borrow().clone().expect("desktop installed");
    app.executor.borrow_mut().spawn(desktop.clone().run());
    desktop.start();
    app.frames(1);
    (app, desktop)
}

fn wait_text(app: &mut TestApp, id: &str, expected: &str) {
    let ok = app.wait_until(|app| app.text(id) == expected);
    assert!(ok, "`{id}` was {:?}, expected {expected:?}", app.text(id));
}

#[test]
fn shutdown_drains_pending_saves_in_order_and_stops_enqueuing() {
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let completed = Arc::new(Mutex::new(Vec::new()));
    let ports = Ports {
        vcs: Arc::new(FakeVcs),
        reviews: Arc::new(FakeReviewStore {
            gate: Some(SaveGate {
                started: Mutex::new(started_tx),
                release: Mutex::new(release_rx),
            }),
            first: AtomicBool::new(true),
            completed: completed.clone(),
        }),
        guides: Arc::new(FakeGuideStore),
        answers: Arc::new(NoAnswers),
        threads: Arc::new(NoThreads) as Arc<dyn Threads>,
        pull_requests: Arc::new(NoPullRequests),
        settings: Arc::new(FakeSettingsStore {
            completed: completed.clone(),
        }),
        config: Arc::new(crate::project::MemoryConfig::with_projects(vec![
            PathBuf::from("/work/repo"),
        ])),
        launcher: Arc::new(crate::project::MacLauncher),
        vcs_for: Arc::new(crate::repository::PathVcs::default()),
    };
    let (mut app, desktop) = mount(ports);

    wait_text(&mut app, "repo_state", "ready");
    wait_text(&mut app, "theme", "dark");
    wait_text(&mut app, "home", "a:unreviewed");

    app.click("review-on");
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the first review save starts");
    app.click("review-off");
    app.click("theme-light");
    assert!(completed.lock().expect("completed lock").is_empty());

    let (go_tx, go_rx) = mpsc::channel();
    let helper = thread::spawn(move || {
        go_rx.recv().expect("wait for shutdown call");
        thread::sleep(Duration::from_millis(100));
        release_tx.send(()).expect("release first save");
    });
    go_tx.send(()).expect("signal helper");
    desktop.shutdown();
    helper.join().expect("helper joins");

    assert_eq!(
        completed.lock().expect("completed lock").as_slice(),
        ["review:a:true", "review:a:false", "settings:light"]
    );

    desktop.apply(Msg::SetTheme(ThemeChoice::Dark));
    assert!(
        desktop.saver.borrow().is_none(),
        "shutdown must not recreate the save worker"
    );
    assert_eq!(completed.lock().expect("completed lock").len(), 3);
    desktop.shutdown();
    assert_eq!(completed.lock().expect("completed lock").len(), 3);
}
