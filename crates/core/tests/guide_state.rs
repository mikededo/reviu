use std::collections::HashMap;
#[path = "support/project_ports.rs"]
mod project_ports;

use project_ports::{NoConfig, NoLauncher, SameVcs};

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use reviu_core::app::palette::{Command, PaletteMsg};
use reviu_core::app::state::{
    AppState, CodeKey, CodeRow, Effect, GuideLoad, GuideLoadResult, Load, Msg, Ports,
    ResolvedGuide, Route, Tab, WorkspaceEntry, guide_request_message, guide_view_request,
    known_guide, update,
};
use reviu_core::app::view::{self, GuidePosition, GuideScreen};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::guide::{
    Change, CodeRef, GUIDE_SCHEMA, Guide, GuideDraft, GuideSource, Stop,
};
use reviu_core::domain::review::{
    FeedbackThread, GuideRequest, ReviewStatus, Side, Target, WorkspaceReview,
};
use reviu_core::domain::settings::Settings;
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, Repo, RepoPath, Revision, Workspace, WorkspaceKind,
};
use reviu_core::ports::{
    GuideStore, PortError, ReviewStore, SettingsStore, Snapshot, ThreadInfo, ThreadMessage,
    Threads, Vcs,
};

fn err(message: impl Into<String>) -> PortError {
    PortError::Io(std::io::Error::other(message.into()))
}

fn repo() -> Repo {
    Repo {
        root: PathBuf::from("/repo"),
        name: "reviu".into(),
    }
}

fn ws(name: &str) -> Workspace {
    Workspace {
        name: name.into(),
        path: PathBuf::from(format!("/repo/{name}")),
        head: Revision {
            commit: CommitId::new("head"),
            change: ChangeId::new("change"),
            description: "desc".into(),
        },
        is_default: name == "default",
        kind: Default::default(),
        active_at: None,
    }
}

fn thread(id: &str, working: bool, here: bool) -> ThreadInfo {
    ThreadInfo {
        id: id.into(),
        title: format!("Thread {id}"),
        working,
        awaiting_user: false,
        url: format!("https://t3.example/{id}"),
        updated_at: "2026-01-01T00:00:00Z".into(),
        here,
    }
}

fn fixture_diff() -> Diff {
    let patch = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,3 +1,4 @@
 line1
-old
+new
+added
 line3
diff --git a/src/b.rs b/src/b.rs
new file mode 100644
--- /dev/null
+++ b/src/b.rs
@@ -0,0 +1 @@
+b
";
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("head"),
        },
        files: parse_git_patch(patch).expect("patch"),
    }
}

fn code_ref(path: &str, side: Side, start: u32, end: u32, excerpt: &str) -> CodeRef {
    CodeRef {
        label: "Mira esto".into(),
        path: RepoPath::new(path),
        side,
        start,
        end,
        excerpt: excerpt.into(),
    }
}

fn stop(id: &str, title: &str) -> Stop {
    Stop {
        id: id.into(),
        area: "Área".into(),
        title: title.into(),
        lead: "Lead de la parada".into(),
        before: Some("Antes".into()),
        after: Some("Después".into()),
        changes: vec![Change {
            id: format!("{id}-change"),
            title: "Cambio".into(),
            body: "Cuerpo".into(),
            code: vec![code_ref("src/a.rs", Side::New, 2, 3, "new")],
        }],
        ..Stop::default()
    }
}

fn guide_with(stops: Vec<Stop>, generated_at: &str) -> Guide {
    Guide {
        schema: GUIDE_SCHEMA,
        source: GuideSource {
            workspace: "a".into(),
            base: CommitId::new("base"),
            head: CommitId::new("head"),
            thread_id: Some("t1".into()),
            generated_at: generated_at.into(),
        },
        guide: GuideDraft {
            title: "Título".into(),
            lead: "Lead".into(),
            stops,
            set_aside: Vec::new(),
        },
    }
}

fn fixture_guide() -> Guide {
    guide_with(vec![stop("s1", "Parada uno")], "2026-01-01T00:00:00Z")
}

#[derive(Clone, Default)]
struct CallLog(Arc<Mutex<Vec<String>>>);

impl CallLog {
    fn push(&self, text: impl Into<String>) {
        self.0.lock().expect("log").push(text.into());
    }
}

struct FakeVcs {
    diff: Diff,
    files: HashMap<(String, String), String>,
    compare: Option<Diff>,
    log: CallLog,
}

impl Vcs for FakeVcs {
    fn repo(&self, _cwd: &Path) -> Result<Repo, PortError> {
        Ok(repo())
    }
    fn workspaces(&self, _repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        Ok(vec![ws("a")])
    }
    fn diff(&self, _repo: &Repo, _ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError> {
        self.log.push(format!("diff:{snapshot:?}"));
        Ok(self.diff.clone())
    }
    fn file_at(
        &self,
        _ws: &Workspace,
        revision: &CommitId,
        path: &RepoPath,
    ) -> Result<String, PortError> {
        self.log
            .push(format!("file_at:{}:{}", revision.as_str(), path.as_str()));
        self.files
            .get(&(revision.as_str().to_string(), path.as_str().to_string()))
            .cloned()
            .ok_or_else(|| err("missing revision"))
    }
    fn compare(
        &self,
        _repo: &Repo,
        _ws: &Workspace,
        base: &CommitId,
        head: Option<&CommitId>,
        _snapshot: Snapshot,
    ) -> Result<Diff, PortError> {
        self.log.push(format!(
            "compare:{}:{}",
            base.as_str(),
            head.map_or("", |id| id.as_str())
        ));
        self.compare.clone().ok_or_else(|| err("cannot compare"))
    }
}

struct FakeGuides {
    load: Result<Option<Guide>, String>,
    save: Result<(), String>,
    settle: Result<bool, String>,
    verify_due: bool,
    settle_gone: Result<(), String>,
    log: CallLog,
}

impl reviu_core::ports::AnswerStore for FakeGuides {}

impl GuideStore for FakeGuides {
    fn load(&self, _repo: &Repo, workspace: &str) -> Result<Option<Guide>, PortError> {
        self.log.push(format!("guide.load:{workspace}"));
        self.load.clone().map_err(err)
    }
    fn save(&self, _repo: &Repo, workspace: &str, _guide: &Guide) -> Result<(), PortError> {
        self.log.push(format!("guide.save:{workspace}"));
        self.save.clone().map_err(err)
    }
    fn images_dir(&self, _repo: &Repo, workspace: &str) -> PathBuf {
        PathBuf::from(format!("/data/{workspace}/guide/images"))
    }
    fn settle(
        &self,
        _repo: &Repo,
        workspace: &str,
        reviewed_head: Option<&reviu_core::domain::workspace::CommitId>,
        days: u32,
        verify: &dyn Fn(&CommitId) -> Result<bool, PortError>,
    ) -> Result<bool, PortError> {
        self.log.push(format!(
            "guide.settle:{workspace}:{}:{days}",
            reviewed_head.is_some()
        ));
        if self.verify_due
            && let Some(head) = reviewed_head
        {
            return verify(head);
        }
        self.settle.clone().map_err(err)
    }
    fn settle_gone(
        &self,
        _repo: &Repo,
        live: &[String],
        days: u32,
        _verify: &dyn Fn() -> Result<Vec<String>, PortError>,
    ) -> Result<(), PortError> {
        self.log
            .push(format!("guide.settle_gone:{}:{days}", live.join(",")));
        self.settle_gone.clone().map_err(err)
    }
}

struct FakeReviews {
    load: Result<WorkspaceReview, String>,
    save: Result<(), String>,
    log: CallLog,
}

impl ReviewStore for FakeReviews {
    fn load(&self, _repo: &Repo, workspace: &str) -> Result<WorkspaceReview, PortError> {
        self.log.push(format!("review.load:{workspace}"));
        self.load.clone().map_err(err)
    }
    fn save(
        &self,
        _repo: &Repo,
        workspace: &str,
        _review: &WorkspaceReview,
    ) -> Result<(), PortError> {
        self.log.push(format!("review.save:{workspace}"));
        self.save.clone().map_err(err)
    }
}

struct FakeThreads {
    candidates: Result<Vec<ThreadInfo>, String>,
    newly_awaiting: Option<&'static str>,
    lost: bool,
    messages: Vec<ThreadMessage>,
    start: Result<ThreadInfo, String>,
    log: CallLog,
}

impl Threads for FakeThreads {
    fn for_workspace(&self, _workspace_path: &Path) -> Result<Vec<ThreadInfo>, PortError> {
        Ok(Vec::new())
    }
    fn candidates(
        &self,
        _repo: &Repo,
        workspace_path: &Path,
    ) -> Result<Vec<ThreadInfo>, PortError> {
        self.log
            .push(format!("threads.candidates:{}", workspace_path.display()));
        self.candidates.clone().map_err(err)
    }
    fn messages(&self, _thread_id: &str) -> Result<Vec<ThreadMessage>, PortError> {
        Ok(self.messages.clone())
    }
    fn send(&self, thread_id: &str, message: &str) -> Result<(), PortError> {
        self.log.push(format!("threads.send:{thread_id}:{message}"));
        if self.newly_awaiting == Some(thread_id) {
            return Err(PortError::ThreadAwaitingUser);
        }
        if self.lost {
            return Err(PortError::ThreadDeliveryUnknown);
        }
        Ok(())
    }
    fn start(&self, _repo: &Repo, title: &str, message: &str) -> Result<ThreadInfo, PortError> {
        self.log.push(format!("threads.start:{title}:{message}"));
        self.start.clone().map_err(err)
    }
}

struct FakeSettings;

impl SettingsStore for FakeSettings {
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

#[derive(Clone)]
struct Harness {
    vcs: Arc<FakeVcs>,
    guides: Arc<FakeGuides>,
    reviews: Arc<FakeReviews>,
    threads: Arc<FakeThreads>,
    #[allow(dead_code)]
    log: CallLog,
}

impl Harness {
    fn new() -> Self {
        let log = CallLog::default();
        let mut files = HashMap::new();
        files.insert(
            ("base".to_string(), "src/a.rs".to_string()),
            "line1\nold\nline3\n".to_string(),
        );
        files.insert(
            ("head".to_string(), "src/a.rs".to_string()),
            "line1\nnew\nadded\nline3\n".to_string(),
        );
        files.insert(
            ("head".to_string(), "src/b.rs".to_string()),
            "b\n".to_string(),
        );
        Self {
            vcs: Arc::new(FakeVcs {
                diff: fixture_diff(),
                files,
                compare: None,
                log: log.clone(),
            }),
            guides: Arc::new(FakeGuides {
                load: Ok(Some(fixture_guide())),
                save: Ok(()),
                settle: Ok(false),
                verify_due: false,
                settle_gone: Ok(()),
                log: log.clone(),
            }),
            reviews: Arc::new(FakeReviews {
                load: Ok(WorkspaceReview::default()),
                save: Ok(()),
                log: log.clone(),
            }),
            threads: Arc::new(FakeThreads {
                candidates: Ok(vec![thread("t1", false, true), thread("t2", true, false)]),
                newly_awaiting: None,
                lost: false,
                messages: Vec::new(),
                start: Ok(thread("t3", true, true)),
                log: log.clone(),
            }),
            log,
        }
    }

    fn ports(&self) -> Ports {
        Ports {
            vcs: self.vcs.clone(),
            reviews: self.reviews.clone(),
            guides: self.guides.clone(),
            answers: self.guides.clone() as Arc<dyn reviu_core::ports::AnswerStore>,
            threads: self.threads.clone(),
            settings: Arc::new(FakeSettings),
            config: Arc::new(NoConfig),
            launcher: Arc::new(NoLauncher),
            vcs_for: Arc::new(SameVcs(self.vcs.clone())),
            pull_requests: Arc::new(reviu_core::ports::NoPullRequests),
        }
    }

    fn state(&self) -> AppState {
        let mut state = AppState::new();
        update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
        let entry = WorkspaceEntry {
            workspace: ws("a"),
            review: WorkspaceReview::default(),
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        };
        update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry]))));
        update(&mut state, Msg::OpenWorkspace("a".into()));
        let request = state.open.as_ref().expect("open").request;
        update(
            &mut state,
            Msg::DiffLoaded {
                request,
                result: Ok(self.vcs.diff.clone()),
            },
        );
        state
    }

    fn open_guide(&self, state: &mut AppState) -> Msg {
        let effects = update(state, Msg::SetTab(Tab::Guide));
        let [
            Effect::LoadGuide {
                request,
                repo,
                workspace,
                current,
                known,
            },
        ] = effects.as_slice()
        else {
            panic!("expected LoadGuide, got {effects:?}");
        };
        let ports = self.ports();
        reviu_core::app::state::run_effect(
            &ports,
            Effect::LoadGuide {
                request: *request,
                repo: repo.clone(),
                workspace: workspace.clone(),
                current: current.clone(),
                known: known.clone(),
            },
        )
    }
}

#[test]
fn bookmark_guide_requests_never_target_the_default_checkout() {
    let mut state = AppState::new();
    let mut bookmark = ws("branch");
    bookmark.kind = WorkspaceKind::Bookmark;
    bookmark.path = "/repo".into();
    update(
        &mut state,
        Msg::RepoLoaded(Ok((
            repo(),
            vec![WorkspaceEntry {
                workspace: bookmark,
                review: WorkspaceReview::default(),
                review_error: None,
                threads: Vec::new(),
                stats: Load::Idle,
            }],
        ))),
    );
    update(&mut state, Msg::OpenWorkspace("branch".into()));
    state.open.as_mut().unwrap().guide_load = GuideLoad::Missing;

    assert!(matches!(
        view::guide(&state),
        Some(GuideScreen::Empty {
            request: Some(view::RequestView::Unavailable)
        })
    ));
    assert!(update(&mut state, Msg::RequestGuide).is_empty());
}

#[test]
fn guide_request_message_is_exact_and_quotes_spaces() {
    assert_eq!(
        guide_request_message(Path::new("/repo/a"), "reviu guide", false),
        "Escribe la guía de este cambio para Reviu.\n\nWorkspace: `/repo/a`\n\nEjecuta `reviu guide brief --workspace /repo/a` y sigue sus instrucciones. No cambies el código."
    );
    assert_eq!(
        guide_request_message(Path::new("/repo/My Repo"), "reviu guide", true),
        "Actualiza la guía de este cambio en Reviu.\n\nWorkspace: `/repo/My Repo`\n\nEjecuta `reviu guide brief --workspace '/repo/My Repo'` y sigue sus instrucciones. No cambies el código."
    );
}

#[test]
fn guide_coverage_uses_the_singular_for_one_changed_file() {
    let mut harness = Harness::new();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .diff
        .files
        .truncate(1);
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    let Some(GuideScreen::Ready(view)) = view::guide(&state) else {
        panic!("ready guide");
    };
    let coverage = view.coverage.expect("coverage");
    assert_eq!((coverage.explained, coverage.changed), (1, 1));
    assert_eq!(coverage.label, "1 de 1 archivo explicado");
}

#[test]
fn load_guide_resolves_code_pairs_and_other_files() {
    let harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    assert!(matches!(msg, Msg::GuideLoaded { .. }));
    update(&mut state, msg);
    let Route::Workspace {
        tab: Tab::Guide, ..
    } = &state.route
    else {
        panic!("guide tab");
    };
    let Some(GuideScreen::Ready(view)) = view::guide(&state) else {
        panic!("ready guide");
    };
    assert_eq!(view.rail.len(), 3);
    let coverage = view.coverage.as_ref().expect("coverage");
    assert_eq!((coverage.explained, coverage.changed), (1, 2));
    assert_eq!(coverage.label, "1 de 2 archivos explicados");
    assert_eq!(view.rail[0].area, "1 parada");
    assert_eq!(view.rail[2].title, "Otros archivos");
    let GuidePosition::Overview { title, cards, .. } = &view.position else {
        panic!("overview default");
    };
    assert_eq!(title, "Título");
    assert_eq!(cards[0].id, "s1");
    let resolved = match &state.open.as_ref().expect("open").guide_load {
        GuideLoad::Ready(resolved) => resolved,
        other => panic!("not ready: {other:?}"),
    };
    let key = CodeKey::Change {
        stop: "s1".into(),
        change: 0,
        index: 0,
    };
    let code = resolved.code.get(&key).expect("code");
    assert!(!code.saved);
    let rows: Vec<_> = code
        .rows
        .iter()
        .map(|row| match row {
            CodeRow::Line { left, right } => (
                left.as_ref().map(|cell| (cell.number, cell.text.as_str())),
                right.as_ref().map(|cell| (cell.number, cell.text.as_str())),
            ),
            CodeRow::Gap => (None, None),
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            (Some((2, "old")), Some((2, "new"))),
            (None, Some((3, "added"))),
        ]
    );
    assert_eq!(resolved.files.len(), 1);
    assert_eq!(resolved.files[0].path, RepoPath::new("src/b.rs"));
    assert_eq!(resolved.files[0].kind, None);
    update(&mut state, Msg::SelectStop("files".into()));
    let Some(GuideScreen::Ready(guide)) = view::guide(&state) else {
        panic!("ready guide");
    };
    let GuidePosition::Files { files } = guide.position else {
        panic!("files");
    };
    assert_eq!(files[0].file, Some(1), "its place in the diff on screen");
}

#[test]
fn a_stop_lists_each_file_it_shows_once_with_the_place_cambios_can_open() {
    use reviu_core::domain::diff::FileStatus;
    use reviu_core::domain::settings::FileKind;
    let mut harness = Harness::new();
    let vcs = Arc::get_mut(&mut harness.vcs).unwrap();
    let mut lock = vcs.diff.files[1].clone();
    lock.path = RepoPath::new("Cargo.lock");
    vcs.diff.files.push(lock);
    vcs.diff.files[1].old_path = Some(RepoPath::new("src/was_b.rs"));
    vcs.diff.files[1].status = FileStatus::Renamed;
    // A copy of `src/a.rs` ahead of it in the diff is another file.
    let mut copy = vcs.diff.files[1].clone();
    copy.path = RepoPath::new("src/copy.rs");
    copy.old_path = Some(RepoPath::new("src/a.rs"));
    copy.status = FileStatus::Copied;
    vcs.diff.files.insert(0, copy);
    let mut first = stop("s1", "Parada uno");
    first.changes[0]
        .code
        .push(code_ref("src/a.rs", Side::Old, 2, 2, "old"));
    first.tests = vec![code_ref("tests/gone.rs", Side::New, 1, 1, "gone")];
    first.more = vec![
        code_ref("src/was_b.rs", Side::Old, 1, 1, "b"),
        code_ref("src/b.rs", Side::New, 1, 1, "b"),
        code_ref("Cargo.lock", Side::New, 1, 1, "b"),
    ];
    Arc::get_mut(&mut harness.guides).unwrap().load =
        Ok(Some(guide_with(vec![first], "2026-01-01T00:00:00Z")));
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    update(&mut state, Msg::SelectStop("s1".into()));
    let files = |state: &AppState| {
        let Some(GuideScreen::Ready(guide)) = view::guide(state) else {
            panic!("ready guide");
        };
        let GuidePosition::Stop(stop) = guide.position else {
            panic!("stop");
        };
        stop.files
            .into_iter()
            .map(|file| (file.path, file.file))
            .collect::<Vec<_>>()
    };
    let listed = |lock: Option<usize>| {
        vec![
            ("src/a.rs".to_string(), Some(1)),
            ("tests/gone.rs".to_string(), None),
            ("src/b.rs".to_string(), Some(2)),
            ("Cargo.lock".to_string(), lock),
        ]
    };
    update(&mut state, Msg::SetApart(false));
    assert_eq!(files(&state), listed(Some(3)));

    // A file set apart is not in Cambios: it is named, with nowhere to open.
    update(&mut state, Msg::SetApart(true));
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: true,
        },
    );
    assert_eq!(files(&state), listed(None));
}

#[test]
fn single_side_references_use_one_column_and_missing_revision_saves_excerpt() {
    let mut h = Harness::new();
    let mut guide = fixture_guide();
    guide.guide.stops[0].changes[0].code = vec![code_ref("src/a.rs", Side::New, 1, 1, "line1")];
    Arc::get_mut(&mut h.guides).expect("unique").load = Ok(Some(guide));
    let mut state = h.state();
    let msg = h.open_guide(&mut state);
    update(&mut state, msg);
    let GuideLoad::Ready(resolved) = &state.open.as_ref().expect("open").guide_load else {
        panic!("ready");
    };
    let key = CodeKey::Change {
        stop: "s1".into(),
        change: 0,
        index: 0,
    };
    let code = resolved.code.get(&key).expect("code");
    let row = match &code.rows[0] {
        CodeRow::Line { left, right } => (left, right),
        _ => panic!("line"),
    };
    assert!(row.0.is_none());
    assert_eq!(row.1.as_ref().map(|c| c.text.as_str()), Some("line1"));

    let mut failing = Harness::new();
    Arc::get_mut(&mut failing.vcs)
        .expect("unique")
        .files
        .clear();
    let mut guide = fixture_guide();
    guide.guide.stops[0].changes[0].code =
        vec![code_ref("src/a.rs", Side::New, 10, 10, "guardado")];
    Arc::get_mut(&mut failing.guides).expect("unique").load = Ok(Some(guide));
    let mut state = failing.state();
    let msg = failing.open_guide(&mut state);
    update(&mut state, msg);
    let GuideLoad::Ready(resolved) = &state.open.as_ref().expect("open").guide_load else {
        panic!("ready");
    };
    let code = resolved.code.get(&key).expect("code");
    assert!(code.saved);
    assert_eq!(code.rows.len(), 1);
}

#[test]
fn a_legacy_mark_keeps_read_when_only_prose_changes_and_loses_when_code_changes() {
    let harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    let legacy: WorkspaceReview =
        serde_json::from_str(r#"{"read_stops":{"s1":5848641562074219950}}"#).unwrap();
    state.workspaces[0].review.read_stops = legacy.read_stops;
    let message = Msg::GuideLoaded {
        request: 999,
        workspace: "a".into(),
        known: known_guide(&state),
        result: Ok(GuideLoadResult::Loaded(Arc::new(
            match &state.open.as_ref().expect("open").guide_load {
                GuideLoad::Ready(resolved) => resolved.as_ref().clone(),
                _ => panic!("ready"),
            },
        ))),
    };
    // Stale reply changes nothing.
    let before = state.clone();
    assert!(update(&mut state, message).is_empty());
    assert_eq!(
        state.open.as_ref().expect("open").guide_load,
        before.open.as_ref().expect("open").guide_load
    );

    let mut h = Harness::new();
    let mut changed = fixture_guide();
    changed.guide.stops[0].lead = "Lead nuevo".into();
    changed.source.generated_at = "2026-01-02T00:00:00Z".into();
    Arc::get_mut(&mut h.guides).expect("unique").load = Ok(Some(changed));
    let effects = update(&mut state, Msg::SetTab(Tab::Guide));
    let Effect::LoadGuide {
        request,
        repo,
        workspace,
        current,
        known,
    } = &effects[0]
    else {
        panic!("load");
    };
    let msg = reviu_core::app::state::run_effect(
        &h.ports(),
        Effect::LoadGuide {
            request: *request,
            repo: repo.clone(),
            workspace: workspace.clone(),
            current: current.clone(),
            known: known.clone(),
        },
    );
    update(&mut state, msg);
    let GuideLoad::Ready(resolved) = &state.open.as_ref().expect("open").guide_load else {
        panic!("ready");
    };
    let fp = resolved.fingerprints.get("s1").copied().expect("fp");
    assert!(state.workspaces[0].review.is_stop_read("s1", fp));

    let mut changed_code = fixture_guide();
    changed_code.source.generated_at = "2026-01-03T00:00:00Z".into();
    changed_code.guide.stops[0].changes[0].code[0].excerpt = "new".into();
    changed_code.guide.stops[0].changes[0].code[0].label = "Otro".into();
    changed_code.guide.stops[0].changes[0].code[0].start = 2;
    changed_code.guide.stops[0].changes[0].code[0].end = 2;
    Arc::get_mut(&mut h.guides).expect("unique").load = Ok(Some(changed_code));
    let effects = update(&mut state, Msg::SetTab(Tab::Guide));
    let Effect::LoadGuide {
        request,
        repo,
        workspace,
        current,
        known,
    } = &effects[0]
    else {
        panic!("load");
    };
    let msg = reviu_core::app::state::run_effect(
        &h.ports(),
        Effect::LoadGuide {
            request: *request,
            repo: repo.clone(),
            workspace: workspace.clone(),
            current: current.clone(),
            known: known.clone(),
        },
    );
    update(&mut state, msg);
    let GuideLoad::Ready(resolved) = &state.open.as_ref().expect("open").guide_load else {
        panic!("ready");
    };
    let fp = resolved.fingerprints.get("s1").copied().expect("fp");
    assert!(!state.workspaces[0].review.is_stop_read("s1", fp));
}

#[test]
fn a_marked_stop_becomes_unread_when_its_explanation_changes() {
    use reviu_core::domain::guide::{Decision, FlowVisual, Question, Visual};

    let mut harness = Harness::new();
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    let effects = update(
        &mut state,
        Msg::ReadStop {
            id: "s1".into(),
            read: true,
        },
    );
    let [Effect::SaveReview { review, .. }] = effects.as_slice() else {
        panic!("expected a read mark save")
    };
    state.workspaces[0].review =
        serde_json::from_slice(&serde_json::to_vec(review).unwrap()).unwrap();
    let is_read = |state: &AppState| {
        let Some(view::GuideScreen::Ready(view)) = view::guide(state) else {
            panic!("expected guide")
        };
        view.rail.iter().find(|item| item.id == "s1").unwrap().read
    };
    type Edit = fn(&mut Stop);
    let cases: [(&str, Edit); 8] = [
        ("unchanged", |_| {}),
        ("title", |stop| stop.title = "Otro título".into()),
        ("lead", |stop| stop.lead = "Otra introducción".into()),
        ("code", |stop| stop.changes[0].code[0].end = 2),
        ("text", |stop| {
            stop.changes[0].body = "Otra explicación".into()
        }),
        ("decision", |stop| {
            stop.decisions.push(Decision {
                id: "d".into(),
                title: "Decisión".into(),
                body: "Detalle".into(),
                reason: None,
            })
        }),
        ("question", |stop| {
            stop.questions.push(Question {
                id: "q".into(),
                title: "Pregunta".into(),
                body: "Detalle".into(),
            })
        }),
        ("visual", |stop| {
            stop.visual = Some(Visual::Flow(FlowVisual::default()))
        }),
    ];
    for (index, (field, edit)) in cases.into_iter().enumerate() {
        let mut candidate = fixture_guide();
        candidate.source.generated_at = format!("2026-01-{:02}T00:00:00Z", index + 2);
        edit(&mut candidate.guide.stops[0]);
        Arc::get_mut(&mut harness.guides).unwrap().load = Ok(Some(candidate));
        let loaded = harness.open_guide(&mut state);
        update(&mut state, loaded);
        assert_eq!(is_read(&state), field == "unchanged", "{field}");
    }
}

#[test]
fn replacing_a_guide_falls_back_to_the_next_surviving_stop() {
    let harness = Harness::new();
    let mut guide = fixture_guide();
    guide.guide.stops.push(stop("s2", "Parada dos"));
    guide.guide.stops.push(stop("s3", "Parada tres"));
    let mut h = Harness::new();
    Arc::get_mut(&mut h.guides).expect("unique").load = Ok(Some(guide));
    let mut state = h.state();
    let msg = h.open_guide(&mut state);
    update(&mut state, msg);
    update(&mut state, Msg::SelectStop("s2".into()));
    assert_eq!(state.open.as_ref().expect("open").guide_stop, "s2");
    let mut next = fixture_guide();
    next.guide.stops = vec![stop("s1", "Parada uno"), stop("s3", "Parada tres")];
    next.source.generated_at = "2026-01-02T00:00:00Z".into();
    let mut h2 = Harness::new();
    Arc::get_mut(&mut h2.guides).expect("unique").load = Ok(Some(next));
    let msg = h2.open_guide(&mut state);
    update(&mut state, msg);
    assert_eq!(state.open.as_ref().expect("open").guide_stop, "s3");
    let _ = harness;
}

#[test]
fn comments_on_guide_code_choose_line_or_guide_target_by_displayed_diff() {
    let harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    let key = CodeKey::Change {
        stop: "s1".into(),
        change: 0,
        index: 0,
    };
    let effects = update(
        &mut state,
        Msg::AddGuideLineDraft {
            id: "d1".into(),
            workspace: "a".into(),
            path: RepoPath::new("src/a.rs"),
            text: "new".into(),
            key: key.clone(),
            side: Side::New,
            number: 2,
            body: "dentro".into(),
        },
    );
    assert!(matches!(effects.as_slice(), [Effect::SaveReview { .. }]));
    let drafts = &state.workspaces[0].review.drafts;
    assert_eq!(
        drafts[0].target,
        Target::Lines(reviu_core::domain::review::Anchor {
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 2,
            end: 2,
            excerpt: "new".into(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        })
    );
    // The replaced line, on the other side of the same reference.
    update(
        &mut state,
        Msg::AddGuideLineDraft {
            id: "d3".into(),
            workspace: "a".into(),
            path: RepoPath::new("src/a.rs"),
            text: "old".into(),
            key: key.clone(),
            side: Side::Old,
            number: 2,
            body: "antes".into(),
        },
    );
    update(&mut state, Msg::SelectStop("s1".into()));
    let Some(GuideScreen::Ready(guide)) = view::guide(&state) else {
        panic!("ready guide");
    };
    let GuidePosition::Stop(stop) = guide.position else {
        panic!("stop");
    };
    let shown: Vec<_> = stop.changes[0].code[0]
        .drafts
        .iter()
        .map(|draft| draft.id.as_str())
        .collect();
    assert_eq!(shown, ["d1", "d3"]);
    let mut changed = Harness::new();
    Arc::get_mut(&mut changed.vcs).expect("unique").diff.files[0].hunks[0].lines[2].text =
        "new line".into();
    let mut guide_head = fixture_diff();
    guide_head.range.head = CommitId::new("guidehead");
    Arc::get_mut(&mut changed.vcs).expect("unique").compare = Some(guide_head);
    let mut guide = fixture_guide();
    guide.source.head = CommitId::new("guidehead");
    Arc::get_mut(&mut changed.guides).expect("unique").load = Ok(Some(guide));
    let mut state2 = changed.state();
    let msg = changed.open_guide(&mut state2);
    update(&mut state2, msg);
    let effects = update(
        &mut state2,
        Msg::AddGuideLineDraft {
            id: "d2".into(),
            workspace: "a".into(),
            path: RepoPath::new("src/a.rs"),
            text: "new".into(),
            key,
            side: Side::New,
            number: 2,
            body: "fuera".into(),
        },
    );
    assert!(matches!(effects.as_slice(), [Effect::SaveReview { .. }]));
    assert_eq!(
        state2.workspaces[0].review.drafts[0].target,
        Target::Guide {
            point: "s1-change".into(),
            title: "src/a.rs:2".into(),
        }
    );
}

#[test]
fn expiry_waits_for_readable_settings_even_if_repository_loaded_first() {
    let harness = Harness::new();
    let mut state = AppState::new();
    let entries = harness.state().workspaces;
    update(&mut state, Msg::SettingsLoaded(Err("unreadable".into())));
    let effects = update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::SettleGoneGuides { .. }))
    );
    let effects = update(
        &mut state,
        Msg::SettingsLoaded(Ok(Settings {
            guide_days: 0,
            ..Settings::default()
        })),
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::SettleGoneGuides { days: 0, .. }))
    );
}

#[test]
fn one_click_selects_the_local_thread_and_ignores_duplicate_clicks() {
    let harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    let mut effects = update(&mut state, Msg::RequestGuide);
    assert!(matches!(effects.as_slice(), [Effect::RequestGuide { .. }]));
    assert!(matches!(
        guide_view_request(&state, "a"),
        Some(view::RequestView::Sending)
    ));
    assert!(update(&mut state, Msg::RequestGuide).is_empty());
    let msg = reviu_core::app::state::run_effect(&harness.ports(), effects.remove(0));
    assert!(matches!(
        update(&mut state, msg.clone()).as_slice(),
        [Effect::SaveReview { .. }]
    ));
    assert!(update(&mut state, msg).is_empty());
    assert!(update(&mut state, Msg::RequestGuide).is_empty());
    let request = state.workspaces[0].review.guide_request.as_ref().unwrap();
    assert_eq!(request.thread_id, "t1");
    assert_eq!(request.previous.as_deref(), Some("2026-01-01T00:00:00Z"));
}

#[test]
fn thread_selection_prefers_the_local_author_and_refuses_ambiguous_or_foreign_threads() {
    use reviu_core::app::state::choose_guide_thread;
    let a = thread("a", false, true);
    let b = thread("b", false, true);
    let other = thread("other", false, false);
    let mut asking = thread("asking", false, true);
    asking.awaiting_user = true;
    let local = [a.clone(), other, asking];
    assert_eq!(
        choose_guide_thread(&local, &["other".to_string()])
            .unwrap()
            .id,
        "other"
    );
    assert_eq!(
        choose_guide_thread(&local, &["gone".to_string()])
            .unwrap()
            .id,
        "a"
    );
    assert_eq!(
        choose_guide_thread(&local, &["asking".to_string()])
            .unwrap()
            .id,
        "a"
    );
    assert!(choose_guide_thread(&local[1..], &[]).is_none());
    let ambiguous = [a, b];
    assert!(choose_guide_thread(&ambiguous, &[]).is_none());
    assert_eq!(
        choose_guide_thread(&ambiguous, &["b".to_string()])
            .unwrap()
            .id,
        "b"
    );
}

#[test]
fn a_thread_that_starts_waiting_after_listing_is_skipped() {
    let mut harness = Harness::new();
    Arc::get_mut(&mut harness.threads).unwrap().newly_awaiting = Some("t1");
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    let effect = update(&mut state, Msg::RequestGuide).remove(0);
    let completion = reviu_core::app::state::run_effect(&harness.ports(), effect);
    update(&mut state, completion);
    let request = state.workspaces[0].review.guide_request.as_ref().unwrap();
    assert_eq!(request.thread_id, "t3");
}

#[test]
fn a_delivered_guide_request_survives_an_unreadable_review() {
    for published in [false, true] {
        let harness = Harness::new();
        let mut state = harness.state();
        let loaded = harness.open_guide(&mut state);
        update(&mut state, loaded);
        let send = update(&mut state, Msg::RequestGuide).remove(0);
        let repaired = state.workspaces.clone();
        let mut unreadable = repaired.clone();
        unreadable[0].review_error = Some("unreadable".into());
        state.accept_background(Msg::RepoLoaded(Ok((repo(), unreadable))));
        let completion = reviu_core::app::state::run_effect(&harness.ports(), send);
        assert!(update(&mut state, completion).is_empty());
        assert!(matches!(
            guide_view_request(&state, "a"),
            Some(view::RequestView::Pending { .. })
        ));
        assert!(state.awaits_guide());
        assert!(update(&mut state, Msg::RequestGuide).is_empty());

        if published {
            let GuideLoad::Ready(current) = &state.open.as_ref().unwrap().guide_load else {
                panic!("expected a guide");
            };
            let mut newer = (**current).clone();
            newer.guide.source.generated_at = "2030-01-01T00:00:00Z".into();
            let known = known_guide(&state);
            let effects = state.accept_background(Msg::GuideLoaded {
                request: 0,
                workspace: "a".into(),
                known,
                result: Ok(GuideLoadResult::Loaded(Arc::new(newer))),
            });
            assert_eq!(effects, Some(Vec::new()));
            assert!(guide_view_request(&state, "a").is_none());
        }
        let effects = state
            .accept_background(Msg::RepoLoaded(Ok((repo(), repaired))))
            .unwrap();
        assert!(effects.iter().any(|effect| matches!(effect,
            Effect::SaveReview { workspace, review, .. }
                if workspace == "a" && review.guide_request.is_none() == published
        )));
        if !published {
            assert!(update(&mut state, Msg::RequestGuide).is_empty());
        }
    }
}

#[test]
fn a_request_that_may_have_arrived_is_not_sent_elsewhere_and_a_guide_settles_it() {
    let mut harness = Harness::new();
    let threads = Arc::get_mut(&mut harness.threads).unwrap();
    threads.lost = true;
    threads.candidates = Ok(vec![thread("t2", false, false)]);
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    // The thread that took this workspace's feedback runs elsewhere in the repository.
    state.workspaces[0].review.feedback_thread = Some(FeedbackThread {
        id: "t2".into(),
        title: "Thread t2".into(),
        url: String::new(),
        workspace_path: state.workspaces[0].workspace.path.clone(),
    });
    let effect = update(&mut state, Msg::RequestGuide).remove(0);
    let result = reviu_core::app::state::run_effect(&harness.ports(), effect);
    assert!(update(&mut state, result).is_empty());
    let Some(view::RequestView::Failed(failure)) = guide_view_request(&state, "a") else {
        panic!("expected a failure");
    };
    assert!(failure.uncertain && failure.text.contains("Thread t2"));
    assert_eq!(failure.thread_url.as_deref(), Some("https://t3.example/t2"));
    let calls = harness.log.0.lock().unwrap().clone();
    let delivered =
        |call: &&String| call.starts_with("threads.send:") || call.starts_with("threads.start:");
    assert_eq!(calls.iter().filter(delivered).count(), 1, "{calls:?}");

    // The same guide, read again after visiting another workspace, settles nothing.
    let open = state.open.as_mut().unwrap();
    let GuideLoad::Ready(same) = std::mem::replace(&mut open.guide_load, GuideLoad::Idle) else {
        panic!("expected a guide");
    };
    state.accept_background(Msg::GuideLoaded {
        request: 0,
        workspace: "a".into(),
        known: known_guide(&state),
        result: Ok(GuideLoadResult::Loaded(same)),
    });
    assert!(guide_view_request(&state, "a").is_some());
    // Nor does its expiry stop the wait for the new one.
    update(
        &mut state,
        Msg::GuideSettled {
            repo: repo(),
            workspace: ws("a"),
            result: Ok(true),
        },
    );
    update(&mut state, Msg::SetTab(Tab::Code));
    let reads = state.background_guide_reads(0);
    assert!(
        reads
            .iter()
            .any(|effect| matches!(effect, Effect::LoadGuide { .. })),
        "{reads:?}"
    );

    let GuideLoad::Ready(current) = &state.open.as_ref().unwrap().guide_load else {
        panic!("expected a guide");
    };
    let mut newer = (**current).clone();
    newer.guide.source.generated_at = "2030-01-01T00:00:00Z".into();
    state.accept_background(Msg::GuideLoaded {
        request: 0,
        workspace: "a".into(),
        known: known_guide(&state),
        result: Ok(GuideLoadResult::Loaded(Arc::new(newer))),
    });
    assert!(guide_view_request(&state, "a").is_none());
}

/// When the guide on screen was written.
fn shown(state: &AppState) -> Option<String> {
    match &state.open.as_ref()?.guide_load {
        GuideLoad::Ready(resolved) => Some(resolved.guide.source.generated_at.clone()),
        _ => None,
    }
}

#[test]
fn an_unreadable_guide_from_a_stopped_thread_can_be_asked_again() {
    let mut harness = Harness::new();
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    let request = GuideRequest {
        thread_id: "t3".into(),
        thread_title: "Thread t3".into(),
        thread_url: "https://t3.example/t3".into(),
        previous: Some("before".into()),
    };
    state.workspaces[0].review.guide_request = Some(request);
    let unreadable = |state: &mut AppState| {
        state.accept_background(Msg::GuideLoaded {
            request: 0,
            workspace: "a".into(),
            known: known_guide(state),
            result: Err("bad file".into()),
        })
    };
    let listed = |working| Msg::GuideCandidatesLoaded {
        workspace: "a".into(),
        attempt: 0,
        result: Ok(vec![thread("t3", working, false)]),
    };
    state.accept_background(listed(true));
    state.accept_background(listed(true));
    assert!(unreadable(&mut state).is_none());
    assert!(matches!(view::guide(&state), Some(GuideScreen::Ready(_))));
    assert!(update(&mut state, Msg::RequestGuide).is_empty());

    // Reads from before it stopped say nothing about what it left, even if it had
    // stopped once already.
    let working = known_guide(&state);
    state.accept_background(listed(false));
    let earlier_stop = known_guide(&state);
    state.accept_background(listed(true));
    state.accept_background(listed(false));
    for known in [working, earlier_stop] {
        for result in [Ok(GuideLoadResult::Unchanged), Err("bad file".into())] {
            let late = Msg::GuideLoaded {
                request: 0,
                workspace: "a".into(),
                known: known.clone(),
                result,
            };
            assert!(state.accept_background(late).is_none());
        }
    }
    // Nothing read before asking again can hide the guide while the thread may be at
    // work on the new request, whether it is on its way or may have arrived.
    let mut asking = state.clone();
    let known = known_guide(&asking);
    let unchanged = Msg::GuideLoaded {
        request: 0,
        workspace: "a".into(),
        known: known.clone(),
        result: Ok(GuideLoadResult::Unchanged),
    };
    assert!(asking.accept_background(unchanged).is_some());
    let late = Msg::GuideLoaded {
        request: 0,
        workspace: "a".into(),
        known,
        result: Err("bad file".into()),
    };
    let sent = update(&mut asking, Msg::RequestGuide).remove(0);
    assert!(asking.accept_background(late.clone()).is_none());
    Arc::get_mut(&mut harness.threads).unwrap().lost = true;
    let unknown = reviu_core::app::state::run_effect(&harness.ports(), sent);
    update(&mut asking, unknown);
    Arc::get_mut(&mut harness.threads).unwrap().lost = false;
    assert!(matches!(
        guide_view_request(&asking, "a"),
        Some(view::RequestView::Failed(failure)) if failure.uncertain
    ));
    assert!(asking.accept_background(late).is_none());
    assert!(matches!(view::guide(&asking), Some(GuideScreen::Ready(_))));

    assert!(unreadable(&mut state).is_some());
    assert!(
        unreadable(&mut state).is_none(),
        "an idle pass redraws nothing"
    );
    assert!(matches!(
        view::guide(&state),
        Some(GuideScreen::Failed {
            request: Some(view::RequestView::Pending { stopped: true, .. }),
            ..
        })
    ));

    // A retry that fails can be retried, even if the first thread resumes work.
    Arc::get_mut(&mut harness.threads).unwrap().candidates = Err("no list".into());
    let retry = update(&mut state, Msg::RequestGuide).remove(0);
    assert!(
        matches!(&retry, Effect::RequestGuide { known, update: true, .. } if known == &["t3".to_string()])
    );
    let result = reviu_core::app::state::run_effect(&harness.ports(), retry);
    update(&mut state, result);
    state.accept_background(listed(true));
    assert_eq!(update(&mut state, Msg::RequestGuide).len(), 1);
}

#[test]
fn an_ignored_notice_stays_away_until_another_guide_is_stale() {
    let mut harness = Harness::new();
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    let notice = |state: &AppState| match view::guide(state) {
        Some(GuideScreen::Ready(guide)) => (guide.stale_notice, guide.request),
        other => panic!("expected a guide, got {other:?}"),
    };
    let set_guide = |state: &mut AppState, change: &dyn Fn(&mut ResolvedGuide)| {
        let open = state.open.as_mut().expect("open");
        let GuideLoad::Ready(resolved) = &mut open.guide_load else {
            panic!("expected a guide");
        };
        change(Arc::make_mut(resolved));
    };
    assert!(
        update(&mut state, Msg::IgnoreGuideNotice).is_empty(),
        "nothing to ignore"
    );
    set_guide(&mut state, &|guide| {
        guide.guide.source.base = CommitId::new("cccccccccccc3333");
    });
    assert_eq!(notice(&state), (true, None));

    // A request under way is not a notice, one that came to nothing is.
    state.workspaces[0].review.guide_request = Some(GuideRequest {
        thread_id: "t3".into(),
        thread_title: "Thread t3".into(),
        thread_url: String::new(),
        previous: None,
    });
    assert!(update(&mut state, Msg::IgnoreGuideNotice).is_empty());
    assert!(state.workspaces[0].review.guide_request.is_some());
    for _ in 0..2 {
        state.accept_background(Msg::GuideCandidatesLoaded {
            workspace: "a".into(),
            attempt: 0,
            result: Ok(vec![thread("t3", false, false)]),
        });
    }
    let unchanged = Msg::GuideLoaded {
        request: 0,
        workspace: "a".into(),
        known: known_guide(&state),
        result: Ok(GuideLoadResult::Unchanged),
    };
    state.accept_background(unchanged);

    // Another request that may have arrived is still awaited.
    let mut unsure = state.clone();
    let sent = update(&mut unsure, Msg::RequestGuide).remove(0);
    Arc::get_mut(&mut harness.threads).unwrap().lost = true;
    let unknown = reviu_core::app::state::run_effect(&harness.ports(), sent);
    update(&mut unsure, unknown);
    assert!(update(&mut unsure, Msg::IgnoreGuideNotice).is_empty());
    assert!(matches!(
        guide_view_request(&unsure, "a"),
        Some(view::RequestView::Failed(failure)) if failure.uncertain
    ));
    assert!(unsure.awaits_guide());

    let effects = update(&mut state, Msg::IgnoreGuideNotice);
    assert!(
        matches!(effects.as_slice(), [Effect::SaveReview { review, .. }]
            if review.guide_request.is_none() && review.ignored_stale_guide.is_some())
    );
    assert_eq!(notice(&state), (false, None));

    // It can still be updated from the palette, and another guide speaks for itself.
    let mut from_palette = state.clone();
    update(&mut from_palette, Msg::Palette(PaletteMsg::Open));
    let items = &from_palette.palette.as_ref().expect("palette").items;
    let index = items
        .iter()
        .position(|item| item.command == Command::UpdateGuide)
        .expect("the palette offers to update it");
    update(
        &mut from_palette,
        Msg::Palette(PaletteMsg::Move(index as i32)),
    );
    let confirmed = update(&mut from_palette, Msg::Palette(PaletteMsg::Confirm));
    assert!(!confirmed.is_empty());
    assert_eq!(confirmed, update(&mut state.clone(), Msg::RequestGuide));
    set_guide(&mut state, &|guide| {
        guide.guide.source.generated_at = "2031-01-01T00:00:00Z".into();
    });
    assert_eq!(notice(&state), (true, None));
}

#[test]
fn an_awaited_guide_shows_only_what_the_thread_says_about_it() {
    let mut harness = Harness::new();
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    assert!(!state.awaits_guide());
    state.workspaces[0].review.guide_request = Some(GuideRequest {
        thread_id: "t3".into(),
        thread_title: "Thread t3".into(),
        thread_url: String::new(),
        previous: None,
    });
    assert!(state.awaits_guide());
    assert!(
        !state
            .background_reads(0)
            .iter()
            .any(|effect| matches!(effect, Effect::LoadGuide { .. })),
        "the guide's own watch reads it"
    );

    let message = |from_user, turn: &str, text: &str| ThreadMessage {
        from_user,
        text: text.into(),
        turn: Some(turn.into()),
    };
    let request = guide_request_message(&state.workspaces[0].workspace.path, "reviu guide", false);
    let progress = |harness: &mut Harness, state: &mut AppState, messages| {
        Arc::get_mut(&mut harness.threads).unwrap().messages = messages;
        let read = state.background_guide_reads(1).remove(0);
        assert!(matches!(read, Effect::LoadGuideProgress { .. }));
        let result = reviu_core::app::state::run_effect(&harness.ports(), read);
        let redraws = state.accept_background(result).is_some();
        let Some(view::RequestView::Pending { said, .. }) = guide_view_request(state, "a") else {
            panic!("expected a pending request");
        };
        (redraws, said)
    };
    // It is still finishing something else: that is not about the guide.
    let mut messages = vec![
        message(true, "r1", "Arregla la fecha"),
        message(true, "r2", &request),
        message(false, "r1", "Fecha arreglada."),
    ];
    assert_eq!(
        progress(&mut harness, &mut state, messages.clone()),
        (false, None)
    );
    messages.push(message(false, "r2", "Leo `card.ts`:\n\n- detalle"));
    let said = Some("Leo card.ts".to_string());
    assert_eq!(
        progress(&mut harness, &mut state, messages.clone()),
        (true, said.clone())
    );
    assert_eq!(
        progress(&mut harness, &mut state, messages),
        (false, said.clone()),
        "an idle read redraws nothing"
    );
    assert_eq!(
        progress(&mut harness, &mut state, Vec::new()),
        (false, said),
        "a read without messages keeps the last line"
    );
}

#[test]
fn a_late_guide_progress_reply_cannot_answer_a_newer_project_with_the_same_workspace_name() {
    let mut harness = Harness::new();
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    let request = GuideRequest {
        thread_id: "old".into(),
        thread_title: "Old".into(),
        thread_url: String::new(),
        previous: None,
    };
    state.workspaces[0].review.guide_request = Some(request.clone());
    let workspace = &state.workspaces[0].workspace;
    Arc::get_mut(&mut harness.threads).unwrap().messages = vec![
        ThreadMessage {
            from_user: true,
            text: guide_request_message(&workspace.path, "reviu guide", false),
            turn: Some("request".into()),
        },
        ThreadMessage {
            from_user: false,
            text: "Progress from the first project".into(),
            turn: Some("request".into()),
        },
    ];
    let old = state.background_guide_reads(1).remove(0);
    let old = reviu_core::app::state::run_effect(&harness.ports(), old);
    let mut other = state.workspaces.to_vec();
    other[0].workspace.path = "/another/a".into();
    other[0].review.guide_request = Some(GuideRequest {
        thread_id: "new".into(),
        ..request
    });
    let repo = Repo {
        name: "other".into(),
        root: "/another".into(),
    };
    update(&mut state, Msg::RepoLoaded(Ok((repo, other))));
    update(&mut state, Msg::OpenWorkspace("a".into()));
    let new = state.background_guide_reads(1).remove(0);
    assert!(matches!(new, Effect::LoadGuideProgress { .. }));
    assert!(state.accept_background(old).is_none());
    assert!(matches!(
        guide_view_request(&state, "a"),
        Some(view::RequestView::Pending { said: None, .. })
    ));
}

#[test]
fn a_late_read_undoes_neither_a_newer_guide_nor_a_newer_request() {
    let mut harness = Harness::new();
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);

    let GuideLoad::Ready(first) = state.open.as_ref().unwrap().guide_load.clone() else {
        panic!("expected a guide");
    };
    let read = |state: &AppState, generated_at: &str| {
        let mut guide = (*first).clone();
        guide.guide.source.generated_at = generated_at.into();
        Msg::GuideLoaded {
            request: 0,
            workspace: "a".into(),
            known: known_guide(state),
            result: Ok(GuideLoadResult::Loaded(Arc::new(guide))),
        }
    };
    let late = read(&state, "2030-01-01T00:00:00Z");
    let newest = read(&state, "2030-01-02T00:00:00Z");
    assert!(state.accept_background(newest).is_some());
    assert!(state.accept_background(late).is_none());
    assert_eq!(shown(&state).as_deref(), Some("2030-01-02T00:00:00Z"));

    // Ask, read its progress, ask the same thread again: the first reading comes late.
    let ask = |state: &mut AppState, harness: &Harness| {
        let effect = update(state, Msg::RequestGuide).remove(0);
        let result = reviu_core::app::state::run_effect(&harness.ports(), effect);
        update(state, result);
    };
    ask(&mut state, &harness);
    let message = |from_user, text: String| ThreadMessage {
        from_user,
        text,
        turn: Some("r1".into()),
    };
    let request = guide_request_message(&state.workspaces[0].workspace.path, "reviu guide", true);
    Arc::get_mut(&mut harness.threads).unwrap().messages = vec![
        message(true, request),
        message(false, "Del intento anterior".into()),
    ];
    let late = reviu_core::app::state::run_effect(
        &harness.ports(),
        state.background_guide_reads(1).remove(0),
    );
    Arc::get_mut(&mut harness.threads).unwrap().candidates = Ok(vec![thread("t3", false, true)]);
    let list = |state: &mut AppState| {
        let read = state
            .background_guide_reads(0)
            .into_iter()
            .find(|effect| matches!(effect, Effect::LoadGuideCandidates { .. }))
            .expect("a list of threads");
        reviu_core::app::state::run_effect(&harness.ports(), read)
    };
    for _ in 0..2 {
        let idle_thread = list(&mut state);
        state.accept_background(idle_thread);
    }
    let unchanged = |state: &AppState| Msg::GuideLoaded {
        request: 0,
        workspace: "a".into(),
        known: known_guide(state),
        result: Ok(GuideLoadResult::Unchanged),
    };
    let idle = unchanged(&state);
    state.accept_background(idle);
    let late_list = list(&mut state);
    assert!(
        !state.awaits_guide(),
        "a stopped thread is followed by the slower project pass"
    );
    assert!(
        !state
            .background_reads(1)
            .iter()
            .any(|effect| matches!(effect, Effect::LoadGuideProgress { .. }))
    );
    ask(&mut state, &harness);
    assert!(state.awaits_guide());
    assert!(state.accept_background(late).is_none());
    for _ in 0..2 {
        state.accept_background(late_list.clone());
    }
    let idle = unchanged(&state);
    state.accept_background(idle);
    assert!(matches!(
        guide_view_request(&state, "a"),
        Some(view::RequestView::Pending {
            said: None,
            stopped: false,
            ..
        })
    ));
}

#[test]
fn listing_failure_shows_retry_without_starting_or_sending() {
    let mut harness = Harness::new();
    Arc::get_mut(&mut harness.threads).unwrap().candidates = Err("no list".into());
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    let effect = update(&mut state, Msg::RequestGuide).remove(0);
    let result = reviu_core::app::state::run_effect(&harness.ports(), effect);
    assert!(update(&mut state, result).is_empty());
    assert!(
        matches!(guide_view_request(&state, "a"), Some(view::RequestView::Failed(text)) if text.text.contains("no list") && !text.uncertain)
    );
    assert!(
        !harness
            .log
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|call| call.starts_with("threads.start:") || call.starts_with("threads.send:"))
    );
    assert!(matches!(
        update(&mut state, Msg::RequestGuide).as_slice(),
        [Effect::RequestGuide { .. }]
    ));
}

#[test]
fn a_completion_after_project_switch_writes_the_original_review_once() {
    let harness = Harness::new();
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    let effect = update(&mut state, Msg::RequestGuide).remove(0);
    assert!(
        matches!(&effect, Effect::RequestGuide { repo: origin, workspace, .. } if origin == &repo() && workspace.path == ws("a").path)
    );
    let completion = reviu_core::app::state::run_effect(&harness.ports(), effect);
    let other = Repo {
        name: "other".into(),
        root: "/other".into(),
    };
    let mut entry = state.workspaces[0].clone();
    entry.workspace.path = "/other/a".into();
    update(&mut state, Msg::RepoLoaded(Ok((other, vec![entry]))));
    let effects = update(&mut state, completion.clone());
    assert!(
        matches!(effects.as_slice(), [Effect::SaveGuideRequest { repo: origin, workspace, request }]
        if origin == &repo() && workspace == "a" && request.thread_id == "t1")
    );
    assert!(state.workspaces[0].review.guide_request.is_none());
    assert!(update(&mut state, completion).is_empty());
}

#[test]
fn loading_the_new_guide_before_the_send_result_does_not_leave_it_pending() {
    let mut harness = Harness::new();
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    let effect = update(&mut state, Msg::RequestGuide).remove(0);
    let completion = reviu_core::app::state::run_effect(&harness.ports(), effect);
    let mut newer = fixture_guide();
    newer.source.generated_at = "2026-01-01T00:00:00.001Z".into();
    Arc::get_mut(&mut harness.guides).unwrap().load = Ok(Some(newer));
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    assert!(update(&mut state, completion).is_empty());
    assert!(state.workspaces[0].review.guide_request.is_none());
}

#[test]
fn pending_request_clears_only_for_a_new_generated_guide_and_waits_two_lists() {
    let harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    state.workspaces[0].review.guide_request = Some(GuideRequest {
        thread_id: "t1".into(),
        thread_title: "Thread t1".into(),
        thread_url: String::new(),
        previous: Some("2026-01-01T00:00:00Z".into()),
    });
    let Some(GuideScreen::Ready(view)) = view::guide(&state) else {
        panic!("ready");
    };
    let request = view.request.expect("request");
    assert!(matches!(
        request,
        view::RequestView::Pending {
            stopped: false,
            thread_url: None,
            ..
        }
    ));

    // Same generated_at does not clear.
    let same = Harness::new();
    let msg = same.open_guide(&mut state);
    update(&mut state, msg);
    assert!(state.workspaces[0].review.guide_request.is_some());

    let mut newer = Harness::new();
    let mut guide = fixture_guide();
    guide.source.generated_at = "2026-01-02T00:00:00Z".into();
    Arc::get_mut(&mut newer.guides).expect("unique").load = Ok(Some(guide));
    let effects = update(&mut state, Msg::SetTab(Tab::Guide));
    let Effect::LoadGuide {
        request,
        repo,
        workspace,
        current,
        known,
    } = &effects[0]
    else {
        panic!("load");
    };
    let msg = reviu_core::app::state::run_effect(
        &newer.ports(),
        Effect::LoadGuide {
            request: *request,
            repo: repo.clone(),
            workspace: workspace.clone(),
            current: current.clone(),
            known: known.clone(),
        },
    );
    let effects = update(&mut state, msg);
    assert!(state.workspaces[0].review.guide_request.is_none());
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::SaveReview { .. }))
    );
}

#[test]
fn settle_is_skipped_for_unknown_heads_and_repeated_answers() {
    let harness = Harness::new();
    let mut state = harness.state();
    state.workspaces[0].workspace.head.commit = CommitId::new("");
    let effects = update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".into(),
            reviewed: true,
        },
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::SettleGuide { .. }))
    );
    state.workspaces[0].workspace.head.commit = CommitId::new("head");
    state.workspaces[0].review_error = Some("bad".into());
    let effects = update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".into(),
            reviewed: true,
        },
    );
    assert!(effects.is_empty());
    state.workspaces[0].review_error = None;
    let effects = update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".into(),
            reviewed: true,
        },
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::SettleGuide {
            reviewed_head: Some(_),
            ..
        }
    )));
    state.workspaces[0]
        .review
        .mark_stop_read("x", reviu_core::domain::review::StopMark::Legacy(1));
    let effects = update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".into(),
            reviewed: true,
        },
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::SettleGuide { .. }))
    );
}

#[test]
fn reviewing_a_historical_comparison_does_not_finish_the_task() {
    use reviu_core::app::state::Comparison;
    let harness = Harness::new();
    let mut state = harness.state();
    let mut historical = fixture_diff();
    historical.range.head = CommitId::new("historical");
    let open = state.open.as_mut().unwrap();
    open.comparison = Comparison::Range {
        base: historical.range.base.clone(),
        head: Some(historical.range.head.clone()),
    };
    open.diff = Load::Ready(Arc::new(historical));
    let effects = update(&mut state, Msg::ToggleDisplayedReview);
    assert!(
        matches!(effects.as_slice(), [Effect::SaveReview { review, .. }]
        if review.reviewed_at == Some(CommitId::new("historical")))
    );
}

#[test]
fn due_expiry_reads_the_live_task_and_persisted_review() {
    let mut harness = Harness::new();
    Arc::get_mut(&mut harness.guides).unwrap().verify_due = true;
    let mut state = harness.state();
    let effects = update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".into(),
            reviewed: true,
        },
    );
    let settle = effects
        .into_iter()
        .find(|effect| matches!(effect, Effect::SettleGuide { .. }))
        .unwrap();

    let msg = reviu_core::app::state::run_effect(&harness.ports(), settle.clone());
    assert!(
        matches!(
            msg,
            Msg::GuideSettled {
                result: Ok(false),
                ..
            }
        ),
        "unsaved review cannot expire"
    );
    assert!(
        harness
            .log
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|call| call == "diff:Refresh")
    );

    Arc::get_mut(&mut harness.reviews)
        .unwrap()
        .load
        .as_mut()
        .unwrap()
        .mark_reviewed(&CommitId::new("head"));
    Arc::get_mut(&mut harness.vcs).unwrap().diff.range.head = CommitId::new("new-head");
    let msg = reviu_core::app::state::run_effect(&harness.ports(), settle.clone());
    assert!(
        matches!(
            msg,
            Msg::GuideSettled {
                result: Ok(false),
                ..
            }
        ),
        "a newer task head cannot expire"
    );

    Arc::get_mut(&mut harness.vcs).unwrap().diff.range.head = CommitId::new("head");
    let msg = reviu_core::app::state::run_effect(&harness.ports(), settle.clone());
    assert!(matches!(
        msg,
        Msg::GuideSettled {
            result: Ok(true),
            ..
        }
    ));

    Arc::get_mut(&mut harness.reviews).unwrap().load = Err("unreadable".into());
    let msg = reviu_core::app::state::run_effect(&harness.ports(), settle);
    assert!(matches!(msg, Msg::GuideSettled { result: Err(_), .. }));
}

#[test]
fn expiry_is_revisited_on_the_hour_and_failed_checks_can_retry() {
    let harness = Harness::new();
    let mut state = harness.state();
    update(
        &mut state,
        Msg::GuidesSettled {
            repo: repo(),
            result: Ok(()),
        },
    );
    assert!(update(&mut state, Msg::CheckGuideExpiry { hourly: false }).is_empty());
    let checks = update(&mut state, Msg::CheckGuideExpiry { hourly: true });
    assert!(
        checks
            .iter()
            .any(|effect| matches!(effect, Effect::SettleGoneGuides { .. }))
    );
    assert!(
        checks
            .iter()
            .any(|effect| matches!(effect, Effect::SettleGuide { .. }))
    );
    update(
        &mut state,
        Msg::GuideSettled {
            repo: repo(),
            workspace: ws("a"),
            result: Err("busy".into()),
        },
    );
    assert!(state.guide_expiry_needs_retry());
    assert!(matches!(
        update(&mut state, Msg::CheckGuideExpiry { hourly: false }).as_slice(),
        [Effect::SettleGuide { .. }]
    ));
}

#[test]
fn a_guide_that_expires_while_a_new_one_is_pending_is_still_awaited() {
    let harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    let effect = update(&mut state, Msg::RequestGuide).remove(0);
    let sent = reviu_core::app::state::run_effect(&harness.ports(), effect);
    update(&mut state, sent);
    update(
        &mut state,
        Msg::GuideSettled {
            repo: repo(),
            workspace: ws("a"),
            result: Ok(true),
        },
    );
    let reads = state.background_guide_reads(0);
    let position = |wanted: fn(&Effect) -> bool| reads.iter().position(wanted);
    let thread = position(|effect| matches!(effect, Effect::LoadGuideCandidates { .. }));
    let guide = position(|effect| matches!(effect, Effect::LoadGuide { .. }));
    assert!(thread.is_some() && thread < guide, "{reads:?}");
}

#[test]
fn idle_background_pass_for_unchanged_guide_publishes_nothing() {
    let harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    state.workspaces[0].review.guide_request = None;
    let reads = state.background_reads(0);
    let Some(Effect::LoadGuide {
        request,
        repo,
        workspace,
        current,
        known,
    }) = reads
        .iter()
        .find(|effect| matches!(effect, Effect::LoadGuide { .. }))
    else {
        panic!("expected guide read, got {reads:?}");
    };
    let request = *request;
    let msg = reviu_core::app::state::run_effect(
        &harness.ports(),
        Effect::LoadGuide {
            request,
            repo: (*repo).clone(),
            workspace: (*workspace).clone(),
            current: current.clone(),
            known: known.clone(),
        },
    );
    assert!(matches!(
        msg,
        Msg::GuideLoaded {
            result: Ok(GuideLoadResult::Unchanged),
            ..
        }
    ));
    assert!(state.accept_background(msg).is_none());
}

#[test]
fn guide_outside_a_hunk_reads_context_from_the_revision() {
    let patch = "\
diff --git a/src/c.rs b/src/c.rs
--- a/src/c.rs
+++ b/src/c.rs
@@ -3,1 +3,1 @@
-old3
+new3
";
    let mut h = Harness::new();
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new("head"),
        },
        files: parse_git_patch(patch).expect("patch"),
    };
    let vcs = Arc::get_mut(&mut h.vcs).expect("unique");
    vcs.diff = diff;
    vcs.files.insert(
        ("base".into(), "src/c.rs".into()),
        "one\ntwo\nold3\nfour\nfive\n".into(),
    );
    let mut guide = fixture_guide();
    guide.guide.stops[0].changes[0].code = vec![
        code_ref("src/c.rs", Side::New, 1, 2, "one"),
        code_ref("src/c.rs", Side::New, 5, 5, "five"),
    ];
    Arc::get_mut(&mut h.guides).expect("unique").load = Ok(Some(guide));
    let mut state = h.state();
    let msg = h.open_guide(&mut state);
    update(&mut state, msg);
    let GuideLoad::Ready(resolved) = &state.open.as_ref().expect("open").guide_load else {
        panic!("ready");
    };
    let key = CodeKey::Change {
        stop: "s1".into(),
        change: 0,
        index: 0,
    };
    let code = resolved.code.get(&key).expect("code");
    let texts: Vec<_> = code
        .rows
        .iter()
        .map(|row| match row {
            CodeRow::Line { left, right } => {
                assert!(left.is_none());
                right.as_ref().map(|cell| (cell.number, cell.text.as_str()))
            }
            CodeRow::Gap => None,
        })
        .collect();
    assert_eq!(texts, vec![Some((1, "one")), Some((2, "two"))]);
    let tail = CodeKey::Change {
        stop: "s1".into(),
        change: 0,
        index: 1,
    };
    let code = resolved.code.get(&tail).expect("tail code");
    match code.rows.as_slice() {
        [
            CodeRow::Line {
                left: None,
                right: Some(cell),
            },
        ] => {
            assert_eq!(cell.number, 5);
            assert_eq!(cell.text, "five");
        }
        other => panic!("unexpected tail rows: {other:?}"),
    }
}

#[test]
fn reads_mark_overview_and_last_position_without_touching_seen_or_reviewed() {
    let harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    let effects = update(&mut state, Msg::ReadAndNext);
    assert!(matches!(effects.as_slice(), [Effect::SaveReview { .. }]));
    assert_eq!(state.open.as_ref().expect("open").guide_stop, "s1");
    let effects = update(&mut state, Msg::SelectStop("files".into()));
    assert!(effects.is_empty());
    assert_eq!(state.open.as_ref().expect("open").guide_stop, "files");
    let effects = update(&mut state, Msg::ReadAndNext);
    assert!(matches!(effects.as_slice(), [Effect::SaveReview { .. }]));
    assert_eq!(state.open.as_ref().expect("open").guide_stop, "files");
    let review = &state.workspaces[0].review;
    assert!(review.read_stops.contains_key("overview"));
    assert!(review.read_stops.contains_key("files"));
    assert!(review.seen.is_empty());
    assert_ne!(
        review.status(&CommitId::new("head")),
        ReviewStatus::Reviewed
    );
    let Some(GuideScreen::Ready(view)) = view::guide(&state) else {
        panic!("ready");
    };
    assert!(view.rail[0].read);
    assert!(view.rail[2].read);
    let effects = update(
        &mut state,
        Msg::ReadStop {
            id: "overview".into(),
            read: false,
        },
    );
    assert!(matches!(effects.as_slice(), [Effect::SaveReview { .. }]));
    assert!(
        !state.workspaces[0]
            .review
            .read_stops
            .contains_key("overview")
    );
}

#[test]
fn guide_text_comment_appears_on_its_point() {
    let harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    let effects = update(
        &mut state,
        Msg::AddGuideDraft {
            id: "d1".into(),
            workspace: "a".into(),
            point: "s1-change".into(),
            title: "Cambio".into(),
            body: "texto".into(),
        },
    );
    assert!(matches!(effects.as_slice(), [Effect::SaveReview { .. }]));
    update(&mut state, Msg::SelectStop("s1".into()));
    let Some(GuideScreen::Ready(view)) = view::guide(&state) else {
        panic!("ready");
    };
    let GuidePosition::Stop(stop) = view.position else {
        panic!("overview?");
    };
    assert_eq!(stop.changes[0].drafts.len(), 1);
    assert_eq!(stop.changes[0].drafts[0].body, "texto");
}

#[test]
fn a_retry_deferred_behind_a_replacement_does_not_keep_the_old_stop() {
    let harness = Harness::new();
    let mut state = harness.state();
    let loaded = harness.open_guide(&mut state);
    update(&mut state, loaded);
    state.workspaces[0].review.guide_request = Some(GuideRequest {
        thread_id: "t3".into(),
        thread_title: "Thread t3".into(),
        thread_url: "https://t3.example/t3".into(),
        previous: None,
    });
    for working in [true, false, false] {
        state.accept_background(Msg::GuideCandidatesLoaded {
            workspace: "a".into(),
            attempt: 0,
            result: Ok(vec![thread("t3", working, false)]),
        });
    }
    state.accept_background(Msg::GuideLoaded {
        request: 0,
        workspace: "a".into(),
        known: known_guide(&state),
        result: Ok(GuideLoadResult::Unchanged),
    });
    assert!(matches!(
        guide_view_request(&state, "a"),
        Some(view::RequestView::Pending { stopped: true, .. })
    ));

    let retry = update(&mut state, Msg::RequestGuide).remove(0);
    let acknowledged = reviu_core::app::state::run_effect(&harness.ports(), retry);
    let checkout = state.workspaces.to_vec();
    let mut bookmark = checkout.clone();
    bookmark[0].workspace.kind = WorkspaceKind::Bookmark;
    bookmark[0].review_error = Some("unreadable".into());
    update(&mut state, Msg::RepoLoaded(Ok((repo(), bookmark))));
    assert!(update(&mut state, acknowledged).is_empty());
    assert!(state.has_deferred_deliveries());

    update(&mut state, Msg::RepoLoaded(Ok((repo(), checkout))));
    assert!(!state.has_deferred_deliveries());
    assert!(matches!(
        guide_view_request(&state, "a"),
        Some(view::RequestView::Pending { stopped: false, .. })
    ));
}

#[test]
fn background_candidate_lists_confirm_stopped_and_fill_the_thread_link() {
    let mut harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    state.workspaces[0].review.guide_request = Some(GuideRequest {
        thread_id: "t3".into(),
        thread_title: "Thread t3".into(),
        thread_url: String::new(),
        previous: None,
    });
    // Poll only every fourth pass.
    for turn in 1..4 {
        assert!(
            !state
                .background_guide_reads(turn)
                .iter()
                .any(|effect| { matches!(effect, Effect::LoadGuideCandidates { .. }) })
        );
    }
    let reads = state.background_guide_reads(0);
    let Some(Effect::LoadGuideCandidates {
        repo,
        workspace,
        attempt,
    }) = reads
        .iter()
        .find(|effect| matches!(effect, Effect::LoadGuideCandidates { .. }))
    else {
        panic!("expected candidate read");
    };
    // Replace candidates result for both reads.
    Arc::get_mut(&mut harness.threads)
        .expect("unique")
        .candidates = Ok(vec![thread("t3", false, true)]);
    let msg = reviu_core::app::state::run_effect(
        &harness.ports(),
        Effect::LoadGuideCandidates {
            repo: repo.clone(),
            workspace: workspace.clone(),
            attempt: *attempt,
        },
    );
    // First read keeps waiting, but takes the missing link and saves.
    let effects = state.accept_background(msg).expect("first list");
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::SaveReview { .. }))
    );
    assert!(
        state.workspaces[0]
            .review
            .guide_request
            .as_ref()
            .is_some_and(|request| request.thread_id == "t3")
    );
    assert_eq!(
        state.workspaces[0]
            .review
            .guide_request
            .as_ref()
            .expect("request")
            .thread_url,
        "https://t3.example/t3"
    );
    let Some(GuideScreen::Ready(view)) = view::guide(&state) else {
        panic!("ready");
    };
    assert!(matches!(
        view.request,
        Some(view::RequestView::Pending { stopped: false, .. })
    ));
    let msg = reviu_core::app::state::run_effect(
        &harness.ports(),
        Effect::LoadGuideCandidates {
            repo: repo.clone(),
            workspace: workspace.clone(),
            attempt: *attempt,
        },
    );
    // The thread may have saved the guide before stopping: read it before offering a retry.
    assert!(state.accept_background(msg).is_none());
    assert!(matches!(
        guide_view_request(&state, "a"),
        Some(view::RequestView::Pending { stopped: false, .. })
    ));
    let unchanged = Msg::GuideLoaded {
        request: 0,
        workspace: "a".into(),
        known: known_guide(&state),
        result: Ok(GuideLoadResult::Unchanged),
    };
    assert!(state.accept_background(unchanged).is_some());
    let Some(GuideScreen::Ready(view)) = view::guide(&state) else {
        panic!("ready");
    };
    assert!(
        matches!(view.request, Some(view::RequestView::Pending { stopped: true, thread_url: Some(url), .. }) if url == "https://t3.example/t3")
    );
}

#[test]
fn new_thread_request_saves_empty_link_and_never_publishes_it() {
    let mut harness = Harness::new();
    let mut start_info = thread("t3", true, true);
    start_info.url = String::new();
    Arc::get_mut(&mut harness.threads).expect("unique").start = Ok(start_info);
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    Arc::get_mut(&mut harness.threads).unwrap().candidates = Ok(Vec::new());
    let effect = update(&mut state, Msg::RequestGuide).remove(0);
    let msg = reviu_core::app::state::run_effect(&harness.ports(), effect);
    update(&mut state, msg);
    assert!(
        harness
            .log
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|call| call.starts_with("threads.start:")
                && call.contains("No hiciste este cambio"))
    );
    let request = state.workspaces[0]
        .review
        .guide_request
        .as_ref()
        .expect("request");
    assert_eq!(request.thread_id, "t3");
    assert_eq!(request.thread_url, "");
    let Some(GuideScreen::Ready(view)) = view::guide(&state) else {
        panic!("ready");
    };
    assert!(matches!(
        view.request,
        Some(view::RequestView::Pending {
            thread_url: None,
            ..
        })
    ));
}

#[test]
fn foreground_load_failure_sets_notice_and_keeps_last_guide() {
    let harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    let effects = update(&mut state, Msg::SetTab(Tab::Guide));
    let Effect::LoadGuide { request, .. } = &effects[0] else {
        panic!("load");
    };
    let request = *request;
    update(
        &mut state,
        Msg::GuideLoaded {
            request,
            workspace: "a".into(),
            known: Default::default(),
            result: Err("boom".into()),
        },
    );
    assert!(state.notice.is_some());
    assert!(matches!(view::guide(&state), Some(GuideScreen::Ready(_))));
    update(&mut state, Msg::DismissNotice);
    let msg = Msg::GuideLoaded {
        request: 0,
        workspace: "a".into(),
        known: known_guide(&state),
        result: Err("boom".into()),
    };
    assert!(state.accept_background(msg).is_none());
    assert!(state.notice.is_none());
    assert!(matches!(view::guide(&state), Some(GuideScreen::Ready(_))));
}

#[test]
fn settle_deletion_keeps_the_open_guide_until_the_workspace_closes() {
    let harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    update(
        &mut state,
        Msg::GuideSettled {
            repo: repo(),
            workspace: ws("a"),
            result: Ok(true),
        },
    );
    assert!(matches!(view::guide(&state), Some(GuideScreen::Ready(_))));
    assert!(update(&mut state, Msg::SetTab(Tab::Guide)).is_empty());
    assert!(matches!(view::guide(&state), Some(GuideScreen::Ready(_))));
}

#[test]
fn foreground_repo_load_settles_gone_guides_with_hidden_names() {
    let harness = Harness::new();
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    let hidden = WorkspaceEntry {
        workspace: ws("hidden"),
        review: WorkspaceReview {
            hidden: true,
            ..WorkspaceReview::default()
        },
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    };
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((
            repo(),
            vec![
                WorkspaceEntry {
                    workspace: ws("a"),
                    review: WorkspaceReview::default(),
                    review_error: None,
                    threads: Vec::new(),
                    stats: Load::Idle,
                },
                hidden,
            ],
        ))),
    );
    let Some(Effect::SettleGoneGuides { live, days, .. }) = effects
        .iter()
        .find(|effect| matches!(effect, Effect::SettleGoneGuides { .. }))
    else {
        panic!("settle gone");
    };
    assert_eq!(*days, 14);
    assert_eq!(live, &vec!["a".to_string(), "hidden".to_string()]);
    let msg = reviu_core::app::state::run_effect(
        &harness.ports(),
        effects
            .into_iter()
            .find(|effect| matches!(effect, Effect::SettleGoneGuides { .. }))
            .expect("settle gone"),
    );
    assert!(matches!(msg, Msg::GuidesSettled { result: Ok(()), .. }));
}

#[test]
fn revealing_a_guide_comment_resolves_its_containing_stop_even_before_the_guide_is_loaded() {
    let harness = Harness::new();
    let mut state = harness.state();
    let point = fixture_guide().guide.stops[0].changes[0].id.clone();
    let session = 7;
    update(
        &mut state,
        Msg::SetComposerSession {
            session: Some(session),
        },
    );
    update(
        &mut state,
        Msg::AddGuideDraft {
            id: "guide-comment".into(),
            workspace: "a".into(),
            point,
            title: "El cambio, no la parada".into(),
            body: "Revisar el cambio".into(),
        },
    );
    let effects = update(
        &mut state,
        Msg::RevealDraft {
            workspace: "a".into(),
            id: "guide-comment".into(),
        },
    );
    assert!(matches!(
        state.route,
        Route::Workspace {
            tab: Tab::Guide,
            ..
        }
    ));
    let effect = effects
        .into_iter()
        .find(|effect| matches!(effect, Effect::LoadGuide { .. }))
        .unwrap();
    let loaded = reviu_core::app::state::run_effect(&harness.ports(), effect);
    update(&mut state, loaded);
    assert_eq!(state.open.as_ref().unwrap().guide_stop, "s1");
    assert_eq!(
        view::review_preview(&state).guide[0].stop_title,
        "Parada uno"
    );
    // A point the loaded guide no longer has offers no destination.
    state.workspaces[0]
        .review
        .drafts
        .push(reviu_core::domain::review::Comment {
            id: "stale-guide".into(),
            target: reviu_core::domain::review::Target::Guide {
                point: "missing".into(),
                title: "Ya no está".into(),
            },
            body: "Revisar".into(),
            reply_to: None,
            made_at: reviu_core::domain::workspace::CommitId::new("a-head"),
        });
    let revealable: Vec<(String, bool)> = view::review_preview(&state)
        .guide
        .iter()
        .map(|item| (item.id.clone(), item.revealable))
        .collect();
    assert_eq!(
        revealable,
        [
            ("guide-comment".to_string(), true),
            ("stale-guide".to_string(), false),
        ]
    );
    state.workspaces[0]
        .review
        .drafts
        .retain(|draft| draft.id != "stale-guide");

    update(&mut state, Msg::SelectStop("overview".into()));
    update(
        &mut state,
        Msg::RevealDraft {
            workspace: "a".into(),
            id: "guide-comment".into(),
        },
    );
    assert_eq!(state.open.as_ref().unwrap().guide_stop, "s1");

    update(&mut state, Msg::SetTab(Tab::Code));
    update(
        &mut state,
        Msg::ScrollToComposer {
            row: 0,
            session,
            delta: 12.0,
        },
    );
    assert_eq!(
        state.open.as_ref().unwrap().scroll_to.unwrap().delta,
        Some(12.0)
    );
}

#[test]
fn palette_lists_guide_stops_and_confirm_opens_the_guide_on_the_stop() {
    let harness = Harness::new();
    let mut state = harness.state();
    let msg = harness.open_guide(&mut state);
    update(&mut state, msg);
    update(&mut state, Msg::SetTab(Tab::Code));
    let items = reviu_core::app::palette::items(&state, "");
    let guide_item = items
        .iter()
        .find(|item| item.title == "Parada uno")
        .expect("guide stop item");
    assert_eq!(
        guide_item.group,
        reviu_core::app::palette::PaletteGroup::Guide
    );
    assert_eq!(guide_item.detail, "Área");
    update(
        &mut state,
        Msg::Palette(reviu_core::app::palette::PaletteMsg::Open),
    );
    update(
        &mut state,
        Msg::Palette(reviu_core::app::palette::PaletteMsg::Query(
            "Parada uno".into(),
        )),
    );
    let effects = update(
        &mut state,
        Msg::Palette(reviu_core::app::palette::PaletteMsg::Confirm),
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadGuide { .. }))
    );
    assert!(matches!(
        state.route,
        Route::Workspace {
            tab: Tab::Guide,
            ..
        }
    ));
    assert_eq!(state.open.as_ref().expect("open").guide_stop, "s1");
}
