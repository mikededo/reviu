use std::path::PathBuf;

use reviu_core::app::palette::{Command, PaletteGroup, items as palette_items};
use reviu_core::app::shortcuts::{Key, Surface, resolve};
use reviu_core::app::state::{
    AppState, Comparison, DiffStats, Effect, Load, Msg, Route, Settings, WorkspaceEntry, update,
};
use reviu_core::app::view::{TreeFooterKind, next_pending_workspace, notice_text, tree_footer};
use reviu_core::domain::config::Config;
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::review::{Comment, Target, WorkspaceReview};
use reviu_core::domain::workspace::{ChangeId, CommitId, DiffRange, Repo, Revision, Workspace};

fn root(project: &str) -> PathBuf {
    PathBuf::from("/src").join(project)
}

fn repo(project: &str) -> Repo {
    Repo {
        name: project.to_string(),
        root: root(project),
    }
}

fn ws(project: &str, name: &str) -> Workspace {
    Workspace {
        name: name.to_string(),
        path: root(project).join(name),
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

fn entry(project: &str, name: &str, review: WorkspaceReview, files: u32) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: ws(project, name),
        review,
        review_error: None,
        threads: Vec::new(),
        stats: Load::Ready(DiffStats {
            files,
            additions: files,
            deletions: 0,
        }),
    }
}

fn added_patch(path: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+x\n"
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

fn seen_review(diff: &Diff, head: &str) -> WorkspaceReview {
    let mut review = WorkspaceReview::default();
    for file in &diff.files {
        review.mark_seen(file);
    }
    if head != "unreviewed" {
        review.mark_reviewed(&CommitId::new(head));
    }
    review
}

fn report_draft(id: &str, path: &str, made_at: &str) -> Comment {
    Comment {
        id: id.to_string(),
        target: Target::File(reviu_core::domain::workspace::RepoPath::new(path)),
        body: "comentario".into(),
        reply_to: None,
        made_at: CommitId::new(made_at),
    }
}

fn state_with_projects(
    order: &[&str],
    live_project: &str,
    live_entries: Vec<WorkspaceEntry>,
    overviews: Vec<(&str, Vec<WorkspaceEntry>)>,
) -> AppState {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    update(
        &mut state,
        Msg::ConfigLoaded(Ok((
            Config {
                projects: order.iter().map(|project| root(project)).collect(),
                has_projects_key: true,
                ..Config::default()
            },
            Vec::new(),
        ))),
    );
    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(live_project), live_entries))),
    );
    for (project, entries) in overviews {
        update(
            &mut state,
            Msg::OverviewLoaded {
                path: root(project),
                result: Ok((repo(project), entries)),
            },
        );
    }
    state
}

fn open(state: &mut AppState, name: &str, diff: Diff) {
    update(state, Msg::OpenWorkspace(name.to_string()));
    let request = state.open.as_ref().expect("open").request;
    update(
        state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
}

#[test]
fn footer_marks_reviewed_only_after_every_visible_file_is_seen() {
    let diff = diff_of(&["src/a.rs", "src/b.rs"], "a-head");
    let mut review = WorkspaceReview::default();
    let mut state = state_with_projects(
        &["p1"],
        "p1",
        vec![entry("p1", "a", review.clone(), 2)],
        Vec::new(),
    );
    update(&mut state, Msg::OpenWorkspace("a".into()));
    assert_eq!(tree_footer(&state), None, "loading says no Todo visto");
    let request = state.open.as_ref().expect("open").request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff.clone()),
        },
    );
    assert_eq!(tree_footer(&state), None, "unseen files say no Todo visto");

    update(&mut state, Msg::ToggleSeen(1));
    review.mark_seen(&diff.files[1]);
    assert_eq!(tree_footer(&state), None, "one file is still unseen");
    update(&mut state, Msg::ToggleSeen(0));
    let footer = tree_footer(&state).expect("all seen footer");
    assert_eq!(footer.kind, TreeFooterKind::MarkReviewed);
    assert_eq!(footer.label, "Todo visto");
    assert_eq!(footer.button.as_deref(), Some("Marcar como revisada"));

    let marked = update(&mut state, Msg::MarkCompletedReview);
    assert_eq!(
        marked
            .iter()
            .filter(|effect| matches!(effect, Effect::SaveReview { .. }))
            .count(),
        1
    );
    assert!(update(&mut state, Msg::MarkCompletedReview).is_empty());
    assert_eq!(
        state.workspaces[0].review.reviewed_at,
        Some(CommitId::new("a-head"))
    );

    update(&mut state, Msg::ToggleSeen(1));
    assert_eq!(
        tree_footer(&state),
        None,
        "unmarking seen leaves the today footer"
    );

    let mut hidden_diff = diff_of(&["src/a.rs", "Cargo.lock"], "a-head");
    hidden_diff.files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut hidden_review = WorkspaceReview::default();
    hidden_review.mark_seen(
        hidden_diff
            .files
            .iter()
            .find(|file| file.path.as_str() == "src/a.rs")
            .expect("a.rs"),
    );
    let mut hidden = state_with_projects(
        &["p1"],
        "p1",
        vec![entry("p1", "a", hidden_review, 1)],
        Vec::new(),
    );
    open(&mut hidden, "a", hidden_diff);
    assert_eq!(
        tree_footer(&hidden).map(|footer| footer.kind),
        Some(TreeFooterKind::MarkReviewed),
        "a hidden file does not keep Todo visto away"
    );

    let mut empty = state_with_projects(
        &["p1"],
        "p1",
        vec![entry("p1", "a", WorkspaceReview::default(), 0)],
        Vec::new(),
    );
    open(&mut empty, "a", diff_of(&[], "a-head"));
    assert_eq!(
        tree_footer(&empty),
        None,
        "an empty diff never says Todo visto"
    );
}

#[test]
fn footer_offers_comments_until_the_drafts_are_sent() {
    let diff = diff_of(&["src/a.rs"], "a-head");
    let mut review = seen_review(&diff, "a-head");
    review.drafts.push(report_draft("c1", "src/a.rs", "a-head"));
    let mut state =
        state_with_projects(&["p1"], "p1", vec![entry("p1", "a", review, 1)], Vec::new());
    open(&mut state, "a", diff.clone());
    let footer = tree_footer(&state).expect("comment footer");
    assert_eq!(footer.kind, TreeFooterKind::ReviewComments);
    assert_eq!(footer.label, "Todo visto · 1 comentario sin enviar");
    assert_eq!(footer.button.as_deref(), Some("Revisar comentarios"));

    let opened = update(&mut state, Msg::OpenCompletedComments);
    let version = state.feedback_version();
    assert!(
        reviu_core::app::state::feedback::panel(&state)
            .unwrap()
            .open
    );
    assert!(update(&mut state, Msg::OpenCompletedComments).is_empty());
    assert_eq!(
        state.feedback_version(),
        version,
        "repeat keeps the same lookup"
    );
    assert!(
        opened.len() <= 1,
        "uses the app's one feedback candidate read"
    );

    let mut plural = state_with_projects(
        &["p1"],
        "p1",
        vec![entry(
            "p1",
            "a",
            WorkspaceReview {
                drafts: vec![
                    report_draft("c1", "src/a.rs", "a-head"),
                    report_draft("c2", "src/a.rs", "a-head"),
                    report_draft("c3", "src/a.rs", "a-head"),
                ],
                ..seen_review(&diff, "unreviewed")
            },
            1,
        )],
        Vec::new(),
    );
    open(&mut plural, "a", diff);
    let footer = tree_footer(&plural).expect("comment footer");
    assert_eq!(footer.kind, TreeFooterKind::ReviewComments);
    assert_eq!(footer.label, "Todo visto · 3 comentarios sin enviar");
    assert_eq!(footer.button.as_deref(), Some("Revisar comentarios"));
}

#[test]
fn a_general_draft_counts_only_on_the_full_task_with_no_other_comparison_pending() {
    let full = diff_of(&["src/a.rs"], "a-head");
    let mut review = seen_review(&full, "a-head");
    review.note = "An invented general note".into();
    review.mark_seen_outside(&full.files[0]);
    let mut state =
        state_with_projects(&["p1"], "p1", vec![entry("p1", "a", review, 1)], Vec::new());
    open(&mut state, "a", full.clone());
    let footer = tree_footer(&state).unwrap();
    assert_eq!(footer.kind, TreeFooterKind::ReviewComments);
    assert_eq!(footer.label, "Todo visto · feedback sin enviar");

    let base = CommitId::new("other-base");
    state.parents.insert(
        "a".into(),
        reviu_core::domain::workspace::WorkspaceParent {
            name: "default".into(),
            tip: base.clone(),
        },
    );
    update(
        &mut state,
        Msg::SelectComparison(Comparison::Range {
            base: base.clone(),
            head: None,
        }),
    );
    assert!(
        state.open.as_ref().unwrap().diff.ready().is_some(),
        "old full task stays visible"
    );
    assert_eq!(
        tree_footer(&state),
        None,
        "pending comparison hides the completion"
    );
    let request = state.open.as_ref().unwrap().request;
    let mut range = full;
    range.range.base = base;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(range),
        },
    );
    assert!(matches!(
        state.open.as_ref().unwrap().comparison,
        Comparison::Range { .. }
    ));
    assert_eq!(reviu_core::app::view::tree_progress(&state).seen, 1);
    assert_eq!(
        tree_footer(&state),
        None,
        "a completed alternate comparison is not the task"
    );
    assert!(update(&mut state, Msg::MarkCompletedReview).is_empty());
}

#[test]
fn footer_limits_keep_multi_selection_and_review_errors_as_today() {
    let diff = diff_of(&["src/a.rs", "src/b.rs"], "a-head");
    let review = seen_review(&diff, "a-head");
    let mut state =
        state_with_projects(&["p1"], "p1", vec![entry("p1", "a", review, 2)], Vec::new());
    open(&mut state, "a", diff);
    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: true,
        },
    );
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: true,
        },
    );
    assert_eq!(tree_footer(&state), None, "multi-selection keeps priority");
    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: true,
        },
    );
    assert!(tree_footer(&state).is_some());
    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: true,
        },
    );
    assert_eq!(
        tree_footer(&state).map(|footer| footer.kind),
        Some(TreeFooterKind::NothingPending),
        "with no selection the footer returns"
    );

    let mut errored = state_with_projects(
        &["p1"],
        "p1",
        vec![WorkspaceEntry {
            review_error: Some("unreadable".into()),
            ..entry(
                "p1",
                "a",
                seen_review(&diff_of(&["src/a.rs"], "a-head"), "a-head"),
                1,
            )
        }],
        Vec::new(),
    );
    open(&mut errored, "a", diff_of(&["src/a.rs"], "a-head"));
    assert_eq!(tree_footer(&errored), None);
}

#[test]
fn footer_shows_next_pending_after_review_or_feedback() {
    let diff = diff_of(&["src/a.rs"], "a-head");
    let mut review = seen_review(&diff, "a-head");
    let state = state_with_projects(
        &["p1"],
        "p1",
        vec![
            entry("p1", "a", review.clone(), 1),
            entry("p1", "b", WorkspaceReview::default(), 1),
        ],
        Vec::new(),
    );
    let mut state = state;
    open(&mut state, "a", diff.clone());
    let footer = tree_footer(&state).expect("next footer");
    assert_eq!(footer.kind, TreeFooterKind::NextPending);
    assert_eq!(footer.label, "Todo visto");
    assert_eq!(footer.button.as_deref(), Some("Siguiente: b"));
    assert_eq!(
        footer.target.as_ref().map(|target| target.name.as_str()),
        Some("b")
    );

    review.reviewed_at = None;
    review.mark_feedback_sent(
        &CommitId::new("a-head"),
        &reviu_core::domain::review::FeedbackThread {
            id: "t".into(),
            title: "Hilo".into(),
            url: "https://t3.example/t".into(),
            workspace_path: PathBuf::from("/src/p1/a"),
        },
    );
    assert_eq!(
        review.status(&CommitId::new("a-head")),
        reviu_core::domain::review::ReviewStatus::FeedbackSent
    );
    let mut sent =
        state_with_projects(&["p1"], "p1", vec![entry("p1", "a", review, 1)], Vec::new());
    open(&mut sent, "a", diff.clone());
    let footer = tree_footer(&sent).expect("no pending footer");
    assert_eq!(footer.kind, TreeFooterKind::NothingPending);
    assert_eq!(footer.label, "No queda nada por revisar");
    assert_eq!(footer.button, None);

    let mut changed = state_with_projects(
        &["p1"],
        "p1",
        vec![entry(
            "p1",
            "a",
            WorkspaceReview {
                reviewed_at: Some(CommitId::new("old-head")),
                ..seen_review(&diff, "unreviewed")
            },
            1,
        )],
        Vec::new(),
    );
    open(&mut changed, "a", diff);
    assert_eq!(
        tree_footer(&changed).map(|footer| footer.kind),
        Some(TreeFooterKind::MarkReviewed),
        "a task whose reviewed revision moved is pending at this head"
    );
}

#[test]
fn next_pending_orders_the_same_project_then_other_projects_in_sidebar_order() {
    let diff = diff_of(&["src/a.rs"], "b-head");
    let mut current_review = WorkspaceReview::default();
    for file in &diff.files {
        current_review.mark_seen(file);
    }
    current_review.mark_reviewed(&CommitId::new("b-head"));
    let mut state = state_with_projects(
        &["p2", "p1", "p3"],
        "p1",
        vec![
            entry("p1", "a", WorkspaceReview::default(), 1),
            entry("p1", "b", current_review, 1),
            entry(
                "p1",
                "c",
                WorkspaceReview {
                    reviewed_at: Some(CommitId::new("old-head")),
                    ..WorkspaceReview::default()
                },
                1,
            ),
            entry(
                "p1",
                "h",
                WorkspaceReview {
                    hidden: true,
                    ..WorkspaceReview::default()
                },
                1,
            ),
        ],
        vec![
            (
                "p2",
                vec![
                    entry("p2", "d", WorkspaceReview::default(), 1),
                    entry(
                        "p2",
                        "e",
                        WorkspaceReview {
                            reviewed_at: Some(CommitId::new("e-head")),
                            ..WorkspaceReview::default()
                        },
                        1,
                    ),
                    entry(
                        "p2",
                        "f",
                        WorkspaceReview {
                            feedback_sent_at: Some(CommitId::new("f-head")),
                            ..WorkspaceReview::default()
                        },
                        1,
                    ),
                    WorkspaceEntry {
                        workspace: ws("p2", "unknown"),
                        review: WorkspaceReview::default(),
                        review_error: None,
                        threads: Vec::new(),
                        stats: Load::Idle,
                    },
                ],
            ),
            (
                "p3",
                vec![
                    entry("p3", "g", WorkspaceReview::default(), 1),
                    entry("p3", "empty", WorkspaceReview::default(), 0),
                    entry(
                        "p3",
                        "h3",
                        WorkspaceReview {
                            hidden: true,
                            ..WorkspaceReview::default()
                        },
                        1,
                    ),
                ],
            ),
        ],
    );
    open(&mut state, "b", diff);

    let pending = |state: &AppState| {
        next_pending_workspace(state).map(|pending| (pending.project, pending.name))
    };
    assert_eq!(pending(&state), Some((root("p1"), "c".to_string())));
    state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == "c")
        .expect("c")
        .review
        .mark_reviewed(&CommitId::new("c-head"));
    assert_eq!(
        pending(&state),
        Some((root("p1"), "a".to_string())),
        "same project wraps around before other projects"
    );
    state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == "a")
        .expect("a")
        .review
        .mark_reviewed(&CommitId::new("a-head"));
    assert_eq!(
        pending(&state),
        Some((root("p2"), "d".to_string())),
        "other projects follow sidebar order"
    );
    let p2 = match &mut state
        .projects
        .iter_mut()
        .find(|slot| slot.path == root("p2"))
        .expect("p2")
        .overview
    {
        Load::Ready(overview) => overview,
        _ => panic!("p2 overview"),
    };
    p2.workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == "d")
        .expect("d")
        .review
        .mark_reviewed(&CommitId::new("d-head"));
    assert_eq!(pending(&state), Some((root("p3"), "g".to_string())));
    let p3 = match &mut state
        .projects
        .iter_mut()
        .find(|slot| slot.path == root("p3"))
        .expect("p3")
        .overview
    {
        Load::Ready(overview) => overview,
        _ => panic!("p3 overview"),
    };
    p3.workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == "g")
        .expect("g")
        .review
        .mark_reviewed(&CommitId::new("g-head"));
    assert_eq!(pending(&state), None);
}

#[test]
fn the_footer_uses_the_shown_project_identity_and_does_not_skip_on_a_stale_click() {
    let diff = diff_of(&["src/a.rs"], "default-head");
    let mut state = state_with_projects(
        &["tiempo", "live", "norte"],
        "live",
        vec![entry(
            "live",
            "default",
            seen_review(&diff, "default-head"),
            1,
        )],
        vec![
            (
                "tiempo",
                vec![entry("tiempo", "default", WorkspaceReview::default(), 1)],
            ),
            (
                "norte",
                vec![entry("norte", "default", WorkspaceReview::default(), 1)],
            ),
        ],
    );
    open(&mut state, "default", diff);
    update(&mut state, Msg::ToggleProject(root("tiempo")));
    let footer = tree_footer(&state).unwrap();
    assert_eq!(
        footer.button.as_deref(),
        Some("Siguiente: tiempo / default")
    );
    let target = footer.target.unwrap();
    let stale = Msg::OpenFooterWorkspace {
        project: target.project.clone(),
        workspace: target.name,
    };
    update(
        &mut state,
        Msg::ToggleProjectHidden {
            project: target.project,
            workspace: "default".into(),
        },
    );
    assert!(update(&mut state, stale).is_empty());
    assert!(state.pending_open.is_none());
    let next = tree_footer(&state).unwrap();
    assert_eq!(next.button.as_deref(), Some("Siguiente: norte / default"));
    let target = next.target.unwrap();
    let open = || Msg::OpenFooterWorkspace {
        project: target.project.clone(),
        workspace: target.name.clone(),
    };
    let actions = update(&mut state, open());
    assert!(
        actions.iter().any(
            |effect| matches!(effect, Effect::SwitchProject { path } if *path == root("norte"))
        )
    );
    assert_eq!(
        state.pending_open,
        Some((root("norte"), "default".to_owned()))
    );
    assert!(
        update(&mut state, open()).is_empty(),
        "a duplicate does not start a second switch"
    );
}

#[test]
fn the_next_pending_action_opens_a_workspace_or_says_there_is_none() {
    let diff = diff_of(&["src/a.rs"], "a-head");
    let mut state = state_with_projects(
        &["p1"],
        "p1",
        vec![
            entry("p1", "a", WorkspaceReview::default(), 1),
            entry("p1", "b", WorkspaceReview::default(), 1),
        ],
        Vec::new(),
    );
    open(&mut state, "b", diff.clone());
    assert_eq!(notice_text(&state), None);
    update(&mut state, Msg::OpenNextPending);
    assert_eq!(
        state.route,
        Route::Workspace {
            name: "a".into(),
            tab: reviu_core::app::state::Tab::Code,
        },
        "the next pending opens before the review ends too"
    );

    let mut none = state_with_projects(
        &["p1"],
        "p1",
        vec![entry("p1", "b", WorkspaceReview::default(), 1)],
        Vec::new(),
    );
    open(&mut none, "b", diff);
    update(&mut none, Msg::OpenNextPending);
    assert_eq!(notice_text(&none), Some("No queda nada por revisar"));
    assert_eq!(
        none.route,
        Route::Workspace {
            name: "b".into(),
            tab: reviu_core::app::state::Tab::Code,
        }
    );
}

#[test]
fn the_next_pending_shortcut_is_w_and_listed_in_the_palette() {
    assert_eq!(
        resolve(
            Surface::Workspace,
            Key {
                key: "w",
                ..Key::default()
            }
        ),
        Some("open_next_pending")
    );
    let mut state = state_with_projects(
        &["p1"],
        "p1",
        vec![entry("p1", "a", WorkspaceReview::default(), 1)],
        Vec::new(),
    );
    open(&mut state, "a", diff_of(&["src/a.rs"], "a-head"));
    let item = palette_items(&state, ">")
        .into_iter()
        .find(|item| {
            item.command
                == Command::Shortcut {
                    surface: Surface::Workspace,
                    action: "open_next_pending",
                }
        })
        .expect("palette action");
    assert_eq!(item.title, "Abrir el siguiente workspace pendiente");
    assert_eq!(item.key, Some("w"));
    assert_eq!(item.group, PaletteGroup::Actions);
}
