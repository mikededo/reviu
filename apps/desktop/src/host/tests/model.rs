use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use reviu_core::app::state::{Load, Msg, WorkspaceEntry};
use reviu_core::domain::review::{Side, WorkspaceReview};
use reviu_core::domain::workspace::Repo;
use reviu_core::ports::Snapshot;
use zgx_script::ScriptHost;
use zgx_script::testing::TestApp;

use crate::host::{Desktop, install};
use crate::model::Section;

const FIXTURE: &str = r#"
local store = ui.shared("app.model", nil :: any)
local model = ui.computed(function(): any
	return store:get()
end)

local function dispatch(kind: string, value: any)
	ui.invoke("app.dispatch", { kind = kind, value = value })
end

local function action(id: string, kind: string, value: any)
	return ui.button {
		id = id,
		".",
		on_click = function()
			dispatch(kind, value)
		end,
	}
end

return ui.column {
	w_full = true,
	h_full = true,
	ui.row {
		action("open-a", "open_workspace", "a"),
		action("go-home", "go_home", nil),
		action("theme-light", "set_theme", "light"),
		action("palette-open", "palette_open", nil),
		action("palette-close", "palette_close", nil),
		action("palette-query", "palette_query", "a"),
		action("palette-move", "palette_move", 1),
	},
	ui.text { id = "repo_state", function() return model:get().repo_state end },
	ui.text { id = "route", function() return model:get().route end },
	ui.text {
		id = "palette_open",
		function()
			return tostring(model:get().palette ~= nil)
		end,
	},
	ui.text {
		id = "palette_query",
		function()
			local palette = model:get().palette
			if palette == nil then
				return ""
			end
			return palette.query
		end,
	},
	ui.text {
		id = "palette_selected",
		function()
			local palette = model:get().palette
			if palette == nil then
				return ""
			end
			return tostring(palette.selected)
		end,
	},
}
"#;

fn mount(harness: &super::Harness) -> (Rc<Desktop>, TestApp) {
    let slot: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::new(RefCell::new(None));
    let set = slot.clone();
    let ports = harness.ports();
    let app = TestApp::new(move |runtime| {
        let host = ScriptHost::inline(runtime, "model", FIXTURE);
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

fn wait_repo_ready(desktop: &Desktop, app: &mut TestApp) {
    let ready = app.wait_until(|_| {
        let state = desktop.state.borrow();
        state.repo.ready().is_some()
            && state
                .workspaces
                .iter()
                .all(|entry| entry.stats.ready().is_some())
    });
    assert!(ready, "repo and workspace stats did not load");
}

fn wait_workspace_diff(desktop: &Desktop, app: &mut TestApp) {
    // Warm rows are ready before the foreground read finishes. During that
    // interval the host intentionally skips background refresh.
    let ready = app.wait_until(|_| {
        desktop.diff_started.get().is_none()
            && desktop
                .state
                .borrow()
                .open
                .as_ref()
                .is_some_and(|open| open.diff.ready().is_some())
    });
    assert!(ready, "workspace diff did not load");
}

fn published(desktop: &Desktop) -> zgx_script::Value {
    desktop.model.with_untracked(Clone::clone)
}

fn assert_matches_full(desktop: &Desktop, system_dark: bool) {
    let actual = published(desktop);
    let state = desktop.state.borrow();
    let expected = crate::model::full_value(
        &state,
        system_dark,
        desktop.code_version.get(),
        desktop.rows_version.get(),
    );
    assert_eq!(
        actual, expected,
        "published model diverged from full projection"
    );
}

fn build_counts(desktop: &Desktop) -> [u64; 7] {
    let publisher = desktop.model_publisher.borrow();
    [
        publisher.build_count(Section::Scalars),
        publisher.build_count(Section::Sidebar),
        publisher.build_count(Section::Home),
        publisher.build_count(Section::Header),
        publisher.build_count(Section::Comparison),
        publisher.build_count(Section::Code),
        publisher.build_count(Section::Palette),
    ]
}

fn code_diff_harness() -> super::Harness {
    let mut harness = super::harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff =
        Box::new(|_, _| Ok(super::code_diff()));
    harness
}

fn refresh_once(desktop: &Rc<Desktop>, app: &mut TestApp) {
    let desktop = desktop.clone();
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    app.executor.borrow_mut().spawn(async move {
        desktop.refresh_once(0).await;
        finished.set(true);
    });
    assert!(
        app.wait_until(|_| done.get()),
        "background pass did not finish"
    );
}

#[test]
fn publisher_matches_full_projection_through_actions() {
    let harness = code_diff_harness();
    let (desktop, mut app) = mount(&harness);
    wait_repo_ready(&desktop, &mut app);
    assert_matches_full(&desktop, true);

    app.click("open-a");
    wait_workspace_diff(&desktop, &mut app);
    assert_matches_full(&desktop, true);

    app.click("palette-open");
    assert!(app.wait_until(|app| app.text("palette_open") == "true"));
    assert_matches_full(&desktop, true);
    app.click("palette-query");
    assert!(app.wait_until(|app| app.text("palette_query") == "a"));
    assert_matches_full(&desktop, true);
    app.click("palette-move");
    assert!(app.wait_until(|app| app.text("palette_selected") == "1"));
    assert_matches_full(&desktop, true);
    app.click("palette-close");
    assert!(app.wait_until(|app| app.text("palette_open") == "false"));
    assert_matches_full(&desktop, true);

    desktop.apply(Msg::ClickFile {
        file: 1,
        shift: false,
        toggle: false,
    });
    assert_matches_full(&desktop, true);

    let (base, head) = {
        let state = desktop.state.borrow();
        let diff = state
            .open
            .as_ref()
            .and_then(|open| open.diff.ready())
            .expect("open diff");
        (diff.range.base.clone(), diff.range.head.clone())
    };
    desktop.apply(Msg::AddDraft {
        id: "draft-1".into(),
        workspace: "a".into(),
        base,
        head,
        path: reviu_core::domain::workspace::RepoPath::new("src/a.rs"),
        side: Side::New,
        start: 2,
        end: 2,
        body: "first draft".into(),
    });
    assert_matches_full(&desktop, true);
    desktop.apply(Msg::EditDraft {
        workspace: "a".into(),
        id: "draft-1".into(),
        body: "edited draft".into(),
    });
    assert_matches_full(&desktop, true);
    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "general note".into(),
    });
    assert_matches_full(&desktop, true);
    desktop.apply(Msg::DeleteDraft {
        workspace: "a".into(),
        id: "draft-1".into(),
    });
    assert_matches_full(&desktop, true);

    desktop.apply(Msg::ToggleSeen(0));
    assert_matches_full(&desktop, true);
    desktop.apply(Msg::SetFilter("a".into()));
    assert_matches_full(&desktop, true);
    desktop.apply(Msg::ToggleDir(
        reviu_core::domain::workspace::RepoPath::new("src"),
    ));
    assert_matches_full(&desktop, true);
    desktop.apply(Msg::SetLayout(reviu_core::app::state::DiffLayout::Split));
    assert_matches_full(&desktop, true);
    desktop.apply(Msg::SetHideGenerated(true));
    assert_matches_full(&desktop, true);
    desktop.apply(Msg::ShowHidden(true));
    assert_matches_full(&desktop, true);

    app.click("theme-light");
    assert!(app.wait_until(|app| app.text("repo_state") == "ready"));
    assert_matches_full(&desktop, true);

    desktop.apply(Msg::Reload);
    let reloaded = app.wait_until(|_| {
        desktop.diff_started.get().is_none()
            && desktop
                .state
                .borrow()
                .open
                .as_ref()
                .is_some_and(|open| open.diff.ready().is_some())
    });
    assert!(reloaded, "reload did not finish");
    assert_matches_full(&desktop, true);

    desktop.apply(Msg::Saved(Err("disk full".into())));
    assert_matches_full(&desktop, true);
    desktop.apply(Msg::DismissNotice);
    assert_matches_full(&desktop, true);

    desktop.apply(Msg::GoHome);
    assert_matches_full(&desktop, true);

    let other = Repo {
        root: PathBuf::from("/other"),
        name: "other".into(),
    };
    let entries = vec![WorkspaceEntry {
        workspace: super::workspace("b", "bbbbbbbbbbbb2222"),
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }];
    desktop.apply(Msg::RepoLoaded(Ok((other, entries))));
    wait_repo_ready(&desktop, &mut app);
    assert_matches_full(&desktop, true);
    app.click("open-a");
    let still_home = app.wait_until(|app| app.text("route") == "home");
    assert!(still_home, "unknown workspace must stay on home");
    assert_matches_full(&desktop, true);
    assert_eq!(app.error(), None);
}

#[test]
fn background_stats_for_another_workspace_skip_code_projection() {
    let mut harness = super::harness();
    let changed = Arc::new(AtomicBool::new(false));
    let flag = changed.clone();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff =
        Box::new(move |workspace, snapshot| {
            if workspace.name == "a" {
                Ok(super::code_diff())
            } else if snapshot == Snapshot::Skip && flag.load(Ordering::SeqCst) {
                Ok(super::tall_diff("x", 2))
            } else {
                Ok(super::diff_of("a.rs", "bbbbbbbbbbbb2222"))
            }
        });
    let (desktop, mut app) = mount(&harness);
    wait_repo_ready(&desktop, &mut app);
    app.click("open-a");
    wait_workspace_diff(&desktop, &mut app);
    app.frames(2);
    assert_matches_full(&desktop, true);

    let before = build_counts(&desktop);
    changed.store(true, Ordering::SeqCst);
    refresh_once(&desktop, &mut app);
    assert!(
        app.wait_until(|_| {
            desktop
                .state
                .borrow()
                .workspaces
                .iter()
                .find(|entry| entry.workspace.name == "default")
                .and_then(|entry| entry.stats.ready())
                .is_some_and(|stats| stats.files == 2)
        }),
        "unrelated workspace stats did not update"
    );
    let after = build_counts(&desktop);
    assert!(
        after[2] > before[2],
        "home should rebuild for stats: {before:?} -> {after:?}"
    );
    assert_eq!(after[0], before[0], "scalars");
    assert_eq!(after[1], before[1], "sidebar");
    assert_eq!(after[3], before[3], "header");
    assert_eq!(after[4], before[4], "comparison");
    assert_eq!(after[5], before[5], "code, tree and drafts");
    assert_eq!(after[6], before[6], "palette");
    assert_matches_full(&desktop, true);
    assert_eq!(app.error(), None);
}

#[test]
fn palette_changes_rebuild_only_the_palette_section() {
    let harness = code_diff_harness();
    let (desktop, mut app) = mount(&harness);
    wait_repo_ready(&desktop, &mut app);
    app.click("open-a");
    wait_workspace_diff(&desktop, &mut app);
    app.frames(2);
    assert_matches_full(&desktop, true);

    desktop.apply(Msg::ClickFile {
        file: 1,
        shift: false,
        toggle: false,
    });
    let model = published(&desktop);
    let code = model.field("code").expect("published code");
    let publisher = desktop.model_publisher.borrow();
    let cached = publisher.cached_code().expect("cached code");
    assert!(std::ptr::eq(
        code.field("tree").expect("published tree"),
        cached.field("tree").expect("cached tree")
    ));
    drop(publisher);

    let before = build_counts(&desktop);
    app.click("palette-open");
    assert!(app.wait_until(|app| app.text("palette_open") == "true"));
    let opened = build_counts(&desktop);
    assert_eq!(opened[6], before[6] + 1, "palette opens once");
    assert_eq!(&opened[..6], &before[..6]);

    app.click("palette-query");
    assert!(app.wait_until(|app| app.text("palette_query") == "a"));
    let queried = build_counts(&desktop);
    assert_eq!(queried[6], opened[6] + 1, "palette query rebuilds it");
    assert_eq!(&queried[..6], &opened[..6]);

    app.click("palette-move");
    assert!(app.wait_until(|app| app.text("palette_selected") == "1"));
    let moved = build_counts(&desktop);
    assert_eq!(moved[6], queried[6] + 1, "palette move rebuilds it");
    assert_eq!(&moved[..6], &queried[..6]);

    app.click("palette-close");
    assert!(app.wait_until(|app| app.text("palette_open") == "false"));
    let closed = build_counts(&desktop);
    assert_eq!(closed[6], moved[6] + 1, "palette close rebuilds it");
    assert_eq!(&closed[..6], &moved[..6]);
    desktop.apply(Msg::ToggleDisplayedReview);
    assert_ne!(
        closed[3],
        build_counts(&desktop)[3],
        "header status changed"
    );
    assert_eq!(
        closed[5],
        build_counts(&desktop)[5],
        "review status is not a code input"
    );
    assert_matches_full(&desktop, true);
    assert_eq!(app.error(), None);
}

#[test]
fn draft_edits_rebuild_code_without_other_sections() {
    let harness = code_diff_harness();
    let (desktop, mut app) = mount(&harness);
    wait_repo_ready(&desktop, &mut app);
    app.click("open-a");
    wait_workspace_diff(&desktop, &mut app);
    app.frames(2);

    let (base, head) = {
        let state = desktop.state.borrow();
        let diff = state
            .open
            .as_ref()
            .and_then(|open| open.diff.ready())
            .expect("open diff");
        (diff.range.base.clone(), diff.range.head.clone())
    };
    desktop.apply(Msg::AddDraft {
        id: "draft-1".into(),
        workspace: "a".into(),
        base,
        head,
        path: reviu_core::domain::workspace::RepoPath::new("src/a.rs"),
        side: Side::New,
        start: 2,
        end: 2,
        body: "first draft".into(),
    });
    app.frames(1);
    let before = build_counts(&desktop);

    desktop.apply(Msg::EditDraft {
        workspace: "a".into(),
        id: "draft-1".into(),
        body: "edited draft".into(),
    });
    let after_edit = build_counts(&desktop);
    assert_eq!(after_edit[5], before[5] + 1, "draft edit rebuilds code");
    assert_eq!(&after_edit[..5], &before[..5]);
    assert_eq!(after_edit[6], before[6]);
    assert_matches_full(&desktop, true);

    desktop.apply(Msg::SetReviewNote {
        workspace: "a".into(),
        note: "note".into(),
    });
    let after_note = build_counts(&desktop);
    assert_eq!(after_note[5], after_edit[5] + 1, "note edits rebuild code");
    assert_eq!(&after_note[..5], &after_edit[..5]);
    assert_eq!(after_note[6], after_edit[6]);

    desktop.apply(Msg::ClickFile {
        file: 1,
        shift: false,
        toggle: false,
    });
    let after_selection = build_counts(&desktop);
    assert_eq!(
        after_selection[5],
        after_note[5] + 1,
        "selection rebuilds code"
    );
    assert_eq!(&after_selection[..5], &after_note[..5]);
    assert_eq!(after_selection[6], after_note[6]);
    assert_matches_full(&desktop, true);
    assert_eq!(app.error(), None);
}

#[test]
fn noop_notifications_do_not_write_the_shared_model() {
    let harness = code_diff_harness();
    let (desktop, mut app) = mount(&harness);
    wait_repo_ready(&desktop, &mut app);
    app.frames(2);
    let published = desktop.model.version();
    let counts = build_counts(&desktop);

    desktop.apply(Msg::DismissNotice);
    assert_eq!(desktop.model.version(), published);
    assert_eq!(build_counts(&desktop), counts);

    desktop.apply(Msg::ShowHidden(false));
    assert_eq!(desktop.model.version(), published);
    assert_eq!(build_counts(&desktop), counts);

    desktop.apply(Msg::Saved(Err("disk full".into())));
    let noticed = desktop.model.version();
    assert!(noticed > published);
    let after_notice = build_counts(&desktop);
    assert_eq!(after_notice[0], counts[0] + 1, "notice rebuilds scalars");
    assert_eq!(&after_notice[1..], &counts[1..]);

    desktop.apply(Msg::Saved(Err("disk full".into())));
    assert_eq!(desktop.model.version(), noticed);
    assert_eq!(build_counts(&desktop), after_notice);

    desktop.apply(Msg::DismissNotice);
    let dismissed = desktop.model.version();
    assert!(dismissed > noticed);
    desktop.apply(Msg::DismissNotice);
    assert_eq!(desktop.model.version(), dismissed);
    assert_matches_full(&desktop, true);
    assert_eq!(app.error(), None);
}
