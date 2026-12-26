use std::path::Path;

use zgx_script::ScriptHost;
use zgx_script::Value;
use zgx_script::testing::TestApp;

use super::visuals::temp_dir;

// Home as the shell mounts it, fed a model whose card count and settled flag
// the test sets.
const FIXTURE: &str = r#"
local Theme = require("@ui/ds/theme")
ui.theme.set(Theme.for_mode("dark"))
local Home = require("@ui/screens/home")

local shown = ui.state("fixture.cards", 0)
local settled = ui.state("fixture.settled", false)
local progress = ui.state("fixture.fold", 0)

local function snapshot(): any
	local cards = {}
	for index = 1, shown:get() do
		table.insert(cards, {
			name = `task-{index}`,
			project = "/repo",
			repo = "repo",
			title = `task-{index}`,
			status = "unreviewed",
			working = false,
			drafts = 0,
		})
	end
	return {
		theme = "dark",
		show_hidden = false,
		home = {
			reviewed = 0,
			total = #cards,
			additions = 0,
			deletions = 0,
			drafts = 0,
			has_hidden = false,
			cards = cards,
			settled = settled:get(),
			recent_limit = 5,
		},
	}
end

return ui.column {
	w_full = true,
	h_full = true,
	Home.view(snapshot, function() end, {
		progress = progress,
		widens = function(): number
			return 0
		end,
		shortens = function(): number
			return 0
		end,
	}),
}
"#;

fn mount(height: f32) -> TestApp {
    let script = temp_dir("home").join("main.luau");
    std::fs::write(&script, FIXTURE).expect("fixture script");
    let ui_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let app = TestApp::new(move |runtime| {
        let host = ScriptHost::new(runtime, script.clone()).package("ui", ui_dir);
        crate::host::install_pane_widths(&host);
        host.window_size(runtime.signal((900., height)));
        host
    });
    app.ui.scene.borrow_mut().resize(900., height);
    app.frames(2);
    assert_eq!(app.error(), None, "fixture failed to render");
    app
}

fn show(app: &mut TestApp, cards: usize, settled: bool) {
    app.host
        .set_state("fixture.cards", Value::Num(cards as f64))
        .expect("cards state");
    app.host
        .set_state("fixture.settled", Value::Bool(settled))
        .expect("settled state");
    app.frames(2);
}

#[test]
fn the_launcher_rows_show_hover_as_fill_and_keep_their_ink() {
    let mut app = mount(720.);
    show(&mut app, 5, true);

    super::assert_hover_changes_fill_not_ink(
        &mut app,
        "home-search",
        "Abrir un workspace…",
        "home-open-project",
    );
    super::assert_hover_changes_fill_not_ink(
        &mut app,
        "home-open-project",
        "Abrir proyecto…",
        "home-search",
    );
}

#[test]
fn home_island_keeps_its_top_while_recents_load_arrive_or_run_out() {
    let mut app = mount(720.);
    show(&mut app, 5, true);
    let full = app.bounds("home-copy");
    let search = app.bounds("home-search").y;
    let viewport = app.bounds("home-scroll");
    assert!(
        (full.y + full.height / 2. - viewport.y - viewport.height / 2.).abs() < 0.5,
        "with five recents the island {full:?} sits centred in {viewport:?}"
    );

    for (cards, settled) in [(0, false), (2, false), (3, true), (0, true), (5, true)] {
        show(&mut app, cards, settled);
        let island = app.bounds("home-copy");
        assert_eq!(
            (island.y, app.bounds("home-search").y),
            (full.y, search),
            "{cards} recents (settled: {settled}) moved the island"
        );
        assert_eq!(
            island.y + island.height + app.bounds("home-reserve").height,
            full.y + full.height,
            "{cards} recents (settled: {settled}) leave the rest of the list as room below"
        );
        let empty = app
            .texts()
            .iter()
            .any(|text| text == "Sin workspaces visibles");
        assert_eq!(
            empty,
            cards == 0 && settled,
            "only a settled, empty list says so ({cards} recents, settled: {settled})"
        );
    }
}
