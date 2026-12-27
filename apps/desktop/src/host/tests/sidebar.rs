use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use zgx::input::{InputEvent, PointerButton};
use zgx::scene::{Color, NodeKind, Rect};
use zgx_script::ScriptHost;
use zgx_script::testing::TestApp;

#[test]
fn short_update_notes_still_count_the_internal_changes() {
    use super::{harness, mount_shell_at, quad_style};
    use reviu_core::app::{state::Msg, updates::UpdateCommits};
    use reviu_core::domain::workspace::CommitId;

    let (desktop, mut app) = mount_shell_at(&harness(), Some((760., 500.)));
    app.ui.scene.borrow_mut().resize(760., 500.);
    let target = CommitId::new("abcd123456789");
    desktop.apply(Msg::BuildInstalled {
        build: "update".into(),
        bundle: "/Applications/Reviu.app".into(),
        commit: Some(target.clone()),
    });
    reviu_core::app::state::update(
        &mut desktop.state.borrow_mut(),
        Msg::UpdateDetailsRequested(3600),
    );
    desktop.apply(Msg::UpdateDetailsLoaded {
        target,
        commits: Some(UpdateCommits {
            target_time: 0,
            subjects: vec!["feat: add a shortcut".into(), "docs: explain it".into()],
        }),
    });
    assert!(app.wait_until(|app| app.shown("update-button")));
    app.click("update-button");
    assert!(app.wait_until(|app| {
        app.texts()
            .iter()
            .any(|text| text == "y 1 cambio interno más")
    }));
    assert!(!app.shown("update-expand"));
    app.frames(16);
    assert_eq!(
        app.bounds("update-details-panel").x,
        app.bounds("sidebar-search").x,
        "the panel starts where the sidebar's rows do"
    );
    let settings = app.bounds("settings-btn");
    let panel = app.bounds("update-details-panel");
    assert_eq!(
        panel.x + panel.width,
        settings.x + settings.width,
        "the panel ends where the sidebar's rows do"
    );
    assert_eq!(
        quad_style(&mut app, "update-details-panel").map(|quad| quad.fill.3),
        Some(255),
        "macOS shows its own light material behind a popover that is not opaque"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn update_details_stay_anchored_and_keep_restart_clickable() {
    use super::{harness, mount_shell_at, quad_style};
    use reviu_core::app::{
        state::{self, Effect, Msg},
        updates::UpdateCommits,
    };
    use reviu_core::domain::workspace::CommitId;

    let (desktop, mut app) = mount_shell_at(&harness(), Some((760., 500.)));
    app.ui.scene.borrow_mut().resize(760., 500.);
    let target = CommitId::new("abcd123456789");
    desktop.apply(Msg::BuildInstalled {
        build: "update".into(),
        bundle: "/Applications/Reviu.app".into(),
        commit: Some(target.clone()),
    });
    let effects = state::update(
        &mut desktop.state.borrow_mut(),
        Msg::UpdateDetailsRequested(3600),
    );
    assert_eq!(effects, [Effect::LoadUpdateDetails(target.clone())]);
    assert!(app.wait_until(|app| app.shown("update-button")));
    app.click("update-button");
    assert!(app.wait_until(|app| app.texts().iter().any(|text| text == "Cargando cambios…")));
    desktop.apply(Msg::UpdateDetailsLoaded {
        target,
        commits: Some(UpdateCommits {
            target_time: 0,
            subjects: [
                "feat: read release notes",
                "fix: keep drafts",
                "docs: explain",
            ]
            .into_iter()
            .map(str::to_owned)
            .chain((0..4).map(|i| format!("feat: show detail {i}")))
            .chain((0..5).map(|i| format!("fix: correct detail {i}")))
            .chain((0..40).map(|i| format!("perf: speed up step {i}")))
            .collect(),
        }),
    });
    assert!(app.wait_until(|app| {
        let texts = app.texts();
        [
            "Novedades",
            "Read release notes",
            "Correcciones",
            "Keep drafts",
            "Rendimiento",
            "Speed up step 2",
            "Ver los 51",
        ]
        .iter()
        .all(|text| texts.iter().any(|shown| shown == text))
            && !texts.iter().any(|text| text == "Speed up step 3")
    }));
    app.click("update-expand");
    assert!(app.wait_until(|app| {
        let texts = app.texts();
        ["Speed up step 39", "y 1 cambio interno más", "Ver menos"]
            .iter()
            .all(|text| texts.iter().any(|shown| shown == text))
    }));

    for trigger in ["update-button", "rail-update-button"] {
        let rail = trigger == "rail-update-button";
        if rail {
            desktop.apply(Msg::UpdateRestartCancelled);
            app.click("sidebar-collapse");
            assert!(app.wait_until(|app| app.shown(trigger) && !app.shown("update-button")));
            app.frames(16);
            app.click(trigger);
        }
        assert!(app.wait_until(|app| app.shown("update-action")));
        app.frames(16);
        let panel = app.bounds("update-details-panel");
        let anchor = app.bounds(trigger);
        assert!(panel.y >= 0. && panel.y + panel.height <= 500. && panel.x + panel.width <= 760.);
        assert!(
            if rail {
                panel.x >= anchor.x + anchor.width
            } else {
                panel.y + panel.height <= anchor.y
            },
            "{trigger}: panel {panel:?}, anchor {anchor:?}"
        );
        assert!(app.bounds("update-details-list").height <= 272.);
        if !rail {
            let item = r#"#update-details-list >> "Keep drafts""#;
            let position = app.bounds(item).y;
            let restart = app.bounds("update-action");
            app.scroll("update-details-list", 140.);
            assert!(app.wait_until(|app| app.bounds(item).y < position));
            assert_eq!(app.bounds("update-action"), restart);
        }
        app.hover("update-details-title");
        let fill = |app: &mut TestApp| quad_style(app, trigger).map_or(0, |quad| quad.fill.3);
        assert!(fill(&mut app) > 0);
        app.keys("Escape");
        assert!(app.wait_until(|app| !app.shown("update-details-title")));
        app.frames(30);
        assert_eq!(fill(&mut app), 0);
        app.click(trigger);
        assert!(app.wait_until(|app| app.shown("update-action")));
        app.click("update-action");
        assert!(
            desktop.restarting(),
            "the click in {trigger} must reach restart"
        );
    }
}

const FIXTURE: &str = r#"
local Theme = require("@ui/ds/theme")
ui.theme.set(Theme.for_mode("{mode}"))
local Sidebar = require("@ui/screens/sidebar")

local snapshot = ui.state("fixture.snapshot", __SNAPSHOT__)
local calls = ui.state("fixture.calls", "")
local collapse = ui.state("fixture.collapse", __COLLAPSE__)

local function update_project(path: string, change: (any) -> ())
	local current = snapshot:peek()
	local projects = {}
	for _, project in current.sidebar do
		local copy = {}
		for key, value in project do
			copy[key] = value
		end
		if copy.path == path then
			local rows = {}
			for _, row in copy.rows do
				local row_copy = {}
				for key, value in row do
					row_copy[key] = value
				end
				table.insert(rows, row_copy)
			end
			copy.rows = rows
			change(copy)
		end
		table.insert(projects, copy)
	end
	local next = {}
	for key, value in current do
		next[key] = value
	end
	next.sidebar = projects
	snapshot:set(next)
end

local function record(kind: string, value: any)
	local parts = { kind }
	if type(value) == "table" then
		table.insert(parts, tostring(value.project or ""))
		table.insert(parts, tostring(value.workspace or ""))
		if value.reviewed ~= nil then
			table.insert(parts, tostring(value.reviewed))
		end
		if value.hidden ~= nil then
			table.insert(parts, tostring(value.hidden))
		end
		if value.app ~= nil then
			table.insert(parts, tostring(value.app))
		end
	elseif value ~= nil then
		table.insert(parts, tostring(value))
	end
	local line = table.concat(parts, "|")
	local before = calls:peek()
	calls:set(if before == "" then line else before .. ";" .. line)
end

local function dispatch(kind: string, value: any?)
	record(kind, value)
	if kind == "toggle_project" and type(value) == "string" then
		update_project(value, function(project)
			project.folded = not project.folded
		end)
	elseif kind == "toggle_empty" and type(value) == "string" then
		update_project(value, function(project)
			project.empty_open = not project.empty_open
		end)
	elseif kind == "toggle_stack" and type(value) == "table" then
		update_project(value.project, function(project)
			for _, row in project.rows do
				if row.name == value.workspace then
					row.open = not row.open
				end
			end
		end)
	end
end

local sidebar = Sidebar.view(function(): any
	return snapshot:get()
end, dispatch, { collapse = collapse })

return ui.overlay {
	w_full = true,
	h_full = true,
	sidebar,
	ui.text {
		id = "calls",
		absolute = true,
		left = 0,
		top = 0,
		function(): string
			return calls:get()
		end,
	},
}
"#;

static NEXT: AtomicUsize = AtomicUsize::new(0);

#[test]
fn inicio_keeps_its_space_when_core_publishes_no_count() {
    let mut pending = mount(
        "{ sidebar = {}, home = { settled = false, reviewed = 0, total = 0 } }",
        "dark",
        false,
    );
    let mut failed = mount(
        "{ sidebar = {}, home = { settled = true, reviewed = 0, total = 0 } }",
        "dark",
        false,
    );
    let mut ready = mount(
        r#"{ sidebar = {}, home = { inicio_count = "1/2" } }"#,
        "dark",
        false,
    );
    assert!(pending.shown("inicio"));
    assert_eq!(pending.text("inicio-count"), "");
    assert_eq!(failed.text("inicio-count"), "");
    assert_eq!(ready.text("inicio-count"), "1/2");
    assert_eq!(pending.bounds("inicio"), ready.bounds("inicio"));
    assert_eq!(failed.bounds("inicio"), ready.bounds("inicio"));
}

fn mount(snapshot: &str, mode: &str, desktop: bool) -> TestApp {
    mount_with(snapshot, mode, desktop, 0)
}

/// `collapse` 1 mounts the sidebar folded into its rail.
fn mount_with(snapshot: &str, mode: &str, desktop: bool, collapse: u8) -> TestApp {
    let script = FIXTURE
        .replace("{mode}", mode)
        .replace("__COLLAPSE__", &collapse.to_string())
        .replace("__SNAPSHOT__", snapshot);
    let dir = std::env::temp_dir().join(format!(
        "reviu-sidebar-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let _cleanup = super::RemoveDir(&dir);
    let path = dir.join("main.luau");
    std::fs::write(&path, script).expect("fixture script");
    let ui_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let host = move |runtime: &zgx::reactive::Runtime| {
        let host = ScriptHost::new(runtime, path.clone()).package("ui", ui_dir);
        crate::host::install_pane_widths(&host);
        host.window_size(runtime.signal((1100., 720.)));
        host
    };
    let app = if desktop {
        TestApp::with_desktop(host)
    } else {
        TestApp::new(host)
    };
    app.ui.scene.borrow_mut().resize(1100., 720.);
    app.frames(2);
    assert_eq!(app.error(), None, "fixture failed to render");
    app
}

#[test]
fn update_actions_and_status_work_in_the_sidebar_and_rail() {
    for folded in [0, 1] {
        let mount_stage = |stage: &str, title: &str, label: &str, action: &str, intent: &str| {
            mount_with(
                &format!(
                    r#"{{ route = "home", sidebar = {{}}, update = {{
                        stage = "{stage}", title = "{title}", label = "{label}", action = "{action}",
                        action_intent = "{intent}",
                        message = "No se pudo cargar la lista de cambios", sections = {{}},
                    }} }}"#
                ),
                "dark",
                false,
                folded,
            )
        };
        let trigger = if folded == 0 {
            "update-button"
        } else {
            "rail-update-button"
        };
        let mut available = mount_stage(
            "available",
            "Nueva versión disponible",
            "Nueva versión disponible",
            "Actualizar",
            "install_update",
        );
        if folded == 0 {
            let mut idle = mount_with(r#"{ route = "home", sidebar = {} }"#, "dark", false, folded);
            assert!(!idle.shown(trigger));
            assert_eq!(
                available.bounds("sidebar-footer"),
                idle.bounds("sidebar-footer")
            );
            let button = available.bounds(trigger);
            let gear = available.bounds("settings-btn");
            assert_eq!(
                (button.y, button.width, button.height),
                (gear.y, gear.width, gear.height)
            );
            assert!(button.x + button.width <= gear.x);
        }
        available.click(trigger);
        assert!(available.wait_until(|app| app.shown("update-action")));
        assert_eq!(available.text("update-action"), "Actualizar");
        assert!(
            available
                .texts()
                .iter()
                .any(|text| text == "No se pudo cargar la lista de cambios")
        );
        available.click("update-action");
        assert_eq!(available.text("calls"), "install_update");

        let mut updating = mount_stage("updating", "Actualizando…", "Actualizando Reviu", "", "");
        updating.click(trigger);
        assert!(updating.wait_until(|app| app.shown("update-details-title")));
        assert_eq!(updating.text("update-details-title"), "Actualizando…");
        assert!(!updating.shown("update-action"));
        assert_eq!(updating.text("calls"), "");

        let failure = "No se pudo actualizar";
        let mut failed = mount_stage("failed", failure, failure, "Reintentar", "install_update");
        failed.click(trigger);
        assert!(failed.wait_until(|app| app.shown("update-action")));
        assert_eq!(failed.text("update-details-title"), failure);
        failed.click("update-action");
        failed.click("update-log");
        assert_eq!(failed.text("calls"), "install_update;open_update_log");

        // Stage is visual; the dispatcher follows the model's explicit intent.
        let mut override_intent = mount_stage(
            "available",
            "Lista para instalar",
            "Reviu actualizado",
            "Reiniciar",
            "restart_for_update",
        );
        override_intent.click(trigger);
        assert!(override_intent.wait_until(|app| app.shown("update-action")));
        override_intent.click("update-action");
        assert_eq!(override_intent.text("calls"), "restart_for_update");
    }
}

fn right_click(app: &mut TestApp, id: &str) {
    let bounds = app.bounds(id);
    let x = bounds.x + bounds.width / 2.;
    let y = bounds.y + bounds.height / 2.;
    app.ui.dispatch(InputEvent::PointerMove { x, y });
    app.ui.dispatch(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Secondary,
    });
    app.ui.dispatch(InputEvent::PointerUp {
        x,
        y,
        button: PointerButton::Secondary,
    });
    app.settle();
    app.frames(1);
}

const PROJECT_STATES: &str = r#"
{
	theme = "dark",
	route = "home",
	home = { reviewed = 0, total = 0 },
	themes = {},
	launch = { editor = false, terminal = false },
	sidebar = {
		{
			name = "ready",
			path = "/ready",
			display_path = "/ready",
			live = true,
			folded = false,
			state = "ready",
			error = nil,
			removable = true,
			inert = false,
			rows = {},
			empty = {},
			empty_open = false,
		},
		{
			name = "loading",
			path = "/loading",
			display_path = "/loading",
			live = false,
			folded = false,
			state = "loading",
			error = nil,
			removable = true,
			inert = false,
			rows = {},
			empty = {},
			empty_open = false,
		},
		{
			name = "failed",
			path = "/failed",
			display_path = "/failed",
			live = false,
			folded = false,
			state = "failed",
			error = "permission denied",
			removable = false,
			inert = false,
			rows = {},
			empty = {},
			empty_open = false,
		},
		{
			name = "quiet",
			path = "/quiet",
			display_path = "/quiet",
			live = false,
			folded = false,
			state = "ready",
			error = nil,
			removable = true,
			inert = true,
			rows = {},
			empty = {},
			empty_open = false,
		},
	},
}
"#;

#[test]
fn project_rows_name_only_a_failed_state() {
    let mut app = mount(PROJECT_STATES, "dark", false);
    assert_eq!(
        app.text("project-unavailable-/failed"),
        "No disponible",
        "a failed project names its state"
    );
    for path in ["/ready", "/loading", "/quiet"] {
        assert!(
            app.find(&format!("project-unavailable-{path}")).is_none(),
            "{path} shows nothing after its name: {}",
            app.tree()
        );
    }
    assert!(
        !app.texts().iter().any(|text| text.contains("revisados")),
        "project rows carry no review count"
    );

    app.click("project-/loading");
    assert_eq!(app.text("calls"), "toggle_project|/loading");
}

#[test]
fn a_project_with_nothing_to_list_neither_folds_nor_shows_a_chevron() {
    let mut app = mount(PROJECT_STATES, "dark", true);
    app.click("project-/quiet");
    assert_eq!(app.text("calls"), "", "an inert row does not fold");

    let chevron = app.find("project-chevron-/quiet").expect("chevron slot");
    assert!(
        app.ui.scene.borrow().children(chevron).is_empty(),
        "an inert row draws no chevron: {}",
        app.tree()
    );
    assert_eq!(
        app.bounds("project-name-/quiet").x,
        app.bounds("project-name-/ready").x,
        "the name keeps its place without the chevron"
    );

    right_click(&mut app, "project-/quiet");
    assert!(
        app.find(r#"role:menuitem "Quitar de la lista""#).is_some(),
        "its menu stays reachable: {}",
        app.tree()
    );
}

#[test]
fn a_project_with_nothing_to_list_is_inert_in_the_folded_rail_too() {
    let mut app = mount_with(PROJECT_STATES, "dark", true, 1);
    app.click("rail-project-/quiet");
    assert_eq!(app.text("calls"), "", "an inert folder does not fold");
    app.click("rail-project-/ready");
    assert_eq!(app.text("calls"), "toggle_project|/ready");

    right_click(&mut app, "rail-project-/quiet");
    assert!(
        app.find(r#"role:menuitem "Quitar de la lista""#).is_some(),
        "its menu stays reachable: {}",
        app.tree()
    );
}

const EMPTY_SNAPSHOT: &str = r#"
{
	theme = "dark",
	route = "home",
	home = { reviewed = 0, total = 1 },
	themes = {},
	launch = { editor = false, terminal = false },
	sidebar = {
		{
			name = "reviu",
			path = "/repo",
			display_path = "~/repo",
			live = true,
			folded = false,
			state = "ready",
			error = nil,
			removable = true,
			inert = false,
			rows = {
				{
					name = "main",
					path = "/repo/main",
					status = "unreviewed",
					working = false,
					active = false,
					hidden = false,
					stats = { files = 1, additions = 2, deletions = 1, additions_text = "2", deletions_text = "1" },
					stacked = false,
					more = 0,
					open = false,
				},
			},
			empty = {
				{
					name = "clean",
					path = "/repo/clean",
					status = "unreviewed",
					working = false,
					active = false,
					hidden = false,
					stats = { files = 0, additions = 0, deletions = 0, additions_text = "0", deletions_text = "0" },
					stacked = false,
					more = 0,
					open = false,
				},
			},
			empty_open = false,
		},
	},
}
"#;

#[test]
fn empty_group_is_folded_until_clicked_and_lists_the_empty_rows() {
    let mut app = mount(EMPTY_SNAPSHOT, "dark", false);
    assert_eq!(app.text("empty-/repo"), "Sin cambios · 1");
    assert!(app.find("workspace-clean").is_none());
    assert_eq!(app.text("workspace-main"), "main");

    app.click("empty-/repo");
    let opened = app.wait_until(|app| app.find("workspace-clean").is_some());
    assert!(
        opened,
        "clicking Sin cambios unfolds its rows: {}",
        app.tree()
    );
    assert_eq!(app.text("calls"), "toggle_empty|/repo");
    assert_eq!(app.text("workspace-clean"), "clean");

    app.click("empty-/repo");
    let folded = app.wait_until(|app| app.find("workspace-clean").is_none());
    assert!(folded, "clicking Sin cambios folds its rows again");
    assert_eq!(app.text("calls"), "toggle_empty|/repo;toggle_empty|/repo");
}

#[test]
fn empty_group_is_hidden_when_the_project_has_no_empty_rows() {
    let snapshot = EMPTY_SNAPSHOT.replace(
        r#"			empty = {
				{
					name = "clean",
					path = "/repo/clean",
					status = "unreviewed",
					working = false,
					active = false,
					hidden = false,
					stats = { files = 0, additions = 0, deletions = 0, additions_text = "0", deletions_text = "0" },
					stacked = false,
					more = 0,
					open = false,
				},
			},"#,
        "			empty = {},",
    );
    assert_ne!(snapshot, EMPTY_SNAPSHOT);
    let mut app = mount(&snapshot, "light", false);
    assert!(app.find("empty-/repo").is_none());
    assert!(
        !app.texts()
            .iter()
            .any(|text| text.starts_with("Sin cambios ·"))
    );
    assert!(app.find("workspace-main").is_some());
}

#[test]
fn bookmarks_render_after_the_empty_group_without_checkout_actions() {
    let section = "bookmark-section-/repo";
    assert!(!mount(EMPTY_SNAPSHOT, "dark", false).shown(section));

    let snapshot = EMPTY_SNAPSHOT
        .replace(
            "launch = { editor = false, terminal = false }",
            "launch = { editor = true, terminal = true }",
        )
        .replace(
            "empty_open = false,",
            r#"empty_open = false,
            bookmark_rows = {
                {
                    name = "topic",
                    status = "unreviewed",
                    working = false,
                    active = false,
                    hidden = false,
                    visibility_label = "Ocultar",
                },
            },"#,
        );
    let mut app = mount(&snapshot, "dark", true);
    assert_eq!(app.text(section), "Bookmarks");
    assert!(app.bounds("empty-/repo").y < app.bounds(section).y);
    assert!(app.bounds(section).y < app.bounds("workspace-topic").y);
    right_click(&mut app, "workspace-topic");
    for label in [
        "Abrir revisión",
        "Copiar nombre",
        "Marcar como revisada",
        "Ocultar",
    ] {
        assert!(app.find(&format!(r#"role:menuitem "{label}""#)).is_some());
    }
    for label in [
        "Abrir en el editor",
        "Abrir en la terminal",
        "Copiar ruta del workspace",
    ] {
        assert!(app.find(&format!(r#"role:menuitem "{label}""#)).is_none());
    }
}

fn menu_snapshot(editor: bool, terminal: bool) -> String {
    format!(
        r#"{{
	theme = "dark",
	route = "home",
	home = {{ reviewed = 0, total = 1 }},
	themes = {{}},
	launch = {{ editor = {editor}, terminal = {terminal} }},
	sidebar = {{
		{{
			name = "reviu",
			path = "/repo",
			display_path = "~/repo",
			live = true,
			folded = false,
			state = "ready",
			error = nil,
			removable = true,
			inert = false,
			rows = {{
				{{
					name = "alpha",
					path = "/repo/alpha",
					status = "unreviewed",
					working = false,
					active = false,
					hidden = false,
					visibility_label = "Ocultar",
					stats = {{ files = 2, additions = 3, deletions = 1, additions_text = "3", deletions_text = "1" }},
					stacked = false,
					more = 0,
					open = false,
				}},
			}},
			empty = {{}},
			empty_open = false,
		}},
	}},
}}"#
    )
}

#[test]
fn a_hidden_recent_workspace_offers_to_show_it() {
    use reviu_core::app::state::Msg;

    let (desktop, mut app) = super::mount_real_shell_with_desktop(&super::harness());
    let recent = "home-workspace-/repo/a";
    assert!(app.wait_until(|app| app.shown(recent)));
    desktop.apply(Msg::SetHidden {
        workspace: "a".into(),
        hidden: true,
    });
    assert!(app.wait_until(|app| !app.shown(recent)));
    desktop.apply(Msg::ShowHidden(true));
    assert!(app.wait_until(|app| app.shown(recent)));
    right_click(&mut app, recent);
    app.click(r#"role:menuitem "Mostrar""#);
    app.settle();
    right_click(&mut app, recent);
    assert!(app.shown(r#"role:menuitem "Ocultar""#));
}

#[test]
fn workspace_menu_lists_launch_items_only_for_configured_apps() {
    for (editor, terminal) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut app = mount(&menu_snapshot(editor, terminal), "dark", true);
        right_click(&mut app, "workspace-alpha");
        for label in [
            "Abrir revisión",
            "Marcar como revisada",
            "Ocultar",
            "Copiar nombre",
            "Copiar ruta del workspace",
        ] {
            assert!(
                app.find(&format!(r#"role:menuitem "{label}""#)).is_some(),
                "missing menu item {label} (editor={editor}, terminal={terminal}): {}",
                app.tree()
            );
        }
        assert_eq!(
            app.find(r#"role:menuitem "Abrir en el editor""#).is_some(),
            editor,
            "editor item with editor={editor}"
        );
        assert_eq!(
            app.find(r#"role:menuitem "Abrir en la terminal""#)
                .is_some(),
            terminal,
            "terminal item with terminal={terminal}"
        );
        assert!(
            app.find(r#"role:menuitem "Marcar como sin revisar""#)
                .is_none(),
            "an unreviewed row offers marking reviewed"
        );
    }
}

fn box_fill(app: &mut TestApp, selector: &str) -> Color {
    let node = app
        .find(selector)
        .unwrap_or_else(|| panic!("no node `{selector}`"));
    app.ui.prepare_frame();
    app.ui.scene.borrow_mut().flush();
    match app.ui.scene.borrow().kind(node) {
        NodeKind::Panel { quad, .. } | NodeKind::Quad(quad) => quad.fill,
        NodeKind::Container(_) => Color(0, 0, 0, 0),
        other => panic!("`{selector}` is not a box: {other:?}"),
    }
}

#[test]
fn workspace_menu_is_a_titled_panel_whose_rows_hover_like_ghost_buttons() {
    let mut app = mount(&menu_snapshot(true, true), "dark", true);
    right_click(&mut app, "workspace-alpha");
    app.frames(2);
    let panel = app.bounds("role:menu");
    let first = app.bounds(r#"role:menuitem "Abrir revisión""#);
    let second = app.bounds(r#"role:menuitem "Marcar como revisada""#);
    assert!(
        (panel.width - 264.).abs() < 0.5,
        "menu width {}",
        panel.width
    );
    assert!(
        (first.height - 28.).abs() < 0.5,
        "row height {}",
        first.height
    );
    assert!(
        (second.y - first.y - 28.).abs() < 0.5,
        "rows are not flush: {first:?} then {second:?}"
    );
    assert!(
        (first.x - panel.x - 6.).abs() < 0.5,
        "rows sit 5 pt inside the 1 pt border: {panel:?} {first:?}"
    );
    assert!(
        first.y - panel.y > 6. + 20.,
        "the workspace name sits above the first row: {panel:?} {first:?}"
    );

    let rest = box_fill(&mut app, r#"role:menuitem "Abrir revisión""#);
    assert_eq!(rest.3, 0, "a row at rest has no fill");
    let ghost_hover = Color(255, 255, 255, 0x0d);
    app.ui.dispatch(InputEvent::PointerMove {
        x: first.x + first.width / 2.,
        y: first.y + first.height / 2.,
    });
    app.frames(2);
    assert_eq!(
        box_fill(&mut app, r#"role:menuitem "Abrir revisión""#),
        ghost_hover,
        "a hovered row takes the ghost button's hover"
    );
}

#[test]
fn a_workspace_row_takes_its_hover_fill_on_the_pointers_first_frame() {
    let mut app = mount(&menu_snapshot(false, false), "dark", true);
    app.frames(2);
    let row = app.bounds("workspace-alpha");
    app.ui.dispatch(InputEvent::PointerMove {
        x: row.x + row.width / 2.,
        y: row.y + row.height / 2.,
    });
    app.frames(1);
    assert_eq!(
        box_fill(&mut app, "workspace-alpha"),
        Color(255, 255, 255, 0x0d),
        "no fade: a row the pointer crosses is filled at once"
    );
    app.ui.dispatch(InputEvent::PointerMove {
        x: row.x + row.width / 2.,
        y: row.y + row.height * 4.,
    });
    app.frames(1);
    assert_eq!(
        box_fill(&mut app, "workspace-alpha").3,
        0,
        "and cleared at once when it leaves"
    );
}

#[test]
fn workspace_menu_copies_the_name_and_the_workspace_path() {
    let mut app = mount(&menu_snapshot(false, false), "dark", true);
    right_click(&mut app, "workspace-alpha");
    app.click(r#"role:menuitem "Copiar nombre""#);
    assert_eq!(app.desktop.as_ref().expect("desktop").clipboard(), "alpha");

    right_click(&mut app, "workspace-alpha");
    app.click(r#"role:menuitem "Copiar ruta del workspace""#);
    assert_eq!(
        app.desktop.as_ref().expect("desktop").clipboard(),
        "/repo/alpha"
    );
}

const STACKED_SNAPSHOT: &str = r#"
{
	theme = "dark",
	route = "home",
	home = { reviewed = 0, total = 2 },
	themes = {},
	launch = { editor = false, terminal = false },
	sidebar = {
		{
			name = "reviu",
			path = "/repo",
			display_path = "~/repo",
			live = true,
			folded = false,
			state = "ready",
			error = nil,
			removable = true,
			inert = false,
			rows = {
				{
					name = "base",
					path = "/repo/base",
					status = "unreviewed",
					working = false,
					active = true,
					hidden = false,
					stats = { files = 2, additions = 5, deletions = 1, additions_text = "5", deletions_text = "1" },
					stacked = false,
					more = 0,
					open = false,
				},
				{
					name = "feature",
					path = "/repo/feature",
					status = "new_changes",
					working = false,
					active = false,
					hidden = false,
					stats = { files = 1, additions = 2, deletions = 0, additions_text = "2", deletions_text = "0" },
					stacked = true,
					parent = "base",
					more = 2,
					open = false,
				},
			},
			connectors = { { name = "feature", row = 1, start_row = 0, start = "ring_bottom", turn = true } },
			empty = {},
			empty_open = false,
		},
	},
}
"#;

#[test]
fn stacked_row_shows_a_connector_and_a_stack_toggle() {
    let mut app = mount(STACKED_SNAPSHOT, "dark", false);
    assert!(app.find("stack-connector-feature").is_some());
    assert!(app.find("stack-connector-base").is_none());
    assert_eq!(app.text("stack-more-feature"), "+2");

    let base = app.bounds(r#"#workspace-base >> "base""#);
    let feature = app.bounds(r#"#workspace-feature >> "feature""#);
    assert!(
        feature.x > base.x + 10.,
        "a stacked row is indented one level: {base:?} vs {feature:?}"
    );

    app.click("stack-more-feature");
    assert_eq!(app.text("calls"), "toggle_stack|/repo|feature");
}

#[test]
fn stacked_connector_crosses_the_selected_row_in_one_opaque_colour() {
    for (mode, expected) in [("dark", (66, 66, 68)), ("light", (207, 210, 212))] {
        let mut app = mount(STACKED_SNAPSHOT, mode, false);
        let selected = app.bounds("workspace-base");
        let stem = app.bounds("stack-stem-feature");
        let selected_end = selected.y + selected.height;
        assert!(stem.y < selected_end && stem.y + stem.height > selected_end);
        let on_selection = super::quad_style(&mut app, "workspace-base").unwrap().fill;
        let off_selection = super::quad_style(&mut app, "workspace-feature")
            .unwrap()
            .fill;
        assert_ne!(on_selection, off_selection);

        let spine = super::quad_style(&mut app, "stack-stem-feature")
            .unwrap()
            .fill;
        assert_eq!((spine.0, spine.1, spine.2), expected, "{mode}");
        assert_eq!(
            spine.3, 255,
            "{mode}: the same stroke spans both row backgrounds"
        );
    }
}

// A line that ends turns into its last tick through a rounded elbow: a box
// whose left border continues the line and whose bottom border is the tick.
fn assert_elbow(app: &mut TestApp, id: &str, line: Rect, row: Rect) {
    let near = |a: f32, b: f32| (a - b).abs() < 0.02;
    let elbow = app.bounds(id);
    assert!(
        near(elbow.x, line.x),
        "{id} {elbow:?} leaves the line {line:?}"
    );
    assert!(
        near(elbow.y, line.y + line.height),
        "{id} {elbow:?} continues {line:?}"
    );
    assert!(
        near(elbow.x + elbow.width, row.x),
        "{id} {elbow:?} ends at the fill {row:?}"
    );
    assert!(
        near(elbow.y + elbow.height - 0.5, row.y + row.height / 2.),
        "{id} {elbow:?} turns at the row centre {row:?}"
    );
    let arc_id = format!("{id}-arc");
    let arc = app.bounds(&arc_id);
    let node = app.find(&arc_id).expect("elbow arc");
    let quad = super::quad_style(app, &arc_id).expect("elbow arc box");
    let sides = quad.border_sides();
    assert_eq!(
        (sides.top, sides.right, sides.bottom, sides.left),
        (1., 1., 1., 1.)
    );
    // Once any box has corners of its own (a per-corner radius, or a rounded box
    // with borders per side), zgx draws every later `ui.svg` at its intrinsic size.
    assert!(
        !app.ui.scene.borrow().has_corner_radii(),
        "{id}: a box with corners of its own breaks SVG sizes"
    );
    let radii = zgx::native_view::corner_radii(app.ui.scene.borrow().kind(node), arc);
    assert!(radii[3] > 2.5, "{id} corners {radii:?}");
    // Only the bottom-left corner shows: the arc overhangs the clip above and to the right.
    assert!(near(arc.x, elbow.x) && near(arc.y + arc.height, elbow.y + elbow.height));
    assert!(arc.y < elbow.y && arc.x + arc.width > elbow.x + elbow.width);
}

#[test]
fn stacked_connectors_follow_the_parent_ring_and_label() {
    use super::{CommitId, WorkspaceParent, diff_of, harness, mount_shell_at, workspace};
    use std::sync::Arc;

    let mut harness = harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    let head = "bbbbbbbbbbbb2222";
    vcs.workspaces = Ok(["base", "feature", "detail", "sibling", "last", "clean"]
        .map(|name| workspace(name, head))
        .into());
    vcs.parents = [
        ("feature", "base"),
        ("detail", "feature"),
        ("sibling", "base"),
        ("last", "base"),
    ]
    .into_iter()
    .map(|(name, parent)| {
        (
            name.into(),
            WorkspaceParent {
                name: parent.into(),
                tip: CommitId::new(head),
            },
        )
    })
    .collect();
    vcs.diff = Box::new(move |ws, _| {
        let mut diff = diff_of("file.rs", head);
        if ws.name == "clean" {
            diff.files.clear();
        }
        Ok(diff)
    });
    let (_, mut app) = mount_shell_at(&harness, Some((1100., 720.)));
    assert!(
        app.wait_until(|app| app.shown("stack-more-feature") && app.shown("empty-/repo")),
        "{:?}",
        app.error()
    );
    app.click("stack-more-feature");
    assert!(
        app.wait_until(|app| app.shown("workspace-circle-detail")),
        "{:?}",
        app.error()
    );

    let near = |a: f32, b: f32| (a - b).abs() < 0.02;
    let base_circle = app.bounds("workspace-circle-base");
    let feature_circle = app.bounds("workspace-circle-feature");
    let detail_circle = app.bounds("workspace-circle-detail");
    let base_label = app.bounds("workspace-label-base");
    let feature_connector = app.bounds("stack-stem-feature");
    let detail_connector = app.bounds("stack-stem-detail");
    let mut bottom = base_circle.y + base_circle.height;
    for child in ["feature", "sibling", "last"] {
        let stem = app.bounds(&format!("stack-stem-{child}"));
        let circle = app.bounds(&format!("workspace-circle-{child}"));
        assert!(near(stem.x, feature_connector.x) && near(stem.width, 1.));
        assert!(
            near(stem.y, bottom),
            "sibling stems must tile without overlapping: {stem:?} after {bottom}"
        );
        bottom = stem.y + stem.height;
        let centre = circle.y + circle.height / 2.;
        if child == "last" {
            // The line ends here, so the stem stops where the rounded elbow
            // takes over and the elbow's bottom border is the tick.
            let row = app.bounds("workspace-last");
            assert_elbow(&mut app, "stack-tick-last", stem, row);
        } else {
            assert!(near(bottom - 0.5, centre));
        }
    }
    assert!(near(
        detail_connector.y,
        feature_circle.y + feature_circle.height
    ));
    assert!(near(
        detail_connector.y + detail_connector.height,
        detail_circle.y
    ));

    assert!(
        near(feature_connector.y, base_circle.y + base_circle.height),
        "feature connector {feature_connector:?} starts at the base ring bottom {base_circle:?}"
    );
    assert!(
        near(feature_circle.x, base_label.x),
        "feature circle {feature_circle:?} starts at the parent label x {base_label:?}"
    );
    assert!(
        near(
            detail_connector.x + detail_connector.width / 2.,
            feature_circle.x + feature_circle.width / 2.
        ),
        "descendant connector {detail_connector:?} aligns with the feature circle centre {feature_circle:?}"
    );
    assert!(
        near(detail_circle.x, feature_circle.x),
        "flattened descendants keep the same indent: {detail_circle:?} vs {feature_circle:?}"
    );

    let empty = app.bounds("empty-/repo");
    let hairline = app.bounds("empty-line-/repo");
    assert!(
        near(hairline.x + hairline.width, empty.x + empty.width),
        "Sin cambios hairline {hairline:?} ends at the row right edge {empty:?}"
    );

    let chevron = app.bounds("project-chevron-/repo");
    let project_name = app.bounds("project-name-/repo");
    let project_line = app.bounds("project-line-/repo");
    assert!(
        near(
            project_line.x + project_line.width / 2.,
            chevron.x + chevron.width / 2.
        ),
        "project line {project_line:?} is not under the chevron {chevron:?}"
    );
    assert!(
        near(base_circle.x, project_name.x),
        "root workspace circle {base_circle:?} does not start at the project name {project_name:?}"
    );
    let base_row = app.bounds("workspace-base");
    let feature_row = app.bounds("workspace-feature");
    assert!(near(base_row.x, empty.x), "root rows share one indent");
    assert!(
        near(base_circle.x - base_row.x, 8.),
        "the root circle keeps a gap after the row fill starts"
    );
    let project_tick = app.bounds("project-tick-/repo-0");
    assert!(near(
        project_tick.y + project_tick.height / 2.,
        base_row.y + base_row.height / 2.
    ));
    assert!(near(project_tick.x, project_line.x + project_line.width));
    assert!(near(project_tick.x + project_tick.width, base_row.x));
    assert_elbow(&mut app, "project-tick-/repo-5", project_line, empty);
    let feature_tick = app.bounds("stack-tick-feature");
    assert!(near(
        feature_tick.y + feature_tick.height / 2.,
        feature_row.y + feature_row.height / 2.
    ));
    assert!(near(
        feature_tick.x,
        feature_connector.x + feature_connector.width
    ));
    assert!(near(feature_tick.x + feature_tick.width, feature_row.x));
    assert!(
        near(feature_circle.x - feature_row.x, 8.),
        "the stacked circle keeps a gap after its fill starts"
    );

    app.ui.scene.borrow_mut().resize(1100., 720.);
    app.frames(2);
    app.click("empty-/repo");
    assert!(
        app.wait_until(
            |app| app.shown("workspace-clean") && app.find("project-tick-/repo-6").is_some()
        ),
        "{:?}",
        app.error()
    );
    let clean = app.bounds("workspace-clean");
    let clean_circle = app.bounds("workspace-circle-clean");
    let project_line = app.bounds("project-line-/repo");
    assert!(
        near(clean_circle.x, base_circle.x),
        "empty rows sit at the workspace indent"
    );
    assert_elbow(&mut app, "project-tick-/repo-6", project_line, clean);
    let empty_tick = app.bounds("project-tick-/repo-5");
    assert!(
        near(empty_tick.height, 1.) && near(empty_tick.x + empty_tick.width, empty.x),
        "Sin cambios is no longer last, so its tick is a straight junction"
    );
}

// The `+additions` or `−deletions` texts of a sidebar row, left to right.
fn texts_starting(app: &TestApp, prefix: &str) -> Vec<Rect> {
    let scene = app.ui.scene.borrow();
    let mut found = vec![];
    let mut stack = vec![scene.root()];
    while let Some(node) = stack.pop() {
        if let NodeKind::Text { text, .. } = scene.kind(node)
            && text.starts_with(prefix)
        {
            found.push(scene.bounds(node));
        }
        stack.extend(scene.children(node).iter().rev());
    }
    found
}

#[test]
fn bookmark_levels_hang_from_their_workspace_as_its_children() {
    use super::{
        BookmarkLevel, CommitId, WorkspaceBookmarks, diff_of, harness, mount_shell_at, workspace,
    };
    use reviu_core::app::state::Comparison;
    use std::sync::Arc;
    use zgx_script::Value;

    let mut harness = harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    let trunk = "aaaaaaaaaaaa1111";
    let base = "bbbbbbbbbbbb2222";
    let head = "cccccccccccc3333";
    vcs.workspaces = Ok(vec![workspace("feature", head)]);
    *vcs.bookmarks.get_mut().unwrap() = [(
        "feature".to_string(),
        WorkspaceBookmarks {
            base: CommitId::new(trunk),
            tip: CommitId::new(head),
            levels: vec![
                BookmarkLevel {
                    commit: CommitId::new(base),
                    refs: vec!["mike/bank-account".into()],
                },
                BookmarkLevel {
                    commit: CommitId::new(head),
                    refs: vec!["mike/movement-detail".into()],
                },
            ],
        },
    )]
    .into();
    vcs.diff = Box::new(move |_, _| Ok(diff_of("file.rs", head)));
    let (desktop, mut app) = mount_shell_at(&harness, Some((1100., 720.)));
    assert!(
        app.wait_until(|app| app.shown("levels-feature")),
        "{:?}",
        app.error()
    );
    assert_eq!(app.text("levels-feature"), "2");
    assert!(
        app.find(&format!("level-feature/{base}")).is_none(),
        "folded by default"
    );

    let near = |a: f32, b: f32| (a - b).abs() < 0.02;
    let toggle = app.bounds("levels-feature");
    let row = app.bounds("workspace-feature");
    let toggle_centre = toggle.y + toggle.height / 2.;
    assert!(
        near(toggle_centre, row.y + row.height / 2.),
        "the toggle sits on the row's centre line: {toggle:?} in {row:?}"
    );
    let stats = texts_starting(&app, "+")
        .into_iter()
        .find(|rect| rect.y >= row.y && rect.y < row.y + row.height)
        .expect("the workspace row shows its additions");
    assert!(
        stats.x >= toggle.x + toggle.width && near(stats.y + stats.height / 2., toggle_centre),
        "the toggle sits beside the stats: {toggle:?} then {stats:?}"
    );

    app.click("levels-feature");
    assert!(
        app.wait_until(|app| app.shown(&format!("level-feature/{base}"))
            && app.shown(&format!("level-feature/{head}"))),
        "{:?}",
        app.error()
    );
    let first = app.bounds(&format!("level-feature/{base}"));
    let second = app.bounds(&format!("level-feature/{head}"));
    let row = app.bounds("workspace-feature");
    // Rows keep the 30 pt pitch; their fills are 1 pt apart.
    let gap = 1.;
    assert!(
        near(first.y, row.y + row.height + gap) && near(second.y, first.y + first.height + gap),
        "the sub-rows hang right below the workspace row: {row:?}, {first:?}, {second:?}"
    );
    for (label, sub) in [("first", first), ("second", second)] {
        assert!(
            near(sub.height + gap, 30.),
            "{label} sub-row's pitch is {} pt, not $reviu.size.sidebarRow",
            sub.height + gap
        );
    }

    // A level hangs from its root workspace as a stacked child does: its row
    // starts where the turn from the workspace's ring ends, and its icon and
    // label sit in the row as the workspace's circle and label sit in its own.
    let circle = app.bounds("workspace-circle-feature");
    let icon = app.bounds(&format!("level-circle-feature/{base}"));
    assert!(
        first.x > row.x && near(icon.x - first.x, circle.x - row.x),
        "the branch icon {icon:?} sits where a child's status circle does, not at {circle:?}"
    );
    assert!(near(icon.width, circle.width));
    assert!(
        near(icon.y + icon.height / 2., first.y + first.height / 2.),
        "the branch icon is centred on its row"
    );
    let tick = app.bounds(&format!("stack-tick-feature\u{1}{base}"));
    assert!(
        near(tick.x + tick.width, first.x)
            && near(tick.y + tick.height / 2., first.y + first.height / 2.),
        "the turn from the workspace's ring ends at the first level: {tick:?}, {first:?}"
    );
    let label = app.bounds(&format!("level-label-feature/{base}"));
    assert!(
        near(
            label.x - first.x,
            app.bounds("workspace-label-feature").x - row.x
        ),
        "the label takes the label column of its row"
    );
    assert_eq!(
        app.text(&format!("level-label-feature/{base}")),
        "bank-account"
    );
    assert_eq!(
        app.text(&format!("level-label-feature/{head}")),
        "movement-detail"
    );
    assert!(
        !app.texts().iter().any(|text| text.contains("mike/")),
        "the owner segment stays out of the labels: {:?}",
        app.texts()
    );

    let displayed = || {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .expect("active")
            .comparison
            .clone()
    };
    // The published fill of each level row, base first: the publisher must
    // follow the open comparison, which changes while the workspace does not.
    let fills = || {
        let model = desktop.model.with_untracked(Clone::clone);
        let projects = model.field("sidebar").map_or(&[][..], Value::items);
        projects
            .iter()
            .flat_map(|project| project.field("rows").map_or(&[][..], Value::items))
            .filter(|row| row.field("level").is_some_and(|level| *level != Value::Nil))
            .map(|row| row.field("active").is_some_and(Value::truthy))
            .collect::<Vec<_>>()
    };
    let root = desktop.state.borrow().repo.ready().unwrap().root.clone();
    assert!(
        app.wait_until(|_| {
            let state = desktop.state.borrow();
            [(trunk, base), (base, head)].iter().all(|(below, level)| {
                state
                    .level_stats(&root, &CommitId::new(*below), &CommitId::new(*level))
                    .is_some()
            })
        }),
        "the level stats settle before the clicks"
    );
    app.click(&format!("level-feature/{base}"));
    assert!(
        app.wait_until(|_| {
            displayed()
                == Comparison::Range {
                    base: CommitId::new(trunk),
                    head: Some(CommitId::new(base)),
                }
        }),
        "the first level opens trunk..{base}: {:?}",
        displayed()
    );
    assert!(
        app.wait_until(|_| fills() == [true, false]),
        "{:?}",
        fills()
    );
    app.click(&format!("level-feature/{head}"));
    assert!(
        app.wait_until(|_| {
            displayed()
                == Comparison::Range {
                    base: CommitId::new(base),
                    head: None,
                }
        }),
        "the working copy's level opens {base}..@: {:?}",
        displayed()
    );
    assert!(
        app.wait_until(|_| fills() == [false, true]),
        "the fill moves to the open level: {:?}",
        fills()
    );

    app.click("levels-feature");
    assert!(
        app.wait_until(|app| !app.shown(&format!("level-feature/{base}"))
            && !app.shown(&format!("level-feature/{head}")))
    );
}

#[test]
fn a_pass_reads_the_refs_version_with_its_listing_and_a_moved_one_reads_the_layout() {
    use super::{RefsVersion, harness, mount_shell_at};
    use std::cell::Cell;
    use std::rc::Rc;

    let harness = harness();
    *harness.vcs.refs.lock().unwrap() = Some(RefsVersion::new("op1"));
    let (desktop, mut app) = mount_shell_at(&harness, None);
    assert!(app.wait_until(|_| {
        let state = desktop.state.borrow();
        state.repo.ready().is_some()
            && state
                .workspaces
                .iter()
                .all(|entry| entry.stats.ready().is_some())
            && harness.log.count("layout") > 0
    }));
    app.frames(4);
    let pass = |app: &mut TestApp| {
        let done = Rc::new(Cell::new(false));
        let finished = done.clone();
        let worker = desktop.clone();
        app.executor.borrow_mut().spawn(async move {
            worker.refresh_once(0).await;
            finished.set(true);
        });
        assert!(app.wait_until(|_| done.get()), "the pass did not finish");
        app.frames(4);
    };
    let layouts = harness.log.count("layout");
    let probes = harness.log.count("refs_version");

    pass(&mut app);
    assert_eq!(
        harness.log.count("refs_version"),
        probes + 1,
        "every pass probes"
    );
    assert_eq!(
        harness.log.last_thread("refs_version"),
        harness.log.last_thread("workspaces:"),
        "the probe runs on the listing's worker"
    );
    assert_eq!(
        harness.log.count("layout"),
        layouts,
        "an unchanged version reads nothing"
    );

    *harness.vcs.refs.lock().unwrap() = Some(RefsVersion::new("op2"));
    pass(&mut app);
    assert!(
        app.wait_until(|_| harness.log.count("layout") == layouts + 1),
        "a moved version reads the layout once: {} reads",
        harness.log.count("layout") - layouts
    );
    app.frames(4);
    pass(&mut app);
    assert_eq!(
        harness.log.count("layout"),
        layouts + 1,
        "the layout read carried the new version"
    );
}
