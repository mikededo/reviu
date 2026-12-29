use std::sync::{Arc, Mutex};

use crate::model::Section;
use reviu_core::domain::pull_request::{
    Check, CheckState, Issue, PullRequest, PullRequestState, Review, ReviewVerdict,
};
use reviu_core::domain::workspace::{BookmarkLevel, CommitId, Repo, WorkspaceBookmarks};
use reviu_core::ports::{PortError, PullRequests};

use super::{Harness, harness, mount_shell_at};
use crate::host::{browser::take_opened, unix_now};

struct FakePullRequests {
    result: Mutex<Result<Option<PullRequest>, String>>,
}

impl FakePullRequests {
    fn new(result: Result<Option<PullRequest>, String>) -> Self {
        Self {
            result: Mutex::new(result),
        }
    }
}

impl PullRequests for FakePullRequests {
    fn find(&self, _repo: &Repo, _branches: &[String]) -> Result<Option<PullRequest>, PortError> {
        self.result
            .lock()
            .unwrap()
            .clone()
            .map_err(PortError::InvalidData)
    }
}

fn pull(number: u64, state: PullRequestState) -> PullRequest {
    PullRequest {
        number,
        title: "El cupón ya no descuenta el envío".into(),
        body: concat!(
            "<!-- plantilla -->\n## Problema\n\nEl cupón incluía el envío.\n\n",
            "| Antes | Ahora |\n|---|---|\n",
            "| Una línea que solo cabe entera en la mitad | a |\n",
            "| Otra línea que solo cabe entera en la mitad | b |\n",
            "| Y otra línea que solo cabe entera en la mitad | c |\n",
            "| Descuenta el envío y los productos del carrito | Solo los productos |\n\n",
            "| c1 | c2 | c3 | c4 | c5 | c6 |\n|---|---|---|---|---|---|\n| 1 | 2 | 3 | 4 | 5 | 6 |\n",
        )
        .into(),
        url: Some(format!("https://github.com/acme/app/pull/{number}")),
        state,
        author: "laura-g".into(),
        created_at: unix_now() - 7200,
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

fn harness_with_pull_request() -> Harness {
    let mut harness = harness();
    let base = CommitId::new("aaaaaaaaaaaa1111");
    let head = CommitId::new("bbbbbbbbbbbb2222");
    harness.vcs.bookmarks.lock().unwrap().insert(
        "a".into(),
        WorkspaceBookmarks {
            base: base.clone(),
            tip: head,
            levels: vec![BookmarkLevel {
                commit: base,
                refs: vec!["feature".into()],
            }],
        },
    );
    *harness.vcs.refs.lock().unwrap() =
        Some(reviu_core::domain::workspace::RefsVersion::new("op0"));
    harness.pull_requests = Some(Arc::new(FakePullRequests::new(Ok(Some(pull(
        214,
        PullRequestState::Open,
    ))))));
    harness
}

#[test]
fn pr_button_opens_the_dialog_with_facts_and_the_fold_shows_passed_checks() {
    let harness = harness_with_pull_request();
    let (_, mut app) = mount_shell_at(&harness, Some((1100., 720.)));
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(
        app.wait_until(|app| app.shown("workspace-pr")),
        "{:?}",
        app.error()
    );
    assert_eq!(app.text("workspace-pr"), "#214");

    app.click("workspace-pr");
    assert!(
        app.wait_until(|app| app.shown("pr-dialog-panel")),
        "{:?}",
        app.error()
    );
    assert!(app.wait_until(|app| app.text("pr-title") == "El cupón ya no descuenta el envío"));
    assert_eq!(app.text("pr-number"), "#214");
    assert_eq!(app.text("pr-state"), "Abierta");
    assert_eq!(app.text("pr-byline"), "laura-g, hace 2 h");
    assert_eq!(app.text("pr-checks-count"), "1 de 3");
    assert_eq!(app.text("pr-destination-value"), "main");
    assert!(app.shown("pr-check-0"));
    assert!(app.shown("pr-checks-fold"));
    assert!(!app.shown("pr-check-1"));

    let panel = app.bounds("pr-dialog-panel");
    assert!((panel.width - 1068.).abs() < 0.02, "{panel:?}");
    assert!((panel.height - 612.).abs() < 0.02, "{panel:?}");
    assert!(app.shown("pr-dialog-columns"));
    assert_eq!(app.bounds("pr-facts-column").width, 272.);
    assert_eq!(app.bounds("pr-description-scroll").width, 794.);

    app.click("pr-checks-fold");
    assert!(app.wait_until(|app| app.shown("pr-check-1")));
    assert!(app.text("pr-check-1").contains("tipos"));
    let unlinked = app.find("pr-check-1").expect("check row");
    let spoken = app
        .ui
        .semantics
        .borrow()
        .get(unlinked)
        .map(|node| (node.role, node.label.clone()));
    let (role, label) = spoken.expect("a check says its verdict");
    assert_eq!(role, zgx::semantics::Role::Image);
    assert!(label.contains("tipos, correcto"), "{label}");

    app.click("pr-check-0");
    app.click("pr-issue-0");
    app.click("pr-open-github");
    let opened = std::cell::RefCell::new(Vec::new());
    assert!(app.wait_until(|_| {
        opened.borrow_mut().extend(take_opened());
        opened.borrow().len() == 3
    }));
    assert_eq!(
        opened.into_inner(),
        [
            "https://github.com/acme/app/runs/1",
            "https://github.com/acme/app/issues/198",
            "https://github.com/acme/app/pull/214",
        ]
    );
    assert_eq!(app.error(), None);

    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("pr-dialog-panel")));
    assert!(app.shown("workspace-pr"));
    assert_eq!(app.error(), None);
}

#[test]
fn description_tables_fill_the_column_and_wide_ones_keep_readable_cells() {
    const CELL: f32 = 180.;
    const GAP: f32 = 12.;
    let harness = harness_with_pull_request();
    let (_, mut app) = mount_shell_at(&harness, Some((1100., 720.)));
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("workspace-pr")));
    app.click("workspace-pr");
    assert!(app.wait_until(|app| app.shown("pr-description")));

    let column = app.bounds("pr-description").width;
    let mut at = |text: &str| app.bounds(&format!(r#"#pr-description >> "{text}""#));
    let row = at("Descuenta el envío y los productos del carrito");
    let below = at("c1").y - (row.y + row.height);
    assert!(below < row.height * 2., "{below} left under the table");
    let mut step = |from: &str, to: &str| at(to).x - at(from).x;
    let shared = (column - GAP) / 2. + GAP;
    assert!((step("Antes", "Ahora") - shared).abs() < 0.02);
    assert!(
        (step(
            "Descuenta el envío y los productos del carrito",
            "Solo los productos"
        ) - shared)
            .abs()
            < 0.02
    );
    assert!((step("c1", "c2") - (CELL + GAP)).abs() < 0.02);
    assert_eq!(app.error(), None);
}

#[test]
fn description_references_read_short_and_link_to_their_page() {
    let mut harness = harness_with_pull_request();
    harness.pull_requests = Some(Arc::new(FakePullRequests::new(Ok(Some(PullRequest {
        body: concat!(
            "Cierra **#198** y [ENV-7](https://linear.app/acme/issue/ENV-7/cupon), con @laura-g.\n\n",
            "https://github.com/acme/web/pull/31 y `#199` y https://example.test/nota\n\n",
            "![captura](https://example.test/a.png)\n\n",
            "| Antes |\n|---|\n| ![carrito](https://example.test/b.png) |\n",
        )
        .into(),
        ..pull(214, PullRequestState::Open)
    })))));
    let (_, mut app) = mount_shell_at(&harness, Some((1100., 720.)));
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("workspace-pr")));
    app.click("workspace-pr");
    assert!(app.wait_until(|app| app.shown("pr-description")));

    for link in [
        "#198 · https://github.com/acme/app/issues/198",
        "ENV-7 · https://linear.app/acme/issue/ENV-7/cupon",
        "@laura-g · https://github.com/laura-g",
        "acme/web#31 · https://github.com/acme/web/pull/31",
        "https://example.test/nota · https://example.test/nota",
        "captura · https://example.test/a.png",
        "carrito · https://example.test/b.png",
    ] {
        assert!(
            app.find(&format!(r#"role:link "{link}""#)).is_some(),
            "{link} in {}",
            app.tree()
        );
    }
    assert!(!app.tree().contains("issues/199"), "code is not a link");
    assert_eq!(app.error(), None);
}

#[test]
fn pr_dialog_at_minimum_window_stacks_in_one_scroll_and_links_resolve_from_state() {
    let harness = harness_with_pull_request();
    let (_, mut app) = mount_shell_at(&harness, Some((760., 500.)));
    app.ui.scene.borrow_mut().resize(760., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("workspace-pr")));
    let panel = app.bounds("main-panel");
    let pr_button = app.bounds("workspace-pr");
    let mark = app.bounds("mark-done");
    let comments = app.bounds("comments-toggle");
    for rect in [pr_button, mark, comments] {
        assert!(
            rect.x >= panel.x && rect.x + rect.width <= panel.x + panel.width + 0.02,
            "{rect:?} in {panel:?}"
        );
    }

    app.click("workspace-pr");
    assert!(app.wait_until(|app| app.shown("pr-dialog-panel")));
    let dialog = app.bounds("pr-dialog-panel");
    assert!((dialog.width - 728.).abs() < 0.02, "{dialog:?}");
    assert!((dialog.height - 468.).abs() < 0.02, "{dialog:?}");
    assert!(
        (dialog.x - 16.).abs() < 0.02 && (dialog.y - 16.).abs() < 0.02,
        "{dialog:?}"
    );
    assert!(app.shown("pr-dialog-scroll"));
    assert!(!app.shown("pr-dialog-columns"));
    assert!(app.find("pr-facts-scroll").is_none());
    let description = app.bounds("pr-description");
    let checks = app.bounds("pr-checks");
    assert!(
        checks.y >= description.y + description.height - 0.02,
        "facts below description: {description:?}, {checks:?}"
    );
    let scroll = app.bounds("pr-dialog-scroll");
    assert!(checks.x >= scroll.x && checks.x + checks.width <= scroll.x + scroll.width + 0.02);

    assert_eq!(app.error(), None);
}

#[test]
fn pull_request_section_rebuilds_only_when_its_view_changes() {
    let harness = harness_with_pull_request();
    let (desktop, mut app) = mount_shell_at(&harness, Some((1100., 720.)));
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("workspace-pr")));
    let builds = || {
        desktop
            .model_publisher
            .borrow()
            .build_count(Section::PullRequest)
    };
    let after_load = builds();
    desktop.publish();
    assert_eq!(builds(), after_load, "an unchanged section is not rebuilt");
    desktop.apply(reviu_core::app::state::Msg::OpenPullRequest(unix_now()));
    assert!(
        builds() > after_load,
        "opening the dialog rebuilds only the section"
    );
}
