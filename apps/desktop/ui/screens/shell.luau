--!strict
local Metrics = require("../ds/metrics")
local Button = require("../ds/button")
local Action = require("../ds/action")
local IconAction = require("../ds/icon_action")
local Icon = require("../ds/icon")
local Home = require("./home")
local StatusCircle = require("../ds/status_circle")
local Sidebar = require("./sidebar")
local Stack = require("./stack")
local progress = require("../ds/progress")
local fade_in = require("../ds/fade_in")
local Guide = require("./guide")
local RequestStatus = require("../guide/request_status")
local Pane = require("../code/pane")
local FilesPane = require("../files/pane")
local Comments = require("../code/comments")

-- 26 holds the icon-only layout switch and centres the 22 px revision box; fixed
-- so loading or error labels never change the header height.
local HEADER_LINE = 40
-- In a narrower window the title needs the room: settings and the palette still wrap.
local WRAP_MIN_W = 900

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
	can_review: boolean,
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
	comparison: { loading: boolean, stack: Stack.Model? }?,
	theme: "dark" | "light",
	route: "home" | "workspace",
	tab: string?,
	repo_state: "idle" | "loading" | "ready" | "failed",
	needs_project: boolean,
	error: string?,
	notice: string?,
	show_hidden: boolean,
	sidebar: { SidebarItem },
	home: HomeModel,
	header: HeaderModel?,
	code: any?,
	files: any?,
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

local function current_tab(read: () -> Model): string
	local tab = read().tab
	if tab == "guide" then
		return "guide"
	elseif tab == "files" then
		return "files"
	end
	return "code"
end

local function current_layout(read: () -> Model): string
	local code = read().code
	if type(code) == "table" and code.layout == "split" then
		return "split"
	end
	return "unified"
end

local function draft_count(read: () -> Model): number
	local snapshot = read()
	local code = snapshot.code
	if type(code) == "table" and type(code.drafts) == "table" then
		return Comments.count(code)
	end
	local h = snapshot.header
	if h ~= nil and type(h.drafts) == "number" then
		return math.max(0, math.floor(h.drafts))
	end
	return 0
end

local function draft_label(n: number): string
	if n == 1 then
		return "Comentarios, 1 borrador"
	end
	return `Comentarios, {n} borradores`
end

type TabProps = {
	id: string,
	label: string,
	icon: Icon.Name,
	value: "code" | "guide" | "files",
	active: () -> boolean,
	dispatch: (kind: string, value: any?) -> (),
	empty_dot: boolean,
}

local TabButton = ui.component(function(props: TabProps): Node
	local active = props.active
	local hovered = ui.use_state(false)
	local function ink(): string
		if active() then
			return "$reviu.primary.text"
		end
		return if hovered:get() then "$text.primary" else "$text.secondary"
	end
	-- A native button darkens under the pointer, which hides the filled pill.
	return ui.row {
		id = props.id,
		h = ui.raw(26, "view pill inside the 36 pt bar"),
		pl = "$space.3",
		pr = "$reviu.space.compact",
		py = 0,
		gap = "$space.2",
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.full",
		bg = function(): string
			if active() then
				return if hovered:get() then "$reviu.primary.hover" else "$reviu.primary.bg"
			end
			return if hovered:get() then "$hover" else TRANSPARENT
		end,
		color = ink,
		cursor = "pointer",
		focus = Sidebar.RING,
		role = "tab",
		selected = active,
		label = props.label,
		description = if props.empty_dot then "Sin guía" else nil,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		focusable = true,
		active = { opacity = 0.85 },
		on_click = function()
			props.dispatch("set_tab", props.value)
		end,
		on_key = function(e: KeyEvent): boolean
			if e.key == "Enter" or e.key == " " then
				props.dispatch("set_tab", props.value)
				return true
			end
			return false
		end,
		Icon.view(props.icon, 14),
		ui.text {
			props.label,
			text_size = "$font.size.md",
			weight = "$font.weight.medium",
			color = ink,
		},
		ui.show(props.empty_dot, ui.div {
			id = "tab-guide-dot",
			w = 6,
			h = 6,
			shrink = 0,
			rounded = "$radius.full",
			border = 1.5,
			border_color = ink,
			bg = TRANSPARENT,
			aria_hidden = true,
		}),
	}
end)

local function tab_button(
	id: string,
	label: string,
	icon_name: Icon.Name,
	value: "code" | "guide" | "files",
	active: () -> boolean,
	dispatch: (kind: string, value: any?) -> (),
	empty_dot: boolean
): Node
	return TabButton {
		id = id,
		label = label,
		icon = icon_name,
		value = value,
		active = active,
		dispatch = dispatch,
		empty_dot = empty_dot,
	}
end

local Fading = ui.component(function(props: { from: number, grow: boolean, build: () -> Node }): Node
	return ui.row {
		w_full = not props.grow,
		grow = if props.grow then 1 else nil,
		basis = if props.grow then 0 else nil,
		min_w = 0,
		shrink = if props.grow then 1 else 0,
		items = "center",
		opacity = fade_in(props.from),
		props.build(),
	}
end)

local function workspace_tabs(
	read: () -> Model,
	dispatch: (kind: string, value: any?) -> (),
	trailing: Node?
): Node
	return ui.row {
		id = "workspace-tabs",
		w_full = true,
		h = "$reviu.size.bar",
		shrink = 0,
		items = "stretch",
		gap = 0,
		pl = "$space.2",
		bg = "$surface.base",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$border",
		ui.row {
			role = "tablist",
			label = "Vistas",
			shrink = 0,
			items = "center",
			gap = "$space.1",
			tab_button("tab-code", "Cambios", "git-branch", "code", function(): boolean
				return current_tab(read) == "code"
			end, dispatch, false),
			tab_button("tab-guide", "Guía", "guide", "guide", function(): boolean
				return current_tab(read) == "guide"
			end, dispatch, true),
			tab_button("tab-files", "Código", "code", "files", function(): boolean
				return current_tab(read) == "files"
			end, dispatch, false),
		},
		trailing,
	}
end

local function view_button(
	id: string,
	label: string,
	icon_name: Icon.Name,
	active: () -> boolean,
	on_click: () -> ()
): Node
	return Button {
		id = id,
		w = 20,
		h = 20,
		p = 0,
		gap = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		border = 1,
		border_color = function(): string
			return if active() then "$border.strong" else TRANSPARENT
		end,
		bg = function(): string
			return if active() then "$surface.raised" else TRANSPARENT
		end,
		color = function(): string
			return if active() then "$text.primary" else "$text.tertiary"
		end,
		cursor = "pointer",
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed", color = "$text.primary" },
		focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
		pressed = active,
		label = label,
		tooltip = label,
		on_click = on_click,
		Icon.view(icon_name, 12),
	}
end

local function layout_control(read: () -> Model, dispatch: (kind: string, value: any?) -> ()): Node
	local function layout_button(id: string, label: string, value: "unified" | "split"): Node
		return view_button(id, label, value, function(): boolean
			return current_layout(read) == value
		end, function()
			dispatch("set_layout", value)
		end)
	end
	local function wrap(): boolean
		local code = read().code
		return code == nil or code.wrap ~= false
	end
	return ui.row {
		id = "workspace-layout",
		items = "center",
		gap = "$space.1",
		p = "$space.1",
		border = 1,
		border_color = "$border",
		rounded = "$radius.full",
		bg = "$surface.sunken",
		shrink = 0,
		selectable = false,
		role = "group",
		label = "Vista",
		layout_button("view-unified", "Unificado", "unified"),
		layout_button("view-split", "Dividido", "split"),
		ui.show(function(): boolean
			return ui.window.size:get().width > WRAP_MIN_W
		end, function(): Node
			return ui.row {
				items = "center",
				gap = "$space.1",
				ui.div { w = 1, h = 12, shrink = 0, bg = "$border" },
				view_button("view-wrap", "Ajustar las líneas largas", "wrap", wrap, function()
					dispatch("set_wrap_code", not wrap())
				end),
			}
		end),
	}
end

local function loaded(read: () -> Model): boolean
	local h = read().header
	return h ~= nil and h.base ~= "" and h.head ~= ""
end

local function files_label(read: () -> Model): string
	local model = read()
	local h = model.header
	if h == nil then
		return ""
	end
	if not loaded(read) then
		return if model.code and model.code.state == "failed" then "Sin datos" else "Cargando…"
	end
	local unit = if h.files == 1 then "archivo" else "archivos"
	return `{h.files} {unit}`
end

local function header_view(
	read: () -> Model,
	peek: () -> Model,
	dispatch: (kind: string, value: any?) -> (),
	in_titlebar: boolean
): Node
	local function display(): StatusCircle.Status
		local h = read().header
		if h == nil then
			return "new"
		end
		return Sidebar.status_key(h.status, h.working)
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
		id = "workspace-status",
		items = "center",
		gap = "$space.3",
		h = 20,
		px = "$space.4",
		shrink = 0,
		border = 1,
		border_color = "$border",
		rounded = "$radius.full",
		StatusCircle.view(display, 12),
		ui.text {
			function(): string
				local label = Sidebar.STATUS_LABEL[display()]
				return if label ~= nil then label else ""
			end,
			text_size = "$font.size.sm",
			color = "$text.secondary",
		},
	}

	local mark_done = Button {
		id = "mark-done",
		disabled = function(): boolean
			local h = read().header
			return h == nil or not h.can_review
		end,
		h = "$control.height",
		px = "$reviu.space.compact",
		py = 0,
		gap = "$space.3",
		shrink = 0,
		items = "center",
		justify = "center",
		border = 1,
		border_color = TRANSPARENT,
		bg = TRANSPARENT,
		color = "$text.secondary",
		cursor = "pointer",
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed", color = "$text.primary" },
		focus = Sidebar.RING,
		on_click = function()
			dispatch("toggle_displayed_review")
		end,
		Icon.view("check", 14),
		ui.text {
			function(): string
				return if display() == "done" then "Revisado" else "Marcar como revisado"
			end,
			text_size = "$reviu.font.size.12",
			weight = "$font.weight.medium",
			color = "$text.secondary",
		},
	}

	local function comments_ink(): string
		return if Comments.is_list_open() then "$reviu.mine.text" else "$text.secondary"
	end

	local comments_toggle = Button {
		id = "comments-toggle",
		label = function(): string
			return draft_label(draft_count(read))
		end,
		h = "$control.height",
		px = "$reviu.space.compact",
		py = 0,
		gap = "$space.3",
		shrink = 0,
		items = "center",
		justify = "center",
		border = 1,
		border_color = function(): string
			return if Comments.is_list_open() then "$reviu.mine.line" else TRANSPARENT
		end,
		bg = function(): string
			return if Comments.is_list_open() then "$reviu.mine.bg" else TRANSPARENT
		end,
		color = function(): string
			return if Comments.is_list_open() then "$reviu.mine.text" else "$text.secondary"
		end,
		cursor = "pointer",
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed", color = "$text.primary" },
		focus = Sidebar.RING,
		pressed = function(): boolean
			return Comments.is_list_open()
		end,
		expanded = function(): boolean
			return Comments.is_list_open()
		end,
		on_click = function()
			Comments.toggle_list(dispatch)
		end,
		Icon.view("chat-circle", 14),
		ui.text {
			id = "comments-toggle-count",
			function(): string
				return tostring(draft_count(read))
			end,
			shrink = 0,
			min_w = ui.raw(7, "reserves the draft count width so the header action row stays aligned"),
			text_size = "$reviu.font.size.12",
			weight = "$font.weight.medium",
			color = comments_ink,
		},
	}

	local actions = ui.row {
		id = "workspace-actions",
		shrink = 0,
		items = "center",
		gap = "$space.1",
		mark_done,
		comments_toggle,
	}

	local range = ui.show(function(): boolean
		return loaded(read)
	end, Button {
		id = "workspace-range",
		tooltip = "Comparar revisiones",
		label = "Comparar revisiones",
		on_click = function()
			dispatch("list_revisions")
		end,
		h = 22,
		cursor = "pointer",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = { outline = 2, outline_color = "$focus.ring", outline_offset = 1 },
		shrink = 0,
		px = "$space.4",
		py = 0,
		items = "center",
		justify = "center",
		bg = "$background",
		border = 1,
		border_color = "$border",
		ui.text {
			function(): string
				local h = read().header
				if h == nil or h.base == "" or h.head == "" then
					return ""
				end
				local choice = read().comparison
				local arrow = if choice and choice.loading then "…" else "→"
				return `{h.base} {arrow} {h.head}`
			end,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.xs",
			line_height = 14,
			color = "$text.secondary",
		},
	})

	local files_count = ui.text {
		id = "workspace-files",
		function(): string
			return files_label(read)
		end,
		shrink = 0,
		text_size = "$reviu.font.size.12",
		color = "$text.secondary",
	}

	local title_row = ui.row {
		id = "workspace-title-row",
		w_full = not in_titlebar,
		grow = if in_titlebar then 1 else nil,
		basis = if in_titlebar then 0 else nil,
		h = HEADER_LINE,
		shrink = if in_titlebar then 1 else 0,
		items = "center",
		gap = "$space.4",
		pl = if in_titlebar then 0 else "$reviu.size.contentInset",
		pr = if in_titlebar then 0 else "$space.6",
		min_w = 0,
		ui.row {
			shrink = 1,
			min_w = 0,
			items = "center",
			gap = "$space.4",
			title,
			chip,
		},
		ui.show(function(): boolean
			return not loaded(read)
		end, files_count),
		range,
		Stack.view(function(): Stack.Model?
			local data = read().comparison
			return if data then data.stack else nil
		end, dispatch),
		ui.div { grow = 1, min_w = 0 },
		layout_control(read, dispatch),
		actions,
	}

	if in_titlebar then
		return title_row
	end
	return ui.column {
		id = "workspace-header",
		w_full = true,
		shrink = 0,
		gap = 0,
		border_sides = { 0, 0, 1, 0 },
		border_color = "$border",
		title_row,
	}
end

local function workspace_view(
	read: () -> Model,
	peek: () -> Model,
	dispatch: (kind: string, value: any?) -> (),
	header_in_titlebar: () -> boolean,
	header_returns: () -> number
): Node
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
		ui.show(function(): boolean
			return not header_in_titlebar()
		end, function(): Node
			return Fading {
				from = header_returns(),
				grow = false,
				build = function(): Node
					return header_view(read, peek, dispatch, false)
				end,
			}
		end),
		ui.row {
			id = "workspace-body",
			relative = true,
			w_full = true,
			grow = 1,
			basis = 0,
			min_h = 0,
			items = "stretch",
			gap = 0,
			ui.column {
				id = "workspace-content",
				relative = true,
				grow = 1,
				shrink = 1,
				basis = 0,
				min_w = 0,
				min_h = 0,
				gap = 0,
				ui.switch(function(): string
					return current_tab(read)
				end, {
					guide = function(): Node
						return ui.column {
							w_full = true,
							h_full = true,
							grow = 1,
							basis = 0,
							min_h = 0,
							workspace_tabs(read, dispatch, RequestStatus.bar(read, dispatch)),
							Guide.view(read, dispatch),
						}
					end,
					code = function(): Node
						return Pane.view(read_code, dispatch, function(): Node
							return workspace_tabs(read, dispatch)
						end)
					end,
					files = function(): Node
						return FilesPane.view(read, dispatch, function(): Node
							return workspace_tabs(read, dispatch)
						end)
					end,
				}),
			},
			Comments.panel(read_code, dispatch),
			Comments.composer(read_code, dispatch, function(): boolean
				return current_tab(read) == "code"
			end),
		},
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

-- Sonner's width: short notices keep one size instead of hugging their text.
local TOAST_MIN_WIDTH = 356
local DISMISS_SIZE = 20

local function notice_text(read: () -> Model, project_error: any): string
	if project_error ~= nil then
		local own = project_error:get()
		if type(own) == "string" and own ~= "" then
			return own
		end
	end
	local n = read().notice
	if type(n) ~= "string" or n == "" then
		return ""
	end
	if read().needs_project and n == "No se pudo abrir el repositorio" then
		return ""
	end
	return n
end

local function error_view(read: () -> Model, dispatch: (kind: string, value: any?) -> ()): Node
	local retry = Action {
		tone = "raised",
		id = "repo-retry",
		text = "Reintentar",
		on_click = function()
			dispatch("reload")
		end,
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
		px = "$reviu.space.9",
		pt = "$reviu.space.10",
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

type ShellProps = {
	model: any,
	dispatch: (kind: string, value: any?) -> (),
	project_error: any?,
}

local Shell = ui.component(function(props: ShellProps): Node
	local model = props.model
	local dispatch = props.dispatch
	local project_error = props.project_error
	local read, peek = reader(model)
	local collapsed = ui.use_state(false)
	local collapse = ui.use_state(0)
	-- The header fades back in only after a fold: a workspace that opens shows it at once.
	local folded_once = false
	progress(collapse, function(): boolean
		return collapsed:get()
	end)

	local failed = function(): boolean
		return read().repo_state == "failed"
	end
	local non_repo = function(): boolean
		return read().needs_project
	end
	local ready = function(): boolean
		return read().repo_state == "ready"
	end
	local workspace = function(): boolean
		return read().route == "workspace"
	end

	local notice = ui.show(function(): boolean
		return notice_text(read, project_error) ~= ""
	end, ui.row {
		-- Bottom right, as far from the panel's right edge as from its bottom:
		-- the panel's 8 pt inset plus 12 pt inside it, on both sides.
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		pr = "$space.7",
		pb = "$space.7",
		justify = "end",
		items = "end",
		pointer_events = "none",
		ui.row {
			id = "notice-toast",
			pointer_events = "auto",
			min_w = TOAST_MIN_WIDTH,
			items = "start",
			gap = "$space.6",
			px = "$space.5",
			py = "$space.4",
			border = 1,
			border_color = "$border.strong",
			rounded = "$radius.lg",
			bg = "$surface.raised",
			shadow = "$shadow.lg",
			live = "polite",
			role = "status",
			ui.text {
				function(): string
					return notice_text(read, project_error)
				end,
				literal = true,
				wrap = true,
				grow = 1,
				max_w = 420,
				-- A line as tall as the dismiss button keeps it on the first line.
				line_height = DISMISS_SIZE,
				text_size = "$reviu.font.size.12",
				color = "$text.primary",
			},
			IconAction {
				id = "notice-dismiss",
				label = "Cerrar aviso",
				size = DISMISS_SIZE,
				icon = Icon.view("x", 12),
				on_click = function()
					local own = if project_error ~= nil then project_error:peek() else ""
					if type(own) == "string" and own ~= "" then
						dispatch("dismiss_project_error")
					else
						dispatch("dismiss_notice")
					end
				end,
			},
		},
	})

	return ui.overlay {
		id = "reviu",
		w_full = true,
		h_full = true,
		bg = "$reviu.sidebar",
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
			Sidebar.view(model, dispatch, {
				collapse = collapse,
				on_collapse = function()
					folded_once = true
					collapsed:set(true)
				end,
			}),
			ui.column {
				grow = 1,
				shrink = 1,
				min_w = 0,
				min_h = 0,
				h_full = true,
				gap = 0,
				ui.show(function(): boolean
					return collapse:get() > 0 or collapsed:get()
				end, Sidebar.collapsed_titlebar(collapse, function(): boolean?
					if ready() and workspace() then
						return collapsed:get()
					end
					return nil
				end, function()
					collapsed:set(false)
				end, ui.show(function(): boolean
					return collapsed:get() and ready() and workspace()
				end, function(): Node
					return Fading {
						from = 0,
						grow = true,
						build = function(): Node
							return header_view(read, peek, dispatch, true)
						end,
					}
				end))),
				ui.column {
					w_full = true,
					grow = 1,
					basis = 0,
					min_h = 0,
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
						ui.show(failed, function(): Node
							return ui.show(non_repo, function(): Node
								return Home.view(model, dispatch, true)
							end, function(): Node
								return error_view(read, dispatch)
							end)
						end, function(): Node
							return ui.show(ready, function(): Node
								return ui.show(workspace, function(): Node
									return workspace_view(read, peek, dispatch, function(): boolean
										return collapsed:get()
									end, function(): number
										return if folded_once then 0 else 1
									end)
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
		},
		notice,
	}
end)

local function view(model: any, dispatch: (kind: string, value: any?) -> (), project_error: any?): Node
	return Shell { model = model, dispatch = dispatch, project_error = project_error }
end

return {
	view = view,
}
