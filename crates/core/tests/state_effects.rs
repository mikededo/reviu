#[path = "support/project_ports.rs"]
mod project_ports;

use project_ports::{NoConfig, NoLauncher, SameVcs};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use reviu_core::app::state::{
    AppState, DiffStats, Effect, Load, Msg, Ports, WorkspaceEntry, run_background_effect,
    run_effect, update,
};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::guide::Guide;
use reviu_core::domain::review::{FeedbackAnswer, WorkspaceReview};
use reviu_core::domain::settings::{DiffLayout, Settings, ThemeChoice};
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, Repo, RepoPath, Revision, Workspace,
};
use reviu_core::ports::{
    GuideStore, PortError, ReviewStore, SettingsStore, Snapshot, ThreadInfo, Threads, Vcs,
};

#[path = "state_effects/feedback.rs"]
mod feedback;

#[derive(Clone, Default)]
struct CallLog(Arc<Mutex<Vec<String>>>);

impl CallLog {
    fn push(&self, entry: impl Into<String>) {
        self.0.lock().expect("call log lock").push(entry.into());
    }

    fn entries(&self) -> Vec<String> {
        self.0.lock().expect("call log lock").clone()
    }
}

fn port_err(message: String) -> PortError {
    PortError::Io(std::io::Error::other(message))
}

struct FakeVcs {
    repo: Result<Repo, String>,
    workspaces: Result<Vec<Workspace>, String>,
    diff: Result<Diff, String>,
    log: CallLog,
}

impl Vcs for FakeVcs {
    fn repo(&self, cwd: &Path) -> Result<Repo, PortError> {
        self.log.push(format!("repo:{}", cwd.display()));
        self.repo.clone().map_err(port_err)
    }

    fn workspaces(&self, repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        self.log.push(format!("workspaces:{}", repo.name));
        self.workspaces.clone().map_err(port_err)
    }

    fn diff(&self, repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError> {
        self.log
            .push(format!("diff:{}:{}:{snapshot:?}", repo.name, ws.name));
        self.diff.clone().map_err(port_err)
    }

    fn file_at(&self, _: &Workspace, _: &CommitId, path: &RepoPath) -> Result<String, PortError> {
        self.log.push(format!("file_at:{}", path.as_str()));
        Err(PortError::InvalidData("no file content".into()))
    }

    fn compare(
        &self,
        repo: &Repo,
        ws: &Workspace,
        base: &CommitId,
        head: Option<&CommitId>,
        snapshot: Snapshot,
    ) -> Result<Diff, PortError> {
        self.log.push(format!(
            "compare:{}:{}:{base}:{}:{snapshot:?}",
            repo.name,
            ws.name,
            head.map_or("working-copy", CommitId::as_str)
        ));
        self.diff.clone().map_err(port_err)
    }
}

struct IncrementalVcs {
    diff: Diff,
    outcome: Arc<Mutex<Result<Option<Diff>, String>>>,
    log: CallLog,
}

impl Vcs for IncrementalVcs {
    fn repo(&self, _cwd: &Path) -> Result<Repo, PortError> {
        Ok(repo())
    }

    fn workspaces(&self, _repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        Ok(Vec::new())
    }

    fn diff(&self, _repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError> {
        self.log.push(format!("diff:{}:{snapshot:?}", ws.name));
        Ok(self.diff.clone())
    }

    fn diff_if_changed(
        &self,
        _repo: &Repo,
        ws: &Workspace,
        snapshot: Snapshot,
        previous: &Diff,
    ) -> Result<Option<Diff>, PortError> {
        self.log.push(format!(
            "diff_if_changed:{}:{snapshot:?}:{}:{}",
            ws.name, previous.range.base, previous.range.head
        ));
        self.outcome
            .lock()
            .expect("outcome lock")
            .clone()
            .map_err(port_err)
    }
}

struct FakeReviewStore {
    handoffs: BTreeMap<PathBuf, String>,
    load: Result<WorkspaceReview, String>,
    save: Result<(), String>,
    saved: Mutex<Vec<(String, WorkspaceReview)>>,
    log: CallLog,
}

impl ReviewStore for FakeReviewStore {
    fn handoff_thread(&self, _: &Repo, checkout: &Path) -> Result<Option<String>, PortError> {
        Ok(self.handoffs.get(checkout).cloned())
    }

    fn load(&self, repo: &Repo, workspace: &str) -> Result<WorkspaceReview, PortError> {
        self.log
            .push(format!("review.load:{}:{}", repo.name, workspace));
        self.load.clone().map_err(port_err)
    }

    fn save(
        &self,
        _repo: &Repo,
        workspace: &str,
        review: &WorkspaceReview,
    ) -> Result<(), PortError> {
        self.log.push(format!("review.save:{workspace}"));
        match &self.save {
            Ok(()) => {
                self.saved
                    .lock()
                    .expect("saved lock")
                    .push((workspace.to_string(), review.clone()));
                Ok(())
            }
            Err(text) => Err(port_err(text.clone())),
        }
    }
}

struct FakeGuideStore {
    log: CallLog,
    answers: Mutex<Result<BTreeMap<String, FeedbackAnswer>, String>>,
}

impl reviu_core::ports::AnswerStore for FakeGuideStore {
    fn load(
        &self,
        _repo: &Repo,
        _workspace: &str,
    ) -> Result<BTreeMap<String, FeedbackAnswer>, PortError> {
        self.answers
            .lock()
            .expect("answers lock")
            .clone()
            .map_err(port_err)
    }
}

impl GuideStore for FakeGuideStore {
    fn load(&self, _repo: &Repo, _workspace: &str) -> Result<Option<Guide>, PortError> {
        self.log.push("guide.load");
        Ok(None)
    }

    fn save(&self, _repo: &Repo, _workspace: &str, _guide: &Guide) -> Result<(), PortError> {
        self.log.push("guide.save");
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

struct FakeThreads {
    threads: Result<Vec<ThreadInfo>, String>,
    log: CallLog,
}

impl Threads for FakeThreads {
    fn for_workspace(&self, workspace_path: &Path) -> Result<Vec<ThreadInfo>, PortError> {
        self.log
            .push(format!("threads:{}", workspace_path.display()));
        self.threads.clone().map_err(port_err)
    }

    fn candidates(
        &self,
        _repo: &Repo,
        _workspace_path: &Path,
    ) -> Result<Vec<ThreadInfo>, PortError> {
        Ok(Vec::new())
    }

    fn send(&self, _thread_id: &str, _message: &str) -> Result<(), PortError> {
        Err(PortError::InvalidData("threads unavailable".into()))
    }

    fn start(&self, _repo: &Repo, _title: &str, _message: &str) -> Result<ThreadInfo, PortError> {
        Err(PortError::InvalidData("threads unavailable".into()))
    }
}

struct FakeSettingsStore {
    load: Result<Settings, String>,
    save: Result<(), String>,
    rules: Result<String, String>,
    save_rules: Result<(), String>,
    log: CallLog,
}

impl SettingsStore for FakeSettingsStore {
    fn load(&self) -> Result<Settings, PortError> {
        self.log.push("settings.load");
        self.load.clone().map_err(port_err)
    }

    fn save(&self, settings: &Settings) -> Result<(), PortError> {
        self.log.push(format!(
            "settings.save:{:?}:{:?}",
            settings.theme, settings.layout
        ));
        self.save.clone().map_err(port_err)
    }

    fn guide_rules(&self, repo: &Repo) -> Result<String, PortError> {
        self.log.push(format!("rules.load:{}", repo.name));
        self.rules.clone().map_err(port_err)
    }

    fn save_guide_rules(&self, repo: &Repo, rules: &str) -> Result<(), PortError> {
        self.log.push(format!("rules.save:{}:{rules}", repo.name));
        self.save_rules.clone().map_err(port_err)
    }
}

struct Harness {
    vcs: Arc<FakeVcs>,
    reviews: Arc<FakeReviewStore>,
    guides: Arc<FakeGuideStore>,
    threads: Arc<FakeThreads>,
    settings: Arc<FakeSettingsStore>,
    log: CallLog,
}

impl Harness {
    fn ports(&self) -> Ports {
        Ports {
            vcs: self.vcs.clone(),
            reviews: self.reviews.clone(),
            guides: self.guides.clone(),
            answers: self.guides.clone() as Arc<dyn reviu_core::ports::AnswerStore>,
            threads: self.threads.clone(),
            settings: self.settings.clone(),
            config: Arc::new(NoConfig),
            launcher: Arc::new(NoLauncher),
            vcs_for: Arc::new(SameVcs(self.vcs.clone())),
            pull_requests: Arc::new(reviu_core::ports::NoPullRequests),
        }
    }

    fn calls(&self) -> Vec<String> {
        self.log.entries()
    }
}

fn added_patch(path: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/{path}\n\
@@ -0,0 +1 @@\n\
+x\n"
    )
}

fn diff_of(paths: &[&str], head: &str) -> Diff {
    let patch: String = paths.iter().map(|path| added_patch(path)).collect();
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new(head),
        },
        files: parse_git_patch(&patch).expect("fixture patch parses"),
    }
}

fn repo() -> Repo {
    Repo {
        root: PathBuf::from("/repo"),
        name: "reviu".to_string(),
    }
}

fn workspace(name: &str) -> Workspace {
    Workspace {
        name: name.to_string(),
        path: PathBuf::from(format!("/repo/{name}")),
        head: Revision {
            commit: CommitId::new(format!("{name}-head")),
            change: ChangeId::new(format!("change-{name}")),
            description: format!("{name} description"),
        },
        is_default: name == "default",
        kind: Default::default(),
        active_at: None,
    }
}

fn thread(id: &str) -> ThreadInfo {
    ThreadInfo {
        id: id.to_string(),
        title: format!("Thread {id}"),
        working: false,
        awaiting_user: false,
        url: format!("https://t3.example/{id}"),
        updated_at: String::new(),
        here: false,
    }
}

fn new_harness() -> Harness {
    let log = CallLog::default();
    Harness {
        vcs: Arc::new(FakeVcs {
            repo: Ok(repo()),
            workspaces: Ok(vec![workspace("a"), workspace("b")]),
            diff: Ok(diff_of(&["a.rs"], "head")),
            log: log.clone(),
        }),
        reviews: Arc::new(FakeReviewStore {
            handoffs: BTreeMap::new(),
            load: Ok(WorkspaceReview::default()),
            save: Ok(()),
            saved: Mutex::new(Vec::new()),
            log: log.clone(),
        }),
        guides: Arc::new(FakeGuideStore {
            log: log.clone(),
            answers: Mutex::new(Ok(BTreeMap::new())),
        }),
        threads: Arc::new(FakeThreads {
            threads: Ok(vec![thread("t1")]),
            log: log.clone(),
        }),
        settings: Arc::new(FakeSettingsStore {
            load: Ok(Settings::default()),
            save: Ok(()),
            rules: Ok(String::new()),
            save_rules: Ok(()),
            log: log.clone(),
        }),
        log,
    }
}

#[test]
fn patch_only_outlines_need_no_file_content_from_vcs() {
    let harness = new_harness();
    let ports = harness.ports();
    let mut diff = diff_of(&[], "a-head");
    let patch = added_patch("added.test.ts").replace("+x", "+it('added', fn)")
        + "diff --git a/deleted.test.ts b/deleted.test.ts\ndeleted file mode 100644\n--- a/deleted.test.ts\n+++ /dev/null\n@@ -1 +0,0 @@\n-it('deleted', fn)\n";
    diff.files = parse_git_patch(&patch).unwrap();
    let diff = Arc::new(diff);
    for file in 0..2 {
        let reply = run_effect(
            &ports,
            Effect::LoadContext {
                request: 1,
                workspace: workspace("a"),
                diff: diff.clone(),
                file,
                gap: 0,
                whole: true,
                previous: None,
            },
        );
        assert!(matches!(
            reply,
            Msg::OutlineLoaded {
                outline: Some(_),
                ..
            }
        ));
    }
    assert!(harness.calls().is_empty());
}

#[test]
fn load_settings_returns_loaded_settings() {
    let mut harness = new_harness();
    let expected = Settings {
        theme: ThemeChoice::Dark,
        layout: DiffLayout::Split,
        ..Settings::default()
    };
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings fake")
        .load = Ok(expected.clone());
    let ports = harness.ports();
    let msg = run_effect(&ports, Effect::LoadSettings);
    assert_eq!(msg, Msg::SettingsLoaded(Ok(expected)));
    assert_eq!(harness.calls(), vec!["settings.load"]);
}

#[test]
fn load_settings_reports_failure_instead_of_defaulting() {
    let mut harness = new_harness();
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings fake")
        .load = Err("broken".to_string());
    let ports = harness.ports();
    let msg = run_effect(&ports, Effect::LoadSettings);
    assert_eq!(msg, Msg::SettingsLoaded(Err("broken".to_string())));
    assert_eq!(harness.calls(), vec!["settings.load"]);
}

#[test]
fn save_settings_returns_saved_result() {
    let harness = new_harness();
    let settings = Settings {
        theme: ThemeChoice::Light,
        layout: DiffLayout::Split,
        ..Settings::default()
    };
    let ports = harness.ports();
    let msg = run_effect(&ports, Effect::SaveSettings(settings.clone()));
    assert_eq!(msg, Msg::Saved(Ok(())));
    assert_eq!(harness.calls(), vec!["settings.save:Light:Split"]);

    let mut failing = new_harness();
    Arc::get_mut(&mut failing.settings)
        .expect("unique settings fake")
        .save = Err("denied".to_string());
    let ports = failing.ports();
    let msg = run_effect(&ports, Effect::SaveSettings(settings));
    assert_eq!(msg, Msg::Saved(Err("denied".to_string())));
}

#[test]
fn save_review_returns_saved_result() {
    let harness = new_harness();
    let review = WorkspaceReview {
        hidden: true,
        ..WorkspaceReview::default()
    };
    let effect = Effect::SaveReview {
        repo: repo(),
        workspace: "a".to_string(),
        review: review.clone(),
    };
    let ports = harness.ports();
    let msg = run_effect(&ports, effect.clone());
    assert_eq!(msg, Msg::Saved(Ok(())));
    assert_eq!(harness.calls(), vec!["review.save:a"]);

    let mut failing = new_harness();
    Arc::get_mut(&mut failing.reviews)
        .expect("unique review fake")
        .save = Err("read only".to_string());
    let ports = failing.ports();
    let msg = run_effect(&ports, effect);
    assert_eq!(msg, Msg::Saved(Err("read only".to_string())));
}

#[test]
fn load_and_save_guide_rules_call_the_settings_store() {
    let mut harness = new_harness();
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings fake")
        .rules = Ok("Reglas".into());
    let ports = harness.ports();
    let repo = repo();
    let msg = run_effect(&ports, Effect::LoadGuideRules { repo: repo.clone() });
    assert_eq!(
        msg,
        Msg::GuideRulesLoaded {
            repo: repo.clone(),
            result: Ok("Reglas".into()),
        }
    );
    assert_eq!(harness.calls(), vec!["rules.load:reviu"]);

    let msg = run_effect(
        &harness.ports(),
        Effect::SaveGuideRules {
            repo: repo.clone(),
            request: 1,
            rules: "Nuevas".into(),
        },
    );
    assert_eq!(
        msg,
        Msg::RepoGuideRulesSaved {
            repo: repo.clone(),
            request: 1,
            rules: "Nuevas".into(),
            result: Ok(())
        }
    );
    assert_eq!(
        harness.calls(),
        vec!["rules.load:reviu", "rules.save:reviu:Nuevas"]
    );

    let mut failing = new_harness();
    Arc::get_mut(&mut failing.settings)
        .expect("unique settings fake")
        .rules = Err("denied".into());
    Arc::get_mut(&mut failing.settings)
        .expect("unique settings fake")
        .save_rules = Err("read only".into());
    let ports = failing.ports();
    assert_eq!(
        run_effect(&ports, Effect::LoadGuideRules { repo: repo.clone() }),
        Msg::GuideRulesLoaded {
            repo: repo.clone(),
            result: Err("denied".into()),
        }
    );
    assert_eq!(
        run_effect(
            &ports,
            Effect::SaveGuideRules {
                repo: repo.clone(),
                request: 2,
                rules: "Otra".into(),
            }
        ),
        Msg::RepoGuideRulesSaved {
            repo,
            request: 2,
            rules: "Otra".into(),
            result: Err("read only".into())
        }
    );
}

#[test]
fn load_repo_loads_workspaces_reviews_and_threads() {
    let mut harness = new_harness();
    let review = WorkspaceReview {
        reviewed_at: Some(CommitId::new("head")),
        ..WorkspaceReview::default()
    };
    Arc::get_mut(&mut harness.reviews)
        .expect("unique review fake")
        .load = Ok(review.clone());
    let ports = harness.ports();
    let msg = run_effect(
        &ports,
        Effect::LoadRepo {
            cwd: PathBuf::from("/work"),
        },
    );
    let expected = Msg::RepoLoaded(Ok((
        repo(),
        vec![
            WorkspaceEntry {
                workspace: workspace("a"),
                review: review.clone(),
                review_error: None,
                threads: vec![thread("t1")],
                stats: Load::Idle,
            },
            WorkspaceEntry {
                workspace: workspace("b"),
                review,
                review_error: None,
                threads: vec![thread("t1")],
                stats: Load::Idle,
            },
        ],
    )));
    assert_eq!(msg, expected);
    assert_eq!(
        harness.calls(),
        vec![
            "repo:/work",
            "workspaces:reviu",
            "review.load:reviu:a",
            "threads:/repo/a",
            "review.load:reviu:b",
            "threads:/repo/b",
        ]
    );
}

#[test]
fn load_repo_exposes_review_error_and_empty_threads_when_stores_fail() {
    let mut harness = new_harness();
    {
        let reviews = Arc::get_mut(&mut harness.reviews).expect("unique review fake");
        reviews.load = Err("review broken".to_string());
    }
    Arc::get_mut(&mut harness.threads)
        .expect("unique threads fake")
        .threads = Err("threads broken".to_string());
    let ports = harness.ports();
    let msg = run_effect(
        &ports,
        Effect::LoadRepo {
            cwd: PathBuf::from("/work"),
        },
    );
    let expected = Msg::RepoLoaded(Ok((
        repo(),
        vec![
            WorkspaceEntry {
                workspace: workspace("a"),
                review: WorkspaceReview::default(),
                review_error: Some("review broken".to_string()),
                threads: Vec::new(),
                stats: Load::Idle,
            },
            WorkspaceEntry {
                workspace: workspace("b"),
                review: WorkspaceReview::default(),
                review_error: Some("review broken".to_string()),
                threads: Vec::new(),
                stats: Load::Idle,
            },
        ],
    )));
    assert_eq!(msg, expected);
    assert_eq!(
        harness.calls(),
        vec![
            "repo:/work",
            "workspaces:reviu",
            "review.load:reviu:a",
            "threads:/repo/a",
            "review.load:reviu:b",
            "threads:/repo/b",
        ]
    );
}

#[test]
fn load_repo_loads_threads_when_review_fails() {
    let mut harness = new_harness();
    Arc::get_mut(&mut harness.reviews)
        .expect("unique review fake")
        .load = Err("review broken".to_string());
    let ports = harness.ports();
    let msg = run_effect(
        &ports,
        Effect::LoadRepo {
            cwd: PathBuf::from("/work"),
        },
    );
    let Msg::RepoLoaded(Ok((_, entries))) = msg else {
        panic!("expected repo to load");
    };
    assert_eq!(entries.len(), 2);
    for entry in entries {
        assert_eq!(entry.review, WorkspaceReview::default());
        assert_eq!(entry.review_error, Some("review broken".to_string()));
        assert_eq!(entry.threads, vec![thread("t1")]);
    }
}

#[test]
fn load_repo_keeps_review_when_threads_fail() {
    let mut harness = new_harness();
    let review = WorkspaceReview {
        reviewed_at: Some(CommitId::new("head")),
        ..WorkspaceReview::default()
    };
    Arc::get_mut(&mut harness.reviews)
        .expect("unique review fake")
        .load = Ok(review.clone());
    Arc::get_mut(&mut harness.threads)
        .expect("unique threads fake")
        .threads = Err("threads broken".to_string());
    let ports = harness.ports();
    let msg = run_effect(
        &ports,
        Effect::LoadRepo {
            cwd: PathBuf::from("/work"),
        },
    );
    let Msg::RepoLoaded(Ok((_, entries))) = msg else {
        panic!("expected repo to load");
    };
    assert_eq!(entries.len(), 2);
    for entry in entries {
        assert_eq!(entry.review, review);
        assert_eq!(entry.review_error, None);
        assert!(entry.threads.is_empty());
    }
}

#[test]
fn load_repo_returns_error_when_vcs_repo_fails() {
    let mut harness = new_harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs fake")
        .repo = Err("not a repo".to_string());
    let ports = harness.ports();
    let msg = run_effect(
        &ports,
        Effect::LoadRepo {
            cwd: PathBuf::from("/work"),
        },
    );
    assert_eq!(msg, Msg::RepoLoaded(Err("not a repo".to_string())));
    assert_eq!(harness.calls(), vec!["repo:/work"]);
}

#[test]
fn load_repo_returns_error_when_vcs_workspaces_fails() {
    let mut harness = new_harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs fake")
        .workspaces = Err("jj failed".to_string());
    let ports = harness.ports();
    let msg = run_effect(
        &ports,
        Effect::LoadRepo {
            cwd: PathBuf::from("/work"),
        },
    );
    assert_eq!(msg, Msg::RepoLoaded(Err("jj failed".to_string())));
    assert_eq!(harness.calls(), vec!["repo:/work", "workspaces:reviu"]);
}

#[test]
fn parent_stats_compare_from_the_matched_tip_without_snapshotting() {
    let mut harness = new_harness();
    let diff = diff_of(&["own.rs"], "head");
    Arc::get_mut(&mut harness.vcs).unwrap().diff = Ok(diff.clone());
    let repo = repo();
    let msg = run_effect(
        &harness.ports(),
        Effect::LoadParentStats {
            repo: repo.clone(),
            workspace: workspace("child"),
            base: CommitId::new("parent-tip"),
            request: 12,
        },
    );
    assert_eq!(
        harness.calls(),
        ["compare:reviu:child:parent-tip:working-copy:Skip"]
    );
    assert_eq!(
        msg,
        Msg::ParentStatsLoaded {
            root: repo.root,
            workspace: "child".into(),
            request: 12,
            result: Ok(DiffStats::of(&diff)),
        }
    );
}

#[test]
fn load_stats_returns_full_diff_uses_skip_and_carries_request() {
    let mut harness = new_harness();
    let diff = diff_of(&["a.rs", "b.rs"], "head");
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs fake")
        .diff = Ok(diff.clone());
    let ports = harness.ports();
    let msg = run_effect(
        &ports,
        Effect::LoadStats {
            repo: repo(),
            workspace: workspace("a"),
            request: 7,
        },
    );
    assert_eq!(
        msg,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: 7,
            result: Ok(diff),
        }
    );
    assert_eq!(harness.calls(), vec!["diff:reviu:a:Skip"]);

    let mut failing = new_harness();
    Arc::get_mut(&mut failing.vcs)
        .expect("unique vcs fake")
        .diff = Err("bad diff".to_string());
    let ports = failing.ports();
    let msg = run_effect(
        &ports,
        Effect::LoadStats {
            repo: repo(),
            workspace: workspace("a"),
            request: 8,
        },
    );
    assert_eq!(
        msg,
        Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: 8,
            result: Err("bad diff".to_string()),
        }
    );
    assert_eq!(failing.calls(), vec!["diff:reviu:a:Skip"]);
}

#[test]
fn load_diff_passes_request_and_snapshot_to_vcs() {
    let harness = new_harness();
    let diff = diff_of(&["a.rs"], "head");
    let ports = harness.ports();
    let msg = run_effect(
        &ports,
        Effect::LoadDiff {
            request: 7,
            repo: repo(),
            workspace: workspace("a"),
            snapshot: Snapshot::Refresh,
        },
    );
    assert_eq!(
        msg,
        Msg::DiffLoaded {
            request: 7,
            result: Ok(diff),
        }
    );
    assert_eq!(harness.calls(), vec!["diff:reviu:a:Refresh"]);

    let mut failing = new_harness();
    Arc::get_mut(&mut failing.vcs)
        .expect("unique vcs fake")
        .diff = Err("boom".to_string());
    let ports = failing.ports();
    let msg = run_effect(
        &ports,
        Effect::LoadDiff {
            request: 8,
            repo: repo(),
            workspace: workspace("a"),
            snapshot: Snapshot::Skip,
        },
    );
    assert_eq!(
        msg,
        Msg::DiffLoaded {
            request: 8,
            result: Err("boom".to_string()),
        }
    );
    assert_eq!(failing.calls(), vec!["diff:reviu:a:Skip"]);
}

#[test]
fn background_worker_uses_incremental_diff_and_full_fallback() {
    let log = CallLog::default();
    let previous = diff_of(&["a.rs"], "old");
    let changed = diff_of(&["a.rs", "b.rs"], "new");
    let outcome = Arc::new(Mutex::new(Ok(Some(changed.clone()))));
    let vcs = IncrementalVcs {
        diff: changed.clone(),
        outcome: outcome.clone(),
        log: log.clone(),
    };
    let harness = new_harness();
    let ports = Ports {
        vcs: Arc::new(vcs),
        ..harness.ports()
    };
    let diff_effect = Effect::LoadDiff {
        request: 7,
        repo: repo(),
        workspace: workspace("a"),
        snapshot: Snapshot::Refresh,
    };
    let stats_effect = Effect::LoadStats {
        repo: repo(),
        workspace: workspace("a"),
        request: 8,
    };
    let range = format!("{}:{}", previous.range.base, previous.range.head);

    assert_eq!(
        ports.run_background_effect_with_previous(diff_effect.clone(), Some(&previous)),
        Some(Msg::DiffLoaded {
            request: 7,
            result: Ok(changed.clone()),
        })
    );
    assert_eq!(
        ports.run_background_effect_with_previous(stats_effect.clone(), Some(&previous)),
        Some(Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: 8,
            result: Ok(changed.clone()),
        })
    );
    *outcome.lock().expect("outcome lock") = Ok(None);
    assert_eq!(
        ports.run_background_effect_with_previous(diff_effect.clone(), Some(&previous)),
        None
    );
    assert_eq!(
        ports.run_background_effect_with_previous(stats_effect.clone(), Some(&previous)),
        None
    );
    *outcome.lock().expect("outcome lock") = Err("boom".to_string());
    assert_eq!(
        ports.run_background_effect_with_previous(diff_effect.clone(), Some(&previous)),
        Some(Msg::DiffLoaded {
            request: 7,
            result: Err("boom".to_string()),
        })
    );
    assert_eq!(
        ports.run_background_effect_with_previous(stats_effect, Some(&previous)),
        Some(Msg::StatsLoaded {
            workspace: "a".to_string(),
            request: 8,
            result: Err("boom".to_string()),
        })
    );
    let entries = log.entries();
    assert_eq!(entries.len(), 6);
    assert!(
        entries
            .iter()
            .all(|entry| entry.starts_with("diff_if_changed:"))
    );
    assert_eq!(entries[0], format!("diff_if_changed:a:Refresh:{range}"));
    assert_eq!(entries[1], format!("diff_if_changed:a:Skip:{range}"));

    let fallback = run_background_effect(&ports, diff_effect);
    assert_eq!(
        fallback,
        Some(Msg::DiffLoaded {
            request: 7,
            result: Ok(changed),
        })
    );
    assert_eq!(
        log.entries().last().map(String::as_str),
        Some("diff:a:Refresh")
    );
}

#[test]
fn background_worker_default_diff_if_changed_skips_equal_results() {
    let mut harness = new_harness();
    let diff = diff_of(&["a.rs"], "head");
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs fake")
        .diff = Ok(diff.clone());
    let ports = harness.ports();
    let effect = Effect::LoadDiff {
        request: 4,
        repo: repo(),
        workspace: workspace("a"),
        snapshot: Snapshot::Refresh,
    };
    assert_eq!(
        ports.run_background_effect_with_previous(effect.clone(), Some(&diff)),
        None
    );
    assert_eq!(
        ports.run_background_effect_with_previous(
            Effect::LoadStats {
                repo: repo(),
                workspace: workspace("a"),
                request: 5,
            },
            Some(&diff),
        ),
        None
    );
    assert_eq!(
        ports.run_background_effect_with_previous(effect, Some(&diff_of(&["b.rs"], "head")),),
        Some(Msg::DiffLoaded {
            request: 4,
            result: Ok(diff),
        })
    );
    assert_eq!(
        harness.calls(),
        vec![
            "diff:reviu:a:Refresh",
            "diff:reviu:a:Skip",
            "diff:reviu:a:Refresh",
        ]
    );
}

#[test]
fn a_launch_failure_explains_which_app_failed() {
    let harness = new_harness();
    let mut state = AppState::new();
    update(&mut state, Msg::OpenWithFinished(Ok(())));
    assert!(state.notice.is_none());
    // The harness's launcher always fails.
    let failed = run_effect(
        &harness.ports(),
        Effect::OpenWith {
            app: "Zed".into(),
            path: PathBuf::from("/repo/a"),
        },
    );
    assert!(update(&mut state, failed).is_empty());
    assert_eq!(state.notice.unwrap().text, "No se pudo abrir en Zed");
}

fn answer_test_sent(id: &str) -> reviu_core::domain::review::SentComment {
    use reviu_core::domain::review::{Comment, SentComment, Target};
    SentComment {
        id: id.to_string(),
        comment: Comment {
            id: id.to_string(),
            target: Target::File(RepoPath::new("a.rs")),
            body: "Comentario".into(),
            reply_to: None,
            made_at: CommitId::new("a-head"),
        },
        head: CommitId::new("a-head"),
        thread: "thread".into(),
    }
}

#[test]
fn answers_load_on_open_keep_shown_and_drop_stale_reads() {
    use reviu_core::app::state::feedback::FeedbackMsg;
    use reviu_core::domain::review::{Comment, Target, WorkspaceReview};

    let mut harness = new_harness();
    let review = WorkspaceReview {
        drafts: vec![Comment {
            id: "draft".into(),
            target: Target::File(RepoPath::new("a.rs")),
            body: "Borrador".into(),
            reply_to: None,
            made_at: CommitId::new("a-head"),
        }],
        sent_comments: vec![answer_test_sent("sent")],
        ..WorkspaceReview::default()
    };
    let answers = BTreeMap::from([(
        "sent".to_string(),
        FeedbackAnswer {
            body: "Claro".into(),
            written_at: "2026-12-26T00:00:00Z".into(),
        },
    )]);
    Arc::get_mut(&mut harness.guides).unwrap().answers = Mutex::new(Ok(answers));
    let guides = harness.guides.clone();
    let ports = harness.ports();
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let entry = |name: &str, review: WorkspaceReview| WorkspaceEntry {
        workspace: workspace(name),
        review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    let b_review = WorkspaceReview {
        sent_comments: vec![answer_test_sent("sent")],
        ..WorkspaceReview::default()
    };
    update(
        &mut state,
        Msg::RepoLoaded(Ok((
            repo(),
            vec![entry("a", review.clone()), entry("b", b_review)],
        ))),
    );
    let effects = update(&mut state, Msg::OpenWorkspace("a".into()));
    let load = effects
        .iter()
        .find(|effect| matches!(effect, Effect::LoadAnswers { .. }))
        .cloned()
        .expect("answers load on open");
    update(&mut state, run_effect(&ports, load));
    let preview = reviu_core::app::view::review_preview(&state);
    assert_eq!(
        preview.sent.files[0].items[0].answer.as_deref(),
        Some("Claro")
    );

    update(&mut state, Msg::Feedback(FeedbackMsg::Open));
    let version = state.feedback_version();
    *guides.answers.lock().unwrap() = Err("unreadable".into());
    let next = state
        .background_reads(0)
        .into_iter()
        .find(|effect| matches!(effect, Effect::LoadAnswers { .. }))
        .expect("background pass watches answers");
    let msg = run_effect(&ports, next);
    assert!(state.accept_background(msg).is_none());
    assert_eq!(
        reviu_core::app::view::review_preview(&state).sent.files[0].items[0]
            .answer
            .as_deref(),
        Some("Claro"),
        "an unreadable answers file keeps the answers already shown"
    );
    assert_eq!(state.feedback_version(), version);
    assert_eq!(state.workspaces[0].review, review);
    assert!(state.workspaces[0].review_error.is_none());
    assert!(state.notice.is_none());

    *guides.answers.lock().unwrap() = Ok(BTreeMap::from([(
        "sent".to_string(),
        FeedbackAnswer {
            body: "Tarde".into(),
            written_at: "2026-12-26T00:00:01Z".into(),
        },
    )]));
    let late = state
        .background_reads(0)
        .into_iter()
        .find(|effect| matches!(effect, Effect::LoadAnswers { .. }))
        .expect("a slow read starts");
    let late_msg = run_effect(&ports, late);
    *guides.answers.lock().unwrap() = Ok(BTreeMap::from([(
        "sent".to_string(),
        FeedbackAnswer {
            body: "Actual".into(),
            written_at: "2026-12-26T00:00:02Z".into(),
        },
    )]));
    let current = state
        .background_reads(0)
        .into_iter()
        .find(|effect| matches!(effect, Effect::LoadAnswers { .. }))
        .expect("a newer read starts");
    let current_msg = run_effect(&ports, current);
    assert!(state.accept_background(current_msg).is_some());
    assert_eq!(
        reviu_core::app::view::review_preview(&state).sent.files[0].items[0]
            .answer
            .as_deref(),
        Some("Actual")
    );
    assert!(state.accept_background(late_msg).is_none());
    assert_eq!(
        reviu_core::app::view::review_preview(&state).sent.files[0].items[0]
            .answer
            .as_deref(),
        Some("Actual"),
        "a late non-empty answer does not replace a different current one"
    );

    let stale_effect = {
        let effects = update(&mut state, Msg::OpenWorkspace("a".into()));
        effects
            .iter()
            .find(|effect| matches!(effect, Effect::LoadAnswers { .. }))
            .cloned()
            .expect("answers load for a")
    };
    let stale_msg = run_effect(&ports, stale_effect);
    update(&mut state, Msg::OpenWorkspace("b".into()));
    assert!(update(&mut state, stale_msg).is_empty());
    update(
        &mut state,
        Msg::EditDraft {
            workspace: "a".into(),
            id: "draft".into(),
            body: "Sigue editable".into(),
        },
    );
}

#[test]
fn answer_background_reads_only_bump_on_change_and_survive_a_cleaned_guide() {
    use reviu_core::app::state::feedback::FeedbackMsg;
    use reviu_core::domain::review::WorkspaceReview;

    let harness = new_harness();
    let guides = harness.guides.clone();
    let ports = harness.ports();
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let review = WorkspaceReview {
        sent_comments: vec![answer_test_sent("sent")],
        ..WorkspaceReview::default()
    };
    let entry = |name: &str, review: WorkspaceReview| WorkspaceEntry {
        workspace: workspace(name),
        review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    update(
        &mut state,
        Msg::RepoLoaded(Ok((
            repo(),
            vec![entry("a", review), entry("b", WorkspaceReview::default())],
        ))),
    );
    let effects = update(&mut state, Msg::OpenWorkspace("a".into()));
    let initial = effects
        .iter()
        .find(|effect| matches!(effect, Effect::LoadAnswers { .. }))
        .cloned()
        .expect("answers load on open");
    update(&mut state, run_effect(&ports, initial));
    let baseline = state.feedback_version();

    for missing in [true, false] {
        *guides.answers.lock().unwrap() = if missing {
            Ok(BTreeMap::new())
        } else {
            Err("unreadable".into())
        };
        for _ in 0..2 {
            let effect = state
                .background_reads(0)
                .into_iter()
                .find(|effect| matches!(effect, Effect::LoadAnswers { .. }))
                .expect("background pass reads answers");
            let msg = run_effect(&ports, effect);
            assert!(state.accept_background(msg).is_none());
            assert_eq!(state.feedback_version(), baseline);
        }
    }

    let shown = BTreeMap::from([(
        "sent".to_string(),
        FeedbackAnswer {
            body: "Claro".into(),
            written_at: "2026-12-26T00:00:00Z".into(),
        },
    )]);
    *guides.answers.lock().unwrap() = Ok(shown);
    let effect = state
        .background_reads(0)
        .into_iter()
        .find(|effect| matches!(effect, Effect::LoadAnswers { .. }))
        .expect("answer arrives");
    let msg = run_effect(&ports, effect);
    assert!(state.accept_background(msg).is_some());
    assert_eq!(
        reviu_core::app::view::review_preview(&state).sent.files[0].items[0]
            .answer
            .as_deref(),
        Some("Claro")
    );
    let changed = state.feedback_version();
    for _ in 0..2 {
        let effect = state
            .background_reads(0)
            .into_iter()
            .find(|effect| matches!(effect, Effect::LoadAnswers { .. }))
            .expect("background pass reads answers");
        let msg = run_effect(&ports, effect);
        assert!(state.accept_background(msg).is_none());
        assert_eq!(
            state.feedback_version(),
            changed,
            "an unchanged read is quiet"
        );
    }

    update(
        &mut state,
        Msg::GuideSettled {
            repo: repo(),
            workspace: workspace("a"),
            result: Ok(true),
        },
    );
    update(&mut state, Msg::Feedback(FeedbackMsg::Open));
    *guides.answers.lock().unwrap() = Ok(BTreeMap::from([(
        "sent".to_string(),
        FeedbackAnswer {
            body: "Después".into(),
            written_at: "2026-12-26T00:00:03Z".into(),
        },
    )]));
    let effect = state
        .background_reads(0)
        .into_iter()
        .find(|effect| matches!(effect, Effect::LoadAnswers { .. }))
        .expect("answers are read after the guide was cleaned up");
    let msg = run_effect(&ports, effect);
    assert!(state.accept_background(msg).is_some());
    assert_eq!(
        reviu_core::app::view::review_preview(&state).sent.files[0].items[0]
            .answer
            .as_deref(),
        Some("Después")
    );

    update(&mut state, Msg::OpenWorkspace("b".into()));
    assert!(
        !state
            .background_reads(0)
            .iter()
            .any(|effect| matches!(effect, Effect::LoadAnswers { .. })),
        "a workspace without sent comments does not read answers"
    );
}
