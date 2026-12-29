#[path = "support/project_ports.rs"]
mod project_ports;

use project_ports::{NoConfig, NoLauncher, SameVcs};

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reviu_core::app::pull_request::{button, dialog};
use reviu_core::app::state::pull_request::REFRESH_DELAY;
use reviu_core::app::state::{
    AppState, Effect, Load, Msg, Ports, WorkspaceEntry, run_effect, update,
};
use reviu_core::domain::diff::Diff;
use reviu_core::domain::guide::Guide;
use reviu_core::domain::pull_request::{
    Check, CheckState, Distance, Issue, PullRequest, PullRequestState, Review, ReviewVerdict,
};
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::settings::Settings;
use reviu_core::domain::workspace::{
    BookmarkLevel, ChangeId, CommitId, RefsVersion, Repo, Revision, Workspace, WorkspaceBookmarks,
    WorkspaceLayout,
};
use reviu_core::ports::{
    AnswerStore, GuideStore, PortError, PullRequests, ReviewStore, SettingsStore, Snapshot,
    ThreadInfo, Threads, Vcs,
};

fn repo() -> Repo {
    Repo {
        root: PathBuf::from("/repo"),
        name: "reviu".into(),
    }
}

fn ws(name: &str, head: &str) -> Workspace {
    Workspace {
        name: name.into(),
        path: PathBuf::from(format!("/repo/{name}")),
        head: Revision {
            commit: CommitId::new(head),
            change: ChangeId::new(format!("change-{name}")),
            description: format!("{name} description"),
        },
        is_default: name == "default",
        kind: Default::default(),
        active_at: None,
    }
}

fn entry(name: &str, head: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: ws(name, head),
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }
}

fn pr(number: u64, state: PullRequestState) -> PullRequest {
    PullRequest {
        number,
        title: "El cupón ya no descuenta el envío".into(),
        body: "Problema\n".into(),
        url: Some(format!("https://github.com/acme/app/pull/{number}")),
        state,
        author: "laura-g".into(),
        created_at: 1_700_000_000,
        base: "main".into(),
        head: CommitId::new("2222222222222222"),
        additions: 36,
        deletions: 4,
        checks: vec![
            Check {
                name: "tests".into(),
                state: CheckState::Failed,
                seconds: Some(72),
                url: Some("https://github.com/acme/app/runs/1".into()),
            },
            Check {
                name: "tipos".into(),
                state: CheckState::Passed,
                seconds: Some(38),
                url: None,
            },
            Check {
                name: "preview".into(),
                state: CheckState::Running,
                seconds: None,
                url: None,
            },
        ],
        reviews: vec![
            Review {
                who: "nvidal".into(),
                verdict: ReviewVerdict::ChangesRequested,
            },
            Review {
                who: "mikel-r".into(),
                verdict: ReviewVerdict::Pending,
            },
        ],
        issues: vec![Issue {
            number: 198,
            url: Some("https://github.com/acme/app/issues/198".into()),
        }],
    }
}

struct FakePullRequests {
    result: Mutex<Result<Option<PullRequest>, String>>,
    calls: Mutex<Vec<(PathBuf, Vec<String>)>>,
}

impl FakePullRequests {
    fn new(result: Result<Option<PullRequest>, String>) -> Self {
        Self {
            result: Mutex::new(result),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn set(&self, result: Result<Option<PullRequest>, String>) {
        *self.result.lock().unwrap() = result;
    }
}

impl PullRequests for FakePullRequests {
    fn find(&self, repo: &Repo, branches: &[String]) -> Result<Option<PullRequest>, PortError> {
        self.calls
            .lock()
            .unwrap()
            .push((repo.root.clone(), branches.to_vec()));
        self.result
            .lock()
            .unwrap()
            .clone()
            .map_err(PortError::InvalidData)
    }
}

struct FakeVcs {
    branches: Mutex<Vec<String>>,
    distance: Mutex<Result<Distance, String>>,
}

impl Vcs for FakeVcs {
    fn repo(&self, _cwd: &Path) -> Result<Repo, PortError> {
        Ok(repo())
    }

    fn workspaces(&self, _repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        Ok(Vec::new())
    }

    fn diff(&self, _repo: &Repo, _ws: &Workspace, _snapshot: Snapshot) -> Result<Diff, PortError> {
        Ok(Diff {
            range: reviu_core::domain::workspace::DiffRange {
                base: CommitId::new("base"),
                head: CommitId::new("head"),
            },
            files: Vec::new(),
        })
    }

    fn workspace_layout(&self, _repo: &Repo) -> Result<WorkspaceLayout, PortError> {
        let level = |commit: &str, name: &str| BookmarkLevel {
            commit: CommitId::new(commit),
            refs: vec![name.into()],
        };
        let bookmarks = WorkspaceBookmarks {
            base: CommitId::new("base"),
            tip: CommitId::new("2222222222222222"),
            levels: vec![
                level("1111111111111111", "old"),
                level("2222222222222222", "feature"),
            ],
        };
        Ok(WorkspaceLayout {
            bookmarks: [("a".to_string(), bookmarks)].into(),
            refs: Some(RefsVersion::new("op0")),
            ..WorkspaceLayout::default()
        })
    }

    fn branches(&self, _ws: &Workspace) -> Result<Vec<String>, PortError> {
        Ok(self.branches.lock().unwrap().clone())
    }

    fn distance(&self, _ws: &Workspace, _published: &CommitId) -> Result<Distance, PortError> {
        self.distance
            .lock()
            .unwrap()
            .clone()
            .map_err(PortError::InvalidData)
    }
}

struct FakeReviews;

impl ReviewStore for FakeReviews {
    fn load(&self, _repo: &Repo, _workspace: &str) -> Result<WorkspaceReview, PortError> {
        Ok(WorkspaceReview::default())
    }

    fn save(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _review: &WorkspaceReview,
    ) -> Result<(), PortError> {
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
        _reviewed_head: Option<&CommitId>,
        _days: u32,
        _verify: &dyn Fn(&CommitId) -> Result<bool, PortError>,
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

impl AnswerStore for FakeGuides {}

struct FakeThreads;

impl Threads for FakeThreads {
    fn for_workspace(&self, _path: &Path) -> Result<Vec<ThreadInfo>, PortError> {
        Ok(Vec::new())
    }

    fn candidates(&self, _repo: &Repo, _path: &Path) -> Result<Vec<ThreadInfo>, PortError> {
        Ok(Vec::new())
    }

    fn send(&self, _id: &str, _message: &str) -> Result<(), PortError> {
        Ok(())
    }

    fn start(&self, _repo: &Repo, _title: &str, _message: &str) -> Result<ThreadInfo, PortError> {
        Err(PortError::InvalidData("no threads".into()))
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

struct Fixture {
    state: AppState,
    ports: Ports,
    vcs: Arc<FakeVcs>,
    pulls: Arc<FakePullRequests>,
}

impl Fixture {
    fn new(pulls: FakePullRequests, distance: Distance) -> Self {
        let vcs = Arc::new(FakeVcs {
            branches: Mutex::new(vec!["feature".into()]),
            distance: Mutex::new(Ok(distance)),
        });
        let pulls = Arc::new(pulls);
        let ports = Ports {
            vcs: vcs.clone(),
            reviews: Arc::new(FakeReviews),
            guides: Arc::new(FakeGuides),
            answers: Arc::new(FakeGuides),
            threads: Arc::new(FakeThreads),
            settings: Arc::new(FakeSettings),
            config: Arc::new(NoConfig),
            launcher: Arc::new(NoLauncher),
            vcs_for: Arc::new(SameVcs(vcs.clone())),
            pull_requests: pulls.clone(),
        };
        let mut state = AppState::new();
        update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
        let effects = update(
            &mut state,
            Msg::RepoLoaded(Ok((
                repo(),
                vec![
                    entry("a", "2222222222222222"),
                    entry("b", "bbbbbbbbbbbb2222"),
                ],
            ))),
        );
        for effect in effects {
            if matches!(effect, Effect::LoadParents { .. }) {
                let layout = run_effect(&ports, effect);
                update(&mut state, layout);
            }
        }
        Self {
            state,
            ports,
            vcs,
            pulls,
        }
    }

    fn open(&mut self, name: &str) -> Vec<Effect> {
        update(&mut self.state, Msg::OpenWorkspace(name.into()))
    }

    fn set_branches(&mut self, branches: &[&str]) {
        let mut bookmarks = self.state.bookmarks.get("a").unwrap().clone();
        bookmarks.levels.last_mut().unwrap().refs =
            branches.iter().map(|name| name.to_string()).collect();
        self.state.bookmarks.insert("a".into(), bookmarks);
    }

    fn touch(&mut self) -> Vec<Effect> {
        update(&mut self.state, Msg::DismissNotice)
    }

    fn answer_to(&mut self, request: u64) -> Vec<Effect> {
        let effect = Effect::LoadPullRequest {
            request,
            repo: repo(),
            workspace: ws("a", "2222222222222222"),
        };
        let msg = run_effect(&self.ports, effect);
        update(&mut self.state, msg)
    }
}

fn load_request(effects: &[Effect]) -> Option<u64> {
    effects.iter().find_map(|effect| match effect {
        Effect::LoadPullRequest { request, .. } => Some(*request),
        _ => None,
    })
}

fn refresh_requests(effects: &[Effect]) -> Vec<(u64, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::RefreshPullRequest { request, delay } => Some((*request, *delay)),
            _ => None,
        })
        .collect()
}

#[test]
fn entering_a_workspace_asks_for_the_branches_its_checkout_is_on() {
    let mut fixture = Fixture::new(
        FakePullRequests::new(Ok(Some(pr(214, PullRequestState::Open)))),
        Distance::Same,
    );
    // The listing gives this workspace no refs, as when a merge is on its way.
    let effects = fixture.open("b");
    let request = load_request(&effects).expect("load");
    fixture.answer_to(request);
    assert_eq!(
        fixture.pulls.calls.lock().unwrap().as_slice(),
        [(PathBuf::from("/repo"), vec!["feature".to_string()])]
    );
    assert!(button(&fixture.state).is_some());
}

#[test]
fn a_moved_head_with_the_same_branches_does_not_load() {
    let mut fixture = Fixture::new(
        FakePullRequests::new(Ok(Some(pr(214, PullRequestState::Open)))),
        Distance::Ahead(3),
    );
    let effects = fixture.open("a");
    let request = load_request(&effects).expect("load");
    fixture.answer_to(request);
    fixture.state.workspaces[0].workspace.head.commit = CommitId::new("new-head");
    assert!(load_request(&fixture.touch()).is_none());

    fixture.set_branches(&["other"]);
    let effects = fixture.touch();
    assert!(load_request(&effects).is_some());
}

#[test]
fn run_effect_computes_distance_with_a_merge_and_tolerates_a_failed_listing() {
    let mut pull = pr(214, PullRequestState::Open);
    pull.head = CommitId::new("base");
    let mut fixture = Fixture::new(FakePullRequests::new(Ok(Some(pull))), Distance::Ahead(3));
    let effects = fixture.open("a");
    let request = load_request(&effects).expect("load");
    let msg = run_effect(
        &fixture.ports,
        Effect::LoadPullRequest {
            request,
            repo: repo(),
            workspace: ws("a", "2222222222222222"),
        },
    );
    let Msg::PullRequestLoaded { found, .. } = &msg else {
        panic!("unexpected message");
    };
    assert_eq!(
        found.result.as_ref().unwrap().as_ref().unwrap().distance,
        Some(Distance::Ahead(3))
    );
    update(&mut fixture.state, msg);
    update(&mut fixture.state, Msg::OpenPullRequest(1_700_000_000));
    assert_eq!(
        dialog(&fixture.state).unwrap().distance.as_deref(),
        Some("3 commits sin subir")
    );

    // A failed listing keeps the PR and drops only the distance.
    *fixture.vcs.distance.lock().unwrap() = Err("no history".into());
    fixture.set_branches(&["feature2"]);
    let request = load_request(&fixture.touch()).expect("reload");
    fixture.answer_to(request);
    update(&mut fixture.state, Msg::OpenPullRequest(1_700_000_000));
    let view = dialog(&fixture.state).unwrap();
    assert_eq!(view.title, "El cupón ya no descuenta el envío");
    assert_eq!(view.distance, None);
}

#[test]
fn a_stale_reply_is_ignored_and_returning_shows_the_cached_pr() {
    let mut fixture = Fixture::new(
        FakePullRequests::new(Ok(Some(pr(214, PullRequestState::Open)))),
        Distance::Ahead(3),
    );
    let effects = fixture.open("a");
    let first = load_request(&effects).expect("load");
    update(&mut fixture.state, Msg::GoHome);
    let effects = update(&mut fixture.state, Msg::OpenWorkspace("a".into()));
    let second = load_request(&effects).expect("reload");
    assert_ne!(first, second);

    fixture.answer_to(first);
    assert!(button(&fixture.state).is_none(), "stale reply ignored");
    fixture.answer_to(second);
    assert!(button(&fixture.state).is_some());

    update(&mut fixture.state, Msg::GoHome);
    assert!(button(&fixture.state).is_none());
    let effects = update(&mut fixture.state, Msg::OpenWorkspace("a".into()));
    assert!(load_request(&effects).is_some());
    let cached = button(&fixture.state).expect("cached PR shows at once");
    assert_eq!(cached.label, "#214");
    assert_eq!(cached.accessible, "Ver la PR 214");
    assert!(!cached.merged);
}

#[test]
fn close_and_reopen_within_thirty_seconds_leaves_one_refresh_loop() {
    let mut fixture = Fixture::new(
        FakePullRequests::new(Ok(Some(pr(214, PullRequestState::Open)))),
        Distance::Ahead(3),
    );
    let effects = fixture.open("a");
    let request = load_request(&effects).expect("load");
    let effects = fixture.answer_to(request);
    assert!(
        refresh_requests(&effects).is_empty(),
        "a closed dialog schedules nothing"
    );

    let effects = update(&mut fixture.state, Msg::OpenPullRequest(1_000));
    let open_load = load_request(&effects).expect("opening loads");
    assert_ne!(open_load, request);
    let effects = fixture.answer_to(open_load);
    assert_eq!(refresh_requests(&effects), [(open_load, REFRESH_DELAY)]);

    update(&mut fixture.state, Msg::ClosePullRequest);
    let effects = update(&mut fixture.state, Msg::OpenPullRequest(1_010));
    let reopen_load = load_request(&effects).expect("reopening loads");
    assert_ne!(reopen_load, open_load);
    let effects = fixture.answer_to(reopen_load);
    assert_eq!(refresh_requests(&effects), [(reopen_load, REFRESH_DELAY)]);

    // The old timer is stale; the current one reloads once.
    assert!(
        update(
            &mut fixture.state,
            Msg::PullRequestDue {
                request: open_load,
                now: 1_030
            }
        )
        .is_empty()
    );
    let effects = update(
        &mut fixture.state,
        Msg::PullRequestDue {
            request: reopen_load,
            now: 1_030,
        },
    );
    let due_load = load_request(&effects).expect("due reloads");
    assert_ne!(due_load, reopen_load);
    let effects = fixture.answer_to(due_load);
    assert_eq!(refresh_requests(&effects), [(due_load, REFRESH_DELAY)]);
}

#[test]
fn no_refresh_when_closed_or_merged_and_a_failure_keeps_the_pr() {
    let mut fixture = Fixture::new(
        FakePullRequests::new(Ok(Some(pr(214, PullRequestState::Open)))),
        Distance::Ahead(3),
    );
    let effects = fixture.open("a");
    let first = load_request(&effects).expect("load");
    let effects = fixture.answer_to(first);
    assert!(refresh_requests(&effects).is_empty(), "closed");
    assert!(button(&fixture.state).is_some());

    // Open and fail: the known PR stays and marks itself as not updated.
    let effects = update(&mut fixture.state, Msg::OpenPullRequest(1_000));
    let second = load_request(&effects).expect("opening loads");
    fixture.pulls.set(Err("network".into()));
    let effects = fixture.answer_to(second);
    assert_eq!(refresh_requests(&effects), [(second, REFRESH_DELAY)]);
    assert!(button(&fixture.state).is_some());
    let view = dialog(&fixture.state).unwrap();
    assert_eq!(view.not_updated, Some("No se pudo actualizar"));
    assert_eq!(view.title, "El cupón ya no descuenta el envío");

    // Merged while open: no more refresh loop.
    fixture
        .pulls
        .set(Ok(Some(pr(214, PullRequestState::Merged))));
    let effects = update(&mut fixture.state, Msg::OpenPullRequest(1_030));
    let third = load_request(&effects).expect("merged reload");
    let effects = fixture.answer_to(third);
    assert!(
        refresh_requests(&effects).is_empty(),
        "merged stops refreshing"
    );
    let merged = button(&fixture.state).unwrap();
    assert!(merged.merged);
    assert_eq!(merged.accessible, "Ver la PR 214, fusionada");
    let view = dialog(&fixture.state).unwrap();
    assert_eq!(view.state_label, "Fusionada");
    assert_eq!(view.distance, None);
    assert_eq!(view.not_updated, None);

    // A pull request that is gone closes the dialog and forgets the button.
    fixture.pulls.set(Ok(None));
    let effects = update(&mut fixture.state, Msg::OpenPullRequest(1_060));
    let fourth = load_request(&effects).expect("last reload");
    let effects = fixture.answer_to(fourth);
    assert!(refresh_requests(&effects).is_empty());
    assert!(button(&fixture.state).is_none());
    assert!(dialog(&fixture.state).is_none());
}

#[test]
fn a_failure_with_nothing_known_gives_no_button_and_no_notice() {
    let mut fixture = Fixture::new(
        FakePullRequests::new(Err("no gh".into())),
        Distance::Ahead(3),
    );
    let effects = fixture.open("a");
    let request = load_request(&effects).expect("load");
    let effects = fixture.answer_to(request);
    assert!(refresh_requests(&effects).is_empty());
    assert!(button(&fixture.state).is_none());
    assert!(dialog(&fixture.state).is_none());
    assert!(reviu_core::app::view::notice_text(&fixture.state).is_none());
}

#[test]
fn dialog_copy_labels_checks_reviews_issues_and_blank_body() {
    let mut pull = pr(214, PullRequestState::Open);
    pull.head = CommitId::new("base");
    pull.created_at = 1_700_000_000 - 2 * 3600;
    let mut fixture = Fixture::new(FakePullRequests::new(Ok(Some(pull))), Distance::Ahead(3));
    let effects = fixture.open("a");
    let request = load_request(&effects).expect("load");
    fixture.answer_to(request);
    update(&mut fixture.state, Msg::OpenPullRequest(1_700_000_000));

    let button = button(&fixture.state).unwrap();
    assert_eq!(button.label, "#214");
    assert_eq!(button.accessible, "Ver la PR 214");
    assert!(!button.merged);

    let view = dialog(&fixture.state).unwrap();
    assert_eq!(view.title, "El cupón ya no descuenta el envío");
    assert_eq!(view.number, "#214");
    assert_eq!(view.state_label, "Abierta");
    assert_eq!(view.byline, "laura-g, hace 2 h");
    assert_eq!((view.additions, view.deletions), (36, 4));
    assert_eq!(view.distance.as_deref(), Some("3 commits sin subir"));
    assert_eq!(view.open_label, "Abrir en GitHub");
    assert_eq!(
        view.url.as_deref(),
        Some("https://github.com/acme/app/pull/214")
    );
    assert!(view.body.formatted);
    assert_eq!(view.body.text, "Problema");

    let checks = view.checks.as_ref().unwrap();
    assert_eq!(checks.title, "Checks");
    assert_eq!(checks.count, "1 de 3");
    assert_eq!(
        checks
            .open
            .iter()
            .map(|row| (row.name.as_str(), row.note.as_str(), row.state))
            .collect::<Vec<_>>(),
        [
            ("tests", "1 min 12 s", "failed"),
            ("preview", "En curso", "running"),
        ]
    );
    assert_eq!(
        checks.open[0].url.as_deref(),
        Some("https://github.com/acme/app/runs/1")
    );
    assert_eq!(checks.passed.len(), 1);
    assert_eq!(checks.passed[0].name, "tipos");
    assert_eq!(checks.passed[0].note, "38 s");
    assert_eq!(checks.passed_label.as_deref(), Some("1 correcto"));
    assert_eq!(checks.open[0].accessible, "tests, falló, 1 min 12 s");
    assert_eq!(checks.open[1].accessible, "preview, en curso");

    let reviews = view.reviews.as_ref().unwrap();
    assert_eq!(reviews.title, "Revisión");
    assert_eq!(
        reviews
            .rows
            .iter()
            .map(|row| (row.who.as_str(), row.verdict))
            .collect::<Vec<_>>(),
        [("nvidal", "Pide cambios"), ("mikel-r", "Pendiente")]
    );
    let issues = view.issues.as_ref().unwrap();
    assert_eq!(issues.title, "Issue");
    assert_eq!(issues.rows[0].number, "#198");
    assert_eq!(view.destination_title, "Destino");
    assert_eq!(view.destination, "main");

    // A comment-only description counts as blank.
    let mut blank = pr(214, PullRequestState::Draft);
    blank.head = CommitId::new("base");
    blank.body = "<!-- solo comentario -->\n".into();
    blank.checks.clear();
    blank.reviews.clear();
    blank.issues.clear();
    fixture.pulls.set(Ok(Some(blank)));
    fixture.set_branches(&["feature2"]);
    let request = load_request(&fixture.touch()).expect("reload");
    fixture.answer_to(request);
    update(&mut fixture.state, Msg::OpenPullRequest(1_700_000_000));
    let view = dialog(&fixture.state).unwrap();
    assert_eq!(view.state_label, "Borrador");
    assert_eq!(view.body.text, "La PR no tiene descripción");
    assert!(!view.body.formatted);
    assert_eq!(view.distance.as_deref(), Some("3 commits sin subir"));
    assert!(view.checks.is_none());
    assert!(view.reviews.is_none());
    assert!(view.issues.is_none());
}

#[test]
fn another_branch_on_the_same_commit_is_looked_up_and_never_keeps_the_previous_one() {
    let mut fixture = Fixture::new(
        FakePullRequests::new(Ok(Some(pr(214, PullRequestState::Open)))),
        Distance::Same,
    );
    let effects = fixture.open("a");
    fixture.answer_to(load_request(&effects).expect("load"));

    // Git gives the branch as the head's description; no ref moves.
    fixture.state.workspaces[0].workspace.head.description = "other".into();
    let request = load_request(&fixture.touch()).expect("load again");
    fixture.pulls.set(Ok(Some(pr(300, PullRequestState::Open))));
    fixture.answer_to(request);
    assert_eq!(button(&fixture.state).unwrap().accessible, "Ver la PR 300");

    // jj describes a head without leaving its bookmark.
    fixture.pulls.set(Err("offline".into()));
    fixture.state.workspaces[0].workspace.head.description = "described".into();
    let request = load_request(&fixture.touch()).expect("load again");
    fixture.answer_to(request);
    assert_eq!(button(&fixture.state).unwrap().accessible, "Ver la PR 300");

    fixture.state.workspaces[0].workspace.head.description = "third".into();
    *fixture.vcs.branches.lock().unwrap() = vec!["third".into()];
    let request = load_request(&fixture.touch()).expect("load again");
    fixture.answer_to(request);
    assert!(button(&fixture.state).is_none());
}
