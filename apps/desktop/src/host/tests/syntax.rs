use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use reviu_core::app::state::Msg;
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::settings::DiffLayout;
use reviu_core::domain::workspace::{CommitId, DiffRange};
use reviu_core::ports::Snapshot;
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
        let desktop = install(&host, runtime, ports, PathBuf::from("/work/repo"), || true);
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
            elapsed: std::time::Duration::from_millis(5),
            key: key.clone(),
            generation,
            job: 1,
            highlighted: HighlightedFile::Plain,
        },
        SyntaxCompletion {
            elapsed: std::time::Duration::from_millis(5),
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
                        assert_eq!(
                            run.font.family,
                            "JetBrainsMono Nerd Font Mono".into(),
                            "{layout}"
                        );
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

fn mounted_line(app: &mut TestApp, line: &str) -> Option<(zgx::scene::NodeId, bool)> {
    let list = app.find("diff-list")?;
    painted_line(app, list, line)
}

fn painted_line(
    app: &TestApp,
    root: zgx::scene::NodeId,
    line: &str,
) -> Option<(zgx::scene::NodeId, bool)> {
    use zgx::scene::NodeKind;
    let mut nodes = vec![root];
    let scene = app.ui.scene.borrow();
    while let Some(node) = nodes.pop() {
        match scene.kind(node) {
            NodeKind::Text { text, .. } if &**text == line => return Some((node, false)),
            NodeKind::RichText { text } if text.text() == line => {
                let colored = text
                    .runs()
                    .windows(2)
                    .any(|pair| pair[0].color != pair[1].color);
                return Some((node, colored));
            }
            _ => nodes.extend_from_slice(scene.children(node)),
        }
    }
    None
}

#[test]
fn tsx_component_after_a_clipped_closing_tag_is_colored_in_both_layouts() {
    let declaration = "export const SettingsUnavailable = ({ onClose, onRetry }: Props) => (";
    let patch = format!(
        "diff --git a/settings.tsx b/settings.tsx
--- a/settings.tsx
+++ b/settings.tsx
@@ -40,3 +40,8 @@
   </BottomSheet>
 )
\x20
+{declaration}
+  <BottomSheet
+    description={{onRetry ? m.route_error() : m.error()}}
+  />
+)
"
    );
    let harness = harness_with_diff(diff_with(&[("settings.tsx", patch)], "bbbbbbbbbbbb2222"));
    let (desktop, mut app) = super::mount_real_shell_with_desktop(&harness);
    app.ui.scene.borrow_mut().resize(1490., 900.);
    open_workspace(&desktop, &mut app);
    for layout in [DiffLayout::Unified, DiffLayout::Split] {
        desktop.apply(Msg::SetLayout(layout));
        app.frames(2);
        assert!(
            app.wait_until(|app| matches!(mounted_line(app, "  <BottomSheet"), Some((_, true))))
        );
        assert!(
            matches!(mounted_line(&mut app, declaration), Some((_, true))),
            "{layout:?}"
        );
    }
}

#[test]
fn pending_highlights_follow_the_viewport_and_keep_resolved_text_mounted() {
    let mut patch = String::from(
        "diff --git a/a.rs b/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/a.rs\n@@ -0,0 +1,96 @@\n",
    );
    for i in 1..=96 {
        patch.push_str(&format!("+const VALUE_{i}: u32 = {i};\n"));
    }
    let diff = diff_with(&[("a.rs", patch)], "bbbbbbbbbbbb2222");
    let key = FileKey::from_file(&diff.files[0]);
    let highlighted = crate::syntax::highlight_file(&diff.files[0]);
    let harness = harness_with_diff(diff);
    let (desktop, mut app) = super::mount_real_shell_with_desktop(&harness);
    app.ui.host_spare_time();
    app.ui.scene.borrow_mut().resize(1300., 720.);
    open_workspace(&desktop, &mut app);
    assert!(app.wait_until(|app| app.shown("diff-list") && desktop.syntax_in_flight.borrow().is_empty()));

    // Hold the split view's completion until the list has built its offscreen rows.
    desktop
        .syntax
        .replace(crate::syntax::SyntaxCache::default());
    desktop.apply(Msg::SetLayout(DiffLayout::Split));
    let generation = desktop.syntax_generation.get();
    let job = desktop.syntax_jobs.get() + 1;
    desktop
        .syntax_in_flight
        .borrow_mut()
        .insert(key.clone(), (job, generation));
    app.frames(3);
    app.scroll("diff-list", 30.);
    app.frames(2);
    app.spend_spare_time();
    let first = "const VALUE_1: u32 = 1;";
    let later = "const VALUE_40: u32 = 40;";
    let plain = mounted_line(&mut app, later).expect("prefetched row");
    assert!(!plain.1);
    desktop.complete_syntax(SyntaxCompletion {
        elapsed: std::time::Duration::from_millis(5),
        key,
        generation,
        job,
        highlighted,
    });
    assert!(app.wait_until(|app| matches!(mounted_line(app, first), Some((_, true)))));
    assert_eq!(mounted_line(&mut app, later), Some(plain));

    app.scroll("diff-list", 480.);
    assert!(app.wait_until(|app| matches!(mounted_line(app, later), Some((_, true)))));
    let mounted = mounted_line(&mut app, later).expect("highlighted line");
    desktop
        .syntax_signal
        .set(Value::Num((desktop.syntax_version.get() + 1) as f64));
    app.frames(3);
    assert_eq!(mounted_line(&mut app, later), Some(mounted));

    super::click_to_first_paint(&mut app, r#"#diff-sticky >> role:checkbox"#);
    let fold = app
        .handle
        .find("diff-collapsing-body")
        .expect("visible fold");
    assert!(matches!(painted_line(&app, fold, later), Some((_, true))));
}

fn refresh_tick(desktop: &Rc<Desktop>, app: &mut TestApp) {
    let worker = desktop.clone();
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    app.executor.borrow_mut().spawn(async move {
        worker.refresh_once(0).await;
        finished.set(true);
    });
    assert!(app.wait_until(|_| done.get()));
}

#[test]
fn a_refresh_that_wraps_an_unchanged_line_in_a_comment_recolors_it() {
    let initial_patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-fn old() {}\n+fn new() {}\n let value = 2;\n";
    let updated_patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,3 @@\n-fn old() {}\n+/* open\n let value = 2;\n+close */\n";
    let initial = diff_with(&[("a.rs", initial_patch.into())], "bbbbbbbbbbbb2222");
    let updated = diff_with(&[("a.rs", updated_patch.into())], "bbbbbbbbbbbb2222");
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let mut harness = super::harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(move |_, snapshot| {
        if snapshot == Snapshot::Refresh && count.fetch_add(1, Ordering::SeqCst) > 0 {
            Ok(updated.clone())
        } else {
            Ok(initial.clone())
        }
    });
    let (desktop, mut app) = super::mount_real_shell_with_desktop(&harness);
    app.ui.scene.borrow_mut().resize(1100., 720.);
    open_workspace(&desktop, &mut app);
    assert!(app.wait_until(|app| app.shown("diff-list")));
    let line = "let value = 2;";
    let colors = |app: &mut TestApp| -> Option<(Vec<zgx::scene::Color>, zgx::scene::NodeId)> {
        use zgx::scene::NodeKind;
        let mut nodes = vec![app.find("diff-list")?];
        let scene = app.ui.scene.borrow();
        while let Some(node) = nodes.pop() {
            if let NodeKind::RichText { text } = scene.kind(node)
                && text.text() == line
            {
                return Some((text.runs().iter().map(|run| run.color).collect(), node));
            }
            nodes.extend_from_slice(scene.children(node));
        }
        None
    };
    let before = app
        .wait_until(|app| colors(app).is_some())
        .then(|| colors(&mut app).expect("colored line"));
    let (before_colors, before_node) = before.expect("initial line was not colored");
    assert!(
        before_colors.len() > 1,
        "initial line was not a multi-token line: {before_colors:?}"
    );
    assert!(app.wait_until(|_| desktop.syntax_in_flight.borrow().is_empty()));
    refresh_tick(&desktop, &mut app);
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .and_then(|open| open.diff.ready())
            .is_some_and(|diff| diff.files[0].hunks[0].lines[1].text == "/* open")
    }));
    assert!(app.wait_until(|_| desktop.syntax_in_flight.borrow().is_empty()));
    let after = app
        .wait_until(|app| {
            colors(app).is_some_and(|(colors, node)| node != before_node && colors.len() == 1)
        })
        .then(|| colors(&mut app).expect("comment line"));
    let (after_colors, _) = after.expect("comment line did not replace the keyword colors");
    assert_ne!(after_colors, before_colors);
    assert_eq!(app.error(), None);
}

#[test]
fn plain_lines_stop_waiting_for_highlights_in_both_layouts() {
    let patch = "diff --git a/a.unknown b/a.unknown\n--- a/a.unknown\n+++ b/a.unknown\n@@ -1 +1 @@\n-before\n+after\n";
    let harness = harness_with_diff(diff_with(
        &[("a.unknown", patch.into())],
        "bbbbbbbbbbbb2222",
    ));
    let (desktop, mut app) = mount(&harness);
    open_workspace(&desktop, &mut app);
    let pending = desktop.row(Value::Num(3.));
    assert!(matches!(pending.field("spans"), Some(Value::Nil) | None));
    assert!(app.wait_until(|_| desktop.syntax_in_flight.borrow().is_empty()));
    let plain = desktop.row(Value::Num(3.));
    assert!(matches!(plain.field("spans"), Some(Value::List(list)) if list.is_empty()));
    desktop.apply(Msg::SetLayout(DiffLayout::Split));
    let split = desktop.row(Value::Num(3.));
    for side in ["left", "right"] {
        let spans = split.field(side).and_then(|line| line.field("spans"));
        assert!(matches!(spans, Some(Value::List(list)) if list.is_empty()));
    }
}

#[test]
fn the_performance_bar_updates_in_place_and_resets_on_home() {
    let (desktop, mut app) = super::mount_real_shell_with_desktop(&super::harness());
    app.ui.scene.borrow_mut().resize(760., 500.);
    assert!(
        app.wait_until(|app| app.shown("workspace-a") && app.shown("performance-bar")),
        "{:?}",
        app.error()
    );
    let bar = app.bounds("performance-bar");
    assert!((bar.y + bar.height - 500.).abs() < 0.1, "{bar:?}");
    let first = app.bounds("performance-fps");
    let next = app.bounds("performance-frame_ms");
    assert!(next.x - first.x - first.width >= 8., "{first:?} {next:?}");
    let last = app.bounds("performance-syntax_ms");
    assert!(
        (first.y - last.y).abs() < 1. && first.x < last.x && last.x + last.width <= 760.,
        "{first:?} {last:?}"
    );
    assert!(app.text("performance-fps-value").contains('—'));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    let list = app.find("diff-list").expect("visible list");
    assert!(app.wait_until(|_| desktop.syntax_in_flight.borrow().is_empty()));
    let version = desktop.rows_version.get();
    desktop
        .performance
        .update_process(Some(100.0), Some(1234 * 1024 * 1024));
    desktop
        .performance
        .record_diff(std::time::Duration::from_millis(12));
    desktop.performance.record_syntax(std::time::Duration::ZERO);
    app.frames(3);
    assert!(
        app.text("performance-diff_ms-value").contains("12.0 ms"),
        "{}",
        app.text("performance-diff_ms-value")
    );
    assert!(app.text("performance-syntax_ms-value").contains("0.0 ms"));
    let updated = app.bounds("performance-syntax_ms");
    assert_eq!(last.x, updated.x);
    assert!(updated.x + updated.width <= 760., "{updated:?}");
    assert_eq!(app.text("performance-cpu_percent-value"), "100.0 %");
    assert_eq!(app.text("performance-memory_bytes-value"), "1234.0 MiB");
    desktop
        .performance
        .update_process(Some(15.0), Some(90 * 1024 * 1024));
    app.frames(3);
    assert_eq!(app.text("performance-cpu_percent-value"), "100.0 %");
    app.scroll("diff-list", 4.);
    assert_eq!(app.text("performance-cpu_percent-value"), "15.0 %");
    assert_eq!(app.text("performance-memory_bytes-value"), "90.0 MiB");
    assert_eq!(app.find("diff-list"), Some(list));
    assert_eq!(desktop.rows_version.get(), version);
    desktop.apply(Msg::GoHome);
    app.frames(3);
    assert!(app.text("performance-diff_ms-value").contains('—'));
}
