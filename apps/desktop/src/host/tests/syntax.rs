use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use reviu_core::app::state::Msg;
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::settings::DiffLayout;
use reviu_core::domain::workspace::{CommitId, DiffRange};
use zgx_script::testing::TestApp;
use zgx_script::{ScriptHost, Value};

use crate::host::{Desktop, SyntaxCompletion, install};
use crate::syntax::{FileKey, HighlightedFile};

const FIXTURE: &str = r#"
local store = ui.shared("app.model", nil :: any)
local model = ui.computed(function(): any
	return store:get()
end)
return ui.column {
	w_full = true,
	h_full = true,
	ui.text { id = "repo_state", function() return model:get().repo_state end },
}
"#;

fn mount(harness: &super::Harness) -> (Rc<Desktop>, TestApp) {
    let slot: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::new(RefCell::new(None));
    let set = slot.clone();
    let ports = harness.ports();
    let app = TestApp::new(move |runtime| {
        let host = ScriptHost::inline(runtime, "syntax", FIXTURE);
        let desktop = install(&host, ports, PathBuf::from("/work/repo"), || true);
        *set.borrow_mut() = Some(desktop);
        host
    });
    let desktop = slot.borrow().clone().expect("desktop installed");
    app.executor.borrow_mut().spawn(desktop.clone().run());
    desktop.start();
    app.frames(1);
    (desktop, app)
}

fn open_workspace(desktop: &Rc<Desktop>, app: &mut TestApp) {
    assert!(
        app.wait_until(|_| desktop.state.borrow().repo.ready().is_some()),
        "repo did not load"
    );
    desktop.apply(Msg::OpenWorkspace("a".to_string()));
    assert!(
        app.wait_until(|_| {
            desktop
                .state
                .borrow()
                .open
                .as_ref()
                .and_then(|open| open.diff.ready())
                .is_some()
        }),
        "diff did not load"
    );
}

fn diff_with(files: &[(&str, String)], head: &str) -> Diff {
    let patch: String = files.iter().map(|(_, patch)| patch.as_str()).collect();
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new(head),
        },
        files: parse_git_patch(&patch).expect("fixture patch parses"),
    }
}

fn harness_with_diff(diff: Diff) -> super::Harness {
    let mut harness = super::harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    harness
}

fn spans_len(value: Option<&Value>) -> usize {
    match value {
        Some(Value::List(spans)) => spans.len(),
        _ => 0,
    }
}

#[test]
fn row_requests_dedup_and_cache_highlight_jobs() {
    let harness = harness_with_diff(super::code_diff());
    let (desktop, mut app) = mount(&harness);
    open_workspace(&desktop, &mut app);
    assert_eq!(desktop.syntax_jobs.get(), 0);

    for row in [3., 4., 5., 6.] {
        let _ = desktop.row(Value::Num(row));
    }
    assert_eq!(desktop.syntax_jobs.get(), 1);
    assert_eq!(desktop.syntax_in_flight.borrow().len(), 1);

    assert!(
        app.wait_until(|_| desktop.syntax_in_flight.borrow().is_empty()),
        "syntax job did not complete"
    );
    let _ = desktop.row(Value::Num(3.));
    assert_eq!(desktop.syntax_jobs.get(), 1);
}

#[test]
fn rapid_row_requests_limit_in_flight_highlight_jobs() {
    let harness = harness_with_diff(super::tall_diff("x", 6));
    let (desktop, mut app) = mount(&harness);
    open_workspace(&desktop, &mut app);

    for file in 0..6 {
        let _ = desktop.row(Value::Num((3 + file * 3) as f64));
    }
    assert_eq!(desktop.syntax_jobs.get(), 2);
    assert_eq!(desktop.syntax_in_flight.borrow().len(), 2);

    assert!(
        app.wait_until(|_| desktop.syntax_in_flight.borrow().is_empty()),
        "first syntax jobs did not complete"
    );
    for file in 0..2 {
        let _ = desktop.row(Value::Num((3 + file * 3) as f64));
    }
    assert_eq!(desktop.syntax_jobs.get(), 2);

    for file in 2..4 {
        let _ = desktop.row(Value::Num((3 + file * 3) as f64));
    }
    assert_eq!(desktop.syntax_jobs.get(), 4);
    assert!(
        app.wait_until(|_| desktop.syntax_in_flight.borrow().is_empty()),
        "second syntax jobs did not complete"
    );

    for file in 4..6 {
        let _ = desktop.row(Value::Num((3 + file * 3) as f64));
    }
    assert_eq!(desktop.syntax_jobs.get(), 6);
    assert!(
        app.wait_until(|_| desktop.syntax_in_flight.borrow().is_empty()),
        "last syntax jobs did not complete"
    );

    for file in 0..6 {
        let _ = desktop.row(Value::Num((3 + file * 3) as f64));
    }
    assert_eq!(desktop.syntax_jobs.get(), 6);
}

#[test]
fn stale_syntax_completions_are_ignored() {
    let harness = harness_with_diff(super::code_diff());
    let (desktop, mut app) = mount(&harness);
    open_workspace(&desktop, &mut app);

    let key = {
        let state = desktop.state.borrow();
        let diff = state
            .open
            .as_ref()
            .and_then(|open| open.diff.ready())
            .expect("diff ready");
        FileKey::from_file(&diff.files[0])
    };
    let generation = desktop.syntax_generation.get();
    let version = desktop.syntax_version.get();
    for completion in [
        SyntaxCompletion {
            key: key.clone(),
            generation,
            job: 1,
            highlighted: HighlightedFile::Plain,
        },
        SyntaxCompletion {
            key: key.clone(),
            generation: generation.wrapping_sub(1),
            job: 0,
            highlighted: HighlightedFile::Plain,
        },
    ] {
        desktop.complete_syntax(completion);
        assert_eq!(desktop.syntax_version.get(), version);
        assert!(desktop.syntax.borrow_mut().get(&key).is_none());
    }
}

#[test]
fn unified_and_split_rows_share_cached_highlight() {
    let patch = "\
diff --git a/src/s.rs b/src/s.rs
--- a/src/s.rs
+++ b/src/s.rs
@@ -1,2 +1,2 @@
 fn main() {
-    let value = 1;
+    let value = 2;
";
    let harness = harness_with_diff(diff_with(
        &[("src/s.rs", patch.to_string())],
        "bbbbbbbbbbbb2222",
    ));
    let (desktop, mut app) = mount(&harness);
    open_workspace(&desktop, &mut app);

    let _ = desktop.row(Value::Num(4.));
    assert!(
        app.wait_until(|_| desktop.syntax_in_flight.borrow().is_empty()),
        "syntax job did not complete"
    );
    let unified = desktop.row(Value::Num(4.));
    assert!(spans_len(unified.field("spans")) > 0);
    assert_eq!(desktop.syntax_jobs.get(), 1);

    desktop.apply(Msg::SetLayout(DiffLayout::Split));
    let split = desktop.row(Value::Num(4.));
    assert!(spans_len(split.field("left").and_then(|line| line.field("spans"))) > 0);
    assert!(spans_len(split.field("right").and_then(|line| line.field("spans"))) > 0);
    assert_eq!(desktop.syntax_jobs.get(), 1);
}

#[test]
fn bundled_home_opens_a_diff_with_visible_syntax_colors_in_both_layouts() {
    let patch = "diff --git a/src/s.rs b/src/s.rs\n--- a/src/s.rs\n+++ b/src/s.rs\n@@ -1 +1 @@\n-let value = 1;\n+let value = 2;\n";
    let harness = harness_with_diff(diff_with(&[("src/s.rs", patch.into())], "bbbbbbbbbbbb2222"));
    let mut app = super::mount_real_shell(&harness);
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.shown("home")
        && app.shown("home-open-project")
        && app.shown("workspace-a")));
    app.click("workspace-a");
    for layout in ["view-unified", "view-split"] {
        assert!(app.wait_until(|app| app.shown(layout)));
        app.click(layout);
        let colored = app.wait_until(|app| {
            let Some(list) = app.find("diff-list") else {
                return false;
            };
            let scene = app.ui.scene.borrow();
            let mut nodes = vec![list];
            while let Some(node) = nodes.pop() {
                if let zgx::scene::NodeKind::RichText { text } = scene.kind(node)
                    && text.text() == "let value = 2;"
                    && scene.layout_visible(node)
                    && text
                        .runs()
                        .windows(2)
                        .any(|pair| pair[0].color != pair[1].color)
                {
                    for run in text.runs() {
                        assert_eq!(run.font.family, "OpenMono Nerd".into(), "{layout}");
                    }
                    return true;
                }
                nodes.extend_from_slice(scene.children(node));
            }
            false
        });
        assert!(
            colored,
            "{layout} did not paint syntax colors: {:?}",
            app.error()
        );
    }
    app.click("inicio");
    assert!(app.wait_until(|app| app.shown("home") && app.shown("home-open-project")));
}
