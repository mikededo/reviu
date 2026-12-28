use std::sync::Weak;

use reviu_core::app::diff_rows::Row;
use reviu_core::app::state::names::Message;
use reviu_core::app::state::{Comparison, DiffLayout};
use reviu_core::domain::diff::{Line, LineKind};
use reviu_core::domain::names::{
    Certainty, MAX_NAME_SITES, NameAsk, NameEnd, NameEvent, NameHeading, NameQuery, NameSite,
};
use reviu_core::domain::review::Side;
use reviu_core::ports::{SourceFile, SourceReader, SourceTree};
use zgx::input::{InputEvent, Key, Modifiers, PointerButton, set_held_modifiers};

use super::super::names::{Batches, CURSOR_SCAN_LINES, PaintedText};
use super::*;

const WINDOW: (f32, f32) = (1100., 720.);
const CODE_LEFT: usize = 490;
const CODE_TOP: usize = 100;
const CODE_BOTTOM: usize = 300;

fn points_on(app: &TestApp, name: &str) -> usize {
    let scene = app.ui.scene.borrow();
    let mut found = 0;
    for y in (CODE_TOP..CODE_BOTTOM).step_by(6) {
        for x in (CODE_LEFT..WINDOW.0 as usize).step_by(5) {
            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
            let Some(painted) = PaintedText::under(&scene, x, y) else {
                continue;
            };
            let Some(at) = painted.text.find(name) else {
                continue;
            };
            let range = at..at + name.len();
            let inside = painted.boxes(&scene, range.clone()).iter().any(|area| {
                (area.x..area.x + area.width).contains(&x)
                    && (area.y..area.y + area.height).contains(&y)
            });
            let hit = painted
                .offset_at(&scene, x, y)
                .is_some_and(|offset| range.contains(&offset));
            assert_eq!(inside, hit, "{name} at {x},{y}");
            found += usize::from(hit);
        }
    }
    found
}

fn painted_names_are_under_the_pointer(layout: DiffLayout, wrap: bool) {
    // The headless estimate wraps between any two characters: only the real
    // shaper gives a wrapped row the height its text takes.
    let Ok(gpu) = zgx_gpu::GpuRenderer::new(WINDOW.0 as u32, WINDOW.1 as u32) else {
        eprintln!("skipped: no GPU adapter");
        return;
    };
    let long = format!(
        "+\t\tlet 漢字é = \"🦀e\u{301}\"; {}target_name(1);\n",
        "filler_word(1, 2); ".repeat(6)
    );
    let patch = format!(
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n fn ctx_name() {{\n-\told_name(\"ñ\");\n{long}"
    );
    let (_fixture, desktop, mut app) = reading_patch(&patch);
    gpu.install_text(&mut app.ui.scene.borrow_mut());
    app.ui.scene.borrow_mut().resize(WINDOW.0, WINDOW.1);
    desktop.apply(Msg::SetLayout(layout));
    desktop.apply(Msg::SetWrapCode(wrap));
    app.frames(6);
    for name in ["old_name", "ctx_name", "漢字é"] {
        assert!(points_on(&app, name) > 0, "{name} is not on screen");
    }
    if !wrap {
        app.ui.dispatch(InputEvent::Scroll {
            x: 900.,
            y: 138.,
            delta_x: 2000.,
            delta_y: 0.,
        });
        app.frames(6);
    }
    assert!(points_on(&app, "target_name") > 0);
}

#[test]
fn a_name_is_found_under_the_pointer_in_wrapped_lines() {
    painted_names_are_under_the_pointer(DiffLayout::Unified, true);
}

#[test]
fn a_name_is_found_under_the_pointer_in_scrolled_lines() {
    painted_names_are_under_the_pointer(DiffLayout::Unified, false);
}

#[test]
fn a_name_is_found_under_the_pointer_in_wrapped_split_lines() {
    painted_names_are_under_the_pointer(DiffLayout::Split, true);
}

#[test]
fn a_name_is_found_under_the_pointer_in_scrolled_split_lines() {
    painted_names_are_under_the_pointer(DiffLayout::Split, false);
}

#[derive(Default)]
pub(super) struct FakeSources {
    versions: BTreeMap<CommitId, BTreeMap<RepoPath, String>>,
    last: Mutex<Option<Weak<dyn SourceTree>>>,
    gate: Option<Arc<Gate>>,
}

impl FakeSources {
    pub fn tree(
        &self,
        revision: &CommitId,
        wanted: &dyn Fn(&str) -> bool,
    ) -> Result<Arc<dyn SourceTree>, PortError> {
        if let Some(gate) = &self.gate {
            gate.wait();
        }
        let source = self
            .versions
            .get(revision)
            .ok_or_else(|| port_err("missing tree".into()))?;
        let (files, bytes) = source
            .iter()
            .filter(|(path, _)| wanted(path.as_str()))
            .map(|(path, bytes)| {
                (
                    SourceFile {
                        path: path.clone(),
                        content: None,
                    },
                    bytes.clone().into_bytes(),
                )
            })
            .unzip();
        let tree: Arc<dyn SourceTree> = Arc::new(Tree { files, bytes });
        *self.last.lock().expect("weak tree") = Some(Arc::downgrade(&tree));
        Ok(tree)
    }
}

struct Tree {
    files: Vec<SourceFile>,
    bytes: Vec<Vec<u8>>,
}

impl SourceTree for Tree {
    fn files(&self) -> &[SourceFile] {
        &self.files
    }
    fn reader(&self) -> Result<Box<dyn SourceReader + '_>, PortError> {
        Ok(Box::new(Reader(&self.bytes)))
    }
}

struct Reader<'a>(&'a [Vec<u8>]);

impl SourceReader for Reader<'_> {
    fn read(&mut self, index: usize) -> Result<Option<&[u8]>, PortError> {
        Ok(self.0.get(index).map(Vec::as_slice))
    }
}

const BASE: &str = "aaaaaaaaaaaa1111";
const HEAD: &str = "bbbbbbbbbbbb2222";
const NEXT: &str = "2222222222222222";
const TARGET: &str = "target_name";
const OLD: &str = "old_name";

fn sourced(new: &str, old: &str) -> Harness {
    let mut fixture = harness();
    let vcs = Arc::get_mut(&mut fixture.vcs).expect("owned fake repository");
    for (revision, text) in [(BASE, old), (HEAD, new), (NEXT, new)] {
        vcs.source_trees.versions.insert(
            CommitId::new(revision),
            BTreeMap::from([(RepoPath::new("a.rs"), text.into())]),
        );
    }
    fixture
}

fn changed_calls(filler: &str) -> String {
    format!(
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@\n fn call() {{\n-\t{OLD}();\n+\t\t{filler}{TARGET}();\n }}\n"
    )
}

fn point_on(app: &TestApp, name: &str) -> (f32, f32) {
    let scene = app.ui.scene.borrow();
    for y in (CODE_TOP..CODE_BOTTOM).step_by(2) {
        for x in (CODE_LEFT..WINDOW.0 as usize).step_by(4) {
            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
            let Some(painted) = PaintedText::under(&scene, x, y) else {
                continue;
            };
            if let Some(start) = painted.text.find(name)
                && painted
                    .offset_at(&scene, x, y)
                    .is_some_and(|offset| (start..start + name.len()).contains(&offset))
            {
                return (x, y);
            }
        }
    }
    panic!("{name} is not painted");
}

/// The key `cmd` answers to: ⌘ on macOS, Control on Linux, where CI runs.
fn command() -> Modifiers {
    Modifiers {
        meta: cfg!(target_os = "macos"),
        control: !cfg!(target_os = "macos"),
        ..Modifiers::default()
    }
}

fn command_event(app: &mut TestApp, event: InputEvent) {
    set_held_modifiers(&app.ui.runtime, command());
    app.ui.dispatch_with_modifiers(event, command());
}

fn press_name(app: &mut TestApp, (x, y): (f32, f32)) {
    command_event(
        app,
        InputEvent::PointerDown {
            x,
            y,
            button: PointerButton::Primary,
        },
    );
    command_event(
        app,
        InputEvent::PointerUp {
            x,
            y,
            button: PointerButton::Primary,
        },
    );
    set_held_modifiers(&app.ui.runtime, Modifiers::default());
}

fn ask_in_diff(desktop: &Desktop, ask: NameAsk, name: &str) -> u64 {
    let (range, path, line) = {
        let state = desktop.state.borrow();
        let diff = state.open.as_ref().and_then(|open| open.displayed_diff());
        let diff = diff.expect("diff");
        let added = |line: &&Line| line.kind == LineKind::Added;
        let (path, line) = diff
            .files
            .iter()
            .find_map(|file| {
                let line = file.hunks.iter().flat_map(|hunk| &hunk.lines).find(added)?;
                Some((file.path.clone(), line.new_no?))
            })
            .expect("added line");
        (diff.range.clone(), path, line)
    };
    desktop.apply(Msg::Names(Box::new(Message::Ask {
        range,
        query: NameQuery {
            name: name.into(),
            ask,
            side: Side::New,
            path,
            line,
            column: 2,
        },
    })));
    desktop
        .state
        .borrow()
        .name_reading()
        .expect("question")
        .request
}

fn finish(desktop: &Desktop, request: u64, events: Vec<NameEvent>, end: Result<NameEnd, String>) {
    desktop.apply(Msg::Names(Box::new(Message::Answer {
        request,
        events,
        end: Some(end),
    })));
}

fn heading(ask: NameAsk, certainty: Certainty) -> NameEvent {
    NameEvent::Heading(NameHeading {
        ask,
        side: Side::New,
        certainty,
    })
}

fn site(line: u32) -> NameSite {
    NameSite {
        path: RepoPath::new("a.rs"),
        line,
        text: Arc::from("fn target_name() {}"),
        name: 3..14,
        defines: true,
    }
}

fn wait_syntax(desktop: &Desktop, app: &mut TestApp) {
    assert!(app.wait_until(|_| {
        let state = desktop.state.borrow();
        let open = state.open.as_ref().expect("open diff");
        open.rows
            .rows
            .get(2)
            .and_then(|row| desktop.row_syntax(&state, row))
            .is_some()
    }));
    app.frames(3);
}

fn command_click_opens(layout: DiffLayout, name: &str, filler: &str) {
    let Ok(gpu) = zgx_gpu::GpuRenderer::new(WINDOW.0 as u32, WINDOW.1 as u32) else {
        eprintln!("skipped: no GPU adapter");
        return;
    };
    let new = format!("fn call() {{\n\t\t{filler}{TARGET}();\n}}\nfn {TARGET}() {{}}\n");
    let old = format!("fn call() {{\n\t{OLD}();\n}}\nfn {OLD}() {{}}\n");
    let fixture = sourced(&new, &old);
    let (_fixture, desktop, mut app) = reading_patch_with(&changed_calls(filler), fixture);
    gpu.install_text(&mut app.ui.scene.borrow_mut());
    app.ui.scene.borrow_mut().resize(WINDOW.0, WINDOW.1);
    desktop.apply(Msg::SetLayout(layout));
    app.frames(6);
    wait_syntax(&desktop, &mut app);
    let point @ (x, y) = point_on(&app, name);
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    assert!(desktop.state.borrow().name_reading().is_none());
    assert!(app.find("name-hover").is_none());
    command_event(&mut app, InputEvent::PointerMove { x, y });
    assert_eq!(
        app.ui.input.cursor_at(&app.ui.scene.borrow(), x, y),
        Some(zgx::cursor::Cursor::Pointer)
    );
    assert!(app.shown("name-hover"), "{:?}", app.error());
    set_held_modifiers(&app.ui.runtime, Modifiers::default());
    assert!(!app.shown("name-hover"), "{:?}", app.error());
    press_name(&mut app, point);
    assert!(
        app.wait_until(|app| app.shown("name-peek-line-4")),
        "{:?}",
        app.error()
    );
    app.frames(20);
    let row = app.bounds("names-peek");
    assert!(
        point.1 < row.y && row.y - point.1 < 80.,
        "the answer is not under its line: {point:?} {row:?}"
    );
    let state = desktop.state.borrow();
    let reading = state.name_reading().expect("opened definition");
    assert_eq!(reading.query.name, name);
    assert_eq!(reading.query.line, 2);
    assert_eq!(
        reading.query.column as usize,
        if name == OLD { 1 } else { 2 + filler.len() }
    );
    assert_eq!(
        reading.file.as_ref().expect("file").revision.as_str(),
        if name == OLD { BASE } else { HEAD }
    );
}

#[test]
fn command_click_opens_the_new_side_of_a_wrapped_tabbed_line() {
    command_click_opens(DiffLayout::Unified, TARGET, &"filler(); ".repeat(13));
}

#[test]
fn command_click_opens_the_old_side() {
    command_click_opens(DiffLayout::Unified, OLD, "");
}

#[test]
fn command_click_uses_the_right_split_side() {
    command_click_opens(DiffLayout::Split, TARGET, "");
}

#[test]
fn command_click_uses_the_left_split_side() {
    command_click_opens(DiffLayout::Split, OLD, "");
}

#[test]
fn keyboard_can_read_uses_open_a_site_and_leave_diff_untouched() {
    let source = format!("fn call() {{\n\t\t{TARGET}();\n}}\nfn {TARGET}() {{}}\n");
    let (_, desktop, mut app) = reading_patch_with(&changed_calls(""), sourced(&source, ""));
    app.ui.scene.borrow_mut().resize(WINDOW.0, WINDOW.1);
    app.frames(6);
    wait_syntax(&desktop, &mut app);
    let surface = app.find("diff-surface").expect("diff surface");
    assert!(app.ui.input.focus_in_place(&app.ui.scene, Some(surface)));
    let list = app.find("diff-list").expect("diff list");
    let offset = app.ui.scroll_report(list);
    let top = desktop.reading_rows.get();
    app.keys("s");
    assert!(app.shown("name-keyboard-hint"), "{:?}", app.error());
    app.key(Key::ArrowDown);
    app.key(Key::ArrowDown);
    assert!(
        app.text("name-keyboard-hint").starts_with(TARGET),
        "{:?}",
        app.error()
    );
    app.keys("shift+Enter");
    assert!(
        app.wait_until(|app| app.shown("names-peek") && app.shown("name-site-2")),
        "{:?}",
        app.error()
    );
    assert!(app.wait_until(|app| app.shown("name-peek-line-2")));
    let boxed = app.find("names-body");
    assert!(app.wait_until(|app| app.ui.input.focused() == boxed));
    app.key(Key::ArrowDown);
    assert!(app.wait_until(|app| app.text("names-path") == "a.rs:4"));
    app.key(Key::Enter);
    assert!(
        app.wait_until(|app| app.shown("name-file-line-4")),
        "{:?}",
        app.error()
    );
    let path = app.bounds("name-file-path");
    let layer = app.find("names-file");
    {
        let scene = app.ui.scene.borrow();
        let mut top = scene
            .hit_test_all(path.x + 4., path.y + 4.)
            .first()
            .copied();
        while top.is_some() && top != layer {
            top = top.and_then(|node| scene.parent(node));
        }
        assert!(
            top.is_some(),
            "the diff's pinned header covers the open file"
        );
    }
    app.key(Key::Escape);
    assert!(app.shown("names-peek"));
    assert!(!app.shown("names-file"));
    assert_eq!(app.ui.input.focused(), boxed);
    app.key(Key::Escape);
    assert!(app.wait_until(|app| !app.shown("names-peek")));
    assert_eq!(app.find("diff-list"), Some(list));
    assert_eq!(app.ui.scroll_report(list), offset);
    assert_eq!(desktop.reading_rows.get(), top);
    assert_eq!(app.ui.input.focused(), Some(surface));
}

#[test]
fn the_box_changes_lists_and_goes_to_a_site_the_diff_shows() {
    let source = format!("fn call() {{\n\t\t{TARGET}();\n}}\nfn {TARGET}() {{}}\n");
    let (_, desktop, mut app) = reading_patch_with(&changed_calls(""), sourced(&source, ""));
    app.ui.scene.borrow_mut().resize(WINDOW.0, WINDOW.1);
    app.frames(6);
    wait_syntax(&desktop, &mut app);
    let point = point_on(&app, TARGET);
    press_name(&mut app, point);
    assert!(app.wait_until(|app| app.shown("name-peek-line-4")));
    super::comments::settle_motion(&mut app);
    assert!(!app.shown("names-sites"));
    assert!(!app.shown("names-go"));

    app.click("names-tab-uses");
    assert!(
        app.wait_until(|app| app.shown("name-site-2") && app.shown("name-peek-line-2")),
        "{:?}",
        app.error()
    );
    assert_eq!(app.text("names-count"), "1 uso");
    app.click("names-go");
    assert!(app.wait_until(|app| !app.shown("names-peek")));
    assert!(desktop.state.borrow().name_reading().is_none());
    assert_eq!(app.ui.input.focused(), app.find("diff-surface"));
}

fn added_file(path: &str, lines: u32) -> String {
    let added: String = (1..=lines)
        .map(|line| format!("+call({line});\n"))
        .collect();
    format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -0,0 +1,{lines} @@\n{added}"
    )
}

#[test]
fn going_to_a_site_scrolls_the_diff_there() {
    let patch = added_file("a.rs", 40) + &added_file("b.rs", 40);
    let (_, desktop, mut app) = reading_patch_with(&patch, harness());
    app.ui.scene.borrow_mut().resize(WINDOW.0, WINDOW.1);
    app.frames(6);
    let request = ask_in_diff(&desktop, NameAsk::Uses, "call");
    let far = NameSite {
        path: RepoPath::new("b.rs"),
        line: 30,
        text: Arc::from("call(30);"),
        name: 0..4,
        defines: false,
    };
    finish(
        &desktop,
        request,
        vec![
            heading(NameAsk::Uses, Certainty::Exact),
            NameEvent::Sites(vec![far]),
        ],
        Ok(NameEnd::Complete),
    );
    assert!(app.wait_until(|app| app.shown("names-go")));
    super::comments::settle_motion(&mut app);
    let list = app.find("diff-list").expect("diff list");
    let before = app.ui.scroll_report(list).expect("scroll").0;
    app.click("names-go");
    assert!(
        app.wait_until(|app| app.ui.scroll_report(list).expect("scroll").0 > before + 500.),
        "{:?}",
        app.error()
    );
}

#[test]
fn a_narrow_box_keeps_the_code_under_the_list_and_its_buttons_answer_to_enter() {
    let source = format!("fn call() {{\n\t\t{TARGET}();\n}}\nfn {TARGET}() {{}}\n");
    let (_, desktop, mut app) = reading_patch_with(&changed_calls(""), sourced(&source, ""));
    app.ui.scene.borrow_mut().resize(780., WINDOW.1);
    app.frames(6);
    let request = ask_in_diff(&desktop, NameAsk::Uses, TARGET);
    finish(
        &desktop,
        request,
        vec![
            heading(NameAsk::Uses, Certainty::Exact),
            NameEvent::Sites(vec![
                NameSite {
                    path: RepoPath::new("a.rs"),
                    line: 2,
                    text: Arc::from(format!("\t\t{TARGET}();")),
                    name: 2..13,
                    defines: false,
                },
                NameSite {
                    path: RepoPath::new("a.rs"),
                    line: 4,
                    text: Arc::from(format!("fn {TARGET}() {{}}")),
                    name: 3..14,
                    defines: true,
                },
            ]),
        ],
        Ok(NameEnd::Complete),
    );
    assert!(
        app.wait_until(|app| app.shown("name-site-2") && app.shown("name-peek-line-2")),
        "{:?}",
        app.error()
    );
    super::comments::settle_motion(&mut app);
    let list = app.bounds("names-sites");
    let code = app.bounds("name-peek-list");
    assert!(app.bounds("names-peek").width < 420.);
    assert_eq!(app.text("names-warning"), "1 uso");
    assert!(code.y >= list.y + list.height && code.height > 100.);
    let boxed = app.bounds("names-peek");
    let close = app.bounds("names-close");
    assert!(
        close.x + close.width <= boxed.x + boxed.width,
        "{close:?} outside {boxed:?}"
    );

    let expand = app.find("names-expand");
    assert!(app.ui.input.focus_in_place(&app.ui.scene, expand));
    app.key(Key::Enter);
    assert!(app.wait_until(|app| app.shown("names-file")));
    app.key(Key::Tab);
    assert_eq!(app.ui.input.focused(), app.find("name-file-back"));
    app.key(Key::Tab);
    assert_eq!(app.ui.input.focused(), app.find("name-file-back"));
    app.key(Key::Escape);
    let close = app.find("names-close");
    assert!(app.ui.input.focus_in_place(&app.ui.scene, close));
    app.key(Key::Enter);
    assert!(app.wait_until(|app| !app.shown("names-peek")));
    assert!(!app.shown("names-file"));
}

#[test]
fn an_uncertain_answer_says_so_and_an_empty_one_takes_little_room() {
    let (_, desktop, mut app) = reading_patch_with(&changed_calls(""), harness());
    app.ui.scene.borrow_mut().resize(WINDOW.0, WINDOW.1);
    app.frames(6);
    let request = ask_in_diff(&desktop, NameAsk::Uses, TARGET);
    finish(
        &desktop,
        request,
        vec![
            heading(NameAsk::Uses, Certainty::ByName),
            NameEvent::Sites(vec![site(1), site(2)]),
        ],
        Ok(NameEnd::Complete),
    );
    assert!(app.wait_until(|app| app.shown("name-site-2")));
    super::comments::settle_motion(&mut app);
    assert_eq!(
        app.text("names-warning"),
        "Por nombre: puede incluir otros con el mismo nombre"
    );
    let full = app.bounds("names-peek").height;

    let request = ask_in_diff(&desktop, NameAsk::Definition, "missing");
    finish(
        &desktop,
        request,
        vec![heading(NameAsk::Definition, Certainty::ByName)],
        Ok(NameEnd::Complete),
    );
    assert!(app.wait_until(|app| app.shown("names-notice")));
    super::comments::settle_motion(&mut app);
    assert_eq!(app.text("names-notice"), "No se encontró la definición");
    assert_eq!(app.text("names-warning"), "");
    assert!(app.bounds("names-peek").height < full / 2.);
}

#[test]
fn a_box_opened_at_the_bottom_scrolls_into_view() {
    box_at_the_bottom_shows_whole(WINDOW.0);
}

#[test]
fn a_narrow_box_at_the_bottom_shows_whole_as_its_uses_arrive() {
    box_at_the_bottom_shows_whole(780.);
}

/// A repository whose own search waits, so a test can send the answer in parts.
fn held_search() -> (Harness, Arc<Gate>) {
    let mut fixture = harness();
    let gate = Arc::new(Gate::default());
    Arc::get_mut(&mut fixture.vcs)
        .expect("owned fake repository")
        .source_trees
        .gate = Some(gate.clone());
    (fixture, gate)
}

fn box_at_the_bottom_shows_whole(width: f32) {
    let (fixture, gate) = held_search();
    let (_, desktop, mut app) = reading_patch_with(&added_file("a.rs", 80), fixture);
    app.ui.scene.borrow_mut().resize(width, WINDOW.1);
    app.frames(6);
    let range = {
        let state = desktop.state.borrow();
        let diff = state.open.as_ref().and_then(|open| open.displayed_diff());
        diff.expect("diff").range.clone()
    };
    desktop.apply(Msg::Names(Box::new(Message::Ask {
        range,
        query: NameQuery {
            name: "call".into(),
            ask: NameAsk::Uses,
            side: Side::New,
            path: RepoPath::new("a.rs"),
            line: 30,
            column: 0,
        },
    })));
    let request = desktop
        .state
        .borrow()
        .name_reading()
        .expect("question")
        .request;
    desktop.apply(Msg::Names(Box::new(Message::Answer {
        request,
        events: vec![
            heading(NameAsk::Uses, Certainty::Exact),
            NameEvent::Sites(vec![site(1)]),
        ],
        end: None,
    })));
    assert!(app.wait_until(|app| app.shown("names-peek")));
    super::comments::settle_motion(&mut app);
    finish(
        &desktop,
        request,
        vec![NameEvent::Sites((2..=12).map(site).collect())],
        Ok(NameEnd::Complete),
    );
    gate.release();
    assert!(app.wait_until(|app| app.shown("name-site-2")));
    app.frames(6);
    let list = app.bounds("diff-list");
    let row = app.bounds("names-peek");
    assert!(
        row.y > list.y && row.y + row.height <= list.y + list.height,
        "{row:?} outside {list:?}"
    );
}

#[test]
fn results_are_virtual_and_appending_keeps_visible_sites_mounted() {
    let (fixture, gate) = held_search();
    let (_, desktop, mut app) = reading_patch_with(&changed_calls(""), fixture);
    app.ui.scene.borrow_mut().resize(WINDOW.0, WINDOW.1);
    app.frames(6);
    let request = ask_in_diff(&desktop, NameAsk::Uses, TARGET);
    desktop.apply(Msg::Names(Box::new(Message::Answer {
        request,
        events: vec![
            heading(NameAsk::Uses, Certainty::ByName),
            NameEvent::Sites((1..=12).map(site).collect()),
        ],
        end: None,
    })));
    assert!(
        app.wait_until(|app| app.shown("name-site-1")),
        "{:?}",
        app.error()
    );
    let first = app.find("name-site-1").expect("first site");
    let list = app.find("names-sites").expect("sites list");
    let offset = app.ui.scroll_report(list);
    finish(
        &desktop,
        request,
        vec![NameEvent::Sites(
            (13..=MAX_NAME_SITES as u32).map(site).collect(),
        )],
        Ok(NameEnd::Capped),
    );
    gate.release();
    assert!(
        app.wait_until(|app| app
            .text("names-count")
            .contains("Primeros 10.000 resultados")),
        "{:?}",
        app.error()
    );
    assert_eq!(app.find("name-site-1"), Some(first));
    assert_eq!(
        app.ui.scroll_report(list).map(|scroll| scroll.0),
        offset.map(|scroll| scroll.0)
    );
    assert!(!app.shown("name-site-10000"));
    let scene = app.ui.scene.borrow();
    let mut descendants = vec![list];
    let mut rendered = 0;
    while let Some(node) = descendants.pop() {
        rendered += 1;
        descendants.extend(scene.children(node));
    }
    assert!(rendered < 120, "{rendered} nodes for a short visible list");
}

#[test]
fn source_trees_are_lazy_reused_for_a_range_and_dropped_on_workspace_switch() {
    let source = format!("fn call() {{\n\t\t{TARGET}();\n}}\nfn {TARGET}() {{}}\n");
    let (fixture, desktop, mut app) = reading_patch_with(&changed_calls(""), sourced(&source, ""));
    desktop.apply(Msg::ListRevisions);
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.revisions.ready().is_some())
    }));
    let base = CommitId::new("1111111111111111");
    desktop.apply(Msg::SelectComparison(Comparison::Range {
        base: base.clone(),
        head: None,
    }));
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .name_range()
            .is_some_and(|range| range.base == base && range.head.as_str() == HEAD)
    }));
    assert_eq!(fixture.log.count("source:"), 0);
    let settled = || {
        desktop
            .state
            .borrow()
            .name_reading()
            .is_some_and(|reading| !reading.searching)
    };
    ask_in_diff(&desktop, NameAsk::Uses, TARGET);
    assert!(app.wait_until(|_| settled()));
    ask_in_diff(&desktop, NameAsk::Uses, TARGET);
    assert!(app.wait_until(|_| settled()));
    assert_eq!(fixture.log.count("source:"), 1);
    let first = fixture
        .vcs
        .source_trees
        .last
        .lock()
        .expect("tree log")
        .clone()
        .expect("source tree");
    assert!(first.upgrade().is_some());
    desktop.apply(Msg::SelectComparison(Comparison::Range {
        base,
        head: Some(CommitId::new(NEXT)),
    }));
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .name_range()
            .is_some_and(|range| range.head.as_str() == NEXT)
    }));
    assert_eq!(fixture.log.count("source:"), 1);
    ask_in_diff(&desktop, NameAsk::Uses, TARGET);
    assert!(app.wait_until(|_| settled()));
    assert_eq!(fixture.log.count("source:"), 2);
    assert!(first.upgrade().is_none());
    let second = fixture
        .vcs
        .source_trees
        .last
        .lock()
        .expect("tree log")
        .clone()
        .expect("source tree");
    assert!(second.upgrade().is_some());
    desktop.apply(Msg::OpenWorkspace("default".into()));
    assert!(app.wait_until(|_| second.upgrade().is_none()));
    assert!(desktop.state.borrow().name_reading().is_none());
}

#[test]
fn the_first_sites_do_not_wait_for_a_full_batch() {
    let site = NameSite {
        path: RepoPath::new("a.rs"),
        line: 1,
        text: Arc::from("name"),
        name: 0..4,
        defines: false,
    };
    let mut batches = Batches::default();
    let sent: Vec<_> = (0..300)
        .filter_map(|_| batches.add(vec![site.clone()]))
        .map(|sites| sites.len())
        .collect();
    assert_eq!(sent, [1, 256]);
}

#[test]
fn names_can_be_pointed_at_before_their_colours_arrive() {
    let (_fixture, desktop, _app) = reading_patch(&changed_calls(""));
    desktop.syntax.replace(Default::default());
    let state = desktop.state.borrow();
    let row = (0..6).find(|&row| desktop.names_on_row(&state, row, None).is_some());
    assert!(row.is_some());
}

#[test]
fn keyboard_stops_looking_for_a_name_after_a_bounded_stretch() {
    for (blanks, found) in [
        (CURSOR_SCAN_LINES / 2, true),
        (CURSOR_SCAN_LINES * 3, false),
    ] {
        let added = "+\n".repeat(blanks);
        let count = blanks + 2;
        let patch = format!(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -0,0 +1,{count} @@\n+{OLD}();\n{added}+{TARGET}();\n"
        );
        let (_fixture, desktop, _app) = reading_patch_with(&patch, harness());
        let row = desktop
            .state
            .borrow()
            .open
            .as_ref()
            .and_then(|open| {
                open.rows
                    .rows
                    .iter()
                    .position(|row| matches!(row, Row::Line { .. } | Row::SplitLine { .. }))
            })
            .expect("first line");
        let target = desktop.name_cursor(Value::record([
            ("row", Value::Num(row as f64 + 1.)),
            ("move", Value::from("down")),
        ]));
        assert_eq!(
            target.field("name").cloned(),
            found.then(|| Value::from(TARGET))
        );
    }
}
