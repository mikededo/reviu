--!strict
local Metrics = require("../ds/metrics")
local Button = require("../ds/button")
local Action = require("../ds/action")
local Icon = require("../ds/icon")
local StatusCircle = require("../ds/status_circle")
local Sidebar = require("./sidebar")

export type Stats = {
	state: string,
	files: number?,
	additions: number?,
	deletions: number?,
}

export type Card = {
	name: string,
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
}

type Snapshot = {
	theme: "dark" | "light",
	show_hidden: boolean,
	home: HomeModel,
	projects: { Sidebar.Project }?,
}

local TRANSPARENT = "#00000000"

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

local function draw_glow(c: Canvas, w: number, h: number)
	local hunk = ui.theme.get("reviu.hunk") :: string
	local brush = ui.radial(w * 0.5, h * 0.16, w * 0.58 * 0.72, { hunk, "#00000000" }, { ry = h * 0.42 * 0.72 })
	c:rect(0, 0, w, h, brush)
end

local function draw_diff(c: Canvas, w: number, h: number)
	local scale = math.max(w / 760, h / 840)
	local ox = (w - 760 * scale) / 2

	local function rect(x: number, y: number, rw: number, rh: number, color: Brush, radius: number?)
		c:rect(ox + x * scale, y * scale, rw * scale, rh * scale, color, (radius or 0) * scale)
	end

	local function line(x1: number, y1: number, x2: number, y2: number, color: Brush, width: number?)
		c:line(ox + x1 * scale, y1 * scale, ox + x2 * scale, y2 * scale, color, (width or 1) * scale, { cap = "round" })
	end

	-- A full-window mask can exceed the zgx effect atlas on Retina displays.
	local function tint(token: string, opacity: number): Brush
		local hex = ui.theme.get(token) :: string
		local rgb = string.sub(hex, 1, 7)
		local alpha = (tonumber(string.sub(hex, 8, 9), 16) or 255) * opacity * 0.62
		local function stop(strength: number): string
			return string.format("%s%02x", rgb, math.floor(alpha * strength + 0.5))
		end
		return ui.radial(w * 0.5, h * 0.44, w * 0.78, { stop(1), stop(0.55), stop(0) }, {
			ry = h * 0.72,
			offsets = { 0, 0.54, 0.9 },
		})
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

local function hero_title(home: HomeModel): string
	if home.total == 0 then
		return "Sin workspaces visibles"
	end
	local left = home.total - home.reviewed
	if left == 0 then
		return "Todo revisado hoy"
	end
	local unit = if left == 1 then "workspace listo" else "workspaces listos"
	return `{left} {unit} para revisar`
end

local function card_node(card: Card, dispatch: (kind: string, value: any?) -> ()): Node
	local key = Sidebar.status_key(card.status, card.working)
	local reviewed = key == "done"
	local stats = card.stats
	local state = if stats then stats.state else "idle"
	local ready = state == "ready"
	local files = if ready and stats and stats.files then stats.files else 0
	local additions = if ready and stats and stats.additions then stats.additions else 0
	local deletions = if ready and stats and stats.deletions then stats.deletions else 0
	local total = additions + deletions
	local add_pct = if total > 0 then math.floor(100 * additions / total + 0.5) else 0
	local files_unit = if files == 1 then "archivo" else "archivos"
	local footer_text = if ready then `{files} {files_unit}` elseif state == "failed" then "Sin datos" else "Cargando…"
	local draft_unit = if card.drafts == 1 then "borrador" else "borradores"
	local status_text = if card.drafts > 0 then `{card.drafts} {draft_unit}` else Sidebar.STATUS_LABEL[key]
	local status_color: () -> string = function(): string
		if card.drafts > 0 then
			return "$reviu.mine.text"
		end
		return "$text.tertiary"
	end
	local counts: Node
	if ready then
		counts = ui.rich {
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.sm",
			ui.span { `+{additions}`, color = "$success" },
			ui.span { " " },
			ui.span { `−{deletions}`, color = "$danger" },
		}
	else
		counts = ui.text {
			"—",
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
		}
	end

	return Button {
		id = `workspace-card-{card.name}`,
		w_full = true,
		p = 0,
		gap = 0,
		items = "stretch",
		justify = "start",
		bg = "$surface.raised",
		border = 1,
		border_color = "$border",
		rounded = "$radius.xl",
		shadow = "$shadow.md",
		opacity = if reviewed then 0.78 else 1,
		cursor = "pointer",
		hover = { border_color = "$border.strong", shadow = "$shadow.lg", opacity = 1 },
		active = { border_color = "$border.strong" },
		focus = Sidebar.RING,
		context_menu = function()
			return Sidebar.context_items(card.name, card.status, card.working, false, dispatch)
		end,
		context_menu_style = Sidebar.MENU_STYLE,
		on_click = function()
			if not card.working then
				dispatch("open_workspace", card.name)
			end
		end,
		ui.column {
			grow = 1,
			min_w = 0,
			px = "$space.6",
			py = "$space.5",
			gap = "$space.2",
			items = "stretch",
			ui.row {
				w_full = true,
				items = "center",
				gap = "$space.4",
				ui.text {
					card.repo,
					literal = true,
					font = "$font.mono",
					weight = "$font.weight.light",
					text_size = "$font.size.sm",
					color = "$text.secondary",
					truncate = true,
					min_w = 0,
				},
				ui.row {
					ml = "auto",
					shrink = 0,
					items = "center",
					gap = "$space.3",
					StatusCircle.view(function(): StatusCircle.Status
						return key
					end, 12),
					ui.text {
						status_text,
						literal = true,
						text_size = "$font.size.sm",
						color = status_color,
					},
				},
			},
			ui.text {
				card.title,
				literal = true,
				truncate = true,
				w_full = true,
				min_w = 0,
				text_size = "$font.size.lg",
				weight = "$font.weight.semibold",
				letter_spacing = -0.21,
				line_height = 18.2,
				color = if reviewed then "$text.secondary" else "$text.primary",
			},
			ui.row {
				w_full = true,
				items = "center",
				gap = "$space.3",
				color = "$text.tertiary",
				Icon.view("branch", 11),
				ui.text {
					card.name,
					literal = true,
					font = "$font.mono",
					weight = "$font.weight.light",
					text_size = "$font.size.sm",
					color = "$text.tertiary",
					truncate = true,
					min_w = 0,
				},
			},
			ui.row {
				w_full = true,
				mt = "$space.3",
				items = "center",
				gap = "$space.4",
				pt = "$reviu.space.compact",
				border_sides = { 1, 0, 0, 0 },
				border_color = "$border",
				ui.text {
					footer_text,
					literal = true,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				},
				counts,
				ui.row {
					ml = "auto",
					w = 44,
					h = 4,
					shrink = 0,
					rounded = "$radius.full",
					overflow = "hidden",
					bg = "$danger",
					opacity = 0.85,
					ui.div {
						w = `{add_pct}%`,
						h = 4,
						bg = "$success",
					},
				},
			},
		},
	}
end

type ListedProject = Sidebar.Project & { first: boolean }

local function project_row(project: ListedProject, dispatch: (kind: string, value: any?) -> ()): Node
	return Button {
		id = `home-project-{project.root}`,
		w_full = true,
		h = 44,
		px = "$space.6",
		py = 0,
		gap = "$space.5",
		items = "center",
		justify = "start",
		border_sides = if project.first then { 0, 0, 0, 0 } else { 1, 0, 0, 0 },
		border_color = "$border",
		-- Square: the card's rounded clip shapes the first and last rows.
		rounded = 0,
		bg = TRANSPARENT,
		color = "$text.tertiary",
		cursor = "pointer",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = Sidebar.RING,
		on_click = function()
			dispatch("switch_project", project.root)
		end,
		context_menu = function()
			return {
				ui.menu_item {
					"Quitar de la lista",
					disabled = not project.removable,
					rounded = "$radius.sm",
					on_click = function()
						dispatch("forget_project", project.root)
					end,
				},
			}
		end,
		context_menu_style = Sidebar.MENU_STYLE,
		Icon.view("folder", 14),
		ui.text {
			project.name,
			literal = true,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$reviu.font.size.12",
			color = "$text.primary",
			shrink = 0,
		},
		ui.text {
			project.path,
			literal = true,
			grow = 1,
			min_w = 0,
			align = "right",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
			truncate = true,
		},
	}
end

local function view(model: any, dispatch: (kind: string, value: any?) -> (), needs_project: boolean?): Node
	local read, peek = reader(model)
	-- A row knows whether it leads, so removing the first project redraws the new first.
	local projects = ui.computed(function(): { ListedProject }
		local list = read().projects
		local listed: { ListedProject } = {}
		if not needs_project or list == nil then
			return listed
		end
		for index, project in list do
			table.insert(listed, {
				name = project.name,
				root = project.root,
				path = project.path,
				active = project.active,
				removable = project.removable,
				first = index == 1,
			})
		end
		return listed
	end)
	local function has_projects(): boolean
		return #projects:get() > 0
	end
	local cards = ui.computed(function(): { Card }
		local m = read()
		if m.home == nil or m.home.cards == nil then
			return {}
		end
		return m.home.cards
	end)

	local hero_pill = ui.row {
		items = "center",
		gap = "$space.4",
		h = 26,
		px = "$reviu.space.compact",
		mb = "$space.6",
		border = 1,
		border_color = "$border",
		rounded = "$radius.full",
		bg = "$surface.raised",
		ui.text {
			"Sesión de hoy",
			text_size = "$font.size.sm",
			color = "$text.secondary",
		},
		ui.each(cards, function(card: Card): Node
			local key = Sidebar.status_key(card.status, card.working)
			local color = if key == "done" then "$success"
				elseif key == "changed" then "$warning"
				elseif key == "new" then "$accent"
				else "$border.strong"
			return ui.div {
				w = 10,
				h = 4,
				rounded = "$radius.sm",
				bg = color,
				opacity = if key == "new" then 0.8 else 1,
			}
		end, {
			key = function(card: Card): string
				return card.name
			end,
			direction = "row",
			items = "center",
			gap = "$space.2",
		}),
		ui.text {
			function(): string
				local h = read().home
				return `{h.reviewed}/{h.total}`
			end,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
			tabular = true,
		},
	}

	local title = ui.text {
		function(): string
			return if needs_project then "Inicio" else hero_title(read().home)
		end,
		heading = 1,
		text_size = ui.raw(28, "the mockup's 28-point home headline has no token in ds/theme.luau"),
		weight = "$font.weight.semibold",
		letter_spacing = -0.84,
		line_height = 32.2,
		color = "$text.primary",
		align = "center",
		mb = "$reviu.space.compact",
	}

	local function mono_font(): string
		return ui.theme.get("font.mono") :: string
	end
	local summary = ui.rich {
		align = "center",
		wrap = true,
		max_w = 420,
		mb = "$space.7",
		color = "$text.secondary",
		text_size = "$font.size.md",
		line_height = 20.15,
		ui.span {
			function(): string
				local h = read().home
				if h.total == 0 then
					return ""
				end
				return `+{h.additions}`
			end,
			font = mono_font,
			weight = "$font.weight.light",
			text_size = 11,
			color = "$success",
		},
		ui.span { " " },
		ui.span {
			function(): string
				local h = read().home
				if h.total == 0 then
					return ""
				end
				return `−{h.deletions}`
			end,
			font = mono_font,
			weight = "$font.weight.light",
			text_size = 11,
			color = "$danger",
		},
		ui.span {
			function(): string
				local h = read().home
				return if h.total == 0 then "" else " líneas en "
			end,
		},
		ui.span {
			function(): string
				local h = read().home
				if h.total == 0 then
					return ""
				end
				local unit = if h.total == 1 then "workspace" else "workspaces"
				return `{h.total} {unit}`
			end,
			weight = 500,
			color = "$text.primary",
		},
		ui.span {
			function(): string
				local h = read().home
				return if h.total == 0 or h.drafts == 0 then "" else " · "
			end,
		},
		ui.span {
			function(): string
				local h = read().home
				if h.total == 0 or h.drafts == 0 then
					return ""
				end
				return `{h.drafts}`
			end,
			weight = 500,
			color = "$text.primary",
		},
		ui.span {
			function(): string
				local h = read().home
				if h.total == 0 or h.drafts == 0 then
					return ""
				end
				return if h.drafts == 1 then " borrador pendiente" else " borradores pendientes"
			end,
		},
	}

	local empty_sub = ui.text {
		function(): string
			if not needs_project then
				return "Restaura los workspaces ocultos o abre uno desde la paleta de comandos."
			end
			return if has_projects()
				then "La carpeta actual no es un repositorio. Elige un proyecto o abre otro."
				else "La carpeta actual no es un repositorio"
		end,
		align = "center",
		wrap = true,
		max_w = 420,
		mb = "$space.7",
		color = "$text.secondary",
		text_size = "$font.size.md",
		line_height = 20.15,
	}

	local sub = ui.show(function(): boolean
		return read().home.total > 0
	end, summary, empty_sub)

	local primary = Button {
		id = "home-continue",
		h = "$control.height",
		px = "$reviu.space.compact",
		py = 0,
		gap = "$space.3",
		shrink = 0,
		items = "center",
		justify = "center",
		border = 1,
		border_color = TRANSPARENT,
		bg = "$text.primary",
		color = "$surface.base",
		cursor = "pointer",
		hover = { opacity = 0.9 },
		active = { opacity = 0.82 },
		focus = Sidebar.RING,
		on_click = function()
			local h = peek().home
			if h ~= nil and h.next ~= nil then
				dispatch("open_workspace", h.next)
			end
		end,
		ui.text {
			function(): string
				local h = read().home
				return if h.total - h.reviewed > 0 then "Continuar revisión" else "Abrir último workspace"
			end,
			text_size = "$reviu.font.size.12",
			weight = "$font.weight.medium",
		},
		Icon.view("arrow", 13),
	}

	local open_project = Action {
		tone = "raised",
		id = "home-open-project",
		label = "Abrir proyecto…",
		text = "Abrir proyecto…",
		on_click = function()
			dispatch("open_project")
		end,
	}

	local search = Action {
		tone = "raised",
		id = "home-search",
		text = "Buscar workspace",
		on_click = function()
			dispatch("palette_open")
		end,
	}

	local show_hidden = Action {
		id = "home-show-hidden",
		tone = "ghost",
		text = function(): string
			return if read().show_hidden then "Ocultar ocultos" else "Mostrar ocultos"
		end,
		on_click = function()
			dispatch("show_hidden", not peek().show_hidden)
		end,
	}

	local cta = ui.row {
		items = "center",
		justify = "center",
		flex_wrap = true,
		gap = "$space.4",
		ui.show(function(): boolean
			return read().home.next ~= nil
		end, primary),
		open_project,
		ui.show(not needs_project, search),
		ui.show(function(): boolean
			return read().home.has_hidden
		end, show_hidden),
	}

	local hero = ui.column {
		w_full = true,
		items = "center",
		gap = 0,
		mb = "$reviu.space.9",
		ui.show(not needs_project, hero_pill),
		title,
		sub,
		cta,
	}

	local section_header = ui.row {
		w_full = true,
		items = "center",
		justify = "between",
		px = "$space.1",
		mb = "$reviu.space.compact",
		ui.text {
			"WORKSPACES",
			text_size = "$font.size.sm",
			weight = "$font.weight.semibold",
			letter_spacing = 0.66,
			color = "$text.tertiary",
		},
		ui.text {
			function(): string
				return tostring(read().home.total)
			end,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
			tabular = true,
		},
	}

	local grid = ui.grid {
		w_full = true,
		cols = 2,
		gap = "$space.5",
		ui.each(cards, function(card: Card): Node
			return card_node(card, dispatch)
		end, {
			key = function(card: Card): string
				return card.name
			end,
			display = "contents",
		}),
	}

	local section = ui.show(function(): boolean
		return read().home.total > 0
	end, ui.column {
		w_full = true,
		gap = 0,
		section_header,
		grid,
	})

	local projects_header = ui.row {
		w_full = true,
		items = "center",
		justify = "between",
		px = "$space.1",
		mb = "$reviu.space.compact",
		ui.text {
			"PROYECTOS",
			text_size = "$font.size.sm",
			weight = "$font.weight.semibold",
			letter_spacing = 0.66,
			color = "$text.tertiary",
		},
		ui.text {
			function(): string
				return tostring(#projects:get())
			end,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
			tabular = true,
		},
	}

	local projects_list = ui.each(projects, function(project: ListedProject): Node
		return project_row(project, dispatch)
	end, {
		key = function(project: ListedProject): string
			return project.root
		end,
		direction = "column",
		w_full = true,
		gap = 0,
		bg = "$surface.raised",
		border = 1,
		border_color = "$border",
		rounded = "$radius.xl",
		shadow = "$shadow.md",
		overflow = "hidden",
	})

	local projects_section = ui.show(has_projects, ui.column {
		w_full = true,
		gap = 0,
		projects_header,
		projects_list,
	})

	local hint = ui.row {
		items = "center",
		justify = "center",
		gap = "$space.6",
		mt = "$space.8",
		aria_hidden = true,
		ui.row {
			items = "center",
			justify = "center",
			h = 16,
			min_w = 16,
			px = "$space.2",
			border = 1,
			border_color = "$border.strong",
			rounded = "$radius.sm",
			bg = "$surface.raised",
			ui.text {
				if needs_project then "⌘O" else "⌘K",
				font = "$font.mono",
				weight = "$font.weight.light",
				text_size = "$font.size.xs",
				color = "$text.tertiary",
			},
		},
		ui.text {
			if needs_project then "Abrir proyecto…" else "Buscar workspace",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
		},
	}

	local content = ui.column {
		id = "home-copy",
		relative = true,
		w = "min(760px, 100%)",
		mt = "auto",
		mb = "auto",
		items = "center",
		gap = 0,
		hero,
		section,
		projects_section,
		hint,
	}

	local backdrop = ui.column {
		id = "home",
		relative = true,
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		ui.canvas {
			id = "home-backdrop",
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			pointer_events = "none",
			-- Two Retina-sized rasters evict each other from zgx's canvas cache on every hover frame.
			draw = function(c: Canvas, w: number, h: number)
				draw_glow(c, w, h)
				draw_diff(c, w, h)
			end,
		},
		ui.scroll {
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
			},
		},
	}

	return backdrop
end

return {
	view = view,
}
