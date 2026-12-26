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
fn wrapped_code_continues_at_its_indentation_and_copies_leading_spaces() {
    let code = format!("let value = {};", "a".repeat(260));
    let indented = format!("    {code}");
    let tabbed = format!("\t\t{}", "b".repeat(180));
    let plain = "short".to_string();
    let content = format!("{indented}\n{tabbed}\n{plain}\n");
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.txt", content.as_str())]);
    let (_desktop, mut app) = open_viewer_file(&fixture, "a.txt");
    assert!(app.wait_until(|app| app.bounds("files-line-1").height > 25.));
    app.frames(20);
    let text_bounds = |app: &mut TestApp, needle: &str| {
        let scene = app.ui.scene.borrow();
        let mut stack = vec![scene.root()];
        let mut found = None;
        while let Some(node) = stack.pop() {
            if let NodeKind::Text { text, .. } = scene.kind(node)
                && text.contains(needle)
            {
                found = Some(scene.bounds(node));
            }
            stack.extend(scene.children(node).iter().copied());
        }
        drop(scene);
        found.unwrap_or_else(|| panic!("missing text {needle}"))
    };
    let rest = text_bounds(&mut app, "let value");
    let short = text_bounds(&mut app, "short");
    assert!(
        rest.x > short.x + 4.,
        "continuation has no hanging indent: {rest:?} vs {short:?}"
    );
    let list = app.bounds("files-viewer-list");
    assert!(rest.x + rest.width <= list.x + list.width + 1.);
    assert!(
        app.bounds("files-line-2").height > 25.,
        "tabbed line did not wrap"
    );
    app.ui.clear_text_selection();
    assert!(app.ui.select_all());
    let mut copied = String::new();
    assert!(app.ui.copy_selection_from(|content| {
        copied = content.text.clone();
        true
    }));
    let lines: Vec<&str> = copied.lines().collect();
    assert_eq!(lines[0], indented);
    assert_eq!(lines[1], tabbed);
    assert_eq!(lines[2], plain);
    assert_eq!(app.error(), None);
}

#[test]
fn a_deeply_indented_wrapped_line_caps_its_hanging_indent_at_half_the_code_width() {
    let deep = format!("{}let deep = {};", " ".repeat(220), "c".repeat(160));
    let content = format!("{deep}\n");
    let mut fixture = harness();
    set_files(&mut fixture, &[("b.txt", content.as_str())]);
    let (_desktop, mut app) = open_viewer_file(&fixture, "b.txt");
    assert!(app.wait_until(|app| app.bounds("files-line-1").height > 25.));
    let list = app.bounds("files-viewer-list");
    let line = app.bounds("files-line-1");
    let text_node = {
        let scene = app.ui.scene.borrow();
        let mut stack = vec![scene.root()];
        let mut found = None;
        while let Some(node) = stack.pop() {
            if let NodeKind::Text { text, .. } = scene.kind(node)
                && text.contains("let deep")
            {
                found = Some(scene.bounds(node));
            }
            stack.extend(scene.children(node).iter().copied());
        }
        found.expect("deep code text")
    };
    let indent = text_node.x - line.x;
    let half_available = list.width / 2.;
    assert!(
        indent > 0. && indent <= half_available + 24.,
        "deep hanging indent {indent} not capped at half the code width {half_available}: {text_node:?} in {list:?}"
    );
    app.ui.clear_text_selection();
    assert!(app.ui.select_all());
    let mut copied = String::new();
    assert!(app.ui.copy_selection_from(|content| {
        copied = content.text.clone();
        true
    }));
    assert_eq!(copied.lines().next(), Some(deep.as_str()));
    assert_eq!(app.error(), None);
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

fn drag_resize_edge(app: &mut TestApp, id: &str, dx: f32) {
    let bounds = app.bounds(id);
    let (x, y) = (bounds.x + bounds.width / 2., bounds.y + bounds.height / 2.);
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    app.ui.dispatch(InputEvent::PointerMove { x: x + dx, y });
    app.ui.dispatch(InputEvent::PointerUp {
        x: x + dx,
        y,
        button,
    });
    app.settle();
    app.frames(2);
}

#[test]
fn sidebar_and_files_dividers_resize_persist_and_reset() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.rs", "a\n")]);
    let (desktop, mut app) = mount(&fixture, 1600., 900.);
    app.click("workspace-a");
    assert!(
        app.wait_until(|app| app.error().is_none() && app.shown("code-ready")),
        "workspace did not open: {:?}",
        app.error()
    );
    let default_sidebar = app.bounds("sidebar").width;
    assert!(default_sidebar > 250., "{default_sidebar}");
    drag_resize_edge(&mut app, "sidebar-resize", 80.);
    assert!(
        app.wait_until(|_| desktop.state.borrow().settings.sidebar_width.is_some()),
        "sidebar width was not saved: {:?}",
        app.error()
    );
    let saved_sidebar = desktop.state.borrow().settings.sidebar_width.unwrap();
    assert!(saved_sidebar > 300, "{saved_sidebar}");
    assert!(
        app.wait_until(|app| (app.bounds("sidebar").width - saved_sidebar as f32).abs() < 1.5),
        "sidebar {} saved {saved_sidebar}",
        app.bounds("sidebar").width
    );
    let handle = app.find("sidebar-resize").unwrap();
    app.ui.input.focus(&app.ui.scene, Some(handle));
    app.keys("ArrowLeft");
    assert!(
        app.wait_until(|_| {
            desktop.state.borrow().settings.sidebar_width != Some(saved_sidebar)
        })
    );
    let shrunk = desktop.state.borrow().settings.sidebar_width.unwrap();
    assert!(shrunk < saved_sidebar);
    app.double_click("sidebar-resize");
    assert!(app.wait_until(|_| desktop.state.borrow().settings.sidebar_width.is_none()));
    assert!((app.bounds("sidebar").width - default_sidebar).abs() < 0.5);

    open_files_tab(&desktop, &mut app);
    let default_files = app.bounds("files-tree").width;
    assert!((default_files - 320.).abs() < 0.5, "{default_files}");
    drag_resize_edge(&mut app, "files-resize", 60.);
    assert!(
        app.wait_until(|_| desktop.state.borrow().settings.files_width.is_some()),
        "files width was not saved: {:?}",
        app.error()
    );
    let saved_files = desktop.state.borrow().settings.files_width.unwrap();
    assert!(saved_files > 350, "{saved_files}");
    assert!(app.bounds("files-tree").width > default_files + 50.);
    app.click("tab-code");
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("changes-tree").is_some()),
        "code tree did not return: {:?}",
        app.error()
    );
    assert!(
        (app.bounds("code-tree").width - f32::from(saved_files as u16)).abs() < 1.5,
        "both trees share the width: code {} files {saved_files}",
        app.bounds("code-tree").width
    );
    app.click("tab-files");
    assert!(app.wait_until(|app| app.find("files-resize").is_some()));
    app.double_click("files-resize");
    assert!(app.wait_until(|_| desktop.state.borrow().settings.files_width.is_none()));
    assert!((app.bounds("files-tree").width - default_files).abs() < 0.5);
    assert_eq!(app.error(), None);
}

#[test]
fn shrinking_the_window_under_a_stationary_resize_handle_keeps_the_saved_width() {
    let fixture = harness();
    let (desktop, mut app) = mount(&fixture, 1600., 900.);
    let viewport = app.ui.runtime.signal((1600., 900.));
    app.host.window_size(viewport.clone());
    desktop.apply(Msg::SetSidebarWidth(Some(400)));
    assert!(app.wait_until(|app| app.bounds("sidebar").width == 400.));
    let edge = app.bounds("sidebar-resize");
    let (x, y) = (edge.x + edge.width / 2., edge.y + edge.height / 2.);
    let button = PointerButton::Primary;
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.ui.dispatch(InputEvent::PointerDown { x, y, button });
    viewport.set((640., 900.));
    app.ui.scene.borrow_mut().resize(640., 900.);
    assert!(app.wait_until(|app| app.bounds("sidebar").width < 400.));
    app.ui.dispatch(InputEvent::PointerUp { x, y, button });
    app.frames(2);
    assert_eq!(desktop.state.borrow().settings.sidebar_width, Some(400));
    viewport.set((1600., 900.));
    app.ui.scene.borrow_mut().resize(1600., 900.);
    assert!(app.wait_until(|app| app.bounds("sidebar").width == 400.));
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

fn markdown_runs_colored(app: &mut TestApp, target: &str) -> bool {
    let root = app.find("files-viewer").expect("viewer");
    app.ui.prepare_frame();
    let scene = app.ui.scene.borrow();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match scene.kind(node) {
            NodeKind::RichText { text } if text.text() == target => {
                let colors = text.runs().iter().map(|run| run.color).collect::<Vec<_>>();
                return colors.windows(2).any(|pair| pair[0] != pair[1]);
            }
            _ => stack.extend_from_slice(scene.children(node)),
        }
    }
    false
}

#[test]
fn markdown_files_open_formatted_switch_to_text_and_remember_the_choice() {
    let mut fixture = harness();
    let markdown = "# Título\n\nPárrafo con **negrita** y `código`.\n\n- uno\n- dos\n\n```lua\nlocal x = 1\n```\n";
    set_files(
        &mut fixture,
        &[("README.md", markdown), ("src/a.rs", "fn main() {}\n")],
    );
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "README.md");
    assert!(
        app.wait_until(|app| app.shown("files-markdown") && app.shown("files-markdown-switch")),
        "markdown file did not open formatted: {:?}",
        app.error()
    );
    assert!(app.find("files-viewer-list").is_none());
    let texts = app.texts();
    assert!(texts.iter().any(|text| text == "Título"), "{texts:?}");
    assert!(texts.iter().any(|text| text == "uno"), "{texts:?}");
    assert!(!texts.iter().any(|text| text == "- uno"), "{texts:?}");
    assert!(
        app.wait_until(|app| markdown_runs_colored(app, "local x = 1")),
        "code block did not use syntax colours: {}",
        app.tree()
    );

    app.click("markdown-text");
    assert!(
        app.wait_until(|app| app.shown("files-viewer-list") && app.find("files-markdown").is_none()),
        "switching to text did not show the line viewer: {:?}",
        app.error()
    );
    assert_eq!(
        desktop.state.borrow().settings.markdown_view,
        reviu_core::domain::markdown::MarkdownView::Text
    );
    assert!(
        app.wait_until(|app| app.texts().iter().any(|text| text == "# Título")),
        "the text view did not show the markdown source: {:?}",
        app.texts()
    );

    app.click(r#"role:treeitem "src""#);
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "a.rs""#).is_some()));
    app.click(r#"role:treeitem "a.rs""#);
    assert!(
        app.wait_until(|_| active_file(&desktop).as_deref() == Some("src/a.rs")),
        "rust file did not open: {:?}",
        app.error()
    );
    assert!(
        app.wait_until(|app| app.find("files-viewer-list").is_some()),
        "rust file did not open as text"
    );
    assert!(app.find("files-markdown-switch").is_none());

    open_path(&desktop, &mut app, "README.md");
    assert!(
        app.wait_until(|app| app.find("files-markdown-switch").is_some()),
        "the markdown switch did not return"
    );
    app.click("markdown-formatted");
    assert!(
        app.wait_until(|app| app.shown("files-markdown")),
        "switching back to formatted did not mount it: {:?}",
        app.error()
    );
    assert_eq!(
        desktop.state.borrow().settings.markdown_view,
        reviu_core::domain::markdown::MarkdownView::Formatted
    );
    assert_eq!(app.error(), None);
}

#[test]
fn markdown_over_the_size_limit_opens_as_text_without_the_switch() {
    let mut fixture = harness();
    let mut content = String::from("# Grande\n\n");
    while content.len() <= 512 * 1024 {
        content.push_str("palabra larga para el documento\n");
    }
    set_files(&mut fixture, &[("grande.md", content.as_str())]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    app.click(r#"role:treeitem "grande.md""#);
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("grande.md")));
    assert!(
        app.wait_until(|app| app.find("files-viewer-list").is_some()),
        "large markdown file did not open as text: {:?}",
        app.error()
    );
    assert!(app.find("files-markdown").is_none());
    assert!(app.find("files-markdown-switch").is_none());
    let file = model_files(&desktop);
    let record = file.field("file").expect("file");
    assert_eq!(record.field("markdown").and_then(as_bool), Some(false));
    assert_eq!(extra_bool(record, "formatted"), Some(false));
    assert_eq!(app.error(), None);
}

fn as_bool(value: &zgx_script::Value) -> Option<bool> {
    match value {
        zgx_script::Value::Bool(value) => Some(*value),
        _ => None,
    }
}

fn extra_bool(value: &zgx_script::Value, field: &str) -> Option<bool> {
    value.field(field).and_then(as_bool)
}

#[test]
fn blame_from_formatted_markdown_switches_view_without_changing_the_preference() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.md", "# One\n\nTwo")]);
    set_blame(
        &fixture,
        "a.md",
        FileBlame::new(
            vec![0, 0, 0],
            vec![committed_blame_line("Ana", 300, "example")],
        ),
    );
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "a.md");
    assert!(app.wait_until(|app| app.shown("files-markdown")));
    app.keys("b");
    assert!(
        app.wait_until(|app| app.shown("files-blame-1")),
        "{}",
        app.tree()
    );
    assert_eq!(fixture.log.count("files.blame"), 1);
    assert_eq!(
        desktop.state.borrow().settings.markdown_view,
        reviu_core::domain::markdown::MarkdownView::Formatted
    );
    assert_eq!(app.error(), None);
}

// Scrolls the formatted document until that row is the first one in view.
fn scroll_markdown_to(app: &mut TestApp, row: &str) {
    let list = app.find("files-markdown-body").expect("list");
    for _ in 0..400 {
        let top = app.bounds("files-markdown-body").y;
        let step = app.find(row).map_or(400., |_| app.bounds(row).y - top);
        if step.abs() < 1. {
            return;
        }
        zgx_script::driver::scroll(&mut app.ui, list, step.min(400.));
        app.frames(2);
    }
    panic!("{row} never reached the top");
}

#[test]
fn switching_markdown_views_and_blame_keep_the_same_source_line() {
    let paragraph = "Una línea del primer párrafo.\n".repeat(300);
    let sections: String = (1..=100).map(|n| format!("\n## Apartado {n}\n")).collect();
    let text = format!("---\ntitle: Notas\n---\n{paragraph}{sections}");
    let line = text
        .lines()
        .position(|line| line == "## Apartado 10")
        .expect("heading")
        + 1;
    let mut fixture = harness();
    set_files(&mut fixture, &[("notas.md", &text)]);
    let authors = (0..text.lines().count())
        .map(|index| u32::from(index + 1 == line))
        .collect();
    set_blame(
        &fixture,
        "notas.md",
        FileBlame::new(
            authors,
            vec![
                committed_blame_line("Ana", 300, "otras"),
                committed_blame_line("Berta", 300, "apartado diez"),
            ],
        ),
    );
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "notas.md");
    assert!(app.wait_until(|app| app.shown("files-markdown-row-1")));
    let heading = "files-markdown-row-12";
    scroll_markdown_to(&mut app, heading);
    assert!(app.texts().iter().any(|text| text == "Apartado 10"));

    app.click("markdown-text");
    let source = format!("files-line-{line}");
    assert!(app.wait_until(|app| app.shown(&source)), "{}", app.tree());
    app.frames(4);
    let top = app.bounds("files-viewer-list").y;
    assert!((app.bounds(&source).y - top).abs() < 1.);

    app.click("markdown-formatted");
    assert!(app.wait_until(|app| app.shown(heading)), "{}", app.tree());
    app.frames(4);
    let top = app.bounds("files-markdown-body").y;
    assert!((app.bounds(heading).y - top).abs() < 1.);

    app.keys("b");
    let note = format!("files-blame-{line}");
    assert!(app.wait_until(|app| app.shown(&note)), "{}", app.tree());
    assert!(app.texts().iter().any(|text| text.contains("Berta")));
    assert_eq!(app.error(), None);
}

#[test]
fn a_short_markdown_fence_keeps_its_sideways_offset_after_leaving_the_window() {
    let wide = "palabra ".repeat(60);
    let rest: String = (0..200).map(|n| format!("\nPárrafo {n}\n")).collect();
    let mut fixture = harness();
    set_files(
        &mut fixture,
        &[("corto.md", &format!("```txt\n{wide}\n```\n{rest}"))],
    );
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "corto.md");
    let row = "files-markdown-row-1";
    let code = |app: &mut TestApp| {
        let root = app.find(row).expect("fence");
        let scene = app.ui.scene.borrow();
        let mut nodes = vec![root];
        while let Some(node) = nodes.pop() {
            if matches!(scene.kind(node), NodeKind::Text { text, .. } if text.starts_with("palabra"))
            {
                return scene.bounds(node).x;
            }
            nodes.extend_from_slice(scene.children(node));
        }
        panic!("no code in the fence");
    };
    assert!(app.wait_until(|app| app.shown(row)));
    let still = code(&mut app);
    let area = app.bounds(row);
    app.ui.dispatch(InputEvent::Scroll {
        x: area.x + area.width / 2.,
        y: area.y + area.height - 12.,
        delta_x: 200.,
        delta_y: 0.,
    });
    app.frames(3);
    let panned = code(&mut app);
    assert!(
        panned < still - 100.,
        "the fence did not move: {still} {panned}"
    );

    app.click("files-markdown-body");
    app.keys("End");
    assert!(app.wait_until(|app| app.find(row).is_none()));
    app.keys("Home");
    assert!(app.wait_until(|app| app.shown(row)));
    app.frames(3);
    assert_eq!(code(&mut app), panned);
    assert_eq!(app.error(), None);
}

#[test]
fn an_empty_ordered_item_keeps_its_number() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("lista.md", "1. uno\n2.\n3. tres\n")]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "lista.md");
    assert!(app.wait_until(|app| app.shown("files-markdown-row-3")));
    let markers: Vec<_> = app
        .texts()
        .into_iter()
        .filter(|text| ["1.", "2.", "3."].contains(&text.as_str()))
        .collect();
    assert_eq!(markers, ["1.", "2.", "3."]);
    assert_eq!(app.error(), None);
}

#[test]
fn each_markdown_mount_queues_only_eight_images_and_a_changed_document_reads_again() {
    let mut fixture = harness();
    let source = (0..10)
        .map(|index| format!("![Imagen {index}](picture-{index}.png)\n\n"))
        .collect::<String>();
    set_files(&mut fixture, &[("source.md", source.as_str())]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "source.md");
    assert!(app.wait_until(|_| desktop.markdown_image_loads() == 8));
    assert!(app.texts().iter().any(|text| text == "Imagen 9"));
    app.frames(8);
    assert_eq!(desktop.markdown_image_loads(), 8);

    set_content(
        &fixture,
        "source.md",
        FileContent::Text(FileText::new(format!("# Actualizado\n\n{source}"))),
    );
    desktop.apply(Msg::Reload);
    assert!(app.wait_until(|_| desktop.markdown_image_loads() == 16));
    assert!(app.texts().iter().any(|text| text == "Actualizado"));
    assert_eq!(app.error(), None);
}

#[test]
fn a_linked_markdown_image_keeps_its_destination_without_relisting() {
    let mut fixture = harness();
    let root = tempfile::tempdir().expect("checkout");
    std::fs::write(root.path().join("target.md"), "# Destino").expect("target file");
    Arc::get_mut(&mut fixture.vcs)
        .expect("unique vcs")
        .workspaces
        .as_mut()
        .expect("workspaces")[1]
        .path = root.path().to_owned();
    set_files(
        &mut fixture,
        &[
            (
                "source.md",
                "![Sin enlace](missing.png)\n\n[![Con enlace](missing.png)](target.md)",
            ),
            ("target.md", "# Destino"),
        ],
    );
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "source.md");
    let link = r#"role:link "Con enlace""#;
    assert!(app.wait_until(|app| app.shown(link)), "{}", app.tree());
    assert!(app.find(r#"role:link "Sin enlace""#).is_none());
    let lists = fixture.log.count("files.list");
    app.click(link);
    assert!(app.wait_until(|_| active_file(&desktop).as_deref() == Some("target.md")));
    assert_eq!(fixture.log.count("files.list"), lists);
    assert_eq!(app.error(), None);
}

#[test]
fn a_link_for_another_workspace_leaves_the_current_workspace_alone() {
    let mut fixture = harness();
    set_files(&mut fixture, &[("target.md", "# Target")]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    let stale = desktop
        .state
        .borrow()
        .markdown_workspace()
        .expect("workspace a")
        .clone();
    app.click("workspace-default");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .markdown_workspace()
            .is_some_and(|current| current.name == "default")
    }));
    let lists = fixture.log.count("files.list");
    desktop.apply(Msg::OpenMarkdownLink {
        workspace: stale,
        path: RepoPath::new("target.md"),
    });
    app.frames(2);
    assert_eq!(fixture.log.count("files.list"), lists);
    assert!(active_file(&desktop).is_none());
    assert_eq!(app.error(), None);
}

#[test]
fn markdown_emphasis_draws_more_ink_than_the_same_unstyled_word() {
    use zgx::scene::Rect;
    let mut fixture = harness();
    set_files(&mut fixture, &[("a.md", "MMMM **MMMM**")]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "a.md");
    assert!(app.wait_until(|app| app.shown("files-markdown")));
    let Ok(mut renderer) = zgx_gpu::GpuRenderer::new(1000, 600) else {
        eprintln!("no offscreen GPU adapter");
        return;
    };
    renderer.install_text(&mut app.ui.scene.borrow_mut());
    app.ui.refresh_text_geometry();
    let root = app.find("files-markdown-body").expect("formatted body");
    let mut scene = app.ui.scene.borrow_mut();
    let mut stack = vec![root];
    let node = loop {
        let node = stack.pop().expect("rendered emphasis");
        if matches!(scene.kind(node), NodeKind::RichText { text } if text.text() == "MMMM MMMM") {
            break node;
        }
        stack.extend_from_slice(scene.children(node));
    };
    let _ = scene.flush();
    renderer
        .render(&scene, &[Rect::new(0., 0., 1000., 600.)])
        .expect("paint");
    let pixels = renderer.readback().expect("offscreen pixels");
    let ink = |range| {
        let rect = scene.text_range_area(node, range).expect("word geometry");
        (rect.y.ceil() as usize..(rect.y + rect.height).floor() as usize)
            .flat_map(|y| {
                (rect.x.ceil() as usize..(rect.x + rect.width).floor() as usize)
                    .map(move |x| y * 1000 + x)
            })
            .filter(|pixel| {
                pixels[*pixel * 4..*pixel * 4 + 3]
                    .iter()
                    .all(|value| *value > 128)
            })
            .count()
    };
    let plain = ink(0..4);
    let bold = ink(5..9);
    assert!(
        plain > 0 && bold > plain,
        "plain ink {plain}, bold ink {bold}"
    );
}

#[test]
fn reviu_readme_opens_formatted() {
    let mut fixture = harness();
    set_files(
        &mut fixture,
        &[("README.md", include_str!("../../../../../README.md"))],
    );
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "README.md");
    assert!(app.wait_until(|app| app.shown("files-markdown-row-1")));
    assert!(app.shown("files-markdown-switch"));
    assert_eq!(app.error(), None);
}

#[test]
fn markdown_mounts_a_window_of_quote_and_list_rows_and_copies_past_it() {
    let text: String = (1..=5_000).map(|row| format!("> - Paso {row}\n")).collect();
    let mut fixture = harness();
    set_files(&mut fixture, &[("pasos.md", &text)]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "pasos.md");
    assert!(app.wait_until(|app| app.shown("files-markdown-row-1")));
    assert!(app.find("files-markdown-row-100").is_none());
    let first = app.bounds("files-markdown-row-1");
    assert_eq!(first.y + first.height, app.bounds("files-markdown-row-2").y);
    app.click("files-markdown-body");
    assert!(app.ui.select_all());
    let mut copied = String::new();
    assert!(app.ui.copy_selection_from(|content| {
        copied = content.text.clone();
        true
    }));
    assert!(copied.starts_with("Paso 1\n"), "{:.80}", copied);
    assert!(copied.contains("\nPaso 2500\n"));
    assert!(!copied.contains(['>', '•']));
    app.keys("End");
    assert!(app.wait_until(|app| app.shown("files-markdown-row-5000")));
    assert!(app.find("files-markdown-row-1").is_none());
    assert!(app.texts().iter().any(|text| text == "Paso 5000"));
    assert_eq!(app.error(), None);
}

#[test]
fn markdown_copies_one_fence_whose_body_spans_rows() {
    let code: String = (1..=40).map(|n| format!("\treturn {n}\n")).collect();
    let mut fixture = harness();
    let text = format!("```lua\n{code}```\n");
    set_files(&mut fixture, &[("fence.md", &text)]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "fence.md");
    assert!(app.wait_until(|app| app.shown("files-markdown-row-2")));
    let root = app.find("files-markdown-body").expect("list");
    let copies = {
        let scene = app.ui.scene.borrow();
        let mut nodes = vec![root];
        let mut copies = 0;
        while let Some(node) = nodes.pop() {
            if matches!(scene.kind(node), NodeKind::Text { text, .. } if text.as_ref() == "Copiar")
            {
                copies += 1;
            }
            nodes.extend_from_slice(scene.children(node));
        }
        copies
    };
    assert_eq!(copies, 1);
    app.click("files-markdown-body");
    assert!(app.ui.select_all());
    let mut copied = String::new();
    assert!(app.ui.copy_selection_from(|content| {
        copied = content.text.clone();
        true
    }));
    let lines: Vec<_> = copied
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::trim)
        .collect();
    let expected: Vec<_> = code.lines().map(str::trim).collect();
    assert_eq!(lines, expected);
    app.click(r#"role:button "Copiar código""#);
    assert_eq!(
        app.desktop
            .as_ref()
            .expect("headless clipboard")
            .clipboard(),
        code.trim_end_matches('\n')
    );
    assert_eq!(app.error(), None);
}

#[test]
#[ignore = "release rendering measurements"]
fn measure_markdown_document() {
    use reviu_core::domain::markdown::{
        MAX_RENDER_BYTES, MAX_RENDER_LINE_CHARS, MAX_RENDER_LINES, MAX_TABLE_CELLS,
        MAX_TABLE_COLUMNS, MarkdownView,
    };
    use std::time::Instant;

    let words = "A review needs clear evidence and a place to read it. ";
    let line = words.repeat(MAX_RENDER_LINE_CHARS / words.len() + 1);
    let row = line[..MAX_RENDER_LINE_CHARS - 1].to_owned() + "\n";
    let prose = row.repeat(MAX_RENDER_BYTES / row.len()) + &row[..MAX_RENDER_BYTES % row.len()];
    let mut gpu = zgx_gpu::GpuRenderer::new(1100, 700).expect("offscreen renderer");
    let frame = [zgx::scene::Rect::new(0., 0., 1100., 700.)];
    let table = format!(
        "| File | Result | Detail |\n| --- | --- | --- |\n{}",
        "| Report | Pass | Reviewed the changes |\n".repeat(MAX_RENDER_LINES - 2)
    );
    let wide = format!(
        "{}|\n{}|\n{}",
        "| Column ".repeat(MAX_TABLE_COLUMNS),
        "|---".repeat(MAX_TABLE_COLUMNS),
        "| Short row\n".repeat(MAX_TABLE_CELLS / MAX_TABLE_COLUMNS - 1)
    );
    let list = "- review the change\n".repeat(MAX_RENDER_LINES);
    let blocks = "> # Change\n\n".repeat(MAX_RENDER_LINES / 2);
    let fences = format!(
        "```lua\n{}```\n",
        "local x = 1\n".repeat(MAX_RENDER_LINES - 2)
    );
    for (label, text) in [
        ("single line", "a".repeat(MAX_RENDER_LINE_CHARS)),
        ("paragraph", prose),
        ("table", table),
        ("wide table", wide),
        ("list", list),
        ("small blocks", blocks),
        ("fences", fences),
    ] {
        let mut fixture = harness();
        set_files(&mut fixture, &[("bench.md", &text)]);
        let (desktop, mut app) = mount(&fixture, 1100., 700.);
        open_files_tab(&desktop, &mut app);
        desktop.apply(Msg::SetMarkdownView(MarkdownView::Text));
        open_path(&desktop, &mut app, "bench.md");
        assert!(app.wait_until(|app| app.shown("files-viewer-list")));
        gpu.install_text(&mut app.ui.scene.borrow_mut());
        app.ui.refresh_text_geometry();
        app.frame();
        let mut draw = |app: &TestApp| {
            let mut scene = app.ui.scene.borrow_mut();
            let _ = scene.flush();
            gpu.render(&scene, &frame).expect("offscreen draw");
        };
        draw(&app);
        let now = Instant::now();
        desktop.apply(Msg::SetMarkdownView(MarkdownView::Formatted));
        app.frame();
        draw(&app);
        let initial = now.elapsed();
        assert!(app.shown("files-markdown"), "{label}: {}", app.tree());
        let now = Instant::now();
        desktop.apply(Msg::SetTheme(reviu_core::app::state::ThemeChoice::Light));
        app.frame();
        draw(&app);
        let theme = now.elapsed();
        let node = app.find("files-markdown-body").expect("list");
        let scroll = (0..5)
            .map(|_| {
                let now = Instant::now();
                zgx_script::driver::scroll(&mut app.ui, node, 150.);
                app.frame();
                draw(&app);
                now.elapsed()
            })
            .max()
            .expect("scroll measurements");
        eprintln!("{label}: first {initial:.1?}; theme {theme:.1?}; scroll {scroll:.1?}");
        assert_eq!(app.error(), None);
    }
}

#[test]
fn a_remote_image_in_markdown_shows_its_alt_text_and_loads_nothing() {
    let mut fixture = harness();
    let markdown =
        "![Imagen remota](https://example.invalid/x.png)\n\n![Imagen local](captura.png)\n";
    set_files(&mut fixture, &[("remota.md", markdown)]);
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "remota.md");
    assert!(
        app.wait_until(|app| app.shown("files-markdown")),
        "formatted markdown did not mount: {:?}",
        app.error()
    );
    assert!(
        app.wait_until(|app| app.texts().iter().any(|text| text == "Imagen remota")),
        "remote image alt text missing: {:?}",
        app.texts()
    );
    assert!(app.wait_until(|_| desktop.markdown_image_loads() == 1));
    app.frames(4);
    assert_eq!(desktop.markdown_image_loads(), 1);
    assert_eq!(app.error(), None);
}

#[test]
fn ver_con_formato_opens_the_changed_markdown_file_in_code() {
    let mut fixture = harness();
    let markdown = "# Guía\n\nHola\n";
    set_files(
        &mut fixture,
        &[("docs/guia.md", markdown), ("other.md", "# Otra\n")],
    );
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(|_, _| Ok(super::diff_of("docs/guia.md", "bbbbbbbbbbbb2222")));
    let (desktop, mut app) = mount(&fixture, 1000., 600.);
    open_files_tab(&desktop, &mut app);
    open_path(&desktop, &mut app, "other.md");
    assert!(app.wait_until(|app| app.shown("files-markdown")));
    app.click("markdown-text");
    assert!(app.wait_until(|app| app.shown("files-viewer-list")));
    let lists = fixture.log.count("files.list");
    assert_eq!(lists, 1);
    app.click("tab-code");
    assert!(
        app.wait_until(|app| app.shown("code-ready") && app.find("format-file-0").is_some()),
        "diff header did not offer the formatted view: {}",
        app.tree()
    );
    app.click("format-file-0");
    assert!(
        app.wait_until(|_| active_file(&desktop).as_deref() == Some("docs/guia.md")),
        "the markdown file did not open in Código: {:?}",
        app.error()
    );
    assert!(
        app.wait_until(|app| app.shown("files-markdown")),
        "the opened markdown file was not formatted: {:?}",
        app.error()
    );
    assert!(
        app.wait_until(|app| app.texts().iter().any(|text| text == "Guía")),
        "formatted heading missing: {:?}",
        app.texts()
    );
    assert_eq!(fixture.log.count("files.list"), lists);
    assert_eq!(
        desktop.state.borrow().settings.markdown_view,
        reviu_core::domain::markdown::MarkdownView::Text
    );
    app.click("files-tab-other.md");
    assert!(app.wait_until(|app| app.shown("files-viewer-list")));
    assert_eq!(app.error(), None);
}

#[test]
fn deleted_markdown_files_do_not_offer_the_formatted_view() {
    let mut fixture = harness();
    let patch = "\
diff --git a/keep.md b/keep.md
new file mode 100644
--- /dev/null
+++ b/keep.md
@@ -0,0 +1 @@
+# New

diff --git a/old.md b/old.md
deleted file mode 100644
--- a/old.md
+++ /dev/null
@@ -1 +0,0 @@
-# Viejo
";
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff = Box::new(move |_, _| {
        Ok(reviu_core::domain::diff::Diff {
            range: reviu_core::domain::workspace::DiffRange {
                base: CommitId::new("aaaaaaaaaaaa1111"),
                head: CommitId::new("bbbbbbbbbbbb2222"),
            },
            files: reviu_core::domain::diff::parse_git_patch(patch)
                .expect("patch with two Markdown files"),
        })
    });
    let (_desktop, mut app) = mount(&fixture, 1000., 600.);
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.find("format-file-0").is_some()));
    assert!(app.find("format-file-1").is_none());
    assert_eq!(app.error(), None);
}
