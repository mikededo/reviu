use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use reviu_core::app::state::Ports;
use reviu_core::domain::diff::Diff;
use reviu_core::domain::guide::Guide;
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::settings::Settings;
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
		table.insert(
			out,
			card.name .. ":" .. card.status .. ":" .. card.stats.state
		)
	end
	return table.concat(out, ",")
end

return ui.column {
	w_full = true,
	h_full = true,
	items = "start",
	ui.row {
		ui.button { id = "reload", "reload", on_click = function() dispatch("reload") end },
		ui.button { id = "review-on", "on", on_click = function() dispatch("set_reviewed", { workspace = "a", reviewed = true }) end },
		ui.button { id = "review-off", "off", on_click = function() dispatch("set_reviewed", { workspace = "a", reviewed = false }) end },
	},
	ui.text { id = "repo_state", function() return model:get().repo_state end },
	ui.text { id = "notice", function() return tostring(model:get().notice or "") end },
	ui.text { id = "home", home },
}
"#;

struct LoadGate {
    entered: Mutex<mpsc::Sender<()>>,
    release: Mutex<mpsc::Receiver<()>>,
}

struct FakeReviewStore {
    stored: Mutex<WorkspaceReview>,
    load_calls: AtomicUsize,
    gate: Option<LoadGate>,
    saved: Mutex<Option<mpsc::Sender<()>>>,
}

impl ReviewStore for FakeReviewStore {
    fn load(&self, _repo: &Repo, _workspace: &str) -> Result<WorkspaceReview, PortError> {
        let snapshot = self.stored.lock().expect("stored lock").clone();
        if self.load_calls.fetch_add(1, Ordering::SeqCst) == 1
            && let Some(gate) = &self.gate
        {
            gate.entered
                .lock()
                .expect("entered lock")
                .send(())
                .expect("signal load entered");
            gate.release
                .lock()
                .expect("release lock")
                .recv()
                .expect("wait for load release");
        }
        Ok(snapshot)
    }

    fn save(
        &self,
        _repo: &Repo,
        _workspace: &str,
        review: &WorkspaceReview,
    ) -> Result<(), PortError> {
        *self.stored.lock().expect("stored lock") = review.clone();
        if let Some(saved) = self.saved.lock().expect("saved lock").take() {
            let _ = saved.send(());
        }
        Ok(())
    }
}

struct FakeVcs {
    diff_calls: AtomicUsize,
    stats_done: Mutex<Option<mpsc::Sender<()>>>,
}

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
                commit: CommitId::new("bbbbbbbbbbbb2222"),
                change: ChangeId::new("change-a"),
                description: "a description".to_string(),
            },
            is_default: false,
            kind: Default::default(),
            active_at: None,
        }])
    }

    fn diff(&self, _repo: &Repo, _ws: &Workspace, _snapshot: Snapshot) -> Result<Diff, PortError> {
        let call = self.diff_calls.fetch_add(1, Ordering::SeqCst);
        if call == 1
            && let Some(done) = self.stats_done.lock().expect("stats done lock").take()
        {
            let _ = done.send(());
        }
        Ok(Diff {
            range: DiffRange {
                base: CommitId::new("aaaaaaaaaaaa1111"),
                head: CommitId::new("bbbbbbbbbbbb2222"),
            },
            files: Vec::new(),
        })
    }
}

struct FakeSettingsStore;

impl SettingsStore for FakeSettingsStore {
    fn load(&self) -> Result<Settings, PortError> {
        Ok(Settings::default())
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
fn mount(ports: Ports) -> TestApp {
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
    app
}

fn wait_text(app: &mut TestApp, id: &str, expected: &str) {
    let ok = app.wait_until(|app| app.text(id) == expected);
    assert!(ok, "`{id}` was {:?}, expected {expected:?}", app.text(id));
}

#[test]
fn optimistic_review_edit_during_blocked_repo_load_survives_stale_reply() {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (saved_tx, saved_rx) = mpsc::channel();
    let (stats_tx, stats_rx) = mpsc::channel();
    let ports = Ports {
        vcs: Arc::new(FakeVcs {
            diff_calls: AtomicUsize::new(0),
            stats_done: Mutex::new(Some(stats_tx)),
        }),
        reviews: Arc::new(FakeReviewStore {
            stored: Mutex::new(WorkspaceReview::default()),
            load_calls: AtomicUsize::new(0),
            gate: Some(LoadGate {
                entered: Mutex::new(entered_tx),
                release: Mutex::new(release_rx),
            }),
            saved: Mutex::new(Some(saved_tx)),
        }),
        guides: Arc::new(FakeGuideStore),
        answers: Arc::new(NoAnswers),
        threads: Arc::new(NoThreads) as Arc<dyn Threads>,
        pull_requests: Arc::new(NoPullRequests),
        settings: Arc::new(FakeSettingsStore),
        config: Arc::new(crate::project::MemoryConfig::default()),
        launcher: Arc::new(crate::project::MacLauncher),
        vcs_for: Arc::new(crate::repository::PathVcs::default()),
    };
    let mut app = mount(ports);

    wait_text(&mut app, "repo_state", "ready");
    wait_text(&mut app, "home", "a:unreviewed:ready");

    app.click("reload");
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("repo load reaches the review read");

    app.click("review-on");
    saved_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("review save completes while the repo read is blocked");

    release_tx.send(()).expect("release the stale repo read");
    let applied = app.wait_until(|_| stats_rx.try_recv().is_ok());
    assert!(applied, "repo load reply is applied");

    wait_text(&mut app, "home", "a:reviewed:ready");
    wait_text(&mut app, "notice", "");
}
