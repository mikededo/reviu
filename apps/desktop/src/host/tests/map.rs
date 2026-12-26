use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use reviu_core::app::state::Msg;
use reviu_core::domain::workspace::RepoPath;
use zgx::input::{InputEvent, PointerButton};
use zgx_script::testing::TestApp;
use zgx_script::{Code, MemoryFiles, ScriptFiles, ScriptHost, Value};

use super::{Harness, harness, mount_shell_at};

struct MapApp {
    _fixture: Harness,
    desktop: Rc<super::super::Desktop>,
    app: TestApp,
    draws: Rc<Cell<usize>>,
    corrections: Rc<Cell<usize>>,
}

impl MapApp {
    fn tall(files: usize) -> Self {
        let mut fixture = harness();
        let diff = super::tall_diff("a", files);
        Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
            Box::new(move |_, _| Ok(diff.clone()));
        let draws = Rc::new(Cell::new(0));
        let counter = Rc::clone(&draws);
        let corrections = Rc::new(Cell::new(0));
        let corrections_counter = Rc::clone(&corrections);
        let (desktop, mut app) = super::mount_shell_with_host(
            fixture.ports(),
            Some((1100., 720.)),
            move |runtime| {
                let source = include_str!("../../../ui/code/map.luau").replacen(
                    "draw = function(c: Canvas, w: number, h: number)",
                    "draw = function(c: Canvas, w: number, h: number) ui.call_sync('test.map_draw')",
                    1,
                );
                let diff_source = include_str!("../../../ui/code/diff.luau").replace(
                    "for entry in built_rows do\n\t\t\t\t\tif entry.index:peek() == row then",
                    "ui.call_sync('test.map_correct')\nfor entry in built_rows do\n\t\t\t\t\tif entry.index:peek() == row then",
                );
                let files = MemoryFiles::new_at(
                    crate::UI.root,
                    crate::UI.files.iter().map(|file| {
                        let bytes = match file.path {
                            "code/map.luau" => source.as_bytes(),
                            "code/diff.luau" => diff_source.as_bytes(),
                            _ => file.bytes,
                        };
                        (file.path.to_owned(), bytes.to_vec())
                    }),
                );
                let host = ScriptHost::from_files(
                    runtime,
                    ScriptFiles::Memory(Arc::new(files)),
                    "app.luau",
                    Code::VerifiedBytecode,
                );
                host.function("test.map_draw", move |_| {
                    counter.set(counter.get() + 1);
                    Value::Nil
                });
                host.function("test.map_correct", move |_| {
                    corrections_counter.set(corrections_counter.get() + 1);
                    Value::Nil
                });
                host
            },
        );
        app.ui.scene.borrow_mut().resize(1100., 720.);
        assert!(app.wait_until(|app| app.shown("workspace-a")));
        app.click("workspace-a");
        let mut fixture = Self {
            _fixture: fixture,
            desktop,
            app,
            draws,
            corrections,
        };
        fixture.settle();
        assert!(fixture.app.shown("diff-map"), "{}", fixture.app.tree());
        fixture
    }

    fn settle(&mut self) {
        assert!(self.app.wait_until(|app| {
            app.shown("diff-list")
                && self.desktop.reads_pending.load(Ordering::SeqCst) == 0
                && self.desktop.results.lock().items.is_empty()
        }));
        self.app.frames(2);
        assert_eq!(self.app.error(), None);
    }

    fn counts(&self) -> (u64, u64, usize, usize, usize) {
        (
            self.desktop.model.version(),
            self.desktop.diff_map.version(),
            self.draws.get(),
            reviu_core::app::diff_map::map_builds(&self.desktop.state.borrow()),
            self.desktop.map_encodes.get(),
        )
    }
}

fn assert_line_below_header(app: &mut TestApp, text: &str) {
    let line = app.bounds(&format!(r#"#diff-list >> "{text}""#));
    let list = app.bounds("diff-list");
    let header = app.bounds("diff-sticky");
    assert!(
        line.height > 0. && line.y >= list.y + header.height - 0.5,
        "{text}: line {line:?}, list {list:?}, header {header:?}"
    );
}

fn click_at(app: &mut TestApp, x: f32, y: f32) {
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    app.settle();
}

#[test]
fn a_click_on_the_map_lands_on_the_right_row_in_unified_and_split() {
    for layout in ["view-unified", "view-split"] {
        let MapApp {
            desktop,
            mut app,
            corrections,
            ..
        } = MapApp::tall(60);
        app.click(layout);
        assert!(
            app.wait_until(|app| app.shown("diff-map")),
            "{layout}: map did not show: {}",
            app.tree()
        );
        let rows = desktop
            .state
            .borrow()
            .open
            .as_ref()
            .expect("open")
            .rows
            .rows
            .len();
        let fraction = 131.5 / rows as f32;
        let bounds = app.bounds("diff-map");
        let x = bounds.x + bounds.width / 2.;
        let y = bounds.y + bounds.height * fraction;
        click_at(&mut app, x, y);
        let expected_row = ((fraction * rows as f32).floor() as usize).min(rows - 1);
        let expected_file = format!("f{:02}.rs", expected_row / 3);
        assert!(
            app.wait_until(|app| app.text("diff-sticky") == expected_file),
            "{layout}: sticky was {:?}, expected {expected_file}, corrections {}",
            app.text("diff-sticky"),
            corrections.get()
        );
        assert_line_below_header(&mut app, "a43");
        assert_eq!(app.error(), None);
    }
}

#[test]
fn a_jump_the_end_cuts_short_pins_the_file_really_at_the_top() {
    let MapApp { mut app, .. } = MapApp::tall(60);
    let bounds = app.bounds("diff-map");
    let x = bounds.x + bounds.width / 2.;
    click_at(&mut app, x, bounds.y + bounds.height - 1.);
    let landed = app.text("diff-sticky");
    app.scroll("diff-list", -400.);
    app.settle();
    app.scroll("diff-list", 20_000.);
    app.settle();
    assert_ne!(landed, "f59.rs", "the last file is far below the top");
    assert_eq!(landed, app.text("diff-sticky"));
    assert_eq!(app.error(), None);
}

#[test]
fn the_map_is_absent_when_everything_fits_or_the_pane_is_narrow() {
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(|_, _| Ok(super::code_diff()));
    let (_desktop, mut app) = mount_shell_at(&fixture, Some((1100., 720.)));
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    app.frames(4);
    assert!(app.find("diff-map").is_none(), "a short diff needs no map");
    assert_eq!(app.bounds("diff-map-lane").width, 12.);

    let mut fixture = harness();
    let diff = super::tall_diff("a", 60);
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let (_desktop, mut app) = mount_shell_at(&fixture, Some((620., 600.)));
    app.ui.scene.borrow_mut().resize(620., 600.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    app.frames(4);
    assert!(
        app.find("diff-map").is_none(),
        "a narrow diff pane has no room for the map"
    );
    assert!(app.find("diff-map-lane").is_none());
}

#[test]
fn wheeling_the_lane_moves_only_the_thumb_and_tracks_resizes_and_the_end() {
    let mut fixture = MapApp::tall(60);
    let initial = fixture.counts();
    assert!(initial.2 > 0, "the instrumented canvas drew its marks");
    let before = fixture.app.bounds("diff-map-visible");
    fixture.app.scroll("diff-map", 410.);
    fixture.settle();
    let after = fixture.app.bounds("diff-map-visible");
    assert!(after.y > before.y, "{before:?} -> {after:?}");
    assert_eq!(
        fixture.counts(),
        initial,
        "scrolling publishes and draws nothing"
    );

    fixture.app.scroll("diff-map", 20_000.);
    fixture.settle();
    let thumb = fixture.app.bounds("diff-map-visible");
    let lane = fixture.app.bounds("diff-map");
    assert!(
        (lane.y + lane.height - thumb.y - thumb.height).abs() <= 1.,
        "lane {lane:?}, thumb {thumb:?}, pinned {}",
        fixture.app.text("diff-sticky")
    );
    assert_eq!(fixture.counts(), initial);

    fixture.app.ui.scene.borrow_mut().resize(1100., 480.);
    fixture.settle();
    let resized = fixture.app.bounds("diff-map-visible");
    assert!(resized.height < thumb.height, "{thumb:?} -> {resized:?}");
    assert_eq!(fixture.counts().1, initial.1);
}

#[test]
fn draft_body_and_review_status_do_not_publish_or_redraw_marks() {
    let mut fixture = MapApp::tall(60);
    let initial = fixture.counts();
    let (base, head) = {
        let state = fixture.desktop.state.borrow();
        let range = &state.open.as_ref().unwrap().diff.ready().unwrap().range;
        (range.base.clone(), range.head.clone())
    };
    fixture.desktop.apply(Msg::AddFileDraft {
        id: "map-note".into(),
        workspace: "a".into(),
        base,
        head,
        path: RepoPath::new("f00.rs"),
        body: "An invented comment".into(),
    });
    fixture.settle();
    let added = fixture.counts();
    assert!(
        added.1 > initial.1 && added.2 > initial.2 && added.3 > initial.3 && added.4 > initial.4,
        "a new mark publishes and draws"
    );
    fixture.desktop.apply(Msg::EditDraft {
        workspace: "a".into(),
        id: "map-note".into(),
        body: "A changed body".into(),
    });
    fixture.settle();
    let edited = fixture.counts();
    assert!(edited.0 > added.0, "the changed comment reaches the UI");
    assert_eq!(
        (edited.1, edited.2, edited.3, edited.4),
        (added.1, added.2, added.3, added.4)
    );

    fixture.desktop.apply(Msg::SetReviewed {
        workspace: "a".into(),
        reviewed: true,
    });
    fixture.settle();
    let reviewed = fixture.counts();
    assert!(reviewed.0 > edited.0, "review status reaches the UI");
    assert_eq!(
        (reviewed.1, reviewed.2, reviewed.3, reviewed.4),
        (edited.1, edited.2, edited.3, edited.4)
    );
}

#[test]
fn dragging_on_the_map_scrubs_to_the_release_row() {
    let mut fixture = MapApp::tall(60);
    let initial = fixture.counts();
    let app = &mut fixture.app;
    let rows = fixture
        .desktop
        .state
        .borrow()
        .open
        .as_ref()
        .expect("open")
        .rows
        .rows
        .len();
    let bounds = app.bounds("diff-map");
    let x = bounds.x + bounds.width / 2.;
    let start = (x, bounds.y + bounds.height * 0.2);
    let fraction = 148.5 / rows as f32;
    let finish = (x, bounds.y + bounds.height * fraction);
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerMove {
        x: start.0,
        y: start.1,
    });
    app.ui.dispatch(InputEvent::PointerDown {
        x: start.0,
        y: start.1,
        button,
    });
    let mid_y = bounds.y + bounds.height * (91.5 / rows as f32);
    app.ui.dispatch(InputEvent::PointerMove { x, y: mid_y });
    app.frames(2);
    assert_line_below_header(app, "a30");
    app.ui.dispatch(InputEvent::PointerUp {
        x: finish.0,
        y: finish.1,
        button,
    });
    app.settle();
    let expected_row = ((fraction * rows as f32).floor() as usize).min(rows - 1);
    let expected_file = format!("f{:02}.rs", expected_row / 3);
    assert!(
        app.wait_until(|app| app.text("diff-sticky") == expected_file),
        "sticky was {:?}, expected {expected_file}",
        app.text("diff-sticky")
    );
    assert_line_below_header(app, "a49");
    fixture.settle();
    assert_eq!(
        fixture.counts(),
        initial,
        "scrubbing builds, encodes, publishes and draws nothing"
    );
}

#[test]
fn background_rows_replace_map_marks_even_during_a_scrub() {
    use reviu_core::app::diff_map::diff_map;

    let mut fixture = MapApp::tall(60);
    let initial = fixture.counts();
    let track = fixture.app.bounds("diff-map");
    let x = track.x + track.width / 2.;
    let start = track.y + track.height * 0.2;
    let button = PointerButton::Primary;
    fixture
        .app
        .ui
        .dispatch(InputEvent::PointerMove { x, y: start });
    fixture.app.ui.dispatch(InputEvent::PointerDown {
        x,
        y: start,
        button,
    });
    fixture
        .app
        .ui
        .dispatch(InputEvent::PointerMove { x, y: start + 40. });
    fixture.app.frames(2);

    let mut next = super::tall_diff("refresh", 45);
    let deleted = "diff --git a/f00.rs b/f00.rs\ndeleted file mode 100644\n--- a/f00.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-removed\n";
    next.files[0] = reviu_core::domain::diff::parse_git_patch(deleted)
        .unwrap()
        .remove(0);
    let request = fixture
        .desktop
        .state
        .borrow()
        .open
        .as_ref()
        .unwrap()
        .request;
    assert!(fixture.desktop.apply_background(Msg::DiffLoaded {
        request,
        result: Ok(next)
    }));
    {
        let state = fixture.desktop.state.borrow();
        let map = diff_map(&state).unwrap();
        assert_eq!(map.rows, 135);
        assert!(map.buckets[2].removed);
        assert!(!map.buckets[2].added);
        assert!(map.buckets[5].added);
    }
    let published = fixture.desktop.diff_map.get();
    assert_eq!(published.field("rows"), Some(&Value::Num(135.)));
    assert!(fixture.counts().1 > initial.1);

    let track = fixture.app.bounds("diff-map");
    let y = track.y + track.height * (91.5 / 135.);
    fixture
        .app
        .ui
        .dispatch(InputEvent::PointerUp { x, y, button });
    fixture.settle();
    assert_line_below_header(&mut fixture.app, "refresh30");
}

#[test]
fn a_replaced_list_does_not_get_an_old_clicks_header_correction() {
    let mut fixture = MapApp::tall(60);
    let bounds = fixture.app.bounds("diff-map");
    let x = bounds.x + bounds.width / 2.;
    let y = bounds.y + bounds.height * (91.5 / 180.);
    click_at(&mut fixture.app, x, y);
    fixture.settle();
    let before = fixture.corrections.get();
    assert!(before > 0, "a click on unchanged rows corrects its landing");

    let button = PointerButton::Primary;
    fixture
        .app
        .ui
        .dispatch(InputEvent::PointerDown { x, y, button });
    fixture
        .app
        .ui
        .dispatch(InputEvent::PointerUp { x, y, button });
    let request = fixture
        .desktop
        .state
        .borrow()
        .open
        .as_ref()
        .unwrap()
        .request;
    assert!(fixture.desktop.apply_background(Msg::DiffLoaded {
        request,
        result: Ok(super::tall_diff("new", 60)),
    }));
    fixture.settle();
    assert_eq!(fixture.corrections.get(), before);
}

#[test]
fn the_map_does_not_hide_code_or_a_move_label() {
    let moved = [
        "fn moved_one() {}",
        "fn moved_two() {}",
        "fn moved_three() {}",
    ];
    let mut patch = String::from(
        "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,4 +1,1 @@\n ctx\n-fn moved_one() {}\n-fn moved_two() {}\n-fn moved_three() {}\n",
    );
    patch.push_str(
        "diff --git a/src/b.rs b/src/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/b.rs\n@@ -0,0 +1,104 @@\n",
    );
    for line in moved {
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    let long_line = format!("let long_value = {};", "x".repeat(240));
    for index in 1..=100 {
        patch.push_str(&format!("+let filler_{index} = {index};\n"));
        if index == 1 {
            patch.push_str(&format!("+{long_line}\n"));
        }
    }
    let diff = reviu_core::domain::diff::Diff {
        range: reviu_core::domain::workspace::DiffRange {
            base: reviu_core::domain::workspace::CommitId::new("aaaaaaaaaaaa1111"),
            head: reviu_core::domain::workspace::CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: reviu_core::domain::diff::parse_git_patch(&patch).expect("fixture patch parses"),
    };
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let (_desktop, mut app) = mount_shell_at(&fixture, Some((1500., 720.)));
    app.ui.scene.borrow_mut().resize(1500., 720.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    let label = r#"#diff-list >> role:button "Movido a src/b.rs:L1""#;
    assert!(
        app.wait_until(|app| app.shown("diff-map") && app.shown(label)),
        "{}",
        app.tree()
    );
    let lane = app.bounds("diff-map-lane");
    let map = app.bounds("diff-map");
    assert!(map.y >= lane.y + 7.);
    assert!(map.y + map.height <= lane.y + lane.height - 7.);
    let pane = app.bounds("diff-reading-pane");
    let list = app.bounds("diff-list");
    assert_eq!(map.x, list.x + list.width);
    assert_eq!(map.x + map.width, pane.x + pane.width);
    assert_eq!(app.bounds("diff-sticky").width, list.width);
    let marks = app.bounds("diff-map-marks");
    assert_eq!(marks, map, "the canvas cannot paint outside the lane");
    let thumb = app.bounds("diff-map-visible");
    assert_eq!(thumb.x, map.x);
    assert_eq!(thumb.width, map.width);
    let move_label = app.bounds(label);
    assert!(
        move_label.x + move_label.width <= map.x - 0.5,
        "move label {move_label:?} runs under map {map:?}"
    );
    let code_selector = format!(r#"#diff-list >> "{}""#, "let filler_1 = 1;");
    let code = app.bounds(&code_selector);
    assert!(
        code.x + code.width <= map.x - 0.5,
        "code {code:?} runs under map {map:?}"
    );

    app.click("view-split");
    app.click("view-wrap");
    assert!(app.wait_until(|app| app.shown("diff-map")));
    let list = app.bounds("diff-list");
    let lane = app.bounds("diff-map-lane");
    assert_eq!(lane.x, list.x + list.width);
    assert_eq!(
        lane.x + lane.width,
        app.bounds("diff-reading-pane").x + app.bounds("diff-reading-pane").width
    );
    let long = format!(r#"#diff-list >> "{long_line}""#);
    let before = app.bounds(&long);
    app.ui.dispatch(InputEvent::Scroll {
        x: list.x + list.width - 30.,
        y: before.y + before.height / 2.,
        delta_x: 100.,
        delta_y: 0.,
    });
    app.frames(2);
    assert!(
        app.bounds(&long).x < before.x,
        "the unwrapped split line did not pan"
    );
    assert_eq!(app.bounds("diff-map-lane"), lane);
    assert_eq!(app.bounds("diff-list"), list);

    app.click("comments-toggle");
    assert!(app.wait_until(|app| app.shown("comments-panel")));
    app.frames(20);
    assert_eq!(app.bounds("diff-map-lane"), lane);
    assert_eq!(app.bounds("diff-list"), list);
    assert_eq!(app.error(), None);
}
