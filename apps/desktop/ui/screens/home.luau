--!strict
local Metrics = require("../ds/metrics")
local Button = require("../ds/button")
local Menu = require("../ds/menu")
local Icon = require("../ds/icon")
local Sidebar = require("./sidebar")

export type Stats = {
	state: string,
	files: number?,
	additions: number?,
	deletions: number?,
}

export type Card = {
	name: string,
	project: string,
	repo: string,
	title: string,
	status: string,
	working: boolean,
	drafts: number,
	stats: Stats?,
}

export type HomeModel = {
	reviewed: number,
	total: number,
	additions: number,
	deletions: number,
	drafts: number,
	has_hidden: boolean,
	next: string?,
	cards: { Card },
	settled: boolean,
	recent_limit: number,
}

-- The sidebar's fold as Home's panel sees it: folded, the panel is `widens`
-- wider and `shortens` shorter than open.
export type Fold = {
	progress: State<number>,
	widens: () -> number,
	shortens: () -> number,
}

type Snapshot = {
	theme: "dark" | "light",
	show_hidden: boolean,
	home: HomeModel,
	projects: { Sidebar.Project }?,
}

local TRANSPARENT = "#00000000"
local CONTENT_WIDTH = 560
local SEARCH_HEIGHT = 44
local ROW_HEIGHT = 34

local HUNK_ROWS: { { number } } = { { 96, 28 }, { 388, 28 }, { 656, 28 } }

local DEL_BLOCKS: { { number } } = { { 172, 48 }, { 464, 24 }, { 732, 24 } }

local ADD_BLOCKS: { { number } } = { { 220, 96 }, { 488, 48 }, { 560, 48 }, { 756, 48 } }

local RULES: { { number } } = {
	{ 48.5, 0, 48.5, 840 },
	{ 96.5, 0, 96.5, 840 },
	{ 0, 96.5, 760, 96.5 },
	{ 0, 123.5, 760, 123.5 },
	{ 0, 388.5, 760, 388.5 },
	{ 0, 415.5, 760, 415.5 },
	{ 0, 656.5, 760, 656.5 },
	{ 0, 683.5, 760, 683.5 },
}

local NUM_MARKS: { { number } } = {
	{ 24, 10.5, 14 },
	{ 72, 10.5, 14 },
	{ 24, 34.5, 14 },
	{ 72, 34.5, 14 },
	{ 24, 58.5, 14 },
	{ 72, 58.5, 14 },
	{ 24, 82.5, 14 },
	{ 72, 82.5, 14 },
	{ 22, 134.5, 16 },
	{ 70, 134.5, 16 },
	{ 22, 158.5, 16 },
	{ 70, 158.5, 16 },
	{ 22, 326.5, 16 },
	{ 70, 326.5, 16 },
	{ 22, 350.5, 16 },
	{ 70, 350.5, 16 },
	{ 22, 374.5, 16 },
	{ 70, 374.5, 16 },
	{ 20, 426.5, 18 },
	{ 68, 426.5, 18 },
	{ 20, 450.5, 18 },
	{ 68, 450.5, 18 },
	{ 20, 546.5, 18 },
	{ 68, 546.5, 18 },
	{ 20, 618.5, 18 },
	{ 68, 618.5, 18 },
	{ 20, 642.5, 18 },
	{ 68, 642.5, 18 },
	{ 20, 694.5, 18 },
	{ 68, 694.5, 18 },
	{ 20, 718.5, 18 },
	{ 68, 718.5, 18 },
	{ 20, 814.5, 18 },
	{ 68, 814.5, 18 },
}

local DEL_NUM_MARKS: { { number } } = {
	{ 22, 182.5, 16 },
	{ 22, 206.5, 16 },
	{ 20, 474.5, 18 },
	{ 20, 742.5, 18 },
}

local ADD_NUM_MARKS: { { number } } = {
	{ 70, 230.5, 16 },
	{ 70, 254.5, 16 },
	{ 70, 278.5, 16 },
	{ 70, 302.5, 16 },
	{ 68, 498.5, 18 },
	{ 68, 522.5, 18 },
	{ 68, 570.5, 18 },
	{ 68, 594.5, 18 },
	{ 68, 766.5, 18 },
	{ 68, 790.5, 18 },
}

local DEL_SIGNS: { number } = { 184, 208, 476, 744 }

local ADD_SIGNS: { number } = { 232, 256, 280, 304, 500, 524, 572, 596, 768, 792 }

local CONTEXT_BARS: { { number } } = {
	{ 128, 10, 52 },
	{ 188, 10, 126 },
	{ 148, 34, 84 },
	{ 240, 34, 144 },
	{ 392, 34, 64 },
	{ 168, 58, 62 },
	{ 238, 58, 112 },
	{ 148, 82, 36 },
	{ 114, 108, 96 },
	{ 222, 108, 138 },
	{ 128, 134, 64 },
	{ 200, 134, 148 },
	{ 356, 134, 76 },
	{ 148, 158, 44 },
	{ 200, 158, 164 },
	{ 148, 326, 54 },
	{ 210, 326, 132 },
	{ 148, 350, 98 },
	{ 254, 350, 72 },
	{ 128, 374, 28 },
	{ 114, 400, 88 },
	{ 214, 400, 116 },
	{ 128, 426, 72 },
	{ 208, 426, 134 },
	{ 148, 450, 56 },
	{ 212, 450, 96 },
	{ 168, 546, 84 },
	{ 260, 546, 118 },
	{ 148, 618, 62 },
	{ 218, 618, 108 },
	{ 128, 642, 32 },
	{ 114, 668, 102 },
	{ 228, 668, 124 },
	{ 128, 694, 58 },
	{ 194, 694, 152 },
	{ 148, 718, 74 },
	{ 230, 718, 104 },
	{ 128, 814, 44 },
	{ 180, 814, 96 },
}

local DEL_BARS: { { number } } = {
	{ 168, 182, 68 },
	{ 244, 182, 136 },
	{ 388, 182, 54 },
	{ 168, 206, 92 },
	{ 272, 206, 110 },
	{ 168, 474, 58 },
	{ 234, 474, 148 },
	{ 168, 742, 82 },
	{ 258, 742, 126 },
}

local ADD_BARS: { { number } } = {
	{ 168, 230, 54 },
	{ 230, 230, 168 },
	{ 406, 230, 88 },
	{ 188, 254, 72 },
	{ 272, 254, 144 },
	{ 424, 254, 64 },
	{ 188, 278, 104 },
	{ 300, 278, 132 },
	{ 168, 302, 42 },
	{ 218, 302, 96 },
	{ 168, 498, 58 },
	{ 238, 498, 120 },
	{ 366, 498, 76 },
	{ 188, 522, 94 },
	{ 290, 522, 112 },
	{ 168, 570, 76 },
	{ 252, 570, 154 },
	{ 188, 594, 112 },
	{ 308, 594, 84 },
	{ 168, 766, 66 },
	{ 242, 766, 158 },
	{ 188, 790, 88 },
	{ 284, 790, 118 },
}

local ADDED_WORDS: { { number } } = { { 268, 249, 152 }, { 234, 493, 128 } }

-- A canvas with a gradient rasterizes on the CPU again at every size, tens of
-- milliseconds a frame of a window resize; solid shapes draw as GPU quads. So
-- the canvas draws the diff solid, and this adds the glow and the diff's
-- elliptical fade: the radial gradients it drew, stop for stop. `params[0]` is
-- the glow's colour. The fade applies once the shapes composite, not to each
-- shape before as the gradients did, so where shapes overlap inside the fade
-- they show a little fainter, most with a custom theme's opaque colours.
local BACKDROP = ui.layer_shader([[
fn backdrop_fade(t: f32) -> f32 {
	if t < 0.54 {
		return mix(1.0, 0.55, t / 0.54);
	}
	return mix(0.55, 0.0, clamp((t - 0.54) / 0.36, 0.0, 1.0));
}
fn layer(input: LayerInput) -> vec4<f32> {
	let size = max(input.size, vec2<f32>(1.0));
	let fade = backdrop_fade(length((input.p - size * vec2<f32>(0.5, 0.44)) / (size * vec2<f32>(0.78, 0.72))));
	let reach = length((input.p - size * vec2<f32>(0.5, 0.16)) / (size * vec2<f32>(0.58, 0.42) * 0.72));
	let glow = input.params[0];
	let glow_alpha = glow.a * clamp(1.0 - reach, 0.0, 1.0);
	let diff_alpha = input.color.a * fade;
	let alpha = diff_alpha + glow_alpha * (1.0 - diff_alpha);
	if alpha <= 0.0 {
		return vec4<f32>(0.0);
	}
	let rgb = (input.color.rgb * diff_alpha + glow.rgb * glow_alpha * (1.0 - diff_alpha)) / alpha;
	return vec4<f32>(rgb, alpha);
}]])

-- zgx compiles `BACKDROP` off the frame once the window first draws, and until
-- then the layer shows as painted: the diff at full strength, without fade or
-- glow (`.refs/zgx/crates/zgx-gpu/src/lib.rs:11376-11380`). Uncached, it took
-- about 200 ms on an M-series Mac. So the first Home of a run hides its
-- backdrop that long and fades it in, slow at first; with reduced motion it
-- appears at once, when the fade would be halfway. Later Homes find it ready.
local ARRIVAL_DELAY_MS = 120
local ARRIVAL_MS = 320
local ARRIVAL_HOLD_MS = ARRIVAL_DELAY_MS + ARRIVAL_MS / 2
local backdrop_arrived = false

local function reader(model: any): (() -> Snapshot, () -> Snapshot)
	if type(model) == "function" then
		local read = model :: () -> Snapshot
		return read, read
	end
	local is_state = false
	if type(model) == "userdata" then
		local ok, getter = pcall(function()
			return (model :: any).get
		end)
		is_state = ok and type(getter) == "function"
	elseif type(model) == "table" and getmetatable(model) ~= nil and type(model.get) == "function" then
		is_state = true
	end
	if is_state then
		local state = model :: any
		return function(): Snapshot
			return state:get()
		end, function(): Snapshot
			return state:peek()
		end
	end
	local fixed = model :: Snapshot
	local function same(): Snapshot
		return fixed
	end
	return same, same
end

local function draw_diff(c: Canvas, w: number, h: number)
	local scale = math.max(w / 760, h / 840)
	local ox = (w - 760 * scale) / 2

	local function rect(x: number, y: number, rw: number, rh: number, color: string, radius: number?)
		c:rect(ox + x * scale, y * scale, rw * scale, rh * scale, color, (radius or 0) * scale)
	end

	local function line(x1: number, y1: number, x2: number, y2: number, color: string, width: number?)
		c:line(ox + x1 * scale, y1 * scale, ox + x2 * scale, y2 * scale, color, (width or 1) * scale, { cap = "round" })
	end

	-- Solid colours keep the canvas on zgx's GPU quads; `BACKDROP` fades them.
	local function tint(token: string, opacity: number): string
		local hex = ui.theme.get(token) :: string
		local alpha = (tonumber(string.sub(hex, 8, 9), 16) or 255) * opacity * 0.62
		return string.format("%s%02x", string.sub(hex, 1, 7), math.floor(alpha + 0.5))
	end

	local rule = tint("reviu.line", 1)
	local hunk = tint("reviu.hunk", 1)
	local hunk_accent = tint("reviu.accent", 0.55)
	local guide = tint("reviu.guide", 0.5)
	local add_bg = tint("reviu.add.bg", 1)
	local add_gut = tint("reviu.add.gut", 1)
	local add_bar = tint("reviu.add.line", 0.62)
	local add_sign = tint("reviu.add", 0.6)
	local del_bg = tint("reviu.del.bg", 1)
	local del_gut = tint("reviu.del.gut", 1)
	local del_bar = tint("reviu.del.line", 0.62)
	local del_sign = tint("reviu.del", 0.6)
	local ctx = tint("reviu.text.disabled", 0.28)
	local num = tint("reviu.text.disabled", 0.34)
	local num_add = tint("reviu.add.line", 0.75)
	local num_del = tint("reviu.del.line", 0.75)

	for _, row in HUNK_ROWS do
		rect(0, row[1], 760, row[2], hunk)
	end
	rect(0, 96, 2, 28, hunk_accent)
	for _, block in DEL_BLOCKS do
		rect(0, block[1], 96, block[2], del_gut)
		rect(96, block[1], 664, block[2], del_bg)
	end
	for _, block in ADD_BLOCKS do
		rect(0, block[1], 96, block[2], add_gut)
		rect(96, block[1], 664, block[2], add_bg)
	end
	rect(0, 220, 3, 24, guide)

	for _, rule_line in RULES do
		line(rule_line[1], rule_line[2], rule_line[3], rule_line[4], rule, 1)
	end

	for _, mark in NUM_MARKS do
		rect(mark[1], mark[2], mark[3], 3, num, 1.5)
	end
	for _, mark in DEL_NUM_MARKS do
		rect(mark[1], mark[2], mark[3], 3, num_del, 1.5)
	end
	for _, mark in ADD_NUM_MARKS do
		rect(mark[1], mark[2], mark[3], 3, num_add, 1.5)
	end

	for _, y in DEL_SIGNS do
		line(105, y, 111, y, del_sign, 1.2)
	end
	for _, y in ADD_SIGNS do
		line(105, y, 111, y, add_sign, 1.2)
		line(108, y - 3, 108, y + 3, add_sign, 1.2)
	end

	rect(268, 201, 118, 14, del_gut, 3)
	for _, word in ADDED_WORDS do
		rect(word[1], word[2], word[3], 14, add_gut, 3)
	end

	for _, bar in CONTEXT_BARS do
		rect(bar[1], bar[2], bar[3], 4, ctx, 2)
	end
	for _, bar in DEL_BARS do
		rect(bar[1], bar[2], bar[3], 4, del_bar, 2)
	end
	for _, bar in ADD_BARS do
		rect(bar[1], bar[2], bar[3], 4, add_bar, 2)
	end
end

-- A key hint as the palette and the menus draw it.
local function kbd(text: string): Node
	return ui.row {
		items = "center",
		justify = "center",
		h = 18,
		min_w = 18,
		px = "$space.2",
		shrink = 0,
		border = 1,
		border_color = "$border.strong",
		rounded = "$radius.sm",
		aria_hidden = true,
		ui.text {
			text,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.xs",
			color = "$text.tertiary",
		},
	}
end

-- A quiet list row: the name, and its project or path in mono at the right.
local function list_row(props: {
	id: string,
	name: string,
	detail: string,
	dim: boolean,
	disabled: boolean,
	on_click: () -> (),
	context_menu: () -> { Node },
}): Node
	return Button {
		row = true,
		id = props.id,
		w_full = true,
		h = ROW_HEIGHT,
		px = "$space.6",
		py = 0,
		gap = "$space.6",
		items = "center",
		justify = "start",
		rounded = "$radius.md",
		bg = TRANSPARENT,
		cursor = if props.disabled then "default" else "pointer",
		opacity = if props.disabled then 0.5 else 1,
		hover = if props.disabled then nil else { bg = "$hover" },
		active = if props.disabled then nil else { bg = "$pressed" },
		focus = Sidebar.RING,
		on_click = props.on_click,
		context_menu = props.context_menu,
		context_menu_style = Menu.STYLE,
		ui.text {
			props.name,
			literal = true,
			grow = 1,
			min_w = 0,
			text_size = "$font.size.lg",
			color = if props.dim then "$text.secondary" else "$text.primary",
			truncate = true,
		},
		ui.text {
			props.detail,
			literal = true,
			shrink = 1,
			min_w = 0,
			max_w = "50%",
			align = "right",
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
			truncate = true,
		},
	}
end

local function card_row(card: Card, dispatch: (kind: string, value: any?) -> ()): Node
	local key = Sidebar.status_key(card.status, card.working)
	return list_row {
		id = `home-workspace-{card.project}/{card.name}`,
		name = card.name,
		detail = card.repo,
		dim = key == "done",
		disabled = card.working,
		on_click = function()
			if not card.working then
				dispatch("open_project_workspace", { project = card.project, workspace = card.name })
			end
		end,
		context_menu = function()
			return Sidebar.context_items(card.name, card.status, card.working, false, dispatch, card.project)
		end,
	}
end

local function project_row(project: Sidebar.Project, dispatch: (kind: string, value: any?) -> ()): Node
	return list_row {
		id = `home-project-{project.root}`,
		name = project.name,
		detail = project.path,
		dim = false,
		disabled = false,
		on_click = function()
			dispatch("switch_project", project.root)
		end,
		context_menu = function()
			return {
				Menu.title(project.name),
				Menu.item {
					label = "Quitar de la lista",
					disabled = not project.removable,
					on_click = function()
						dispatch("forget_project", project.root)
					end,
				},
			}
		end,
	}
end

local function section_label(text: string): Node
	return ui.text {
		text,
		px = "$space.6",
		mb = "$space.3",
		text_size = "$font.size.md",
		weight = "$font.weight.medium",
		color = "$text.tertiary",
	}
end

type BackdropProps = {
	fold: Fold,
	content: Node,
}

-- The diff scales with the canvas, so each new size is new commands to draw.
-- The canvas is as wide as the folded panel and as tall as the open one,
-- centred, and folding the sidebar only moves it.
local Backdrop = ui.component(function(props: BackdropProps): Node
	local fold = props.fold
	local arriving = not backdrop_arrived
	local arrival = ui.use_state(if arriving then 0 else 1)
	if arriving then
		-- Only a finished fade counts: leaving Home mid-fade, possibly before
		-- the shader compiled, fades it in again next time.
		ui.effect(function()
			if arrival:get() == 1 then
				backdrop_arrived = true
			end
		end)
		ui.effect(function()
			if arrival:peek() == 1 then
				return
			end
			if ui.prefers.reduced_motion:get() then
				-- Turned on mid-fade: finish now instead of freezing and waiting again.
				if arrival:peek() > 0 then
					arrival:set(1)
					return
				end
				ui.after(ARRIVAL_HOLD_MS, function()
					arrival:set(1)
				end)
				return
			end
			local clip = anime.animate(arrival, {
				value = 1,
				delay = ARRIVAL_DELAY_MS,
				duration = ARRIVAL_MS,
				ease = "inOut(2)",
			})
			ui.on_cleanup(function()
				clip:cancel()
			end)
		end)
	end
	local settled = ui.use_state(nil :: Size?)
	-- Mid-fold the insets no longer add up to the same size bit for bit.
	local function held(): Size?
		local t = fold.progress:get()
		return if t > 0 and t < 1 then settled:get() else nil
	end
	local function overhang(): number
		return -fold.widens() * (1 - fold.progress:get()) / 2
	end

	return ui.column {
		id = "home",
		relative = true,
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		ui.row {
			absolute = true,
			left = overhang,
			right = overhang,
			top = 0,
			bottom = function(): number
				return -fold.shortens() * fold.progress:get()
			end,
			justify = "center",
			items = "start",
			pointer_events = "none",
			ui.canvas {
				id = "home-backdrop",
				shrink = 0,
				w = function(): number | string
					local size = held()
					return if size == nil then "100%" else size.w
				end,
				h = function(): number | string
					local size = held()
					return if size == nil then "100%" else size.h
				end,
				pointer_events = "none",
				opacity = arrival,
				on_resize = function(size: Size)
					settled:set({ w = size.w, h = size.h })
				end,
				layer_shader = BACKDROP,
				layer_params = { "$reviu.hunk" },
				draw = draw_diff,
			},
		},
		props.content,
	}
end)

local function view(
	model: any,
	dispatch: (kind: string, value: any?) -> (),
	fold: Fold,
	needs_project: boolean?
): Node
	local read = reader(model)
	local projects = ui.computed(function(): { Sidebar.Project }
		local list = read().projects
		if not needs_project or list == nil then
			return {}
		end
		return list
	end)
	local cards = ui.computed(function(): { Card }
		local m = read()
		if m.home == nil or m.home.cards == nil then
			return {}
		end
		return m.home.cards
	end)
	local settled = ui.computed(function(): boolean
		local m = read()
		return m.home ~= nil and m.home.settled == true
	end)
	-- The rows *Recientes* leaves free. The island sits as if it held all of
	-- them and grows down into this space, so rows that arrive never move it.
	local reserved = ui.computed(function(): number
		local m = read()
		local limit = if m.home ~= nil then m.home.recent_limit or 0 else 0
		local shown = #cards:get()
		if shown == 0 and settled:get() then
			shown = 1
		end
		return math.max(limit - shown, 0) * ROW_HEIGHT
	end)

	-- The launcher is one island over the decoration, so nothing behind competes with the text.
	local search = Button {
		id = "home-search",
		w_full = true,
		h = SEARCH_HEIGHT,
		px = "$space.6",
		py = 0,
		gap = "$space.5",
		items = "center",
		justify = "start",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$border",
		rounded = 0,
		bg = TRANSPARENT,
		color = "$text.tertiary",
		cursor = "pointer",
		hover = { color = "$text.secondary" },
		active = { color = "$text.secondary" },
		focus = Sidebar.RING,
		label = "Abrir un workspace",
		on_click = function()
			dispatch("palette_open")
		end,
		Icon.view("search", 16),
		ui.text {
			"Abrir un workspace…",
			grow = 1,
			min_w = 0,
			text_size = "$font.size.lg",
			color = "$text.tertiary",
			truncate = true,
		},
		kbd("⌘K"),
	}

	local workspaces = ui.column {
		id = "home-workspaces",
		w_full = true,
		gap = 0,
		section_label("Recientes"),
		ui.show(function(): boolean
			return #cards:get() > 0 or not settled:get()
		end, ui.each(cards, function(card: Card): Node
			return card_row(card, dispatch)
		end, {
			key = function(card: Card): string
				return `{card.project}/{card.name}`
			end,
			direction = "column",
			w_full = true,
			gap = 0,
		}), ui.text {
			id = "home-empty",
			"Sin workspaces visibles",
			px = "$space.6",
			h = ROW_HEIGHT,
			text_size = "$font.size.lg",
			color = "$text.secondary",
		}),
	}

	-- Outside a repository, the projects are how to get into one.
	local project_list = ui.show(function(): boolean
		return #projects:get() > 0
	end, ui.column {
		id = "home-projects",
		w_full = true,
		gap = 0,
		mt = "$space.6",
		section_label("Proyectos"),
		ui.each(projects, function(project: Sidebar.Project): Node
			return project_row(project, dispatch)
		end, {
			key = function(project: Sidebar.Project): string
				return project.root
			end,
			direction = "column",
			w_full = true,
			gap = 0,
		}),
	})

	local open_project = Button {
		id = "home-open-project",
		w_full = true,
		h = ROW_HEIGHT,
		px = "$space.6",
		py = 0,
		gap = "$space.5",
		items = "center",
		justify = "start",
		rounded = "$radius.md",
		bg = TRANSPARENT,
		color = "$text.tertiary",
		cursor = "pointer",
		hover = { bg = "$hover", color = "$text.secondary" },
		active = { bg = "$pressed", color = "$text.secondary" },
		focus = Sidebar.RING,
		label = "Abrir proyecto…",
		on_click = function()
			dispatch("open_project")
		end,
		ui.text {
			"Abrir proyecto…",
			grow = 1,
			text_size = "$font.size.lg",
		},
		kbd("⌘O"),
	}

	local content = ui.column {
		id = "home-copy",
		relative = true,
		w = `min({CONTENT_WIDTH}px, 100%)`,
		mt = "auto",
		items = "stretch",
		gap = 0,
		bg = "$surface.base",
		border = 1,
		border_color = "$border",
		rounded = "$radius.xl",
		shadow = "$shadow.lg",
		search,
		ui.column {
			w_full = true,
			gap = 0,
			px = "$space.3",
			pt = "$space.5",
			pb = "$space.3",
			workspaces,
			project_list,
		},
		ui.column {
			w_full = true,
			gap = 0,
			p = "$space.3",
			border_sides = { 1, 0, 0, 0 },
			border_color = "$border",
			open_project,
		},
	}

	return Backdrop {
		fold = fold,
		content = ui.scroll {
			id = "home-scroll",
			w_full = true,
			grow = 1,
			basis = 0,
			min_h = 0,
			scrollbar = false,
			ui.column {
				relative = true,
				w_full = true,
				min_h = "100%",
				items = "center",
				gap = 0,
				px = "$reviu.space.9",
				pt = "$reviu.space.10",
				pb = "$reviu.space.10",
				content,
				ui.div {
					id = "home-reserve",
					w = 0,
					h = function(): number
						return reserved:get()
					end,
					shrink = 0,
					mb = "auto",
					aria_hidden = true,
				},
			},
		},
	}
end

return {
	view = view,
}
