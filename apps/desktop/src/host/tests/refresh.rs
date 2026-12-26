use std::fs;
use std::process::Command;
use std::sync::mpsc;

use reviu_core::app::state::{Msg, Route};
use zgx::task::LocalExecutor;

use super::*;

const REFRESH_WAKE_LIMIT: Duration = Duration::from_secs(60);

fn run(root: &Path, tool: &str, args: &[&str]) {
    let output = Command::new(tool)
        .current_dir(root)
        .args(args)
        .output()
        .expect("run fixture command");
    assert!(
        output.status.success(),
        "{tool} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn refresh_executor() -> (LocalExecutor, mpsc::Receiver<()>) {
    let (wake, ready) = mpsc::channel();
    (
        LocalExecutor::with_wake(move || {
            let _ = wake.send(());
        }),
        ready,
    )
}

fn run_until(
    executor: &mut LocalExecutor,
    ready: &mpsc::Receiver<()>,
    complete: impl Fn(&LocalExecutor) -> bool,
) {
    while !complete(executor) {
        ready
            .recv_timeout(REFRESH_WAKE_LIMIT)
            .expect("the refresh task never woke its executor");
        executor.tick();
    }
}

fn refresh(desktop: &Rc<Desktop>) {
    let desktop = desktop.clone();
    let (mut executor, ready) = refresh_executor();
    executor.spawn(async move { desktop.refresh_once(0).await });
    run_until(&mut executor, &ready, LocalExecutor::is_empty);
}

fn check_refresh(tool: &str) {
    let temp = TempDir::new();
    let root = temp.path.join("repo");
    fs::create_dir(&root).expect("fixture root");
    if tool == "git" {
        run(&root, tool, &["init", "-b", "main"]);
        run(
            &root,
            tool,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--allow-empty",
                "-m",
                "base",
            ],
        );
    } else {
        run(&root, tool, &["git", "init"]);
    }
    let reviews = Arc::new(FakeReviews::new(
        WorkspaceReview::default(),
        Arc::default(),
        None,
    ));
    let (desktop, mut app) = mount(
        crate::repository::vcs(&root, None),
        reviews.clone(),
        Arc::default(),
        &root,
    );
    wait_text(&mut app, "repo_state", "ready");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .workspaces
            .iter()
            .all(|e| e.stats.ready().is_some())
    }));
    let name = desktop.state.borrow().workspaces[0].workspace.name.clone();
    desktop.apply(Msg::OpenWorkspace(name));
    assert!(app.wait_until(|_| desktop.diff_started.get().is_none()));
    let initial = desktop.state.borrow().next_request;
    {
        let clock = zgx::clock::VirtualClock::new();
        let (mut executor, ready) = refresh_executor();
        executor.spawn(desktop.clone().watch_project());
        executor.tick();

        if tool == "git" {
            run(&root, tool, &["worktree", "add", "-b", "other", "../other"]);
        } else {
            run(
                &root,
                tool,
                &["workspace", "add", "--name", "other", "../other"],
            );
        }
        fs::write(root.join("local.rs"), "fn local() {}\n").expect("uncommitted edit");
        clock.advance(Duration::from_secs(3), || {
            executor.tick();
        });
        assert_eq!(desktop.state.borrow().workspaces.len(), 1);
        clock.advance(Duration::from_secs(4), || {
            executor.tick();
        });
        run_until(&mut executor, &ready, |_| clock.next_deadline().is_some());
    }
    {
        let state = desktop.state.borrow();
        assert_eq!(state.workspaces.len(), 2);
        let open = state.open.as_ref().expect("still reading");
        assert!(open.request > initial);
        assert!(
            open.diff
                .ready()
                .expect("fresh diff")
                .files
                .iter()
                .any(|file| file.path.as_str() == "local.rs")
        );
    }
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .workspaces
            .iter()
            .all(|e| e.stats.ready().is_some())
    }));
    let current = desktop.state.borrow().next_request;
    refresh(&desktop);
    assert_eq!(
        desktop.state.borrow().next_request,
        current,
        "unchanged diff must stay mounted"
    );

    desktop.apply(Msg::OpenWorkspace("other".to_string()));
    assert!(app.wait_until(|_| desktop.diff_started.get().is_none()));
    if tool == "git" {
        run(&root, tool, &["worktree", "remove", "../other"]);
    } else {
        run(&root, tool, &["workspace", "forget", "other"]);
    }
    refresh(&desktop);
    assert_eq!(desktop.state.borrow().route, Route::Home);
    assert_eq!(desktop.state.borrow().workspaces.len(), 1);
    assert!(reviews.saved.lock().expect("writes").is_empty());
}

#[test]
fn refresh_git_discovers_worktrees_and_uncommitted_edits() {
    check_refresh("git");
}

#[test]
fn refresh_jj_discovers_workspaces_and_uncommitted_edits() {
    if Command::new("jj")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        check_refresh("jj");
    }
}

#[test]
fn workspace_events_follow_current_ignores_without_hiding_tracked_files() {
    for tool in ["git", "jj"] {
        let temp = TempDir::new();
        let root = temp.path.canonicalize().unwrap();
        if tool == "git" {
            run(&root, tool, &["init"]);
        } else {
            run(&root, tool, &["git", "init", "--no-colocate"]);
        }
        fs::create_dir(root.join("target")).unwrap();
        fs::write(root.join("target/tracked.rs"), "tracked").unwrap();
        if tool == "git" {
            run(&root, tool, &["add", "target/tracked.rs"]);
        } else {
            run(&root, tool, &["status"]);
        }
        fs::write(root.join(".gitignore"), "/target/\n").unwrap();
        let mut filter = crate::host::watch::WatchFilter::new(root.clone());
        let event = |name| notify::Event::new(notify::EventKind::Any).add_path(root.join(name));
        assert!(!filter.wakes(&event("target/build.log")), "{tool}");
        assert!(filter.wakes(&event("target/tracked.rs")), "{tool}");
        assert!(filter.wakes(&event("new.rs")), "{tool}");
        fs::write(root.join(".gitignore"), "").unwrap();
        assert!(filter.wakes(&event(".gitignore")), "{tool}");
        assert!(filter.wakes(&event("target/build.log")), "{tool}");
    }
}

#[test]
fn refresh_does_not_evict_a_workspace_with_a_failed_draft_write() {
    use reviu_core::domain::review::{Comment, Target};
    use reviu_core::domain::workspace::RepoPath;

    let root = PathBuf::from("/work/old");
    let vcs = |entries| {
        Arc::new(RecordingVcs::new(
            "old",
            Repo {
                root: root.clone(),
                name: "old".into(),
            },
            entries,
            Arc::default(),
        ))
    };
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
    let reviews = Arc::new(FakeReviews::new(review, Arc::default(), None));
    let (desktop, mut app) = mount(
        vcs(vec![workspace("a", "a-head")]),
        reviews.clone(),
        Arc::default(),
        &root,
    );
    wait_text(&mut app, "repo_state", "ready");
    reviews.fail_save.store(true, Ordering::SeqCst);
    desktop.apply(Msg::EditDraft {
        workspace: "a".into(),
        id: "local".into(),
        body: "only in memory".into(),
    });
    wait_text(&mut app, "notice", "No se pudo guardar");
    let ports = desktop.ports.borrow().clone();
    desktop.ports.replace(Arc::new(Ports {
        vcs: vcs(vec![workspace("new", "new-head")]),
        ..ports.as_ref().clone()
    }));
    refresh(&desktop);
    let state = desktop.state.borrow();
    assert!(state.workspaces.iter().any(|e| e.workspace.name == "new"));
    let old = state
        .workspaces
        .iter()
        .find(|e| e.workspace.name == "a")
        .expect("protected workspace");
    assert_eq!(old.review.drafts[0].body, "only in memory");
}

#[test]
fn refresh_reopening_from_home_remaps_again_when_the_foreground_patch_arrives() {
    use zgx_script::{PathKey, Value};
    let root = PathBuf::from("/work/old");
    let vcs = Arc::new(RecordingVcs::new(
        "old",
        Repo {
            root: root.clone(),
            name: "old".into(),
        },
        vec![workspace("a", "first")],
        Arc::default(),
    ));
    let (desktop, mut app) = mount(
        vcs,
        Arc::new(FakeReviews::new(
            WorkspaceReview::default(),
            Arc::default(),
            None,
        )),
        Arc::default(),
        &root,
    );
    wait_text(&mut app, "repo_state", "ready");
    desktop.apply(Msg::OpenWorkspace("a".into()));
    assert!(app.wait_until(|_| desktop.diff_started.get().is_none()));
    let key = crate::model::reading_key(&desktop.state.borrow());
    let position = desktop
        .reading_rows
        .get()
        .set_path(&[PathKey::Key(key.as_str().into())], Value::Num(3.))
        .expect("position");
    desktop.reading_rows.set(position);
    desktop.apply(Msg::GoHome);
    desktop.apply(Msg::SetFileHidden {
        kind: reviu_core::domain::settings::FileKind::Generated,
        hidden: true,
    });
    desktop.apply(Msg::OpenWorkspace("a".into()));
    let request = desktop.state.borrow().open.as_ref().expect("task").request;
    let mut next = diff_of("0.rs", "second");
    next.files.extend(diff_of("a.rs", "second").files);
    desktop.apply(Msg::DiffLoaded {
        request,
        result: Ok(next),
    });
    assert_eq!(
        desktop
            .reading_rows
            .get()
            .field(&key)
            .and_then(crate::host::one_based_index),
        Some(5)
    );
}
