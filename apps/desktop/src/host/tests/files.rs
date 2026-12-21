use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use reviu_core::app::state::{Load, Msg, Route};
use reviu_core::domain::files::{BlameLine, FileBlame, FileContent, FileText};
use reviu_core::domain::workspace::{CommitId, RepoPath};
use zgx::input::{InputEvent, PointerButton};
use zgx::scene::NodeKind;
use zgx_script::testing::TestApp;

use super::{Gate, Harness, harness, mount_shell_at};
use crate::host::{Desktop, FileSyntaxCompletion};
use crate::model::Section;
use crate::syntax::{FileKey, HighlightedFile, highlight_text};

fn set_files(harness: &mut Harness, files: &[(&str, &str)]) {
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.files = files.iter().map(|(path, _)| RepoPath::new(*path)).collect();
    let mut contents = vcs.contents.lock().expect("contents");
    for (path, text) in files {
        contents.insert(
            path.to_string(),
            FileContent::Text(FileText::new(text.to_string())),
        );
    }
}

fn set_content(harness: &Harness, path: &str, content: FileContent) {
    harness
        .vcs
        .contents
        .lock()
        .expect("contents")
        .insert(path.to_string(), content);
}

fn set_blame(harness: &Harness, path: &str, blame: FileBlame) {
    harness
        .vcs
        .blame
        .lock()
        .expect("blame")
        .insert(path.to_string(), blame);
}

fn committed_blame_line(author: &str, seconds_ago: i64, summary: &str) -> BlameLine {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i64;
    BlameLine {
        commit: Some(CommitId::new("abcdef0123456789")),
        author: author.to_string(),
        time: Some(now - seconds_ago),
        summary: summary.to_string(),
    }
}

fn uncommitted_blame_line() -> BlameLine {
    BlameLine {
        commit: None,
        author: String::new(),
        time: None,
        summary: String::new(),
    }
}

fn open_viewer_file(harness: &Harness, path: &str) -> (std::rc::Rc<Desktop>, TestApp) {
    let (desktop, mut app) = mount(harness, 1200., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, path);
    assert!(app.wait_until(|app| app.find("files-line-1").is_some()));
    (desktop, app)
}

fn mount(harness: &Harness, width: f32, height: f32) -> (std::rc::Rc<Desktop>, TestApp) {
    let (desktop, mut app) = mount_shell_at(harness, Some((width, height)));
    app.ui.scene.borrow_mut().resize(width, height);
    app.frames(2);
    assert!(
        app.wait_until(|app| app.shown("workspace-a")),
        "workspace row did not render: {:?}",
        app.error()
    );
    (desktop, app)
}

fn wait_ready_files(desktop: &Desktop, app: &mut TestApp) {
    assert!(
        app.wait_until(|_| {
            desktop
                .state
                .borrow()
                .file_browser()
                .is_some_and(|browser| matches!(browser.files, Load::Ready(_)))
        }),
        "files listing did not load: {:?}",
        app.error()
    );
    let files = model_files(desktop);
    assert_eq!(files.field("state").and_then(text), Some("ready"));
}

fn text(value: &zgx_script::Value) -> Option<&str> {
    match value {
        zgx_script::Value::Str(text) => Some(text.as_ref()),
        _ => None,
    }
}

fn model_files(desktop: &Desktop) -> zgx_script::Value {
    desktop
        .model
        .with_untracked(Clone::clone)
        .field("files")
        .cloned()
        .expect("files section")
}

#[test]
fn files_tab_renders_tree_and_opens_a_file() {
    let mut fixture = harness();
    set_files(
        &mut fixture,
        &[
            ("README.md", "readme\n"),
            ("src/a.rs", "fn main() {}\n"),
            ("src/lib.rs", "pub fn lib() {}\n"),
        ],
    );
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    app.click("workspace-a");
    assert!(
        app.wait_until(|app| app.shown("tab-files")),
        "{:?}",
        app.error()
    );
    app.click("tab-files");
    wait_ready_files(&desktop, &mut app);
    assert!(
        app.wait_until(|app| app.find("files-tree").is_some() && app.find("files-search").is_some()),
        "files pane did not render: {}",
        app.tree()
    );
    assert!(app.find(r#"role:treeitem "README.md""#).is_some());
    assert!(app.find(r#"role:treeitem "src""#).is_some());
    assert!(app.find(r#"role:treeitem "a.rs""#).is_none());
    app.click(r#"role:treeitem "src""#);
    assert!(
        app.wait_until(|app| app.find(r#"role:treeitem "a.rs""#).is_some()),
        "folder did not expand: {:?}",
        app.error()
    );
    app.click(r#"role:treeitem "a.rs""#);
    assert!(
        app.wait_until(|_| {
            desktop
                .state
                .borrow()
                .file_browser()
                .and_then(|browser| browser.active.clone())
                .is_some_and(|path| path.as_str() == "src/a.rs")
        }),
        "file did not open: {:?}",
        app.error()
    );
    assert!(app.wait_until(|app| app.find("files-tab-src/a.rs").is_some()));
    assert!(app.wait_until(|app| app.find("files-lines").is_some()));
    assert!(app.wait_until(|app| {
        app.find(r#"#files-viewer-list >> "fn main() {}""#)
            .is_some()
    }));
    assert_eq!(app.error(), None);
}

fn open_files_tab(desktop: &Desktop, app: &mut TestApp) {
    if !app.shown("tab-files") {
        app.click("workspace-a");
        assert!(
            app.wait_until(|app| app.shown("tab-files")),
            "workspace did not open: {:?}",
            app.error()
        );
    }
    app.click("tab-files");
    wait_ready_files(desktop, app);
    assert!(
        app.wait_until(|app| app.find("files-tree").is_some() && app.find("files-search").is_some()),
        "files pane did not render: {}",
        app.tree()
    );
}

fn active_file(desktop: &Desktop) -> Option<String> {
    desktop
        .state
        .borrow()
        .file_browser()
        .and_then(|browser| browser.active.as_ref())
        .map(|path| path.as_str().to_string())
}

fn highlighted(app: &mut TestApp, target: &str) -> bool {
    super::quad_style(app, target).is_some_and(|quad| quad.fill.3 > 0)
}

fn middle_click(app: &mut TestApp, target: &str) {
    let bounds = app.bounds(target);
    let (x, y) = (bounds.x + bounds.width / 2., bounds.y + bounds.height / 2.);
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.ui.dispatch(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Middle,
    });
    app.ui.dispatch(InputEvent::PointerUp {
        x,
        y,
        button: PointerButton::Middle,
    });
    app.ui.input.forget_clicks();
    app.frames(2);
}

#[test]
fn opening_switching_closing_and_stepping_between_files() {
    let mut fixture = harness();
    set_files(
        &mut fixture,
        &[
            ("src/a.rs", "fn a() {}\n"),
            ("src/b.rs", "fn b() {}\n"),
            ("src/c.rs", "fn c() {}\n"),
        ],
    );
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    app.click(r#"role:treeitem "src""#);
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "a.rs""#).is_some()));
    app.click(r#"role:treeitem "a.rs""#);
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/a.rs")));
    app.click(r#"role:treeitem "b.rs""#);
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/b.rs")));
    assert!(
        app.wait_until(|app| app.find("files-tab-src/a.rs").is_some()
            && app.find("files-tab-src/b.rs").is_some())
    );

    app.click("files-tab-src/a.rs");
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/a.rs")));

    middle_click(&mut app, "files-tab-src/b.rs");
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/a.rs")));
    assert!(app.wait_until(|app| app.find("files-tab-src/b.rs").is_none()));

    app.click(r#"role:treeitem "b.rs""#);
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/b.rs")));
    app.click("files-close-src/b.rs");
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/a.rs")));
    assert!(app.wait_until(|app| app.find("files-tab-src/b.rs").is_none()));

    app.click(r#"role:treeitem "c.rs""#);
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/c.rs")));
    app.keys("ctrl+Tab");
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/a.rs")));
    app.keys("ctrl+shift+Tab");
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/c.rs")));

    app.click("tab-code");
    assert!(app.wait_until(|app| app.find("files-tab-src/c.rs").is_none()));
    app.keys("cmd+w");
    app.frames(2);
    assert_eq!(active_file(&desktop).as_deref(), Some("src/c.rs"));
    assert_eq!(
        desktop
            .state
            .borrow()
            .file_browser()
            .expect("browser")
            .tabs
            .len(),
        2
    );

    app.click("tab-files");
    assert!(app.wait_until(|app| app.find("files-tab-src/c.rs").is_some()));
    app.keys("cmd+w");
    assert!(app.wait_until(|app| app.find("files-tab-src/c.rs").is_none()));
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/a.rs")));
    app.keys("cmd+w");
    assert!(app.wait_until(|app| app.find("files-tab-src/a.rs").is_none()));
    assert_eq!(
        active_file(&desktop),
        None,
        "closing the last tab leaves no active file"
    );
    assert!(app.wait_until(|app| app.find("files-empty").is_some()
        && app.text("files-empty-title") == "Ningún archivo abierto"));
    assert!(app.texts().iter().any(|text| text == "⌘P"));
    assert_eq!(app.error(), None);
}

#[test]
fn search_keys_highlight_move_open_and_clear_then_leave_the_field() {
    let mut fixture = harness();
    set_files(
        &mut fixture,
        &[
            ("one.rs", "fn one() {}\n"),
            ("two.rs", "fn two() {}\n"),
            ("three.rs", "fn three() {}\n"),
            ("src/deep/file.rs", "fn file() {}\n"),
        ],
    );
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    app.click("files-search");
    app.type_text("files-search", "o");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .file_browser()
            .is_some_and(|browser| browser.filter == "o")
    }));
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "one.rs""#).is_some()));
    assert!(
        app.find(r#"role:treeitem "src""#).is_none(),
        "search flattened the tree"
    );
    let shown = app.texts();
    assert!(
        shown.iter().any(|text| text == "one.rs"),
        "a result shows its name: {shown:?}"
    );

    let first = r#"role:treeitem "one.rs""#;
    let second = r#"role:treeitem "two.rs""#;
    assert!(app.wait_until(|app| { highlighted(app, first) && !highlighted(app, second) }));

    app.keys("ArrowDown");
    assert!(app.wait_until(|app| { !highlighted(app, first) && highlighted(app, second) }));
    app.keys("ArrowUp");
    assert!(app.wait_until(|app| highlighted(app, first)));

    app.fill("files-search", "file");
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "file.rs""#).is_some()));
    assert!(app.wait_until(|app| app.find(r#"#files-list >> "src/deep""#).is_some()));
    app.keys("Enter");
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/deep/file.rs")));
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .file_browser()
            .is_some_and(|browser| browser.filter == "file")
    }));
    let search = app.find("files-search").expect("search field");
    assert_eq!(app.ui.input.focused(), Some(search));

    app.keys("Escape");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .file_browser()
            .is_some_and(|browser| browser.filter.is_empty())
    }));
    assert_eq!(
        app.ui.input.focused(),
        Some(search),
        "first Escape keeps the field"
    );
    app.keys("Escape");
    assert!(app.wait_until(|app| app.ui.input.focused() != app.find("files-search")));
    assert_eq!(app.error(), None);
}

#[test]
fn cmd_p_opens_files_and_focuses_search_with_its_text_selected() {
    let mut fixture = harness();
    set_files(
        &mut fixture,
        &[
            ("alpha.rs", "fn alpha() {}\n"),
            ("beta.rs", "fn beta() {}\n"),
        ],
    );
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    app.click("files-search");
    app.type_text("files-search", "alpha");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .file_browser()
            .is_some_and(|browser| browser.filter == "alpha")
    }));
    app.click("tab-code");
    assert!(!app.shown("files-search"));
    app.keys("cmd+p");
    assert!(app.wait_until(|app| {
        app.shown("files-search")
            && !app.text("workspace-tabs").is_empty()
            && app.ui.input.focused() == app.find("files-search")
    }));
    assert_eq!(
        desktop
            .state
            .borrow()
            .file_browser()
            .expect("browser")
            .filter,
        "alpha"
    );
    app.ui.dispatch(InputEvent::Text("beta".into()));
    app.frames(2);
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .file_browser()
            .is_some_and(|browser| browser.filter == "beta")
    }));
    assert_eq!(app.error(), None);
}

fn mounted_runs(app: &mut TestApp, line: &str) -> Option<(usize, bool)> {
    let root = app.find("files-viewer")?;
    app.ui.prepare_frame();
    let scene = app.ui.scene.borrow();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match scene.kind(node) {
            NodeKind::Text { text, .. } if &**text == line => return Some((1, false)),
            NodeKind::RichText { text } if text.text() == line => {
                let runs = text.runs().iter().map(|run| run.color).collect::<Vec<_>>();
                let colored = runs.windows(2).any(|pair| pair[0] != pair[1]);
                return Some((runs.len(), colored));
            }
            _ => stack.extend_from_slice(scene.children(node)),
        }
    }
    None
}

#[test]
fn file_highlight_waits_for_a_slot_and_keeps_the_latest_request() {
    let (desktop, mut app) = mount(&harness(), 1000., 600.);
    let key = |path| FileKey::from_text(path, 1);
    let held = key("first.rs");
    let still_running = key("second.rs");
    desktop
        .file_syntax_in_flight
        .borrow_mut()
        .extend([(held.clone(), 100), (still_running.clone(), 101)]);
    let source = Arc::new(FileContent::Text(FileText::new("fn main() {}\n".into())));
    let skipped = key("third.rs");
    let latest = key("fourth.rs");
    desktop.schedule_file_highlight(skipped.clone(), source.clone());
    desktop.schedule_file_highlight(latest.clone(), source);
    assert_eq!(desktop.file_syntax_in_flight.borrow().len(), 2);
    assert!(!desktop.file_syntax_in_flight.borrow().contains_key(&latest));

    desktop.complete_file_syntax(FileSyntaxCompletion {
        key: held,
        job: 100,
        highlighted: HighlightedFile::Plain,
    });
    assert_eq!(desktop.file_syntax_in_flight.borrow().len(), 2);
    assert!(desktop.file_syntax_in_flight.borrow().contains_key(&latest));
    assert!(app.wait_until(|_| desktop.file_syntax.borrow_mut().get(&latest).is_some()));
    assert_eq!(desktop.file_syntax_in_flight.borrow().len(), 1);
    assert!(desktop.file_syntax.borrow_mut().get(&skipped).is_none());
}

#[test]
fn text_shows_before_highlighting_and_recolors_after_a_diff_refresh() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("src/a.rs", "fn main() {}\n")]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    let baseline = desktop.syntax_version.get();
    open_files_tab(&desktop, &mut app);
    let text = "fn main() {}\n";
    let key = FileKey::from_text("src/a.rs", FileText::new(text.to_string()).fingerprint());
    desktop
        .file_syntax_in_flight
        .borrow_mut()
        .insert(key.clone(), 9999);
    app.click(r#"role:treeitem "src""#);
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "a.rs""#).is_some()));
    app.click(r#"role:treeitem "a.rs""#);
    assert!(app.wait_until(|app| app.find("files-viewer-list").is_some()));
    assert!(app.wait_until(|app| {
        app.find(r#"#files-viewer-list >> "fn main() {}""#)
            .is_some()
    }));
    let before = app.bounds("files-line-1");
    let baseline = desktop.syntax_version.get().max(baseline);

    desktop.apply(Msg::Reload);
    assert!(app.wait_until(|_| desktop.diff_started.get().is_none()));
    app.frames(2);
    assert!(
        desktop.file_syntax_in_flight.borrow().contains_key(&key),
        "a diff refresh cancelled the file's highlight"
    );
    let highlighted: HighlightedFile = highlight_text("src/a.rs", text);
    desktop.complete_file_syntax(FileSyntaxCompletion {
        key,
        job: 9999,
        highlighted,
    });
    assert!(desktop.syntax_version.get() > baseline);
    assert!(
        app.wait_until(|app| mounted_runs(app, "fn main() {}").is_some_and(|(_, colored)| colored)),
        "spans did not reach the viewer: {:?}",
        app.error()
    );
    assert_eq!(
        app.bounds("files-line-1"),
        before,
        "the line moved when it recolored"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn reading_position_is_restored_across_files_tabs_and_workspaces() {
    let mut fixture = harness();
    let mut lines = Vec::new();
    for index in 1..=200 {
        lines.push(format!("line {index} = main();"));
    }
    let long = format!("{}\n", lines.join("\n"));
    set_files(
        &mut fixture,
        &[("src/a.rs", long.as_str()), ("src/b.rs", "fn b() {}\n")],
    );
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    app.click(r#"role:treeitem "src""#);
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "a.rs""#).is_some()));
    app.click(r#"role:treeitem "a.rs""#);
    assert!(app.wait_until(|app| app.find("files-viewer-list").is_some()));
    assert!(app.wait_until(|app| app.find("files-line-1").is_some()));
    app.click("files-viewer-list");
    app.scroll("files-viewer-list", 1900.);
    app.frames(4);
    assert!(
        app.wait_until(|app| app.find("files-line-101").is_some()),
        "the file did not scroll to line 101: {}",
        app.tree()
    );
    let list = app.bounds("files-viewer-list");
    let top = app.bounds("files-line-101");
    assert!(
        (top.y - list.y).abs() < 24.,
        "line 101 was at {} not the top {}",
        top.y,
        list.y
    );

    app.click(r#"role:treeitem "b.rs""#);
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/b.rs")));
    assert!(app.wait_until(|app| app.find(r#"#files-viewer-list >> "fn b() {}""#).is_some()));
    app.click("files-tab-src/a.rs");
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/a.rs")));
    assert!(app.wait_until(|app| app.find("files-line-101").is_some()));
    let list = app.bounds("files-viewer-list");
    let top = app.bounds("files-line-101");
    assert!(
        (top.y - list.y).abs() < 24.,
        "switching file lost the line: {} vs {}",
        top.y,
        list.y
    );

    app.click("tab-code");
    assert!(app.wait_until(|app| !app.shown("files-tree")));
    app.click("tab-files");
    assert!(app.wait_until(|app| app.find("files-line-101").is_some()));
    let list = app.bounds("files-viewer-list");
    let top = app.bounds("files-line-101");
    assert!(
        (top.y - list.y).abs() < 24.,
        "switching tab lost the line: {} vs {}",
        top.y,
        list.y
    );

    app.click("workspace-default");
    assert!(
        app.wait_until(|app| app.shown("workspace-a") && app.text("workspace-title") == "default")
    );
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.text("workspace-title") == "a"));
    app.click("tab-files");
    assert!(app.wait_until(|app| app.find("files-line-101").is_some()));
    let list = app.bounds("files-viewer-list");
    let top = app.bounds("files-line-101");
    assert!(
        (top.y - list.y).abs() < 24.,
        "switching workspace lost the line: {} vs {}",
        top.y,
        list.y
    );
    assert_eq!(app.error(), None);
}

fn text_bounds(app: &mut TestApp, line: &str) -> zgx::scene::Rect {
    let target = format!(r#"#files-viewer-list >> "{line}""#);
    app.bounds(&target)
}

#[test]
fn wrapped_and_unwrapped_lines_follow_the_wrap_setting() {
    let long_one = format!("const ONE = {};", "a".repeat(240));
    let long_two = format!("const TWO = {};", "b".repeat(240));
    let content = format!("{long_one}\n{long_two}\n");
    let mut fixture = harness();
    set_files(&mut fixture, &[("src/a.rs", content.as_str())]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    app.click(r#"role:treeitem "src""#);
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "a.rs""#).is_some()));
    app.click(r#"role:treeitem "a.rs""#);
    assert!(app.wait_until(|app| app.find("files-viewer-list").is_some()));
    let key = FileKey::from_text("src/a.rs", FileText::new(content).fingerprint());
    assert!(
        app.wait_until(|_| desktop.file_syntax.borrow_mut().get(&key).is_some()),
        "syntax highlighting did not finish for src/a.rs"
    );
    assert!(
        app.wait_until(|app| app.bounds("files-line-1").height > 25.),
        "a long line did not wrap: {}",
        app.tree()
    );
    let wrapped_height = app.bounds("files-line-1").height;
    assert!(wrapped_height > 19.);
    let wrapped_width = text_bounds(&mut app, &long_one).width;
    assert!(wrapped_width <= app.bounds("files-viewer-list").width);

    desktop.apply(Msg::SetWrapCode(false));
    assert!(
        app.wait_until(
            |app| app.find("files-line-1").is_some() && app.bounds("files-line-1").height < 20.
        ),
        "unwrapped row did not shrink: {:?}",
        app.error()
    );
    assert!(app.bounds("files-line-1").height <= 19.5);
    let one_before = text_bounds(&mut app, &long_one);
    let two_before = text_bounds(&mut app, &long_two);
    assert!(one_before.width > app.bounds("files-viewer-list").width);

    let row = app.find("files-line-1").expect("first line");
    zgx_script::driver::wheel(&mut app.ui, row, 120., 0., None);
    app.frames(3);
    let one_after = text_bounds(&mut app, &long_one);
    let two_after = text_bounds(&mut app, &long_two);
    let moved_one = one_before.x - one_after.x;
    let moved_two = two_before.x - two_after.x;
    assert!(
        moved_one > 40.,
        "the code did not move sideways: {moved_one}"
    );
    assert!(
        (moved_one - moved_two).abs() < 1.,
        "lines moved apart: {moved_one} vs {moved_two}"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn a_twenty_thousand_line_file_mounts_only_visible_rows() {
    let mut content = String::new();
    for index in 1..=20_000 {
        content.push_str(&format!("const L{index}: u32 = {index};\n"));
    }
    let mut fixture = harness();
    set_files(&mut fixture, &[("src/big.rs", content.as_str())]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    app.click(r#"role:treeitem "src""#);
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "big.rs""#).is_some()));
    app.click(r#"role:treeitem "big.rs""#);
    assert!(app.wait_until(|app| app.find("files-viewer-list").is_some()));
    assert!(app.wait_until(|app| app.find("files-line-1").is_some()));
    assert!(app.find("files-line-20000").is_none());
    let list = app.find("files-viewer-list").expect("list");
    let rows = zgx_script::driver::rows(&app.ui.scene.borrow(), list);
    assert!(!rows.is_empty());
    assert!(
        rows.len() < 200,
        "mounted {} rows for 20000 lines",
        rows.len()
    );
    assert_eq!(app.error(), None);
}

fn assert_model_matches(desktop: &Desktop) {
    let actual = desktop.model.with_untracked(Clone::clone);
    let state = desktop.state.borrow();
    let images_dir = state.repo.ready().and_then(|repo| {
        let Route::Workspace { name, .. } = &state.route else {
            return None;
        };
        Some(desktop.ports.borrow().guides.images_dir(repo, name))
    });
    let expected = match images_dir.as_deref() {
        Some(dir) => crate::model::full_value_with_images(
            &state,
            true,
            desktop.code_version.get(),
            desktop.rows_version.get(),
            Some(dir),
        ),
        None => crate::model::full_value(
            &state,
            true,
            desktop.code_version.get(),
            desktop.rows_version.get(),
        ),
    };
    assert_eq!(
        actual, expected,
        "published model diverged from full projection"
    );
}

fn open_path(desktop: &Desktop, app: &mut TestApp, path: &str) {
    app.click(&format!(r#"role:treeitem "{path}""#));
    assert!(
        app.wait_until(|_| active_file(desktop).as_deref() == Some(path)),
        "did not activate {path}: {:?}",
        app.error()
    );
}

#[test]
fn no_file_open_shows_the_empty_state_with_the_palette_hint() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "a\n")]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    assert!(app.find("files-empty").is_some());
    assert_eq!(app.text("files-empty-title"), "Ningún archivo abierto");
    assert!(app.texts().iter().any(|text| text == "⌘P"));
    assert!(app.texts().iter().any(|text| text == "Buscar archivo"));
    assert_eq!(app.error(), None);
}

#[test]
fn each_file_state_renders_its_message() {
    let mut fixture = harness();
    set_files(
        &mut fixture,
        &[
            ("empty.rs", ""),
            ("binary.rs", ""),
            ("large.rs", ""),
            ("missing.rs", ""),
            ("plain.rs", "ok\n"),
        ],
    );
    set_content(
        &fixture,
        "empty.rs",
        FileContent::Text(FileText::new(String::new())),
    );
    set_content(&fixture, "binary.rs", FileContent::Binary);
    set_content(
        &fixture,
        "large.rs",
        FileContent::TooLarge {
            bytes: 3 * 1024 * 1024,
        },
    );
    set_content(&fixture, "missing.rs", FileContent::Missing);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);

    open_path(&desktop, &mut app, "empty.rs");
    assert!(app.wait_until(|app| app.find("files-empty-file").is_some()));
    assert_eq!(app.text("files-empty-file"), "Archivo vacío");

    open_path(&desktop, &mut app, "binary.rs");
    assert!(app.wait_until(|app| app.find("files-binary").is_some()));
    assert_eq!(app.text("files-binary"), "Archivo binario");

    open_path(&desktop, &mut app, "large.rs");
    assert!(app.wait_until(|app| app.find("files-too-large").is_some()));
    assert!(
        app.text("files-too-large").contains("3.0 MiB"),
        "size missing: {}",
        app.text("files-too-large")
    );

    open_path(&desktop, &mut app, "missing.rs");
    assert!(app.wait_until(|app| app.find("files-missing").is_some()));
    assert_eq!(app.text("files-missing"), "Este archivo ya no existe");

    open_path(&desktop, &mut app, "plain.rs");
    assert!(app.wait_until(|app| app.find("files-viewer-list").is_some()));
    assert!(app.wait_until(|app| { app.find(r#"#files-viewer-list >> "ok""#).is_some() }));
    assert_eq!(app.error(), None);
}

#[test]
fn failed_listing_and_read_show_the_error_and_retry() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "hola\n")]);
    *fixture.vcs.list_error.lock().expect("list error") = Some("permiso denegado".into());
    let (_desktop, mut app) = mount(&fixture, 1000., 600.);
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("tab-files")));
    app.click("tab-files");
    assert!(
        app.wait_until(|app| app.find("files-list-error").is_some()),
        "listing error did not render: {:?}",
        app.error()
    );
    assert!(app.wait_until(|app| {
        app.texts()
            .iter()
            .any(|text| text.contains("permiso denegado"))
    }));
    assert!(app.find("files-list-retry").is_some());

    *fixture.vcs.list_error.lock().expect("list error") = None;
    app.click("files-list-retry");
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "a.rs""#).is_some()));

    *fixture.vcs.read_error.lock().expect("read error") = Some("no se puede leer".into());
    app.click(r#"role:treeitem "a.rs""#);
    assert!(
        app.wait_until(|app| app.find("files-read-error").is_some()),
        "read error did not render: {:?}",
        app.error()
    );
    assert!(app.wait_until(|app| {
        app.texts()
            .iter()
            .any(|text| text.contains("no se puede leer"))
    }));
    assert!(app.find("files-read-retry").is_some());

    *fixture.vcs.read_error.lock().expect("read error") = None;
    app.click("files-read-retry");
    assert!(app.wait_until(|app| app.find("files-viewer-list").is_some()));
    assert!(app.wait_until(|app| { app.find(r#"#files-viewer-list >> "hola""#).is_some() }));
    assert_eq!(app.error(), None);
}

#[test]
fn loading_skeletons_wait_for_the_loading_delay() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "uno\n")]);
    let list_gate = Arc::new(Gate::default());
    let read_gate = Arc::new(Gate::default());
    {
        let vcs = Arc::get_mut(&mut fixture.vcs).expect("unique vcs");
        vcs.list_gate = Some(list_gate.clone());
        vcs.read_gate = Some(read_gate.clone());
    }
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("tab-files")));
    app.click("tab-files");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .file_browser()
            .is_some_and(|browser| matches!(browser.files, Load::Loading))
    }));
    app.frames(4);
    assert!(
        app.find("files-loading-tree").is_none(),
        "the tree skeleton appeared before the delay"
    );
    app.skip_frames(20);
    app.frames(2);
    assert!(
        app.wait_until(|app| app.find("files-loading-tree").is_some()),
        "the tree skeleton did not appear after the delay: {:?}",
        app.error()
    );
    list_gate.release();
    wait_ready_files(&desktop, &mut app);
    assert!(app.wait_until(|app| app.find("files-loading-tree").is_none()));
    assert!(app.find(r#"role:treeitem "a.rs""#).is_some());

    app.click(r#"role:treeitem "a.rs""#);
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .file_browser()
            .is_some_and(|browser| {
                browser
                    .active_file()
                    .is_some_and(|tab| matches!(tab.content, Load::Loading))
            })
    }));
    app.frames(4);
    assert!(
        app.find("files-loading-viewer").is_none(),
        "the viewer skeleton appeared before the delay"
    );
    app.skip_frames(20);
    app.frames(2);
    assert!(
        app.wait_until(|app| app.find("files-loading-viewer").is_some()),
        "the viewer skeleton did not appear after the delay: {:?}",
        app.error()
    );
    read_gate.release();
    assert!(app.wait_until(|app| app.find("files-viewer-list").is_some()));
    assert!(app.wait_until(|app| { app.find(r#"#files-viewer-list >> "uno""#).is_some() }));
    assert_eq!(app.error(), None);
}

#[test]
fn an_empty_checkout_explains_why_the_files_tree_is_blank() {
    let mut fixture = harness();
    set_files(&mut fixture, &[]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    assert!(app.wait_until(|app| app.shown("files-empty-tree")));
    assert_eq!(app.text("files-empty-tree"), "Sin archivos");
    assert!(!app.shown("files-no-results"));
}

#[test]
fn a_search_without_matches_says_sin_resultados() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "a\n"), ("b.rs", "b\n")]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    app.click("files-search");
    app.type_text("files-search", "zzz");
    assert!(app.wait_until(|app| app.find("files-no-results").is_some()));
    assert_eq!(app.text("files-no-results-label"), "Sin resultados");
    assert_eq!(app.error(), None);
}

#[test]
fn the_first_result_stays_highlighted_after_each_search_change() {
    let mut fixture = harness();
    set_files(
        &mut fixture,
        &[("alpha.rs", "a\n"), ("beta.rs", "b\n"), ("gamma.rs", "g\n")],
    );
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    app.click("files-search");
    app.type_text("files-search", "a");
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "alpha.rs""#).is_some()));
    let first = r#"role:treeitem "alpha.rs""#;
    let second = r#"role:treeitem "gamma.rs""#;
    assert!(app.wait_until(|app| highlighted(app, first) && !highlighted(app, second)));
    app.keys("ArrowDown");
    assert!(app.wait_until(|app| highlighted(app, second) && !highlighted(app, first)));
    app.fill("files-search", "ta");
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "beta.rs""#).is_some()));
    assert!(app.wait_until(|app| highlighted(app, r#"role:treeitem "beta.rs""#)));
    assert_eq!(app.error(), None);
}

#[test]
fn cmd_p_opens_files_cold_from_code_and_selects_the_search() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("alpha.rs", "a\n"), ("beta.rs", "b\n")]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("tab-files")));
    assert_eq!(
        desktop.model_publisher.borrow().build_count(Section::Files),
        0
    );
    app.keys("cmd+p");
    assert!(
        app.wait_until(|app| {
            app.shown("files-search") && app.ui.input.focused() == app.find("files-search")
        }),
        "cold cmd+p did not focus the search: {:?}",
        app.error()
    );
    app.ui.dispatch(InputEvent::Text("beta".into()));
    app.frames(2);
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .file_browser()
            .is_some_and(|browser| browser.filter == "beta")
    }));
    assert_eq!(app.error(), None);
}

#[test]
fn a_new_version_keeps_the_reading_position() {
    let mut fixture = harness();
    let lines: Vec<String> = (1..=200)
        .map(|index| format!("line {index} = main();"))
        .collect();
    let long = format!("{}\n", lines.join("\n"));
    set_files(&mut fixture, &[("src/a.rs", long.as_str())]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    app.click(r#"role:treeitem "src""#);
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "a.rs""#).is_some()));
    app.click(r#"role:treeitem "a.rs""#);
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/a.rs")));
    assert!(app.wait_until(|app| app.find("files-viewer-list").is_some()));
    assert!(app.wait_until(|app| app.find("files-line-1").is_some()));
    app.click("files-viewer-list");
    app.scroll("files-viewer-list", 1900.);
    app.frames(4);
    assert!(app.wait_until(|app| app.find("files-line-101").is_some()));
    let list = app.bounds("files-viewer-list");
    let top = app.bounds("files-line-101");
    assert!(
        (top.y - list.y).abs() < 24.,
        "line 101 at {} not {}",
        top.y,
        list.y
    );
    let before = model_files(&desktop);
    let before_version = text(
        before
            .field("file")
            .expect("file")
            .field("version")
            .expect("version"),
    )
    .expect("version text")
    .to_string();

    let mut changed = lines.clone();
    changed[0] = "line 1 = changed();".to_string();
    let new_text = format!("{}\n", changed.join("\n"));
    set_content(
        &fixture,
        "src/a.rs",
        FileContent::Text(FileText::new(new_text)),
    );
    desktop.apply(Msg::Reload);
    assert!(app.wait_until(|_| {
        let model = model_files(&desktop);
        model
            .field("file")
            .and_then(|file| file.field("version"))
            .and_then(text)
            .is_some_and(|version| version != before_version)
    }));
    app.frames(4);
    assert!(
        app.wait_until(|app| app.find("files-line-101").is_some()),
        "version change lost the viewer: {:?}",
        app.error()
    );
    let list = app.bounds("files-viewer-list");
    let top = app.bounds("files-line-101");
    assert!(
        (top.y - list.y).abs() < 24.,
        "version change lost the line: {} vs {}",
        top.y,
        list.y
    );
    assert_eq!(app.error(), None);
}

fn label_within(app: &mut TestApp, tab: &str, label: &str) {
    let tab_bounds = app.bounds(tab);
    let target = format!(r#"#{tab} >> "{label}""#);
    assert!(
        app.find(&target).is_some(),
        "missing label {label} inside {tab}: {}",
        app.tree()
    );
    let bounds = app.bounds(&target);
    assert!(bounds.width > 0., "{tab} label has no width");
    assert!(
        bounds.height <= tab_bounds.height,
        "{tab} label wrapped: {:?} in {:?}",
        bounds,
        tab_bounds
    );
    assert!(
        bounds.x >= tab_bounds.x - 0.02
            && bounds.x + bounds.width <= tab_bounds.x + tab_bounds.width + 0.02,
        "{tab} label clipped: {:?} in {:?}",
        bounds,
        tab_bounds
    );
}

#[test]
fn three_workspace_tabs_fit_the_left_column_at_both_sizes() {
    for (width, height, files_width) in [(760., 500., 264.), (1490., 900., 320.)] {
        let mut fixture = harness();
        set_files(&mut fixture, &[("a.rs", "a\n")]);
        let (desktop, mut app) = mount(&fixture, width, height);
        app.click("workspace-a");
        assert!(app.wait_until(|app| app.shown("tab-files")));
        open_files_tab(&desktop, &mut app);
        app.frames(2);

        let tabs = app.bounds("workspace-tabs");
        let tree = app.bounds("role:tree");
        assert!(
            (tree.width - files_width).abs() < 1.,
            "{width}: tree {tree:?}"
        );
        let code = app.bounds("tab-code");
        let guide = app.bounds("tab-guide");
        let files = app.bounds("tab-files");
        assert!(guide.x >= code.x + code.width - 0.02, "{width}: overlap");
        assert!(files.x >= guide.x + guide.width - 0.02, "{width}: overlap");
        assert!(
            files.x + files.width <= tabs.x + tabs.width + 0.02,
            "{width}: tabs overflow {files:?} in {tabs:?}"
        );
        for (tab, label) in [
            ("tab-code", "Cambios"),
            ("tab-guide", "Guía"),
            ("tab-files", "Código"),
        ] {
            label_within(&mut app, tab, label);
        }
        assert_eq!(app.error(), None);
    }
}

#[test]
fn a_full_strip_scrolls_and_keeps_long_names_inside_their_tabs() {
    for (width, height) in [(760., 500.), (1490., 900.)] {
        let mut fixture = harness();
        let names: Vec<String> = (0..12)
            .map(|index| format!("a-very-long-file-name-that-needs-truncating-{index:02}.rs"))
            .collect();
        let refs: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), "x\n")).collect();
        set_files(&mut fixture, &refs);
        let (desktop, mut app) = mount(&fixture, width, height);
        open_files_tab(&desktop, &mut app);

        for name in &names {
            open_path(&desktop, &mut app, name);
        }
        app.frames(4);
        let strip = app.bounds("files-strip");
        let main = app.bounds("files-main");
        assert!(
            (strip.width - main.width).abs() < 1.,
            "{width}: {strip:?} {main:?}"
        );
        assert!((strip.height - 36.).abs() < 0.5, "{width}: strip {strip:?}");

        let last_id = format!("files-tab-{}", names[11]);
        let last = app.bounds(&last_id);
        assert!(
            last.width <= 220. + 0.5,
            "{width}: long tab not capped: {last:?}"
        );
        assert!(
            last.x >= strip.x - 0.5 && last.x + last.width <= strip.x + strip.width + 0.5,
            "{width}: active last tab outside strip: {last:?} in {strip:?}"
        );
        label_within(&mut app, &last_id, &names[11]);

        app.keys("ctrl+Tab");
        assert!(
            app.wait_until(|_| { active_file(&desktop).as_deref() == Some(names[0].as_str()) })
        );
        let first_id = format!("files-tab-{}", names[0]);
        assert!(
            app.wait_until(|app| {
                if app.find(&first_id).is_none() {
                    return false;
                }
                let bounds = app.bounds(&first_id);
                let strip = app.bounds("files-strip");
                bounds.x >= strip.x - 0.5 && bounds.x + bounds.width <= strip.x + strip.width + 0.5
            }),
            "{width}: active first tab outside strip"
        );
        assert_eq!(app.error(), None);
    }
}

#[test]
fn files_section_is_lazy_stable_and_matches_the_full_projection() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "a\n"), ("b.rs", "b\n")]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    let builds = || desktop.model_publisher.borrow().build_count(Section::Files);
    assert_eq!(builds(), 0, "files section built before a workspace");
    assert_eq!(
        desktop.model.with_untracked(Clone::clone).field("files"),
        Some(&zgx_script::Value::Nil)
    );
    assert_model_matches(&desktop);

    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("tab-files")));
    app.frames(2);
    assert_eq!(builds(), 0, "files section built before the first visit");
    assert_eq!(
        desktop.model.with_untracked(Clone::clone).field("files"),
        Some(&zgx_script::Value::Nil)
    );
    assert_model_matches(&desktop);

    app.click("tab-files");
    wait_ready_files(&desktop, &mut app);
    app.frames(2);
    assert!(builds() >= 1, "visiting archivos builds the section");
    let after_visit = builds();
    assert_model_matches(&desktop);

    let rows_before_refresh = desktop
        .state
        .borrow()
        .file_browser()
        .expect("browser")
        .rows
        .clone();
    desktop.apply(Msg::Reload);
    assert!(app.wait_until(|_| desktop.diff_started.get().is_none()));
    app.frames(2);
    assert_eq!(
        builds(),
        after_visit,
        "an unchanged refresh rebuilt the section"
    );
    let rows_after_refresh = desktop
        .state
        .borrow()
        .file_browser()
        .expect("browser")
        .rows
        .clone();
    assert!(
        Arc::ptr_eq(&rows_before_refresh, &rows_after_refresh),
        "an unchanged refresh rebuilt the rows"
    );
    assert_model_matches(&desktop);

    open_path(&desktop, &mut app, "a.rs");
    open_path(&desktop, &mut app, "b.rs");
    app.frames(2);
    let rows_before = desktop
        .state
        .borrow()
        .file_browser()
        .expect("browser")
        .rows
        .clone();
    let a_tab = "files-tab-a.rs";
    app.click(a_tab);
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("a.rs")));
    app.frames(2);
    let rows_after = desktop
        .state
        .borrow()
        .file_browser()
        .expect("browser")
        .rows
        .clone();
    assert!(
        Arc::ptr_eq(&rows_before, &rows_after),
        "switching the active tab rebuilt the rows"
    );
    assert_model_matches(&desktop);
    assert_eq!(app.error(), None);
}

#[test]
fn viewer_copies_code_without_numbers_and_scrolls_with_keys() {
    let mut fixture = harness();
    let mut content = String::new();
    for index in 1..=120 {
        content.push_str(&format!("line number code {index}\n"));
    }
    set_files(&mut fixture, &[("a.rs", content.as_str())]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "a.rs");
    assert!(app.wait_until(|app| app.find("files-viewer-list").is_some()));
    assert!(app.wait_until(|app| app.find("files-line-1").is_some()));

    app.ui.clear_text_selection();
    assert!(app.ui.select_all());
    let mut copied = String::new();
    assert!(app.ui.copy_selection_from(|content| {
        copied = content.text.clone();
        true
    }));
    let lines: Vec<&str> = copied.lines().collect();
    assert!(lines.len() >= 2, "nothing copied: {copied:?}");
    assert!(
        lines
            .iter()
            .all(|line| line.starts_with("line number code ")),
        "line numbers leaked into the copy: {copied:?}"
    );
    assert!(
        lines
            .iter()
            .all(|line| !line.starts_with("1\t") && !line.starts_with("120\t")),
        "numbers copied: {copied:?}"
    );

    app.click("files-lines");
    app.keys("PageDown");
    app.frames(3);
    assert!(
        app.wait_until(|app| app.find("files-line-1").is_none()),
        "PageDown did not scroll the viewer"
    );
    app.keys("Home");
    assert!(
        app.wait_until(|app| app.find("files-line-1").is_some()),
        "Home did not return to the top"
    );
    app.click("files-lines");
    app.keys("ArrowDown");
    app.frames(2);
    let list = app.bounds("files-viewer-list");
    let first = app.bounds("files-line-1");
    assert!(
        first.y < list.y - 1.,
        "ArrowDown did not move the code by a line: {first:?} in {list:?}"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn number_keys_reach_archivos_and_shortcuts_wait_for_a_dialog() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "a\n"), ("b.rs", "b\n")]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("tab-files")));
    app.keys("3");
    assert!(
        app.wait_until(|app| app.find(r#"role:treeitem "a.rs""#).is_some()),
        ":3 did not open Archivos: {:?}",
        app.error()
    );
    open_path(&desktop, &mut app, "a.rs");
    open_path(&desktop, &mut app, "b.rs");
    app.keys("cmd+k");
    assert!(app.wait_until(|app| app.shown("command-palette")));
    app.keys("ctrl+Tab");
    app.frames(2);
    assert_eq!(active_file(&desktop).as_deref(), Some("b.rs"));
    app.keys("cmd+p");
    app.frames(2);
    assert!(app.shown("command-palette"), "cmd+p closed the palette");
    app.keys("cmd+w");
    app.frames(2);
    assert_eq!(
        desktop
            .state
            .borrow()
            .file_browser()
            .expect("browser")
            .tabs
            .len(),
        2,
        "cmd+w closed a file behind the palette"
    );
    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("command-palette")));
    assert_eq!(app.error(), None);
}

fn background_pass(desktop: &std::rc::Rc<Desktop>, app: &mut TestApp) {
    let pass = desktop.clone();
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    app.executor.borrow_mut().spawn(async move {
        pass.refresh_once(0).await;
        finished.set(true);
    });
    assert!(
        app.wait_until(|_| done.get()),
        "background pass did not finish"
    );
}

#[test]
fn a_background_pass_reads_no_files_while_a_foreground_read_is_in_flight() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "uno\n")]);
    let read_gate = Arc::new(Gate::default());
    Arc::get_mut(&mut fixture.vcs)
        .expect("unique vcs")
        .read_gate = Some(read_gate.clone());
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    app.click(r#"role:treeitem "a.rs""#);
    assert!(app.wait_until(|_| desktop.state.borrow().file_reads_pending()));

    background_pass(&desktop, &mut app);
    assert!(
        !fixture.log.contains("files.list:a:Skip"),
        "the pass listed files under a pending foreground read"
    );

    read_gate.release();
    assert!(app.wait_until(|_| !desktop.state.borrow().file_reads_pending()));
    background_pass(&desktop, &mut app);
    assert!(
        fixture.log.contains("files.list:a:Skip"),
        "the pass did not list files once the foreground read finished"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn the_workspace_header_stays_in_the_title_bar_and_a_collapsed_sidebar_keeps_a_rail() {
    let fixture = harness();
    let (_desktop, mut app) = mount(&fixture, 1100., 720.);
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("workspace-title")));
    let bar = app.bounds("titlebar");
    let title = app.bounds("workspace-title");
    assert!((bar.height - 44.).abs() < 0.1, "{bar:?}");
    assert!(title.y >= bar.y && title.y + title.height <= bar.y + bar.height);
    assert!(app.find("sidebar-reopen").is_none());
    let expanded_y = title.y;
    let panel = app.bounds("main-panel");
    let search = app.bounds("sidebar-search");
    assert!(
        (panel.y - search.y).abs() < 1.5,
        "the panel {panel:?} starts lower than the sidebar's search {search:?}"
    );
    let above = title.y - bar.y;
    let below = panel.y - (title.y + title.height);
    assert!(
        (above - below).abs() < 2.,
        "the header is not centred between the window's top and the panel: {above} above, {below} below"
    );

    app.click("sidebar-collapse");
    app.frames(1);
    assert!(
        (app.bounds("titlebar").height - 44.).abs() < 0.1,
        "the title bar slid instead of holding the header"
    );
    assert!(
        app.wait_until(|app| app.bounds("sidebar").width == 46. && app.shown("sidebar-reopen")),
        "the sidebar did not fold to a rail: {}",
        app.tree()
    );
    let bar = app.bounds("titlebar");
    let reopen = app.bounds("sidebar-reopen");
    let title = app.bounds("workspace-title");
    let row = app.bounds("workspace-title-row");
    assert_eq!(title.y, expanded_y, "the header moved vertically");
    assert!(title.x >= reopen.x + reopen.width, "{title:?} {reopen:?}");
    assert!(
        row.x + row.width <= bar.x + bar.width + 0.5,
        "{row:?} in {bar:?}"
    );
    assert!(app.shown("tab-code"), "the tabs stay in the panel");
    let rail = app.bounds("sidebar-rail");
    for id in [
        "rail-search",
        "rail-inicio",
        "rail-workspace-a",
        "rail-settings",
    ] {
        let button = app.bounds(id);
        assert!(
            app.shown(id) && button.x >= rail.x && button.x + button.width <= rail.x + rail.width,
            "`{id}` {button:?} is not in the rail {rail:?}"
        );
    }
    let axis = rail.x + rail.width / 2.;
    let centred = |app: &mut TestApp, id: &str| {
        let button = app.bounds(id);
        (button.x + button.width / 2. - axis).abs() < 0.5
    };
    for id in ["rail-search", "rail-project-/repo", "rail-workspace-a"] {
        assert!(
            centred(&mut app, id),
            "`{id}` {:?} is off the rail's axis {rail:?}",
            app.bounds(id)
        );
    }
    app.click("rail-project-/repo");
    assert!(
        app.wait_until(|app| app.find("rail-workspace-a").is_none()),
        "the rail did not fold the project"
    );
    assert!(
        centred(&mut app, "rail-project-/repo"),
        "a folded project leaves the rail's axis: {:?} in {rail:?}",
        app.bounds("rail-project-/repo")
    );
    app.click("rail-project-/repo");
    assert!(app.wait_until(|app| app.shown("rail-workspace-a")));

    app.click("rail-inicio");
    assert!(
        app.wait_until(|app| app.find("workspace-title").is_none()),
        "the rail did not lead home"
    );
    app.click("rail-workspace-a");
    assert!(
        app.wait_until(|app| app.shown("workspace-title")),
        "the rail did not open the workspace"
    );

    app.click("sidebar-reopen");
    assert!(
        app.wait_until(
            |app| app.find("sidebar-rail").is_none() && app.find("sidebar-reopen").is_none()
        ),
        "the rail stayed after reopening"
    );
    assert_eq!(app.bounds("workspace-title").y, expanded_y);
    assert_eq!(app.error(), None);
}

#[test]
fn a_keyboard_reader_can_show_blame_on_the_visible_line_without_hover() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "one\ntwo\n")]);
    set_blame(
        &fixture,
        "a.rs",
        FileBlame::new(
            vec![0, 1],
            vec![
                committed_blame_line("Ana", 5 * 60, "first change"),
                uncommitted_blame_line(),
            ],
        ),
    );
    let (_desktop, mut app) = open_viewer_file(&fixture, "a.rs");
    let focused = app.find(r#"role:treeitem "a.rs""#).expect("file tree row");
    app.ui.input.focus(&app.ui.scene, Some(focused));
    assert_eq!(app.ui.input.focused(), Some(focused));
    assert_eq!(fixture.log.count("files.blame"), 0);
    app.keys("b");
    assert!(
        app.wait_until(|app| app.shown("files-blame-1")),
        "{}",
        app.tree()
    );
    assert!(!app.shown("files-blame-2"));
}

#[test]
fn blame_note_appears_after_the_hover_delay_once_blame_is_ready_and_leaves_on_exit() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "one\ntwo\n")]);
    let gate = Arc::new(Gate::default());
    Arc::get_mut(&mut fixture.vcs)
        .expect("unique vcs")
        .blame_gate = Some(gate.clone());
    set_blame(
        &fixture,
        "a.rs",
        FileBlame::new(
            vec![0, 1],
            vec![
                committed_blame_line("Ana", 5 * 60, "first change"),
                uncommitted_blame_line(),
            ],
        ),
    );
    let (desktop, mut app) = open_viewer_file(&fixture, "a.rs");
    let line_before = app.bounds("files-line-1");
    let code_before = text_bounds(&mut app, "one");

    app.hover("files-line-1");
    assert!(app.find("files-blame-1").is_none(), "note appeared at once");
    app.frames(10);
    assert!(
        app.find("files-blame-1").is_none(),
        "note appeared before the delay"
    );
    assert_eq!(
        fixture.log.count("files.blame"),
        0,
        "blame was asked before the hover delay"
    );

    app.skip_frames(20);
    app.frames(2);
    assert!(
        app.wait_until(|_| fixture.log.contains("files.blame")),
        "blame was not asked after the hover delay"
    );
    assert!(
        desktop
            .state
            .borrow()
            .file_browser()
            .and_then(|browser| browser.active_file())
            .is_some_and(|tab| matches!(tab.blame, Load::Loading)),
        "blame finished before the gate released"
    );
    assert!(
        app.find("files-blame-1").is_none(),
        "the note showed while blame was loading"
    );

    gate.release();
    assert!(
        app.wait_until(|app| app.find("files-blame-1").is_some()),
        "the note did not appear when blame arrived: {:?}",
        app.error()
    );
    assert_eq!(app.text("files-blame-1"), "Ana, hace 5 min · first change");
    assert_eq!(app.bounds("files-line-1"), line_before, "the row moved");
    let code_after = text_bounds(&mut app, "one");
    assert_eq!(code_after, code_before, "the code moved");
    let note = app.bounds("files-blame-1");
    let code = app.find(r#"#files-viewer-list >> "one""#).expect("code");
    let ink = app
        .ui
        .scene
        .borrow()
        .text_range_area(code, 0..3)
        .expect("code ink");
    let gap = note.x - (ink.x + ink.width);
    assert!(
        (gap - 24.).abs() <= 1.,
        "expected a 24 pt gap after the last glyph, got {gap}"
    );

    app.hover("files-search");
    assert!(
        app.find("files-blame-1").is_none(),
        "the note stayed after the pointer left"
    );

    app.hover("files-line-1");
    app.skip_frames(20);
    app.frames(2);
    assert!(app.wait_until(|app| app.find("files-blame-1").is_some()));
    assert_eq!(
        fixture.log.count("files.blame"),
        1,
        "blame was asked again for the same version"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn blame_note_says_sin_confirmar_for_an_uncommitted_line_and_only_one_row_shows_it() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "one\ntwo\n")]);
    set_blame(
        &fixture,
        "a.rs",
        FileBlame::new(
            vec![0, 1],
            vec![
                committed_blame_line("Ana", 5 * 60, "first change"),
                uncommitted_blame_line(),
            ],
        ),
    );
    let (_desktop, mut app) = open_viewer_file(&fixture, "a.rs");

    app.hover("files-line-2");
    app.skip_frames(20);
    app.frames(2);
    assert!(app.wait_until(|app| app.find("files-blame-2").is_some()));
    assert_eq!(app.text("files-blame-2"), "Sin confirmar");

    app.hover("files-line-1");
    app.skip_frames(20);
    app.frames(2);
    assert!(app.wait_until(|app| app.find("files-blame-1").is_some()));
    assert_eq!(app.text("files-blame-1"), "Ana, hace 5 min · first change");
    assert!(
        app.find("files-blame-2").is_none(),
        "two rows showed a note at once"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn a_failed_blame_shows_nothing_and_retries_on_the_next_hover() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "one\n")]);
    *fixture.vcs.blame_error.lock().expect("blame error") = Some("sin historial".into());
    let (desktop, mut app) = open_viewer_file(&fixture, "a.rs");

    app.hover("files-line-1");
    app.skip_frames(20);
    app.frames(2);
    assert!(app.wait_until(|_| matches!(
        desktop.state.borrow().file_browser().unwrap().active_file().unwrap().blame,
        Load::Failed(_)
    )));
    assert!(app.find("files-blame-1").is_none());
    assert!(desktop.state.borrow().notice.is_none());

    *fixture.vcs.blame_error.lock().expect("blame error") = None;
    set_blame(&fixture, "a.rs", FileBlame::uncommitted("one\n"));
    app.hover("files-search");
    app.hover("files-line-1");
    app.skip_frames(20);
    app.frames(2);
    assert!(app.wait_until(|app| app.find("files-blame-1").is_some()));
    assert_eq!(fixture.log.count("files.blame"), 2);
    assert_eq!(app.error(), None);
}

#[test]
fn reload_retires_blame_without_remounting_unchanged_text() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "one\n")]);
    set_blame(&fixture, "a.rs", FileBlame::uncommitted("one\n"));
    let (desktop, mut app) = open_viewer_file(&fixture, "a.rs");
    app.hover("files-line-1");
    app.skip_frames(20);
    app.frames(2);
    assert!(app.wait_until(|app| app.find("files-blame-1").is_some()));
    assert_eq!(app.text("files-blame-1"), "Sin confirmar");
    let row = app.find("files-line-1").expect("row");

    set_blame(
        &fixture,
        "a.rs",
        FileBlame::new(
            vec![0],
            vec![committed_blame_line("Ana", 5 * 60, "committed")],
        ),
    );
    desktop.apply(Msg::Reload);
    assert!(app.wait_until(|app| app.find("files-blame-1").is_none()));
    assert_eq!(app.find("files-line-1"), Some(row));
    assert_eq!(fixture.log.count("files.blame"), 1);

    app.hover("files-search");
    app.hover("files-line-1");
    app.skip_frames(20);
    app.frames(2);
    assert!(app.wait_until(|app| app.find("files-blame-1").is_some()));
    assert_eq!(app.text("files-blame-1"), "Ana, hace 5 min · committed");
    assert_eq!(fixture.log.count("files.blame"), 2);
}

#[test]
fn copying_code_does_not_copy_the_blame_note() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "line one\nline two\n")]);
    set_blame(
        &fixture,
        "a.rs",
        FileBlame::new(
            vec![0, 0],
            vec![committed_blame_line("Ana", 5 * 60, "first change")],
        ),
    );
    let (_desktop, mut app) = open_viewer_file(&fixture, "a.rs");
    app.hover("files-line-1");
    app.skip_frames(20);
    app.frames(2);
    assert!(app.wait_until(|app| app.find("files-blame-1").is_some()));
    assert_eq!(app.text("files-blame-1"), "Ana, hace 5 min · first change");

    app.ui.clear_text_selection();
    assert!(app.ui.select_all());
    let mut copied = String::new();
    assert!(app.ui.copy_selection_from(|content| {
        copied = content.text.clone();
        true
    }));
    assert!(copied.contains("line one"), "nothing copied: {copied:?}");
    assert!(copied.contains("line two"), "nothing copied: {copied:?}");
    assert!(!copied.contains("Ana"), "blame author copied: {copied:?}");
    assert!(
        !copied.contains("first change"),
        "blame summary copied: {copied:?}"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn hovering_a_line_reruns_only_the_rows_involved() {
    let mut fixture = harness();
    let content: String = (1..=120)
        .map(|index| format!("line number code {index}\n"))
        .collect();
    set_files(&mut fixture, &[("a.rs", content.as_str())]);
    let lines: Vec<u32> = vec![0; 120];
    let entries: Vec<BlameLine> = (0..120)
        .map(|index| committed_blame_line("Ana", 5 * 60, &format!("change {index}")))
        .collect();
    set_blame(&fixture, "a.rs", FileBlame::new(lines, entries));
    let (desktop, mut app) = open_viewer_file(&fixture, "a.rs");
    assert!(
        app.wait_until(|_| desktop.file_syntax_in_flight.borrow().is_empty()),
        "highlighting did not settle"
    );
    app.frames(4);
    let stable = app.calls();
    app.frames(2);
    assert_eq!(app.calls(), stable, "the idle viewer still ran scripts");
    let list = app.find("files-viewer-list").expect("list");
    let mounted = zgx_script::driver::rows(&app.ui.scene.borrow(), list).len();
    assert!(mounted > 5, "only {mounted} rows mounted");

    let baseline = app.calls();
    app.hover("files-line-1");
    app.skip_frames(20);
    app.frames(2);
    assert!(
        app.wait_until(|app| app.find("files-blame-1").is_some()),
        "the note did not show"
    );
    let moved = app.calls().saturating_sub(baseline);
    assert!(
        moved < mounted as u64,
        "hovering rebuilt mounted rows: {moved} script calls for {mounted} rows"
    );

    let row = app.find("files-line-1").expect("hovered row");
    let before = app.bounds("files-line-1");
    app.scroll("files-viewer-list", 6.);
    app.frames(2);
    assert_eq!(app.find("files-line-1"), Some(row), "the row remounted");
    assert!(
        app.bounds("files-line-1").y < before.y,
        "the viewer did not scroll"
    );
    assert!(
        app.find("files-blame-1").is_none(),
        "the note stayed after the list scrolled"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn blame_omits_wrapped_lines_and_cannot_scroll_into_the_gutter() {
    let mut fixture = harness();
    let long_line = "word ".repeat(120);
    let content = format!("{long_line}\none\n");
    set_files(&mut fixture, &[("a.rs", &content)]);
    set_blame(&fixture, "a.rs", FileBlame::uncommitted(&content));
    let (desktop, mut app) = open_viewer_file(&fixture, "a.rs");
    assert!(app.wait_until(|app| app.bounds("files-line-1").height > 25.));
    app.hover("files-line-1");
    app.skip_frames(20);
    app.frames(2);
    assert!(app.wait_until(|_| matches!(
        desktop.state.borrow().file_browser().unwrap().active_file().unwrap().blame,
        Load::Ready(_)
    )));
    assert!(app.find("files-blame-1").is_none());

    desktop.apply(Msg::SetWrapCode(false));
    assert!(app.wait_until(|app| app.bounds("files-line-1").height < 20.));
    app.hover("files-line-2");
    app.skip_frames(20);
    app.frames(2);
    assert!(app.wait_until(|app| app.find("files-blame-2").is_some()));

    let row = app.find("files-line-2").expect("hovered row");
    let gutter = app.bounds("files-line-number-2");
    let before = text_bounds(&mut app, "one");
    let note_before = app.bounds("files-blame-2");
    let delta = note_before.x - gutter.x - gutter.width + 8.;
    zgx_script::driver::wheel(&mut app.ui, row, delta, 0., None);
    app.frames(3);
    assert!(before.x - text_bounds(&mut app, "one").x > delta - 1.);
    assert_eq!(app.find("files-line-2"), Some(row));
    assert!(
        app.find("files-blame-2").is_none(),
        "scroll did not dismiss the note"
    );

    app.hover("files-search");
    app.hover("files-line-2");
    app.skip_frames(20);
    app.frames(2);
    assert!(
        app.find("files-blame-2").is_none(),
        "the note overpainted the gutter"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn view_pills_use_fill_without_changing_label_ink_on_hover() {
    let fixture = harness();
    let (_desktop, mut app) = mount(&fixture, 1100., 720.);
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("tab-code")));
    super::assert_hover_changes_fill_not_ink(&mut app, "tab-guide", "Guía", "settings-btn");
    let label = r#"#tab-code >> "Cambios""#;
    let ink = super::text_color(&mut app, label);
    let rest = super::quad_style(&mut app, "tab-code").expect("pill").fill;
    app.hover("tab-code");
    app.frames(20);
    assert_eq!(super::text_color(&mut app, label), ink);
    let hovered = super::quad_style(&mut app, "tab-code").expect("pill").fill;
    assert_ne!(hovered, rest);
    assert_eq!(hovered.3, 255, "the selected pill lost its solid fill");
    let light = |fill: zgx::scene::Color| fill.0.min(fill.1).min(fill.2);
    assert!(
        hovered.3 >= rest.3 && light(hovered) >= light(rest),
        "the selected pill darkened under the pointer: {rest:?} -> {hovered:?}"
    );
}
