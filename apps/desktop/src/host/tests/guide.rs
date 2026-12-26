use std::rc::Rc;
use std::sync::{Arc, Mutex};

use reviu_core::app::state::{Msg, Route, Tab};
use reviu_core::app::view::{GuideScreen, RailItem};
use reviu_core::domain::guide::{
    Change, CodeRef, Context, Decision, FlowGraph, FlowNode, FlowVisual, GUIDE_SCHEMA, Guide,
    GuideDraft, GuideImage, GuideSource, ImagesVisual, Question, Stop, Tone, Visual,
};
use reviu_core::domain::review::{Side, Target};
use reviu_core::domain::workspace::{CommitId, RepoPath};
use reviu_core::ports::{GuideStore, PortError, ThreadInfo, ThreadMessage, Threads};
use zgx::scene::NodeKind;
use zgx_script::driver::first_value;
use zgx_script::testing::TestApp;

use super::Harness;
use crate::host::Desktop;

#[derive(Default)]
struct FakeGuides {
    guide: Mutex<Option<Guide>>,
    plan: Mutex<Vec<String>>,
    images: std::path::PathBuf,
}

impl GuideStore for FakeGuides {
    fn plan(
        &self,
        _repo: &reviu_core::domain::workspace::Repo,
        _workspace: &str,
    ) -> Result<Vec<String>, PortError> {
        Ok(self.plan.lock().expect("plan lock").clone())
    }

    fn load(
        &self,
        _repo: &reviu_core::domain::workspace::Repo,
        _workspace: &str,
    ) -> Result<Option<Guide>, PortError> {
        Ok(self.guide.lock().expect("guide lock").clone())
    }

    fn save(
        &self,
        _repo: &reviu_core::domain::workspace::Repo,
        _workspace: &str,
        guide: &Guide,
    ) -> Result<(), PortError> {
        *self.guide.lock().expect("guide lock") = Some(guide.clone());
        Ok(())
    }

    fn images_dir(
        &self,
        _repo: &reviu_core::domain::workspace::Repo,
        _workspace: &str,
    ) -> std::path::PathBuf {
        self.images.clone()
    }

    fn settle(
        &self,
        _repo: &reviu_core::domain::workspace::Repo,
        _workspace: &str,
        _reviewed_head: Option<&reviu_core::domain::workspace::CommitId>,
        _days: u32,
        _verify: &dyn Fn(&reviu_core::domain::workspace::CommitId) -> Result<bool, PortError>,
    ) -> Result<bool, PortError> {
        Ok(false)
    }

    fn settle_gone(
        &self,
        _repo: &reviu_core::domain::workspace::Repo,
        _live: &[String],
        _days: u32,
        _verify: &dyn Fn() -> Result<Vec<String>, PortError>,
    ) -> Result<(), PortError> {
        Ok(())
    }
}

#[derive(Default)]
struct FakeThreads {
    candidates: Vec<ThreadInfo>,
    sent: Mutex<Vec<(String, String)>>,
    said: Mutex<Option<String>>,
}

impl Threads for FakeThreads {
    fn messages(&self, _thread_id: &str) -> Result<Vec<ThreadMessage>, PortError> {
        let message = |from_user, text| ThreadMessage {
            from_user,
            text,
            turn: Some("r1".into()),
        };
        let sent = self.sent.lock().expect("sent lock");
        let asked = sent.iter().map(|(_, text)| message(true, text.clone()));
        let said = self.said.lock().expect("said lock").clone();
        Ok(asked.chain(said.map(|text| message(false, text))).collect())
    }

    fn for_workspace(
        &self,
        _workspace_path: &std::path::Path,
    ) -> Result<Vec<ThreadInfo>, PortError> {
        Ok(Vec::new())
    }

    fn candidates(
        &self,
        _repo: &reviu_core::domain::workspace::Repo,
        _workspace_path: &std::path::Path,
    ) -> Result<Vec<ThreadInfo>, PortError> {
        Ok(self.candidates.clone())
    }

    fn send(&self, thread_id: &str, message: &str) -> Result<(), PortError> {
        self.sent
            .lock()
            .expect("sent lock")
            .push((thread_id.to_string(), message.to_string()));
        Ok(())
    }

    fn start(
        &self,
        _repo: &reviu_core::domain::workspace::Repo,
        title: &str,
        _message: &str,
    ) -> Result<ThreadInfo, PortError> {
        Ok(ThreadInfo {
            id: "new".to_string(),
            title: title.to_string(),
            working: false,
            awaiting_user: false,
            url: "https://t3.example/new".to_string(),
            updated_at: "2026-12-17T12:00:00Z".to_string(),
            here: true,
        })
    }
}

fn code_ref(label: &str, side: Side, start: u32, end: u32, excerpt: &str) -> CodeRef {
    CodeRef {
        label: label.to_string(),
        path: RepoPath::new("src/a.rs"),
        side,
        start,
        end,
        excerpt: excerpt.to_string(),
    }
}

fn sample_guide() -> Guide {
    Guide {
        schema: GUIDE_SCHEMA,
        source: GuideSource {
            workspace: "a".to_string(),
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
            thread_id: None,
            generated_at: "2026-01-01T00:00:00Z".to_string(),
        },
        guide: GuideDraft {
            title: "Un cambio de prueba".to_string(),
            lead: "Una guía para probar la pantalla.".to_string(),
            stops: vec![
                Stop {
                    id: "uno".to_string(),
                    area: "Área uno".to_string(),
                    title: "La primera parada".to_string(),
                    lead: "Lead de la primera parada.".to_string(),
                    before: Some("Antes uno".to_string()),
                    after: Some("Ahora uno".to_string()),
                    visual: Some(Visual::Flow(FlowVisual {
                        graphs: vec![FlowGraph {
                            label: Some("Antes".to_string()),
                            nodes: vec![FlowNode {
                                id: "nodo".to_string(),
                                text: "Nodo".to_string(),
                                detail: Some("detalle".to_string()),
                                tone: Tone::Plain,
                                question: false,
                            }],
                            edges: Vec::new(),
                        }],
                    })),
                    context: Some(Context {
                        title: "Contexto".to_string(),
                        body: "Un párrafo con `código` y **fuerte**.".to_string(),
                        visual: None,
                        source: Some("Fuente".to_string()),
                    }),
                    changes: vec![Change {
                        id: "cambio-uno".to_string(),
                        title: "El cambio".to_string(),
                        body: "Cuerpo del cambio.".to_string(),
                        code: vec![code_ref("El código", Side::New, 1, 3, "ctx")],
                    }],
                    decisions: vec![Decision {
                        id: "decision-uno".to_string(),
                        title: "Una decisión".to_string(),
                        body: "Cuerpo de la decisión.".to_string(),
                        reason: None,
                    }],
                    questions: vec![Question {
                        id: "pregunta-uno".to_string(),
                        title: "Una pregunta".to_string(),
                        body: "Cuerpo de la pregunta.".to_string(),
                    }],
                    tests: vec![code_ref("Un test", Side::Old, 1, 1, "ctx")],
                    ..Stop::default()
                },
                Stop {
                    id: "dos".to_string(),
                    area: "Área dos".to_string(),
                    title: "La segunda parada".to_string(),
                    lead: "Lead de la segunda parada.".to_string(),
                    before: Some("Antes dos".to_string()),
                    after: Some("Ahora dos".to_string()),
                    ..Stop::default()
                },
            ],
            set_aside: Vec::new(),
        },
    }
}

fn harness(guide: Option<Guide>) -> Harness {
    let mut harness = super::harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.workspaces = Ok(vec![super::workspace("a", "bbbbbbbbbbbb2222")]);
    vcs.diff = Box::new(|_, _| Ok(super::code_diff()));
    harness.guides = Some(Arc::new(FakeGuides {
        guide: Mutex::new(guide),
        ..FakeGuides::default()
    }) as Arc<dyn GuideStore>);
    harness
}

fn open_workspace(harness: &Harness, size: (f32, f32)) -> (Rc<Desktop>, TestApp) {
    let (desktop, mut app) = super::mount_shell_at(harness, Some(size));
    app.ui.scene.borrow_mut().resize(size.0, size.1);
    app.frames(2);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("workspace-a").is_some()),
        "home did not render: {:?}",
        app.error()
    );
    app.click("workspace-a");
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("code-ready").is_some()),
        "workspace did not open: {:?}",
        app.error()
    );
    (desktop, app)
}

fn open_guide(desktop: Rc<Desktop>, mut app: TestApp) -> (Rc<Desktop>, TestApp) {
    app.click("tab-guide");
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("guide-rail-uno").is_some()),
        "guide did not render: {:?}",
        app.error()
    );
    (desktop, app)
}

fn rail_item(desktop: &Rc<Desktop>, id: &str) -> Option<RailItem> {
    let state = desktop.state.borrow();
    match reviu_core::app::view::guide(&state) {
        Some(GuideScreen::Ready(guide)) => guide.rail.into_iter().find(|item| item.id == id),
        _ => None,
    }
}

fn drafts(desktop: &Rc<Desktop>) -> Vec<reviu_core::domain::review::Comment> {
    desktop
        .state
        .borrow()
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == "a")
        .map(|entry| entry.review.drafts.clone())
        .unwrap_or_default()
}

fn wait_drafts(desktop: &Rc<Desktop>, app: &mut TestApp, count: usize) {
    assert!(
        app.wait_until(|_| drafts(desktop).len() == count),
        "expected {count} drafts, got {:?}",
        drafts(desktop)
    );
}

fn text_value(app: &mut TestApp, id: &str) -> Option<String> {
    let node = app.find(id)?;
    first_value(&app.ui, node)
}

fn bring_into_view(app: &mut TestApp, id: &str) {
    let viewport = app.bounds("guide-scroll");
    let target = app.bounds(id);
    if target.y < viewport.y + 20. || target.y + target.height > viewport.y + viewport.height - 20.
    {
        app.scroll("guide-scroll", target.y - viewport.y - 200.);
        app.frames(2);
    }
}

#[test]
fn comments_panel_headers_navigate_without_replacing_or_refocusing_an_inline_edit() {
    let harness = harness(Some(sample_guide()));
    let (desktop, mut app) = open_workspace(&harness, (1600., 900.));
    desktop.apply(Msg::AddGuideDraft {
        id: "point".into(),
        workspace: "a".into(),
        point: "cambio-uno".into(),
        title: "El cambio".into(),
        body: "Explicar la causa".into(),
    });
    desktop.apply(Msg::AddDraft {
        id: "line".into(),
        workspace: "a".into(),
        base: CommitId::new("aaaaaaaaaaaa1111"),
        head: CommitId::new("bbbbbbbbbbbb2222"),
        path: RepoPath::new("src/a.rs"),
        side: Side::New,
        start: 2,
        end: 3,
        body: "Revisar el rango".into(),
    });
    app.click("comments-toggle");
    app.frames(20);
    app.click("comment-list-edit-line");
    assert!(
        app.wait_until(|app| app.shown("#diff-list >> #comment-composer-input")),
        "{}",
        app.tree()
    );
    app.frames(20);
    app.fill("comment-composer-input", "Edición aún sin guardar");
    assert_eq!(app.ui.input.focused(), app.find("comment-composer-input"));
    app.click("comment-list-reveal-point");
    assert!(app.wait_until(|app| app.shown("guide-rail-uno") && !app.shown("code-ready")));
    assert_eq!(
        desktop.state.borrow().open.as_ref().unwrap().guide_stop,
        "uno"
    );
    app.frames(20);
    app.frames(20);
    assert_eq!(
        app.ui.input.focused(),
        app.find("comment-list-reveal-point")
    );
    let previous_scroll = desktop.state.borrow().next_scroll;
    app.click("comment-list-reveal-line");
    assert!(app.wait_until(|app| app.shown("code-ready") && !app.shown("guide-rail-uno")));
    assert!(desktop.state.borrow().next_scroll > previous_scroll);
    app.frames(20);
    assert!(app.shown("#diff-list >> #comment-composer-input"));
    assert_eq!(app.ui.input.focused(), app.find("comment-list-reveal-line"));
    assert_eq!(
        text_value(&mut app, "comment-composer-input").as_deref(),
        Some("Edición aún sin guardar")
    );
    assert_eq!(drafts(&desktop)[1].body, "Revisar el rango");
    app.click("comment-composer-save");
    assert!(app.wait_until(|_| drafts(&desktop)[1].body == "Edición aún sin guardar"));
    assert_eq!(app.error(), None);
}

#[test]
fn a_mounted_sent_group_adds_renames_and_removes_its_guide_cards() {
    use reviu_core::app::state::feedback::{FeedbackMsg, panel};
    use reviu_core::domain::review::{Comment, SentComment, WorkspaceReview};

    let mut fixture = harness(None);
    let mut guide = sample_guide();
    let guides = Arc::new(FakeGuides {
        guide: Mutex::new(Some(guide.clone())),
        ..FakeGuides::default()
    });
    fixture.guides = Some(guides.clone());
    let head = guide.source.head.clone();
    Arc::get_mut(&mut fixture.reviews).unwrap().load = Ok(WorkspaceReview {
        drafts: vec![Comment {
            id: "guide-draft".into(),
            target: Target::Guide {
                point: "cambio-uno".into(),
                title: "El cambio".into(),
            },
            body: "Sobre la guía".into(),
            reply_to: None,
            made_at: head.clone(),
        }],
        sent_comments: vec![SentComment {
            id: "sent-file".into(),
            comment: Comment {
                id: "file-draft".into(),
                target: Target::File(RepoPath::new("src/a.rs")),
                body: "Sobre el archivo".into(),
                reply_to: None,
                made_at: head.clone(),
            },
            head,
            thread: "own".into(),
        }],
        ..WorkspaceReview::default()
    });
    let threads = Arc::new(FakeThreads {
        candidates: vec![ThreadInfo {
            id: "own".into(),
            title: "Hilo".into(),
            working: false,
            awaiting_user: false,
            url: "https://example.test/own".into(),
            updated_at: String::new(),
            here: true,
        }],
        ..FakeThreads::default()
    });
    fixture.threads = Some(threads.clone());
    let (desktop, mut app) = super::mount_shell_at(&fixture, Some((1100., 720.)));
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    desktop.apply(Msg::OpenWorkspace("a".into()));
    assert!(app.wait_until(|app| app.shown("code-ready")));
    desktop.apply(Msg::SetTab(Tab::Guide));
    assert!(app.wait_until(|app| app.shown("guide-rail-uno")));
    desktop.apply(Msg::Feedback(FeedbackMsg::Open));
    assert!(app.wait_until(|app| app.shown("sent-card-sent-file")
        && panel(&desktop.state.borrow()).is_some_and(|p| p.can_send)));
    let section = app.find("sent-section").unwrap();
    let heading = r##"#sent-section >> "Guía""##;
    assert!(app.find(heading).is_none());

    let ticket = panel(&desktop.state.borrow()).unwrap().ticket;
    desktop.apply(Msg::Feedback(FeedbackMsg::Send(ticket)));
    let sent_id = || {
        desktop.state.borrow().workspaces[0]
            .review
            .sent_comments
            .iter()
            .find(|sent| sent.comment.id == "guide-draft")
            .map(|sent| sent.id.clone())
    };
    assert!(app.wait_until(|_| sent_id().is_some()));
    let id = sent_id().unwrap();
    let original = format!(r##"#sent-card-{id} >> "La primera parada""##);
    assert!(
        app.wait_until(|app| app.find(heading).is_some() && app.find(&original).is_some()),
        "{}",
        app.tree()
    );

    guide.guide.stops[0].title = "Parada renombrada".into();
    guide.source.generated_at = "2026-01-02T00:00:00Z".into();
    *guides.guide.lock().unwrap() = Some(guide);
    desktop.apply(Msg::SetTab(Tab::Guide));
    let renamed = format!(r##"#sent-card-{id} >> "Parada renombrada""##);
    assert!(
        app.wait_until(|app| app.find(&renamed).is_some() && app.find(&original).is_none()),
        "{}",
        app.tree()
    );

    desktop.apply(Msg::ResolveSentComment {
        workspace: "a".into(),
        id: id.clone(),
    });
    assert!(app.wait_until(
        |app| app.find(heading).is_none() && app.find(&format!("sent-card-{id}")).is_none()
    ));
    assert_eq!(app.find("sent-section"), Some(section));
    assert!(app.shown("sent-card-sent-file"));
    assert_eq!(threads.sent.lock().unwrap().len(), 1);
    assert_eq!(app.error(), None);
}

#[test]
fn the_installed_interface_shows_the_images_of_the_guide() {
    let dir = super::visuals::temp_dir("guide-images");
    std::fs::write(dir.join("captura.png"), super::visuals::TINY_PNG).expect("png");
    let mut guide = sample_guide();
    let image = |label: &str, file: &str| GuideImage {
        label: label.into(),
        file: file.into(),
    };
    guide.guide.stops[0].visual = Some(Visual::Images(ImagesVisual {
        items: vec![image("Hay", "captura.png"), image("Falta", "no-existe.png")],
    }));
    let mut harness = harness(None);
    harness.guides = Some(Arc::new(FakeGuides {
        guide: Mutex::new(Some(guide)),
        images: dir.clone(),
        ..FakeGuides::default()
    }) as Arc<dyn GuideStore>);
    let (desktop, app) = open_workspace(&harness, (1400., 900.));
    let (_desktop, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    app.frames(3);
    assert!(
        app.find(r#"role:button "Ampliar captura: Hay""#).is_some(),
        "{}",
        app.tree()
    );
    assert!(
        app.find(r#"role:button "Ampliar captura: Falta""#)
            .is_none()
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_actions_cross_the_panel_with_the_position_left_and_the_next_step_right() {
    let harness = harness(Some(sample_guide()));
    let (desktop, app) = open_workspace(&harness, (1400., 720.));
    // The tab keeps the focus: the guide's keys answer from there.
    let (desktop, mut app) = open_guide(desktop, app);
    let total = match reviu_core::app::view::guide(&desktop.state.borrow()) {
        Some(GuideScreen::Ready(guide)) => guide.rail.len(),
        _ => 0,
    };
    assert!(total > 2);
    let panel = app.bounds("guide-ready");
    let bar = app.bounds("guide-actions");
    let rail = app.bounds("guide-rail");
    // One line under the rail and the page alike, not one that stops at the rail.
    assert_eq!(
        (bar.x, bar.width),
        (panel.x, panel.width),
        "{bar:?} in {panel:?}"
    );
    assert!(bar.y >= rail.y + rail.height, "{bar:?} beside {rail:?}");
    assert_eq!(app.text("guide-position"), format!("1 de {total}"));
    // The position lines up with the rail's circles above it.
    // (A rail row's circle starts 8 pt into the row.)
    let row = app.bounds("guide-rail-overview");
    let position = app.bounds("guide-position");
    assert!(
        (position.x - (row.x + 8.)).abs() < 0.5,
        "{position:?} under {row:?}"
    );
    // Anterior keeps its room on the first stop but is not there to use.
    let previous = app.bounds("guide-previous");
    zgx_script::driver::click_at(&mut app.ui, previous);
    app.frames(2);
    assert_eq!(app.text("guide-position"), format!("1 de {total}"));
    let next = app.bounds("guide-read");
    let right = bar.x + bar.width;
    assert!(
        next.x >= bar.x && right - (next.x + next.width) <= 40.5 && next.x + next.width <= right,
        "{next:?} not at the right of {bar:?}"
    );
    let painted = super::painted_texts(&app, "guide-actions");
    assert!(painted.iter().any(|text| text == "N"), "{painted:?}");
    // The key is a hint, not part of the name.
    assert!(
        app.find(r#"role:button "Leída y siguiente""#).is_some(),
        "{}",
        app.tree()
    );

    app.keys("n");
    assert!(
        app.wait_until(|app| app.text("guide-position") == format!("2 de {total}")),
        "N did not move on from the tab: {}",
        app.text("guide-position")
    );
    app.frames(2);
    assert!(app.find(r#"role:button "Anterior""#).is_some());
    super::assert_hover_changes_fill_not_ink(&mut app, "guide-previous", "Anterior", "guide-read");
    // Anterior shows on the left: the next step keeps its place.
    let moved = app.bounds("guide-read");
    assert_eq!(moved.x + moved.width, next.x + next.width);
    let painted = super::painted_texts(&app, "guide-actions");
    assert!(painted.iter().any(|text| text == "K"), "{painted:?}");
    app.keys("k");
    assert!(app.wait_until(|app| app.text("guide-position") == format!("1 de {total}")));
    // With nothing focused, keys go to the app's root: the guide hears them there.
    app.ui.input.focus(&app.ui.scene, None);
    app.keys("n");
    assert!(app.wait_until(|app| app.text("guide-position") == format!("2 de {total}")));
    app.keys("k");
    assert!(app.wait_until(|app| app.text("guide-position") == format!("1 de {total}")));

    // The comments drawer covers the right edge; the next step stays clear of it.
    app.click("comments-toggle");
    assert!(app.wait_until(|app| app.shown("comments-panel")));
    for _ in 0..30 {
        if !app.clock.wants_frame() {
            break;
        }
        app.frame();
    }
    let drawer = app.bounds("comments-panel-slot");
    let next = app.bounds("guide-read");
    assert!(
        next.x >= bar.x && next.x + next.width <= drawer.x,
        "{next:?} under the drawer {drawer:?}"
    );
    // Stepping on keeps them where they are: Anterior kept its room.
    app.click("guide-read");
    assert!(app.wait_until(|app| app.text("guide-position") == format!("2 de {total}")));
    assert_eq!(app.bounds("guide-read"), next);
    app.click("guide-previous");
    assert!(app.wait_until(|app| app.text("guide-position") == format!("1 de {total}")));
    // The drawer keeps its own keys: N there marks nothing read.
    let edge = app.find("comments-resize").expect("drawer edge");
    app.ui.input.focus(&app.ui.scene, Some(edge));
    app.keys("n");
    app.frames(2);
    assert_eq!(app.text("guide-position"), format!("1 de {total}"));

    // The last stop's Marcar leída keeps the bar where Leída y siguiente had it.
    app.ui.input.focus(&app.ui.scene, None);
    for _ in 1..total - 1 {
        app.keys("j");
    }
    assert!(
        app.wait_until(|app| app.text("guide-position") == format!("{} de {total}", total - 1))
    );
    let before = (app.bounds("guide-previous"), app.bounds("guide-read"));
    app.keys("j");
    assert!(app.wait_until(|app| app.text("guide-position") == format!("{total} de {total}")));
    assert_eq!(app.text("guide-read"), "Marcar leída");
    assert_eq!(
        (app.bounds("guide-previous"), app.bounds("guide-read")),
        before
    );
}

#[test]
fn where_the_actions_do_not_fit_beside_the_drawer_it_slides_over_them_without_a_jump() {
    for width in [760., 1100.] {
        let harness = harness(Some(sample_guide()));
        let (desktop, app) = open_workspace(&harness, (width, 720.));
        let (_desktop, mut app) = open_guide(desktop, app);
        let position = app.bounds("guide-position");
        let mut next = app.bounds("guide-read");
        let panel = app.bounds("guide-ready");
        let mut drawer = panel.x + panel.width;
        app.click("comments-toggle");
        for _ in 0..40 {
            app.frame();
            let edge = app
                .find("comments-panel-slot")
                .map_or(drawer, |_| app.bounds("comments-panel-slot").x);
            let now = app.bounds("guide-read");
            // The actions move no faster than the drawer's edge, and stop
            // before they reach the position.
            assert!(
                (next.x - now.x).abs() <= (drawer - edge).abs() + 0.5,
                "at {width}: {next:?} to {now:?}, drawer {drawer:?} to {edge:?}"
            );
            assert!(
                app.bounds("guide-previous").x >= position.x + position.width,
                "at {width}: the actions reached the position"
            );
            assert_eq!(app.bounds("guide-position"), position);
            next = now;
            drawer = edge;
            if !app.clock.wants_frame() && app.shown("comments-panel") {
                break;
            }
        }
        assert!(app.shown("comments-panel"));
        // Stepping on moves nothing either.
        app.click("guide-read");
        app.frames(2);
        assert_eq!(app.bounds("guide-read"), next, "at {width}");
    }
}

#[test]
fn rail_selects_stops_and_marks_them_read_and_reviewed() {
    let harness = harness(Some(sample_guide()));
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    let (desktop, mut app) = open_guide(desktop, app);
    assert!(rail_item(&desktop, "uno").is_some_and(|item| !item.current && !item.read));

    app.click("guide-rail-uno");
    assert!(
        app.wait_until(|_| rail_item(&desktop, "uno").is_some_and(|item| item.current)),
        "clicking the rail did not select the stop"
    );
    assert!(app.find("guide-stop").is_some());

    let next = app.bounds("guide-read");
    let page = app.bounds("guide-scroll");
    assert!(next.y >= page.y + page.height, "{next:?} over {page:?}");
    app.scroll("guide-scroll", 300.);
    app.frames(2);
    assert_eq!(app.bounds("guide-read"), next, "it moved with the page");
    app.click("guide-read");
    assert!(
        app.wait_until(|_| {
            rail_item(&desktop, "uno").is_some_and(|item| item.read && !item.current)
                && rail_item(&desktop, "dos").is_some_and(|item| item.current)
        }),
        "read and next did not mark the stop and move on: {:?}",
        rail_item(&desktop, "uno")
    );
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("guide-fold-tests-1").is_none()),
        "the second stop did not render"
    );
    assert_eq!(app.bounds("guide-read").y, next.y);

    app.click("guide-rail-files");
    assert!(
        app.wait_until(|_| rail_item(&desktop, "files").is_some_and(|item| item.current)),
        "files position did not open"
    );
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("guide-files-table").is_some()),
        "other files did not render: {:?}",
        app.error()
    );
    // Each count shows signed, from the text the host shortened.
    let counts: Vec<_> = super::painted_texts(&app, "guide-files-table")
        .into_iter()
        .filter(|text| text.starts_with('+') || text.starts_with('−'))
        .collect();
    assert!(!counts.is_empty(), "no change counts");
    for count in &counts {
        let digits = count.trim_start_matches(['+', '−']);
        assert!(
            !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()),
            "{counts:?}"
        );
    }
    assert!(app.find("guide-review").is_some());
    app.click("guide-review");
    assert!(
        app.wait_until(|_| {
            desktop
                .state
                .borrow()
                .workspaces
                .iter()
                .find(|entry| entry.workspace.name == "a")
                .is_some_and(|entry| entry.review.reviewed_at.is_some())
        }),
        "review toggle did not mark the workspace reviewed"
    );
    assert!(
        app.wait_until(|app| app.texts().iter().any(|text| text == "Revisada")),
        "the review action did not show the reviewed state"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn comments_on_text_and_lines_save_their_drafts_and_edit_in_place() {
    let mut harness = harness(Some(sample_guide()));
    let threads = Arc::new(FakeThreads {
        candidates: vec![ThreadInfo {
            id: "own".into(),
            title: "Hilo de trabajo".into(),
            working: false,
            awaiting_user: false,
            url: "https://t3.example/own".into(),
            updated_at: String::new(),
            here: true,
        }],
        ..FakeThreads::default()
    });
    harness.threads = Some(threads.clone());
    let (desktop, app) = open_workspace(&harness, (1600., 900.));
    let (desktop, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    assert!(app.wait_until(|app| app.find("guide-block-cambio-uno").is_some()));
    bring_into_view(&mut app, "guide-block-cambio-uno");

    app.hover("guide-block-cambio-uno");
    app.click("guide-comment-cambio-uno");
    assert!(app.wait_until(|app| app.shown("guide-comment-composer")));
    app.fill("guide-comment-input", "Comentario de texto");
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("Comentario de texto")
    );
    bring_into_view(&mut app, "guide-comment-save");
    app.click("guide-comment-save");
    wait_drafts(&desktop, &mut app, 1);
    assert!(
        app.wait_until(|app| !app.shown("guide-comment-composer")),
        "saving the text comment did not close the composer"
    );
    let first = drafts(&desktop)[0].clone();
    assert!(matches!(
        &first.target,
        Target::Guide { point, title } if point == "cambio-uno" && title == "El cambio"
    ));
    assert_eq!(first.body, "Comentario de texto");
    assert!(
        app.wait_until(|app| app.find(&format!("comment-card-{}", first.id)).is_some()),
        "the saved text draft card did not appear"
    );

    let line = "guide-line:change|uno|0|0:new:2";
    bring_into_view(&mut app, line);
    app.click(line);
    assert!(app.wait_until(|app| app.shown("guide-comment-composer")));
    app.fill("guide-comment-input", "Comentario de línea");
    bring_into_view(&mut app, "guide-comment-save");
    app.click("guide-comment-save");
    wait_drafts(&desktop, &mut app, 2);
    assert!(
        app.wait_until(|app| !app.shown("guide-comment-composer")),
        "saving the line comment did not close the composer"
    );
    let second = drafts(&desktop)[1].clone();
    assert!(
        matches!(
            &second.target,
            Target::Lines(anchor)
                if anchor.path.as_str() == "src/a.rs"
                    && anchor.side == Side::New
                    && anchor.start == 2
                    && anchor.end == 2
                    && anchor.excerpt == "new"
        ),
        "unexpected line draft: {:?}",
        second.target
    );
    assert!(
        app.wait_until(|app| app.find(&format!("comment-card-{}", second.id)).is_some()),
        "the saved line draft card did not appear"
    );

    bring_into_view(&mut app, &format!("comment-edit-{}", second.id));
    app.click(&format!("comment-edit-{}", second.id));
    assert!(app.wait_until(|app| app.shown("guide-comment-composer")));
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("Comentario de línea")
    );
    app.fill("guide-comment-input", "Comentario de línea editado");
    app.click("comments-toggle");
    assert!(app.wait_until(|_| {
        reviu_core::app::state::feedback::panel(&desktop.state.borrow())
            .is_some_and(|panel| panel.can_send)
    }));
    app.frames(20);
    let input = app.find("guide-comment-input").unwrap();
    assert!(app.ui.input.focus(&app.ui.scene, Some(input)));
    app.keys("cmd+Enter");
    assert!(
        app.wait_until(|_| drafts(&desktop)[1].body == "Comentario de línea editado"),
        "editing the draft did not save"
    );
    assert!(
        app.wait_until(|app| !app.shown("guide-comment-composer")),
        "editing did not close the composer"
    );

    assert!(threads.sent.lock().unwrap().is_empty());
    assert!(app.shown(&format!("comment-list-card-{}", second.id)));
    assert_eq!(app.error(), None);
}

fn comment(app: &mut TestApp, desktop: &Rc<Desktop>, line: &str, text: &str, count: usize) {
    bring_into_view(app, line);
    app.click(line);
    assert!(app.wait_until(|app| app.shown("guide-comment-composer")));
    app.fill("guide-comment-input", text);
    bring_into_view(app, "guide-comment-save");
    app.click("guide-comment-save");
    wait_drafts(desktop, app, count);
    assert!(app.wait_until(|app| !app.shown("guide-comment-composer")));
}

#[test]
fn edit_opens_the_requested_draft_and_parks_other_sessions_at_the_same_slot() {
    let mut harness = harness(Some(sample_guide()));
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(|_, _| {
        let patch = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,2 +1,3 @@ fn main()
     ctx
-    old
+    new
+        added
";
        let mut diff = crate::host::tests::code_diff();
        diff.files = reviu_core::domain::diff::parse_git_patch(patch).expect("patch");
        Ok(diff)
    });
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    let (desktop, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    let line = "guide-line:change|uno|0|0:new:2";
    assert!(app.wait_until(|app| app.find(line).is_some()));
    comment(&mut app, &desktop, line, "Primero", 1);
    comment(&mut app, &desktop, line, "Segundo", 2);

    let ids: Vec<_> = drafts(&desktop).into_iter().map(|draft| draft.id).collect();
    let edit = |app: &mut TestApp, id: &str| {
        let button = format!("comment-edit-{id}");
        bring_into_view(app, &button);
        app.click(&button);
        app.frames(2);
    };
    edit(&mut app, &ids[0]);
    assert!(app.wait_until(|app| app.shown("guide-comment-composer")));
    app.fill("guide-comment-input", "Primero, a medias");
    edit(&mut app, &ids[1]);
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("Segundo")
    );
    app.fill("guide-comment-input", "Segundo, a medias");
    edit(&mut app, &ids[0]);
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("Primero, a medias")
    );
    bring_into_view(&mut app, line);
    app.click(line);
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("")
    );
    app.fill("guide-comment-input", "Nuevo, a medias");
    edit(&mut app, &ids[1]);
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("Segundo, a medias")
    );
    bring_into_view(&mut app, line);
    app.click(line);
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("Nuevo, a medias")
    );
    assert_eq!(app.error(), None);
}

#[test]
fn deleting_a_guide_comment_offers_undo_in_its_original_position() {
    let harness = harness(Some(sample_guide()));
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    let (desktop, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    let line = "guide-line:change|uno|0|0:new:2";
    assert!(app.wait_until(|app| app.find(line).is_some()));
    comment(&mut app, &desktop, line, "Primero", 1);
    comment(&mut app, &desktop, line, "Segundo", 2);
    let before = drafts(&desktop);
    let button = format!("comment-delete-{}", before[0].id);
    bring_into_view(&mut app, &button);
    app.click(&button);
    wait_drafts(&desktop, &mut app, 1);
    assert!(app.wait_until(|app| app.shown("notice-undo-draft")));
    app.click("notice-undo-draft");
    wait_drafts(&desktop, &mut app, 2);
    assert_eq!(drafts(&desktop), before);
    assert!(!app.shown("notice-undo-draft"));

    bring_into_view(&mut app, &button);
    app.click(&button);
    wait_drafts(&desktop, &mut app, 1);
    let token = desktop
        .state
        .borrow()
        .draft_undo_token()
        .expect("undo token");
    desktop.apply(Msg::DraftUndoExpired(token));
    assert!(app.wait_until(|app| !app.shown("notice-undo-draft")));
    assert_eq!(drafts(&desktop), before[1..]);
}

#[test]
fn a_line_outside_the_diff_acknowledges_the_exact_guide_draft() {
    let mut guide = sample_guide();
    guide.guide.stops[0].changes[0].code[0].path = RepoPath::new("src/reference.rs");
    let harness = harness(Some(guide));
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    let (desktop, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    let line = "guide-line:change|uno|0|0:new:1";
    assert!(app.wait_until(|app| app.shown(line)));
    bring_into_view(&mut app, line);
    app.click(line);
    assert!(app.wait_until(|app| app.shown("guide-comment-composer")));
    app.fill("guide-comment-input", "Comentario sobre la referencia");
    bring_into_view(&mut app, "guide-comment-save");
    app.click("guide-comment-save");
    wait_drafts(&desktop, &mut app, 1);
    assert!(matches!(&drafts(&desktop)[0].target, Target::Guide { .. }));
    assert!(app.wait_until(|app| !app.shown("guide-comment-composer")));
}

#[test]
fn replacing_a_line_keeps_unsaved_composer_text_and_refuses_the_draft() {
    use reviu_core::app::state::{Msg, Tab};
    let mut guide = sample_guide();
    let mut harness = harness(Some(guide.clone()));
    let guides = Arc::new(FakeGuides {
        guide: Mutex::new(Some(guide.clone())),
        ..FakeGuides::default()
    });
    harness.guides = Some(guides.clone());
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    let (desktop, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    let line = "guide-line:change|uno|0|0:new:2";
    assert!(app.wait_until(|app| app.shown(line)));
    bring_into_view(&mut app, line);
    app.click(line);
    assert!(app.wait_until(|app| app.shown("guide-comment-composer")));
    app.fill("guide-comment-input", "No perder mi texto");

    guide.source.generated_at = "2026-01-01T00:00:00.001Z".into();
    let reference = &mut guide.guide.stops[0].changes[0].code[0];
    reference.path = RepoPath::new("src/reference.rs");
    reference.start = 2;
    reference.excerpt = "different line".into();
    *guides.guide.lock().unwrap() = Some(guide);
    desktop.apply(Msg::SetTab(Tab::Guide));
    assert!(app.wait_until(|app| app.texts().iter().any(|text| text == "different line")));
    bring_into_view(&mut app, "guide-comment-save");
    app.click("guide-comment-save");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .notice
            .as_ref()
            .is_some_and(|notice| notice.text.contains("La guía ha cambiado"))
    }));
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("No perder mi texto")
    );
    assert!(drafts(&desktop).is_empty());

    // With nothing written, the same line opens on the code it shows now.
    app.fill("guide-comment-input", "");
    bring_into_view(&mut app, line);
    app.click(line);
    app.frames(2);
    app.fill("guide-comment-input", "Sobre la línea nueva");
    bring_into_view(&mut app, "guide-comment-save");
    app.click("guide-comment-save");
    wait_drafts(&desktop, &mut app, 1);
}

enum RemovedGuideAnchor {
    Stop,
    Block,
    Line,
}

#[test]
fn removing_a_guide_stop_unblocks_restart() {
    assert_removed_guide_comment_unblocks_restart(RemovedGuideAnchor::Stop);
}

#[test]
fn removing_a_guide_block_unblocks_restart_even_if_its_stop_survives() {
    assert_removed_guide_comment_unblocks_restart(RemovedGuideAnchor::Block);
}

#[test]
fn removing_guide_code_unblocks_restart_even_if_its_block_survives() {
    assert_removed_guide_comment_unblocks_restart(RemovedGuideAnchor::Line);
}

fn assert_removed_guide_comment_unblocks_restart(removed: RemovedGuideAnchor) {
    use reviu_core::app::state::Tab;
    let mut guide = sample_guide();
    let mut fixture = harness(None);
    let guides = Arc::new(FakeGuides {
        guide: Mutex::new(Some(guide.clone())),
        ..FakeGuides::default()
    });
    fixture.guides = Some(guides.clone());
    let (desktop, app) = open_workspace(&fixture, (1100., 720.));
    let (desktop, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    let line = "guide-line:change|uno|0|0:new:1";
    let block = "guide-block-cambio-uno";
    let (anchor, button) = match removed {
        RemovedGuideAnchor::Line => (line, line),
        _ => (block, "guide-comment-cambio-uno"),
    };
    assert!(app.wait_until(|app| app.find(anchor).is_some()));
    bring_into_view(&mut app, anchor);
    app.hover(anchor);
    app.click(button);
    assert!(app.wait_until(|app| app.shown("guide-comment-composer")));
    app.fill("guide-comment-input", "Borrador a medias");

    desktop.apply(Msg::BuildInstalled {
        build: "build-one".into(),
        bundle: "/Applications/Reviu.app".into(),
        commit: None,
    });
    assert!(app.wait_until(|app| app.shown("update-button")));
    app.click("update-button");
    assert!(app.wait_until(|app| app.shown("update-action")));
    app.click("update-action");
    assert!(!desktop.restarting());

    guide.source.generated_at = "2026-01-01T00:00:00.001Z".into();
    match removed {
        RemovedGuideAnchor::Stop => {
            guide.guide.stops.remove(0);
        }
        RemovedGuideAnchor::Block => guide.guide.stops[0].changes.clear(),
        RemovedGuideAnchor::Line => guide.guide.stops[0].changes[0].code.clear(),
    }
    *guides.guide.lock().unwrap() = Some(guide);
    desktop.apply(Msg::SetTab(Tab::Guide));
    assert!(app.wait_until(|app| {
        app.shown("guide-rail-dos")
            && app.shown("guide-rail-uno") != matches!(removed, RemovedGuideAnchor::Stop)
            && app.find(block).is_some() == matches!(removed, RemovedGuideAnchor::Line)
            && app.find(anchor).is_none()
    }));
    app.click("update-action");
    assert!(desktop.restarting());
}

#[test]
fn unfinished_text_survives_changing_stop_and_tab() {
    let harness = harness(Some(sample_guide()));
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    let (_, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    assert!(app.wait_until(|app| app.find("guide-block-cambio-uno").is_some()));
    bring_into_view(&mut app, "guide-block-cambio-uno");
    app.hover("guide-block-cambio-uno");
    app.click("guide-comment-cambio-uno");
    assert!(app.wait_until(|app| app.shown("guide-comment-composer")));
    app.fill("guide-comment-input", "Borrador a medias");
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("Borrador a medias")
    );

    app.click("guide-rail-dos");
    assert!(
        app.wait_until(
            |app| app.find("guide-stop").is_some() && app.find("guide-block-dos").is_some()
        ),
        "second stop did not open"
    );
    app.click("guide-rail-uno");
    assert!(
        app.wait_until(|app| app.shown("guide-comment-composer")),
        "the unfinished composer did not return to its stop"
    );
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("Borrador a medias")
    );

    app.click("tab-code");
    assert!(app.wait_until(|app| app.find("code-ready").is_some()));
    app.click("tab-guide");
    assert!(
        app.wait_until(|app| app.shown("guide-comment-composer")),
        "the unfinished composer did not survive the tab switch"
    );
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("Borrador a medias")
    );
    bring_into_view(&mut app, "guide-comment-cancel");
    app.click("guide-comment-cancel");
    assert!(app.wait_until(|app| !app.shown("guide-comment-composer")));
    app.hover("guide-block-cambio-uno");
    app.click("guide-comment-cambio-uno");
    assert!(app.wait_until(|app| app.shown("guide-comment-composer")));
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("Borrador a medias")
    );

    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("guide-comment-composer")));
    app.hover("guide-block-cambio-uno");
    app.click("guide-comment-cambio-uno");
    assert!(app.wait_until(|app| app.shown("guide-comment-composer")));
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("Borrador a medias")
    );

    app.fill("guide-comment-input", "");
    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("guide-comment-composer")));
    app.hover("guide-block-cambio-uno");
    app.click("guide-comment-cambio-uno");
    assert!(app.wait_until(|app| app.shown("guide-comment-composer")));
    assert_eq!(
        text_value(&mut app, "guide-comment-input").as_deref(),
        Some("")
    );
    assert_eq!(app.error(), None);
}

#[test]
fn a_stop_names_its_area_and_opens_the_files_it_shows() {
    let harness = harness(Some(sample_guide()));
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    let (desktop, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("guide-stop-files").is_some()),
        "the stop did not list its files: {:?}",
        app.error()
    );
    assert_eq!(super::painted_texts(&app, "guide-stop-area"), ["Área uno"]);
    assert_eq!(super::painted_texts(&app, "guide-stop-files"), ["a.rs"]);
    desktop.apply(Msg::ClickFile {
        file: 1,
        shift: false,
        toggle: false,
    });
    app.click("guide-stop-file-src/a.rs");
    assert!(
        app.wait_until(|_| {
            let state = desktop.state.borrow();
            matches!(state.route, Route::Workspace { tab: Tab::Code, .. })
                && state
                    .open
                    .as_ref()
                    .is_some_and(|open| open.selected.iter().eq([&0]))
        }),
        "the file did not open in Cambios"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn folded_code_opens_below_its_row() {
    let harness = harness(Some(sample_guide()));
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    let (_, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    let fold = "guide-fold-tests-1";
    bring_into_view(&mut app, &format!("{fold}-toggle"));
    assert!(app.find("guide-line:tests|uno||0:old:1").is_none());
    app.click(&format!("{fold}-toggle"));
    assert!(
        app.wait_until(|app| app.find("guide-line:tests|uno||0:old:1").is_some()),
        "the folded code did not open"
    );
    app.frames(16);
    let row = app.bounds(&format!("{fold}-toggle"));
    let line = app.bounds("guide-line:tests|uno||0:old:1");
    assert!(line.y >= row.y + row.height, "{line:?} under {row:?}");
    // A new width only lays the decisions and questions out again.
    app.ui.scene.borrow_mut().resize(2000., 720.);
    app.frames(4);
    assert!(app.find("guide-line:tests|uno||0:old:1").is_some());
    app.ui.scene.borrow_mut().resize(1100., 720.);
    app.frames(4);
    bring_into_view(&mut app, &format!("{fold}-toggle"));
    app.click(&format!("{fold}-toggle"));
    assert!(
        app.wait_until(|app| app.find("guide-line:tests|uno||0:old:1").is_none()),
        "the folded code did not close"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn generating_a_guide_sends_once_and_shows_status_in_place() {
    let mut harness = harness(None);
    let fake = Arc::new(FakeThreads {
        candidates: vec![ThreadInfo {
            id: "t1".into(),
            title: "Hilo ocupado".into(),
            working: true,
            awaiting_user: false,
            url: "https://t3.example/t1".into(),
            updated_at: String::new(),
            here: true,
        }],
        sent: Mutex::new(Vec::new()),
        ..FakeThreads::default()
    });
    harness.threads = Some(fake.clone() as Arc<dyn Threads>);
    let guides = Arc::new(FakeGuides::default());
    harness.guides = Some(guides.clone());
    let (desktop, mut app) = open_workspace(&harness, (1100., 720.));
    app.click("tab-guide");
    assert!(app.wait_until(|app| app.shown("guide-generate")));
    let title = app.bounds("guide-title");
    app.click("guide-generate");
    assert!(app.wait_until(|app| {
        app.texts()
            .iter()
            .any(|text| text == "Pedida a «Hilo ocupado»")
    }));
    assert!(!app.shown("guide-generate"));
    assert_eq!(app.bounds("guide-title").y, title.y);
    assert_eq!(fake.sent.lock().unwrap().len(), 1);

    // What the thread does reaches the page through the guide's own watch.
    let said = |app: &mut TestApp, stops: &[&str], said: &str, heading: &str| {
        *fake.said.lock().unwrap() = Some(said.into());
        *guides.plan.lock().unwrap() = stops.iter().map(|stop| stop.to_string()).collect();
        let watching = desktop.clone();
        app.executor
            .borrow_mut()
            .spawn(async move { watching.watch_guide_once(1).await });
        assert!(app.wait_until(|app| {
            let texts = app.texts();
            [said, heading]
                .iter()
                .chain(stops)
                .all(|wanted| texts.iter().any(|text| text == wanted))
        }));
        assert_eq!(app.bounds("guide-title").y, title.y, "the page jumped");
    };
    said(&mut app, &[], "Leo el cambio", "Preparando la guía");
    said(
        &mut app,
        &["La fecha era otra", "El aviso llega antes"],
        "Escribo el borrador",
        "Escribiendo 2 paradas",
    );
    assert_eq!(app.error(), None);
}

fn wait_for_a_guide(size: (f32, f32)) -> (Arc<FakeThreads>, Rc<Desktop>, TestApp) {
    let mut harness = harness(None);
    let fake = Arc::new(FakeThreads {
        candidates: vec![ThreadInfo {
            id: "t1".into(),
            title: "Hilo ocupado".into(),
            working: true,
            awaiting_user: false,
            url: "https://t3.example/t1".into(),
            updated_at: String::new(),
            here: true,
        }],
        sent: Mutex::new(Vec::new()),
        ..FakeThreads::default()
    });
    harness.threads = Some(fake.clone() as Arc<dyn Threads>);
    harness.guides = Some(Arc::new(FakeGuides::default()));
    let (desktop, mut app) = open_workspace(&harness, size);
    app.click("tab-guide");
    assert!(app.wait_until(|app| app.shown("guide-generate")));
    app.click("guide-generate");
    assert!(app.wait_until(|app| {
        app.texts()
            .iter()
            .any(|text| text == "Pedida a «Hilo ocupado»")
    }));
    (fake, desktop, app)
}

#[test]
fn the_waiting_sheet_keeps_stepping_while_the_thread_talks() {
    let (fake, desktop, mut app) = wait_for_a_guide((1100., 720.));
    let lit = |app: &mut TestApp, title: &str| {
        let node = app.target(&format!("\"{title}\"")).expect("section");
        let scene = app.ui.scene.borrow();
        scene
            .ancestors(node)
            .all(|holder| scene.effects(holder).opacity == 1.)
    };
    assert!(lit(&mut app, "El código"));

    for line in 0..4 {
        let said = format!("Leo el archivo {line}");
        *fake.said.lock().unwrap() = Some(said.clone());
        let watching = desktop.clone();
        app.executor
            .borrow_mut()
            .spawn(async move { watching.watch_guide_once(1).await });
        assert!(app.wait_until(|app| app.texts().contains(&said)));
        app.frames(60);
    }
    assert!(
        !lit(&mut app, "El código"),
        "each line the thread said started the wait for the next section again"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn the_waiting_sheet_repaints_whole_far_from_the_windows_corner() {
    use zgx::scene::Rect;

    // As wide as a window filling a 27-inch display: docs/ZGX-PATTERNS.md.
    let (w, h) = (2560., 1410.);
    let Ok(mut gpu) = zgx_gpu::GpuRenderer::new(w as u32, h as u32) else {
        eprintln!("skipped: no GPU adapter");
        return;
    };
    let (_fake, _desktop, mut app) = wait_for_a_guide((w, h));
    let sheet = app.bounds("guide-art");
    gpu.install_text(&mut app.ui.scene.borrow_mut());
    app.ui.refresh_text_geometry();
    let whole = [Rect::new(0., 0., w, h)];
    {
        let mut scene = app.ui.scene.borrow_mut();
        let _ = scene.flush();
        gpu.render(&scene, &whole).expect("render");
    }

    let mut stepped = false;
    for frame in 0..240 {
        app.frame();
        let mut scene = app.ui.scene.borrow_mut();
        let damage = scene.flush().damage;
        if damage.is_empty() {
            continue;
        }
        gpu.render(&scene, &damage).expect("render");
        let partial = gpu.readback().expect("readback");
        gpu.render(&scene, &whole).expect("render");
        assert!(
            partial == gpu.readback().expect("readback"),
            "frame {frame} repainted {damage:?} unlike a full repaint"
        );
        stepped |= damage.iter().any(|rect| rect.intersection(sheet).is_some());
    }
    assert!(stepped, "the sheet never stepped");
}

#[test]
fn guide_feedback_write_failures_recover_without_sending_the_request_again() {
    use reviu_core::app::state::{Msg, Ports};
    use reviu_core::domain::review::WorkspaceReview;
    use reviu_core::domain::workspace::Repo;
    use reviu_core::ports::ReviewStore;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Default)]
    struct RetryReview {
        offline: AtomicBool,
        stored: Mutex<WorkspaceReview>,
    }

    impl ReviewStore for RetryReview {
        fn load(&self, _: &Repo, _: &str) -> Result<WorkspaceReview, PortError> {
            Ok(self.stored.lock().unwrap().clone())
        }

        fn save(&self, _: &Repo, _: &str, review: &WorkspaceReview) -> Result<(), PortError> {
            if self.offline.load(Ordering::SeqCst) {
                return Err(super::port_err("disk unavailable".into()));
            }
            *self.stored.lock().unwrap() = review.clone();
            Ok(())
        }
    }

    let mut harness = harness(Some(sample_guide()));
    let threads = Arc::new(FakeThreads {
        candidates: vec![ThreadInfo {
            id: "local".into(),
            title: "Local".into(),
            working: true,
            awaiting_user: false,
            url: String::new(),
            updated_at: String::new(),
            here: true,
        }],
        sent: Mutex::new(Vec::new()),
        ..FakeThreads::default()
    });
    harness.threads = Some(threads.clone());
    let reviews = Arc::new(RetryReview::default());
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    desktop.ports.replace(Arc::new(Ports {
        reviews: reviews.clone(),
        ..harness.ports()
    }));
    let (desktop, mut app) = open_guide(desktop, app);

    reviews.offline.store(true, Ordering::SeqCst);
    desktop.apply(Msg::ReadStop {
        id: "uno".into(),
        read: true,
    });
    assert!(app.wait_until(|_| desktop.feedback_write_state().1));
    assert!(rail_item(&desktop, "uno").unwrap().read);
    desktop.apply(Msg::GoHome);
    desktop.apply(Msg::Reload);
    assert!(app.wait_until(|_| !desktop.state.borrow().repo_reload_pending()));
    assert!(
        desktop.state.borrow().workspaces[0]
            .review
            .read_stops
            .contains_key("uno")
    );
    reviews.offline.store(false, Ordering::SeqCst);
    desktop.apply(Msg::Reload);
    assert!(app.wait_until(|_| {
        reviews
            .stored
            .lock()
            .unwrap()
            .read_stops
            .contains_key("uno")
    }));
    assert!(app.wait_until(|_| !desktop.state.borrow().repo_reload_pending()));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("tab-guide")));
    let (desktop, mut app) = open_guide(desktop, app);

    reviews.offline.store(true, Ordering::SeqCst);
    desktop.apply(Msg::RequestGuide);
    assert!(app.wait_until(|_| desktop.feedback_write_state().1));
    assert_eq!(threads.sent.lock().unwrap().len(), 1);
    reviews.offline.store(false, Ordering::SeqCst);
    desktop.apply(Msg::GoHome);
    desktop.apply(Msg::Reload);
    assert!(app.wait_until(|_| reviews.stored.lock().unwrap().guide_request.is_some()));
    assert_eq!(threads.sent.lock().unwrap().len(), 1);
}

#[test]
fn a_stale_guide_says_so_beside_the_tabs_without_moving_the_page() {
    let mut guide = sample_guide();
    guide.source.base = CommitId::new("cccccccccccc3333");
    guide.guide.stops[0].changes.clear();
    guide.guide.stops[0].tests.clear();
    let harness = harness(Some(guide));
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    let (desktop, mut app) = open_guide(desktop, app);
    assert!(
        app.wait_until(|app| app.shown("guide-stale")),
        "the stale row did not show: {:?}",
        app.error()
    );
    let tabs = app.bounds("workspace-tabs");
    let update = app.bounds("guide-update");
    assert!(update.y > tabs.y && update.y + update.height < tabs.y + tabs.height);
    assert!(update.x > app.bounds("guide-stale").x);
    assert_eq!(app.bounds("guide-scroll").y, tabs.y + tabs.height);
    app.click("guide-ignore");
    assert!(app.wait_until(|app| !app.shown("guide-stale")));
    assert!(!app.shown("guide-update"));
    desktop.apply(reviu_core::app::state::Msg::RequestGuide);
    // A request takes its place, however long the name of the thread is.
    assert!(app.wait_until(|app| app.shown("guide-request-status")));
    app.frames(2);
    assert!(!app.shown("guide-stale"));
    let status = app.bounds("guide-request-status");
    assert!(status.y > tabs.y && status.y + status.height < tabs.y + tabs.height);
    assert!(status.x + status.width <= tabs.x + tabs.width);
    assert_eq!(app.error(), None);
}

#[test]
fn the_rail_opens_over_the_guide_for_the_pointer_and_the_keyboard() {
    const CLOSED: f32 = 40.;
    const OPEN: f32 = 336.;
    let harness = harness(Some(sample_guide()));
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    let (desktop, mut app) = open_guide(desktop, app);
    let width_is = |app: &mut TestApp, width: f32| {
        app.wait_until(|app| (app.bounds("guide-rail-panel").width - width).abs() < 0.5)
    };
    let content = app.bounds("guide-scroll");
    assert!(width_is(&mut app, CLOSED));

    app.hover("guide-rail-uno");
    assert!(
        width_is(&mut app, OPEN),
        "the pointer did not open the rail"
    );
    assert_eq!(app.bounds("guide-scroll"), content, "the guide moved");

    app.click("guide-rail-uno");
    assert!(app.wait_until(|_| rail_item(&desktop, "uno").is_some_and(|item| item.current)));
    app.hover("guide-scroll");
    assert!(
        width_is(&mut app, CLOSED),
        "the rail stayed open after a click"
    );

    app.keys("Tab");
    assert!(
        width_is(&mut app, OPEN),
        "the keyboard did not open the rail"
    );
    app.keys("Enter");
    assert!(
        app.wait_until(|_| rail_item(&desktop, "dos").is_some_and(|item| item.current)),
        "the focus did not stay on the row after the clicked one"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn a_pinned_rail_takes_its_own_room_and_gives_it_back() {
    const STRIP: f32 = 45.;
    const PINNED: f32 = 341.;
    let harness = harness(Some(sample_guide()));
    let (desktop, app) = open_workspace(&harness, (1400., 720.));
    let (desktop, mut app) = open_guide(desktop, app);
    let rail_is = |app: &mut TestApp, width: f32| {
        app.wait_until(|app| (app.bounds("guide-rail").width - width).abs() < 0.5)
    };
    let guide = app.bounds("guide-scroll");
    assert!(rail_is(&mut app, STRIP));

    app.hover("guide-rail-uno");
    app.click("guide-rail-pin");
    app.hover("guide-scroll");
    assert!(
        rail_is(&mut app, PINNED),
        "the rail did not take its own room"
    );
    assert!(desktop.state.borrow().settings.guide_rail_open);
    app.frames(30);
    assert!((app.bounds("guide-rail-panel").width - 336.).abs() < 0.5);
    assert!((app.bounds("guide-scroll").x - guide.x - (PINNED - STRIP)).abs() < 0.5);

    // Without room for both, the guide keeps it and the choice is kept for later.
    app.ui.scene.borrow_mut().resize(1000., 720.);
    assert!(rail_is(&mut app, STRIP), "the rail squeezed the guide");
    assert!(!app.shown("guide-rail-pin"));
    app.ui.scene.borrow_mut().resize(1400., 720.);
    assert!(rail_is(&mut app, PINNED));

    app.click("guide-rail-pin");
    assert!(rail_is(&mut app, STRIP), "the rail stayed pinned");
    assert!(!desktop.state.borrow().settings.guide_rail_open);
    assert!(app.wait_until(|app| app.bounds("guide-scroll") == guide));
    assert_eq!(app.error(), None);
}

#[test]
fn comment_buttons_share_one_column_at_the_right_of_every_section() {
    let harness = harness(Some(sample_guide()));
    let (desktop, app) = open_workspace(&harness, (1600., 900.));
    let (_, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    assert!(app.wait_until(|app| app.find("guide-comment-cambio-uno").is_some()));
    app.frames(2);
    let content = app.bounds("guide-content");
    let column = app.bounds("guide-comment-uno").x;
    for id in [
        "guide-comment-uno/visual",
        "guide-comment-uno/context",
        "guide-comment-cambio-uno",
        "guide-comment-pregunta-uno",
    ] {
        assert_eq!(app.bounds(id).x, column, "{id}");
    }
    let button = app.bounds("guide-comment-uno");
    let code = app.bounds("guide-code-change|uno|0|0");
    assert!(button.x >= code.x + code.width, "{button:?} over {code:?}");
    assert!(button.x + button.width <= content.x + content.width);
}

#[test]
fn decisions_and_questions_share_the_width_only_when_both_fit() {
    for (width, beside) in [(1600., true), (1100., false)] {
        let harness = harness(Some(sample_guide()));
        let (desktop, app) = open_workspace(&harness, (width, 900.));
        let (_, mut app) = open_guide(desktop, app);
        app.click("guide-rail-uno");
        assert!(app.wait_until(|app| app.find("guide-block-pregunta-uno").is_some()));
        app.frames(2);
        let decision = app.bounds("guide-block-decision-uno");
        let question = app.bounds("guide-block-pregunta-uno");
        if beside {
            assert_eq!(decision.y, question.y);
            assert!(question.x > decision.x + decision.width);
        } else {
            assert_eq!(decision.x, question.x);
            assert!(question.y > decision.y + decision.height);
        }
    }
}

#[test]
fn the_files_table_shortens_a_large_change_count() {
    let mut harness = harness(Some(sample_guide()));
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(|_, _| {
        let mut diff = super::code_diff();
        let mut patch = String::from(
            "diff --git a/src/big.rs b/src/big.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/big.rs\n@@ -0,0 +1,12345 @@\n",
        );
        for line in 0..12_345 {
            patch.push_str(&format!("+line {line}\n"));
        }
        diff.files
            .extend(reviu_core::domain::diff::parse_git_patch(&patch).expect("patch parses"));
        Ok(diff)
    });
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    let (desktop, mut app) = open_guide(desktop, app);
    app.click("guide-rail-files");
    assert!(
        app.wait_until(|_| rail_item(&desktop, "files").is_some_and(|item| item.current)),
        "files position did not open"
    );
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("guide-files-table").is_some()),
        "other files did not render: {:?}",
        app.error()
    );
    let texts = super::painted_texts(&app, "guide-files-table");
    assert!(texts.iter().any(|text| text == "+12.3k"), "{texts:?}");
    assert!(!texts.iter().any(|text| text == "+12345"), "{texts:?}");
    assert_eq!(app.error(), None);
}

#[test]
fn unified_code_shows_what_was_there_before_what_replaces_it() {
    let mut harness = harness(Some(sample_guide()));
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(|_, _| {
        let mut diff = super::code_diff();
        diff.files = reviu_core::domain::diff::parse_git_patch(
            "diff --git a/src/a.rs b/src/a.rs\n\
             --- a/src/a.rs\n\
             +++ b/src/a.rs\n\
             @@ -1,3 +1,3 @@\n ctx\n-old one\n-old two\n+new one\n+new two\n",
        )
        .expect("patch parses");
        Ok(diff)
    });
    let (desktop, app) = open_workspace(&harness, (760., 900.));
    let (_, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    let lines = ["old:2", "old:3", "new:2", "new:3"]
        .map(|line| format!("guide-line:change|uno|0|0:{line}"));
    assert!(app.wait_until(|app| app.find(&lines[3]).is_some()));
    app.frames(2);
    let tops = lines.map(|id| app.bounds(&id).y);
    assert!(tops.is_sorted(), "{tops:?}");
}

fn harness_changing_a_line(old: String, new: String) -> Harness {
    let mut harness = harness(Some(sample_guide()));
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(move |_, _| {
        let mut diff = super::code_diff();
        diff.files = reviu_core::domain::diff::parse_git_patch(&format!(
            "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n\
             @@ -1,3 +1,3 @@\n ctx\n-{old}\n+{new}\n end\n"
        ))
        .expect("patch parses");
        Ok(diff)
    });
    harness
}

#[test]
fn a_code_block_is_as_wide_as_its_longest_line_and_ends_with_its_last() {
    let last = "guide-line:change|uno|0|0:new:3";
    for columns in [10, 120, 400] {
        let harness = harness_changing_a_line("o".repeat(columns), "n".repeat(columns));
        let (desktop, app) = open_workspace(&harness, (1400., 900.));
        let (_desktop, mut app) = open_guide(desktop, app);
        app.click("guide-rail-uno");
        assert!(app.wait_until(|app| app.find(last).is_some()));
        app.frames(2);
        let block = app.bounds("guide-code-change|uno|0|0");
        let page = app.bounds("guide-block-cambio-uno").width;
        let end = app.bounds(last);
        let changed = app.bounds("guide-line:change|uno|0|0:new:2");
        let lines = (end.y - changed.y) / changed.height;
        match columns {
            10 => assert_eq!((block.width, lines), (720., 1.), "the prose's measure"),
            120 => assert!(
                block.width < page && lines == 1.,
                "{block:?} in {page}, {lines}"
            ),
            _ => assert!(
                block.width == page && lines > 1.,
                "{block:?} in {page}, {lines}"
            ),
        }
        assert_eq!(block.y + block.height, end.y + end.height, "{columns}");
        assert_eq!(app.error(), None);
    }
}

#[test]
fn guide_code_wrapped_lines_continue_at_their_indentation() {
    let old = format!("    let value = {};", "a".repeat(160));
    let new = format!("    let value = {};", "c".repeat(160));
    let harness = harness_changing_a_line(old, new);
    let (desktop, app) = open_workspace(&harness, (1100., 900.));
    let (_desktop, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    let last = "guide-line:change|uno|0|0:new:3";
    assert!(app.wait_until(|app| app.find(last).is_some()));
    app.frames(8);
    let bounds_of = |app: &mut TestApp, needle: &str| {
        let scene = app.ui.scene.borrow();
        let mut stack = vec![scene.root()];
        let mut found = Vec::new();
        while let Some(node) = stack.pop() {
            match scene.kind(node) {
                NodeKind::Text { text, .. } if text.contains(needle) => {
                    found.push(scene.bounds(node));
                }
                NodeKind::RichText { text } if text.text().contains(needle) => {
                    found.push(scene.bounds(node));
                }
                _ => {}
            }
            stack.extend(scene.children(node).iter().copied());
        }
        drop(scene);
        assert!(!found.is_empty(), "{needle}: {found:?}");
        found
    };
    let indented = bounds_of(&mut app, "let value");
    let context = bounds_of(&mut app, "ctx");
    let left = |rects: &[zgx::scene::Rect]| {
        rects
            .iter()
            .map(|rect| rect.x)
            .fold(f32::INFINITY, f32::min)
    };
    assert!(
        left(&indented) > left(&context) + 4.,
        "guide wrapped line has no hanging indent: {indented:?} vs {context:?}"
    );
    assert!(
        indented.iter().all(|rect| rect.height > 25.),
        "{indented:?}"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn code_sits_side_by_side_only_where_its_lines_fit_each_half() {
    let harness = harness_changing_a_line("o".repeat(100), "n".repeat(100));
    let (desktop, app) = open_workspace(&harness, (1300., 900.));
    let (_desktop, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    let [before, after] =
        ["old:2", "new:2"].map(|line| format!("guide-line:change|uno|0|0:{line}"));
    assert!(app.wait_until(|app| app.find(&after).is_some()));
    app.frames(2);
    let line = app.bounds("guide-line:change|uno|0|0:new:1").height;
    let block = app.bounds("guide-code-change|uno|0|0").width;
    assert!(block >= 760., "wide enough for the old rule: {block}");
    assert_eq!(app.bounds(&after).y, app.bounds(&before).y + line);

    app.ui.scene.borrow_mut().resize(2400., 900.);
    assert!(app.wait_until(|app| {
        app.find(&after).is_some() && app.bounds(&after).y == app.bounds(&before).y
    }));
    let next = app.bounds("guide-line:change|uno|0|0:new:3").y;
    assert_eq!(next, app.bounds(&after).y + line, "a half wrapped its line");
    assert_eq!(app.error(), None);
}

#[test]
fn guide_code_follows_the_choice_to_wrap() {
    let long = "x".repeat(400);
    let mut harness = harness(Some(sample_guide()));
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(move |_, _| {
        let mut diff = super::code_diff();
        diff.files = reviu_core::domain::diff::parse_git_patch(&format!(
            "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n\
             @@ -1,2 +1,3 @@\n ctx\n-old\n+{long}\n+short\n"
        ))
        .expect("patch parses");
        Ok(diff)
    });
    let (desktop, app) = open_workspace(&harness, (1100., 900.));
    let (_desktop, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    let [first, next] = ["new:2", "new:3"].map(|line| format!("guide-line:change|uno|0|0:{line}"));
    assert!(app.wait_until(|app| app.find(&next).is_some()));
    let step = |app: &mut TestApp| app.bounds(&next).y - app.bounds(&first).y;
    app.frames(2);
    let line = app.bounds(&first).height;
    assert!(step(&mut app) > 2. * line);
    app.click("view-wrap");
    app.frames(3);
    assert_eq!(step(&mut app), line);
    assert_eq!(app.error(), None);
}

#[test]
fn narrow_guide_stays_inside_the_scroll_without_horizontal_overflow() {
    let harness = harness(Some(sample_guide()));
    let (desktop, app) = open_workspace(&harness, (760., 500.));
    let (_, mut app) = open_guide(desktop, app);
    assert_eq!(app.bounds("guide-rail").width, 45.);
    app.click("guide-rail-uno");
    assert!(app.wait_until(|app| app.find("guide-stop").is_some()));
    app.frames(2);
    let scroll = app.bounds("guide-scroll");
    let content = app.bounds("guide-content");
    assert!(content.x >= scroll.x - 0.5, "{content:?} vs {scroll:?}");
    assert!(
        content.x + content.width <= scroll.x + scroll.width + 0.5,
        "{content:?} vs {scroll:?}"
    );
    let scroll_node = app.find("guide-scroll").expect("guide scroll");
    let scene = app.ui.scene.borrow();
    let mut stack = vec![scroll_node];
    while let Some(node) = stack.pop() {
        if scene.layout_visible(node) {
            let bounds = scene.bounds(node);
            if bounds.width > 0.5 {
                assert!(
                    bounds.x + bounds.width <= scroll.x + scroll.width + 1.,
                    "node {node:?} overflows horizontally: {bounds:?} vs {scroll:?}"
                );
            }
        }
        stack.extend_from_slice(scene.children(node));
    }
    assert_eq!(app.error(), None);
}

#[test]
fn figure_nodes_and_number_columns_keep_their_bounds() {
    let harness = harness(Some(sample_guide()));
    let (desktop, app) = open_workspace(&harness, (1100., 720.));
    let (_, mut app) = open_guide(desktop, app);
    app.click("guide-rail-uno");
    assert!(app.wait_until(|app| app.find("guide-block-uno/visual").is_some()));
    let block = app.bounds("guide-block-uno/visual");
    let figure = app.bounds("guide-visual");
    assert!(figure.x >= block.x - 0.5 && figure.y >= block.y - 0.5);
    assert!(
        figure.x + figure.width <= block.x + block.width + 0.5
            && figure.y + figure.height <= block.y + block.height + 0.5,
        "figure {figure:?} is outside its block {block:?}"
    );

    bring_into_view(&mut app, "guide-line:change|uno|0|0:new:2");
    let line_ids = [
        "guide-line:change|uno|0|0:new:1",
        "guide-line:change|uno|0|0:old:2",
        "guide-line:change|uno|0|0:new:2",
        "guide-line:change|uno|0|0:new:3",
    ];
    let mut nodes = Vec::new();
    for id in line_ids {
        nodes.push(app.find(id).unwrap());
    }
    let scene = app.ui.scene.borrow();
    let mut edges = Vec::new();
    for node in nodes {
        let bounds = scene.bounds(node);
        edges.push((bounds.x, bounds.x + bounds.width));
    }
    drop(scene);
    for (x, edge) in &edges {
        assert!(
            (*x - edges[0].0).abs() < 0.01,
            "number columns misaligned: {edges:?}"
        );
        assert!(
            (*edge - edges[0].1).abs() < 0.01,
            "number columns misaligned: {edges:?}"
        );
    }
    assert_eq!(app.error(), None);
}
