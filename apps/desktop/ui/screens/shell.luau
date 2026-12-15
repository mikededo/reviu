--!strict
local Icon = require("../ds/icon")
local Home = require("./home")
local Sidebar = require("./sidebar")
local Pane = require("../code/pane")

local function app_color(name: string): string
	return ui.raw(ui.theme.get(name) :: string, `theme token {name} has no standard alias`)
end

local function app_number(name: string): number
	return ui.raw(ui.theme.get(name) :: number, `theme token {name} is not in the standard scale aliases`)
end

local BODY_SIZE = app_number("reviu.font.size.12")
local SPACE_9 = app_number("reviu.space.9")
local SPACE_10 = app_number("reviu.space.10")
-- Fits the 24 px revision box with breathing room so mounting it never changes the header height.
local HEADER_META_HEIGHT = 26

export type SidebarItem = {
	name: string,
	status: string,
	working: boolean,
	active: boolean,
	hidden: boolean,
}

export type Stats = {
	state: string,
	files: number?,
	additions: number?,
	deletions: number?,
}

export type HomeCard = {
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
	cards: { HomeCard },
}

export type HeaderModel = {
	name: string,
	repo: string,
	status: string,
	working: boolean,
	base: string,
	head: string,
	files: number,
	additions: number,
	deletions: number,
	drafts: number,
}

export type Model = {
	theme: "dark" | "light",
	route: "home" | "workspace",
	repo_state: "idle" | "loading" | "ready" | "failed",
	error: string?,
	notice: string?,
	show_hidden: boolean,
	sidebar: { SidebarItem },
	home: HomeModel,
	header: HeaderModel?,
	code: any?,
}

local TRANSPARENT = "#00000000"

local function reader(model: any): (() -> Model, () -> Model)
	if type(model) == "function" then
		local read = model :: () -> Model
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
		return function(): Model
			return state:get()
		end, function(): Model
			return state:peek()
		end
	end
	local fixed = model :: Model
	local function same(): Model
		return fixed
	end
	return same, same
end

local function primary_action(text: string, drafts: () -> number): Node
	local function badge(bg: string): Node
		return ui.row {
			ml = "$space.2",
			min_w = 18,
			h = 16,
			px = ui.raw(5, "mockup count pill inset"),
			items = "center",
			justify = "center",
			rounded = "$radius.full",
			bg = bg,
			ui.text {
				function(): string
					return tostring(drafts())
				end,
				font = "$font.mono",
				text_size = "$font.size.xs",
				tabular = true,
			},
		}
	end

	local active = ui.button {
		id = "send-feedback",
		h = "$control.height",
		px = ui.raw(10, "mockup button inset"),
		py = 0,
		gap = "$space.3",
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.md",
		border = 1,
		border_color = TRANSPARENT,
		bg = "$text.primary",
		color = "$surface.base",
		cursor = "pointer",
		hover = { opacity = 0.9 },
		active = { opacity = 0.82 },
		focus = Sidebar.RING,
		Icon.view("send", 14),
		ui.text {
			text,
			text_size = BODY_SIZE,
			weight = "$font.weight.medium",
		},
		badge("$hover"),
	}

	local idle = ui.button {
		id = "send-feedback",
		h = "$control.height",
		px = ui.raw(10, "mockup button inset"),
		py = 0,
		gap = "$space.3",
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.md",
		border = 1,
		border_color = "$border.strong",
		bg = "$surface.raised",
		color = "$text.tertiary",
		cursor = "pointer",
		hover = { opacity = 0.9 },
		active = { opacity = 0.82 },
		focus = Sidebar.RING,
		Icon.view("send", 14),
		ui.text {
			text,
			text_size = BODY_SIZE,
			weight = "$font.weight.medium",
		},
		badge("$pressed"),
	}

	return ui.show(function(): boolean
		return drafts() > 0
	end, active, idle)
end

local function header_view(read: () -> Model, peek: () -> Model, dispatch: (kind: string, value: any?) -> ()): Node
	local function display(): string
		local h = read().header
		if h == nil then
			return "new"
		end
		return Sidebar.status_key(h.status, h.working)
	end

	local function loaded(): boolean
		local h = read().header
		return h ~= nil and h.base ~= "" and h.head ~= ""
	end

	local function code_state(): string
		local code = read().code
		if code == nil or type(code.state) ~= "string" then
			return "idle"
		end
		return code.state
	end

	local title = ui.text {
		id = "workspace-title",
		function(): string
			local h = read().header
			return if h == nil then "" else h.name
		end,
		heading = 1,
		text_size = "$font.size.xl",
		weight = "$font.weight.semibold",
		letter_spacing = -0.15,
		line_height = 21,
		color = "$text.primary",
		truncate = true,
		min_w = 0,
	}

	local chip = ui.row {
		items = "center",
		gap = "$space.3",
		h = 20,
		px = "$space.4",
		shrink = 0,
		border = 1,
		border_color = "$border",
		rounded = "$radius.full",
		Sidebar.status_mark(display),
		ui.text {
			function(): string
				local label = Sidebar.STATUS_LABEL[display()]
				return if label ~= nil then label else ""
			end,
			text_size = "$font.size.sm",
			color = "$text.secondary",
		},
	}

	local mark_done = ui.button {
		id = "mark-done",
		h = "$control.height",
		px = ui.raw(10, "mockup button inset"),
		py = 0,
		gap = "$space.3",
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.md",
		border = 1,
		border_color = TRANSPARENT,
		bg = TRANSPARENT,
		color = "$text.secondary",
		cursor = "pointer",
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed", color = "$text.primary" },
		focus = Sidebar.RING,
		on_click = function()
			local h = peek().header
			if h == nil then
				return
			end
			local reviewed = Sidebar.status_key(h.status, h.working) == "done"
			dispatch("set_reviewed", { workspace = h.name, reviewed = not reviewed })
		end,
		Icon.view("check", 14),
		ui.text {
			function(): string
				return if display() == "done" then "Revisado" else "Marcar como revisado"
			end,
			text_size = BODY_SIZE,
			weight = "$font.weight.medium",
		},
	}

	local actions = ui.row {
		id = "workspace-actions",
		shrink = 0,
		items = "center",
		gap = "$space.4",
		mark_done,
		primary_action("Enviar feedback a T3", function(): number
			local h = read().header
			return if h == nil then 0 else h.drafts
		end),
	}

	local title_row = ui.row {
		id = "workspace-title-row",
		w_full = true,
		h = "$control.height",
		shrink = 0,
		items = "center",
		gap = "$space.6",
		ui.row {
			grow = 1,
			shrink = 1,
			min_w = 0,
			items = "center",
			gap = ui.raw(10, "mockup header title gap"),
			title,
			chip,
		},
		actions,
	}

	local repo_item = ui.row {
		shrink = 0,
		items = "center",
		gap = ui.raw(5, "mockup meta icon gap"),
		color = "$text.tertiary",
		Icon.view("folder", 12),
		ui.text {
			function(): string
				local h = read().header
				return if h == nil then "" else h.repo
			end,
			literal = true,
			text_size = BODY_SIZE,
			color = "$text.secondary",
		},
	}

	local branch_item = ui.row {
		shrink = 1,
		min_w = 0,
		items = "center",
		gap = ui.raw(5, "mockup meta icon gap"),
		color = "$text.tertiary",
		Icon.view("branch", 12),
		ui.text {
			function(): string
				local h = read().header
				return if h == nil then "" else h.name
			end,
			literal = true,
			font = "$font.mono",
			text_size = "$font.size.sm",
			color = "$text.secondary",
			truncate = true,
			min_w = 0,
		},
	}

	local range = ui.show(loaded, ui.row {
		id = "workspace-range",
		shrink = 0,
		px = ui.raw(3, "mockup revision box inset"),
		py = ui.raw(3, "mockup revision box inset"),
		bg = "$background",
		border = 1,
		border_color = "$border",
		rounded = "$radius.md",
		ui.text {
			function(): string
				local h = read().header
				if h == nil or h.base == "" or h.head == "" then
					return ""
				end
				return `{h.base} → {h.head}`
			end,
			text_size = BODY_SIZE,
			color = "$text.secondary",
		},
	})

	local files_count = ui.text {
		id = "workspace-files",
		function(): string
			local h = read().header
			if h == nil then
				return ""
			end
			if h.base == "" or h.head == "" then
				return if code_state() == "failed" then "Sin datos" else "Cargando…"
			end
			local unit = if h.files == 1 then "archivo" else "archivos"
			return `{h.files} {unit}`
		end,
		text_size = BODY_SIZE,
		color = "$text.secondary",
	}

	local counts = ui.rich {
		id = "workspace-counts",
		invisible = function(): boolean
			return not loaded()
		end,
		min_w = ui.raw(56, "reserves the add and delete counts so the meta row does not move while loading"),
		font = "$font.mono",
		text_size = "$font.size.sm",
		ui.span {
			function(): string
				local h = read().header
				return `+{if h == nil then 0 else h.additions}`
			end,
			color = "$success",
		},
		ui.span { " " },
		ui.span {
			function(): string
				local h = read().header
				return `−{if h == nil then 0 else h.deletions}`
			end,
			color = "$danger",
		},
	}

	local blocks = function(): number
		local h = read().header
		if h == nil then
			return 0
		end
		local total = h.additions + h.deletions
		if total <= 0 then
			return 0
		end
		return math.floor(5 * h.additions / total + 0.5)
	end

	local ratio_cells: { Node } = {}
	for i = 1, 5 do
		local index = i
		table.insert(
			ratio_cells,
			ui.div {
				w = 6,
				h = 6,
				shrink = 0,
				rounded = ui.raw(1, "mockup ratio blocks are 6-point squares rounded 1"),
				opacity = 0.85,
				bg = function(): string
					return if index <= blocks() then "$success" else "$danger"
				end,
			}
		)
	end

	local ratio = ui.row {
		id = "workspace-ratio",
		invisible = function(): boolean
			return not loaded()
		end,
		shrink = 0,
		items = "center",
		gap = ui.raw(1.5, "mockup ratio cell gap"),
		ratio_cells,
	}

	local meta = ui.row {
		id = "workspace-meta",
		w_full = true,
		h = HEADER_META_HEIGHT,
		shrink = 0,
		items = "center",
		gap = "$space.5",
		min_w = 0,
		overflow = "hidden",
		repo_item,
		ui.div { w = 1, h = 12, shrink = 0, bg = "$border.strong" },
		branch_item,
		range,
		ui.div { grow = 1, min_w = 0 },
		files_count,
		counts,
		ratio,
	}

	return ui.column {
		id = "workspace-header",
		w_full = true,
		shrink = 0,
		gap = "$space.3",
		px = "$space.6",
		pt = ui.raw(11, "mockup header top inset"),
		pb = ui.raw(9, "mockup header bottom inset"),
		title_row,
		meta,
	}
end

local function workspace_view(read: () -> Model, peek: () -> Model, dispatch: (kind: string, value: any?) -> ()): Node
	local function read_code(): any
		return read().code
	end

	return ui.column {
		id = "workspace",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		gap = 0,
		header_view(read, peek, dispatch),
		Pane.view(read_code, dispatch),
	}
end

local function loading_view(): Node
	return ui.column {
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "center",
		justify = "center",
		ui.text {
			"Cargando…",
			text_size = "$font.size.md",
			color = "$text.tertiary",
		},
	}
end

local function error_view(read: () -> Model, dispatch: (kind: string, value: any?) -> ()): Node
	local retry = ui.button {
		id = "repo-retry",
		h = "$control.height",
		px = ui.raw(10, "mockup button inset"),
		py = 0,
		gap = "$space.3",
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.md",
		border = 1,
		border_color = "$border.strong",
		bg = "$surface.raised",
		color = "$text.primary",
		cursor = "pointer",
		hover = { bg = "$pressed" },
		active = { bg = "$selection.item" },
		focus = Sidebar.RING,
		on_click = function()
			dispatch("reload")
		end,
		ui.text {
			"Reintentar",
			text_size = BODY_SIZE,
			weight = "$font.weight.medium",
		},
	}

	local detail = ui.show(function(): boolean
		local e = read().error
		return e ~= nil and e ~= ""
	end, ui.text {
		function(): string
			local e = read().error
			return if e == nil then "" else e
		end,
		literal = true,
		wrap = true,
		max_w = 520,
		text_size = "$font.size.md",
		color = "$text.secondary",
	})

	return ui.column {
		id = "repo-error",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "start",
		gap = "$space.4",
		px = SPACE_9,
		pt = SPACE_10,
		ui.text {
			"No se pudo abrir el repositorio",
			heading = 2,
			text_size = "$font.size.xl",
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
		detail,
		retry,
	}
end

local function view(model: any, dispatch: (kind: string, value: any?) -> ()): Node
	local read, peek = reader(model)

	local failed = function(): boolean
		return read().repo_state == "failed"
	end
	local ready = function(): boolean
		return read().repo_state == "ready"
	end
	local workspace = function(): boolean
		return read().route == "workspace"
	end

	local notice = ui.show(function(): boolean
		local n = read().notice
		return n ~= nil and n ~= ""
	end, ui.row {
		absolute = true,
		left = 0,
		right = 0,
		bottom = 22,
		justify = "center",
		pointer_events = "none",
		ui.row {
			pointer_events = "auto",
			items = "center",
			gap = "$space.4",
			px = "$space.5",
			py = ui.raw(7, "mockup toast inset"),
			border = 1,
			border_color = "$border.strong",
			rounded = "$radius.lg",
			bg = "$surface.raised",
			shadow = "$shadow.lg",
			live = "polite",
			role = "status",
			ui.text {
				function(): string
					local n = read().notice
					return if n == nil then "" else n
				end,
				literal = true,
				wrap = true,
				max_w = 420,
				text_size = BODY_SIZE,
				color = "$text.primary",
			},
			ui.button {
				w = 20,
				h = 20,
				p = 0,
				gap = 0,
				shrink = 0,
				items = "center",
				justify = "center",
				rounded = "$radius.md",
				bg = TRANSPARENT,
				color = "$text.tertiary",
				cursor = "pointer",
				hover = { bg = "$hover", color = "$text.primary" },
				active = { bg = "$pressed", color = "$text.primary" },
				focus = Sidebar.RING,
				on_click = function()
					dispatch("dismiss_notice")
				end,
				Icon.view("x", 12),
			},
		},
	})

	return ui.overlay {
		id = "reviu",
		w_full = true,
		h_full = true,
		bg = function(): string
			return app_color("reviu.sidebar")
		end,
		color = "$text.primary",
		font = "$font.sans",
		text_size = "$font.size.md",
		ui.row {
			w_full = true,
			h_full = true,
			items = "stretch",
			pt = 0,
			pl = 0,
			pr = "$space.4",
			pb = "$space.4",
			gap = 0,
			Sidebar.view(model, dispatch),
			ui.column {
				grow = 1,
				shrink = 1,
				min_w = 0,
				min_h = 0,
				h_full = true,
				pt = "$space.4",
				gap = 0,
				ui.column {
					id = "main-panel",
					w_full = true,
					grow = 1,
					shrink = 1,
					basis = 0,
					min_h = 0,
					bg = "$surface.base",
					border = 1,
					border_color = "$border",
					rounded = "$radius.xl",
					overflow = "hidden",
					shadow = ui.raw({
						{ x = 0, y = 1, blur = 2, spread = 0, color = "#00000012" },
						{ x = 0, y = 8, blur = 24, spread = -12, color = "#00000026" },
					}, "mockup rounded panel shadow has no token in ds/theme.luau"),
					ui.show(failed, function(): Node
						return error_view(read, dispatch)
					end, function(): Node
						return ui.show(ready, function(): Node
							return ui.show(workspace, function(): Node
								return workspace_view(read, peek, dispatch)
							end, function(): Node
								return Home.view(model, dispatch)
							end)
						end, function(): Node
							return loading_view()
						end)
					end),
				},
			},
		},
		notice,
	}
end

return {
	view = view,
}
