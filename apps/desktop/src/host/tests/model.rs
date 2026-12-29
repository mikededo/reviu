use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use reviu_core::app::state::{Load, Msg, Route, ThemeMsg, ThemeSource, WorkspaceEntry};
use reviu_core::domain::config::Config;
use reviu_core::domain::review::{Side, WorkspaceReview};
use reviu_core::domain::theme::{Appearance, ThemeId};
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

/// No read is running and every reply has been applied. Feedback threads and guide rules
/// arrive after the diff, and a late one rebuilds the sections a test counts.
fn reads_settled(desktop: &Desktop) -> bool {
    desktop.reads_pending.load(Ordering::SeqCst) == 0 && desktop.results.lock().items.is_empty()
}

fn wait_repo_ready(desktop: &Desktop, app: &mut TestApp) {
    let ready = app.wait_until(|_| {
        let state = desktop.state.borrow();
        reads_settled(desktop)
            && state.repo.ready().is_some()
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
            && reads_settled(desktop)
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
    let images_dir = state.repo.ready().and_then(|repo| {
        let Route::Workspace { name, .. } = &state.route else {
            return None;
        };
        Some(desktop.ports.borrow().guides.images_dir(repo, name))
    });
    let expected = match images_dir.as_deref() {
        Some(dir) => crate::model::full_value_with_images(
            &state,
            system_dark,
            desktop.code_version.get(),
            desktop.rows_version.get(),
            Some(dir),
        ),
        None => crate::model::full_value(
            &state,
            system_dark,
            desktop.code_version.get(),
            desktop.rows_version.get(),
        ),
    };
    assert_eq!(
        actual, expected,
        "published model diverged from full projection"
    );
}

fn build_counts(desktop: &Desktop) -> [u64; 10] {
    let publisher = desktop.model_publisher.borrow();
    [
        publisher.build_count(Section::Scalars),
        publisher.build_count(Section::Sidebar),
        publisher.build_count(Section::Home),
        publisher.build_count(Section::Header),
        publisher.build_count(Section::Comparison),
        publisher.build_count(Section::Code),
        publisher.build_count(Section::Palette),
        publisher.build_count(Section::Themes),
        publisher.build_count(Section::Guide),
        publisher.build_count(Section::ReviewFooter),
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
fn publisher_reuses_loaded_update_details_on_unrelated_changes() {
    use reviu_core::app::state::{AppState, update};
    use reviu_core::app::updates::UpdateCommits;
    use reviu_core::domain::workspace::CommitId;
    use zgx_script::{Map, Value};

    let mut publisher = crate::model::Publisher::default();
    let mut state = AppState::new();
    let target = CommitId::new("abcd123456789");
    update(
        &mut state,
        Msg::UpdateChecked {
            current: CommitId::new("old"),
            remote: target.clone(),
        },
    );
    update(&mut state, Msg::UpdateDetailsRequested(3600));
    publisher.publish(&state, true, 0, 0, None).unwrap();

    update(
        &mut state,
        Msg::UpdateDetailsLoaded {
            target,
            commits: Some(UpdateCommits {
                target_time: 0,
                subjects: vec!["fix: keep drafts".into()],
            }),
        },
    );
    let before = publisher.publish(&state, true, 0, 0, None).unwrap();
    update(&mut state, Msg::ShowHidden(true));
    let after = publisher.publish(&state, true, 0, 0, None).unwrap();
    assert!(
        matches!(
            (before.field("update"), after.field("update")),
            (Some(Value::Map(old)), Some(Value::Map(new))) if Map::ptr_eq(old, new)
        ),
        "an unrelated publication must reuse the serialized update section"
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
    desktop.apply(Msg::SetFileHidden {
        kind: reviu_core::domain::settings::FileKind::Generated,
        hidden: true,
    });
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
    assert!(after[1] > before[1], "sidebar publishes workspace stats");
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
    assert_eq!(opened[7], before[7], "palette does not rebuild guide");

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
    let reviewed = build_counts(&desktop);
    assert_ne!(closed[3], reviewed[3], "header status changed");
    assert_eq!(
        reviewed[5], closed[5],
        "review status does not rebuild code"
    );
    assert_eq!(
        reviewed[9], closed[9],
        "unseen files have no completion footer"
    );

    desktop.apply(Msg::ToggleSeen(0));
    desktop.apply(Msg::ToggleSeen(1));
    let finished = build_counts(&desktop);
    desktop.apply(Msg::ToggleDisplayedReview);
    let unmarked = build_counts(&desktop);
    assert_eq!(unmarked[5], finished[5], "code is still unchanged");
    assert_eq!(
        unmarked[9],
        finished[9] + 1,
        "only the footer changes in code"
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

#[test]
fn themes_section_rebuilds_only_for_its_inputs_and_caches_groups_and_tokens() {
    let harness = code_diff_harness();
    let (desktop, mut app) = mount(&harness);
    wait_repo_ready(&desktop, &mut app);
    assert_matches_full(&desktop, true);

    let initial = build_counts(&desktop);
    let before_cache = desktop.model_publisher.borrow().theme_build_counts();
    desktop.apply(Msg::Theme(ThemeMsg::Create(ThemeSource::Base(
        Appearance::Dark,
    ))));
    assert_matches_full(&desktop, true);
    let after_create = build_counts(&desktop);
    assert_eq!(after_create[7], initial[7] + 1, "themes section built once");
    assert_eq!(
        &after_create[..7],
        &initial[..7],
        "other sections unchanged"
    );
    let created_cache = desktop.model_publisher.borrow().theme_build_counts();
    assert_eq!(created_cache.0, before_cache.0, "custom cache reused");
    assert_eq!(created_cache.1, before_cache.1 + 1, "draft tokens built");
    assert_eq!(created_cache.2, before_cache.2 + 1, "draft groups built");

    desktop.apply(Msg::Theme(ThemeMsg::SetToken {
        token: "reviu.accent".to_string(),
        value: "#FF0000".to_string(),
    }));
    assert_matches_full(&desktop, true);
    let first_override = build_counts(&desktop);
    assert_eq!(first_override[7], after_create[7] + 1);
    assert_eq!(&first_override[..7], &after_create[..7]);
    let first_cache = desktop.model_publisher.borrow().theme_build_counts();
    assert_eq!(first_cache.0, created_cache.0, "custom cache reused");
    assert_eq!(first_cache.1, created_cache.1 + 1, "tokens rebuilt");
    assert_eq!(first_cache.2, created_cache.2 + 1, "overridden set changed");

    desktop.apply(Msg::Theme(ThemeMsg::SetToken {
        token: "reviu.accent".to_string(),
        value: "#00ff00".to_string(),
    }));
    assert_matches_full(&desktop, true);
    let second_override = build_counts(&desktop);
    assert_eq!(second_override[7], first_override[7] + 1);
    assert_eq!(&second_override[..7], &first_override[..7]);
    let second_cache = desktop.model_publisher.borrow().theme_build_counts();
    assert_eq!(second_cache.0, first_cache.0);
    assert_eq!(second_cache.1, first_cache.1 + 1, "tokens rebuilt");
    assert_eq!(
        second_cache.2, first_cache.2,
        "groups reused for a colour drag"
    );

    desktop.apply(Msg::Theme(ThemeMsg::SetToken {
        token: "reviu.window".to_string(),
        value: "#000000".to_string(),
    }));
    assert_matches_full(&desktop, true);
    let third_cache = desktop.model_publisher.borrow().theme_build_counts();
    assert_eq!(third_cache.1, second_cache.1 + 1);
    assert_eq!(
        third_cache.2,
        second_cache.2 + 1,
        "new override rebuilds groups"
    );

    desktop.apply(Msg::Theme(ThemeMsg::ResetToken("reviu.accent".to_string())));
    assert_matches_full(&desktop, true);
    let reset_cache = desktop.model_publisher.borrow().theme_build_counts();
    assert_eq!(reset_cache.1, third_cache.1 + 1);
    assert_eq!(reset_cache.2, third_cache.2 + 1);

    desktop.apply(Msg::Theme(ThemeMsg::Filter("codigo".to_string())));
    assert_matches_full(&desktop, true);
    let filtered_cache = desktop.model_publisher.borrow().theme_build_counts();
    assert_eq!(filtered_cache.1, reset_cache.1, "tokens reused on filter");
    assert_eq!(filtered_cache.2, reset_cache.2 + 1, "groups follow filter");

    desktop.apply(Msg::Theme(ThemeMsg::Rename("Otro".to_string())));
    assert_matches_full(&desktop, true);
    let renamed_cache = desktop.model_publisher.borrow().theme_build_counts();
    assert_eq!(renamed_cache.1, filtered_cache.1);
    assert_eq!(renamed_cache.2, filtered_cache.2);

    let before_discard = build_counts(&desktop);
    desktop.apply(Msg::Theme(ThemeMsg::Discard));
    assert_matches_full(&desktop, true);
    let discarded = build_counts(&desktop);
    assert_eq!(discarded[7], before_discard[7] + 1);
    assert_eq!(&discarded[..7], &before_discard[..7]);
    let published_after_discard = published(&desktop);
    let nil = zgx_script::Value::Nil;
    assert_eq!(
        published_after_discard
            .field("themes")
            .and_then(|themes| themes.field("draft")),
        Some(&nil)
    );
    let after_discard_cache = desktop.model_publisher.borrow().theme_build_counts();
    assert_eq!(after_discard_cache.1, renamed_cache.1);
    assert_eq!(after_discard_cache.2, renamed_cache.2);

    desktop.apply(Msg::Theme(ThemeMsg::Create(ThemeSource::Base(
        Appearance::Dark,
    ))));
    desktop.apply(Msg::Theme(ThemeMsg::Rename("Guardable".to_string())));
    assert_matches_full(&desktop, true);
    let before_save_cache = desktop.model_publisher.borrow().theme_build_counts();
    desktop.apply(Msg::Theme(ThemeMsg::Save));
    assert_matches_full(&desktop, true);
    let saved_cache = desktop.model_publisher.borrow().theme_build_counts();
    assert_eq!(
        saved_cache.0,
        before_save_cache.0 + 1,
        "custom list rebuilt"
    );
    let state = desktop.state.borrow();
    assert_eq!(state.settings.themes.len(), 1);
    assert_eq!(state.settings.dark_theme, Some(ThemeId::new("theme-1")));
    assert!(state.theme_draft.is_none());
}

#[test]
fn projects_section_follows_the_known_list_only() {
    let harness = code_diff_harness();
    let (desktop, mut app) = mount(&harness);
    wait_repo_ready(&desktop, &mut app);
    let builds = || {
        desktop
            .model_publisher
            .borrow()
            .build_count(Section::Projects)
    };
    let initial = builds();

    desktop.apply(Msg::ForgetProject(PathBuf::from("/never-known")));
    desktop.apply(Msg::ShowHidden(true));
    assert_eq!(builds(), initial, "unrelated changes keep the projects");

    assert!(app.wait_until(|_| desktop.state.borrow().config.ready().is_some()));
    let initial = builds();
    desktop.state.borrow_mut().config = Load::Loading;
    desktop.apply(Msg::ConfigLoaded(Ok((
        Config {
            projects: vec![PathBuf::from("/repo"), PathBuf::from("/src/lim")],
            has_projects_key: true,
            editor: Some("Zed".into()),
            ..Config::default()
        },
        Vec::new(),
    ))));
    assert_eq!(builds(), initial + 1);
    assert_matches_full(&desktop, true);
    assert_eq!(
        published(&desktop)
            .field("launch")
            .and_then(|launch| launch.field("editor")),
        Some(&zgx_script::Value::Bool(true))
    );

    desktop.apply(Msg::ToggleProject(PathBuf::from("/src/lim")));
    assert_eq!(
        builds(),
        initial + 1,
        "folding does not change Home projects"
    );
    assert_matches_full(&desktop, true);

    desktop.apply(Msg::ForgetProject(PathBuf::from("/src/lim")));
    assert_eq!(builds(), initial + 2);
    assert_matches_full(&desktop, true);
}

#[test]
fn home_follows_workspace_activity_on_unchanged_heads() {
    let harness = code_diff_harness();
    let (desktop, mut app) = mount(&harness);
    wait_repo_ready(&desktop, &mut app);
    assert_matches_full(&desktop, true);

    // A refresh can learn a head's time without the head moving: a Git read that failed once,
    // or jj's snapshot time arriving with the same commit.
    let last = {
        let mut state = desktop.state.borrow_mut();
        let last = state.workspaces.last_mut().expect("a workspace");
        last.workspace.active_at = Some(1_700_000_000);
        last.workspace.name.clone()
    };
    desktop.apply(Msg::ForgetProject(PathBuf::from("/never-known")));
    assert_matches_full(&desktop, true);
    let first = published(&desktop)
        .field("home")
        .and_then(|home| home.field("cards"))
        .and_then(|cards| match cards {
            zgx_script::Value::List(cards) => cards.first().cloned(),
            _ => None,
        })
        .and_then(|card| card.field("name").cloned());
    assert_eq!(first, Some(zgx_script::Value::from(last.as_str())));
}

#[test]
fn home_publishes_an_overview_card_whose_stats_arrive() {
    let harness = code_diff_harness();
    let (desktop, mut app) = mount(&harness);
    wait_repo_ready(&desktop, &mut app);
    assert!(app.wait_until(|_| desktop.state.borrow().config.ready().is_some()));
    let other = PathBuf::from("/other");
    desktop.apply(Msg::ConfigLoaded(Ok((
        Config {
            projects: vec![PathBuf::from("/repo"), other.clone()],
            has_projects_key: true,
            ..Config::default()
        },
        Vec::new(),
    ))));
    let stats_ready = || {
        desktop
            .state
            .borrow()
            .workspaces
            .iter()
            .all(|entry| entry.stats.ready().is_some())
    };
    assert!(app.wait_until(|_| stats_ready()), "live stats did not load");
    let listing = desktop.state.borrow().workspaces.clone();
    let repo = desktop
        .state
        .borrow()
        .repo
        .ready()
        .cloned()
        .expect("live repo");
    desktop.apply(Msg::RepoLoaded(Ok((
        Repo {
            root: other,
            name: "other".into(),
        },
        Vec::new(),
    ))));
    // A reload lists the overview again at the same heads: the sidebar keeps
    // the remembered stats while Home's cards wait for the task read.
    desktop.apply(Msg::Reload);
    let unread = listing
        .iter()
        .cloned()
        .map(|entry| WorkspaceEntry {
            stats: Load::Idle,
            ..entry
        })
        .collect();
    desktop.apply(Msg::OverviewLoaded {
        path: repo.root.clone(),
        result: Ok((repo.clone(), unread)),
    });
    assert_matches_full(&desktop, true);

    let request = desktop
        .state
        .borrow()
        .projects
        .iter()
        .filter_map(|slot| slot.overview.ready())
        .find(|overview| overview.repo.root == repo.root)
        .unwrap()
        .stats_request;
    for entry in &listing {
        let mut diff = super::code_diff();
        diff.range.head = entry.workspace.head.commit.clone();
        desktop.apply(Msg::OverviewStatsLoaded {
            path: repo.root.clone(),
            request,
            workspace: entry.workspace.name.clone(),
            result: Ok(diff),
        });
        assert_matches_full(&desktop, true);
    }
}

#[test]
fn themes_record_carries_included_themes_with_their_tokens_and_the_order_to_show_them() {
    use reviu_core::app::view::{OfferedTheme, offered_themes};
    use reviu_core::domain::theme::{Appearance, included_themes};

    let harness = code_diff_harness();
    let (desktop, mut app) = mount(&harness);
    wait_repo_ready(&desktop, &mut app);
    let model = published(&desktop);
    let themes = model.field("themes").expect("themes record");
    let included = themes.field("included").expect("included list");
    let expected = included_themes();
    let items = included.list();
    assert_eq!(items.len(), expected.len());
    for (item, theme) in items.iter().zip(expected) {
        assert_eq!(
            item.field("id"),
            Some(&zgx_script::Value::from(theme.id.as_str()))
        );
        assert_eq!(
            item.field("name"),
            Some(&zgx_script::Value::from(theme.name))
        );
        let base = match theme.base {
            Appearance::Dark => "dark",
            Appearance::Light => "light",
        };
        assert_eq!(item.field("base"), Some(&zgx_script::Value::from(base)));
        assert_eq!(
            item.field("tokens"),
            Some(&crate::model::theme_token_map_value(&theme.tokens))
        );
    }
    let offered = themes.field("offered").expect("offered lists");
    for (base, appearance) in [("dark", Appearance::Dark), ("light", Appearance::Light)] {
        let listed: Vec<_> = offered
            .field(base)
            .expect("one list an appearance")
            .list()
            .iter()
            .map(|item| (item.field("kind").cloned(), item.field("id").cloned()))
            .collect();
        let expected: Vec<_> = offered_themes(&[], appearance)
            .iter()
            .map(|theme| match theme {
                OfferedTheme::Base => ("base", None),
                OfferedTheme::Included(id) => ("included", Some(id.as_str())),
                OfferedTheme::Custom(id) => ("custom", Some(id.as_str())),
            })
            .map(|(kind, id)| {
                (
                    Some(zgx_script::Value::from(kind)),
                    id.map(zgx_script::Value::from),
                )
            })
            .collect();
        assert_eq!(listed, expected);
    }
}
