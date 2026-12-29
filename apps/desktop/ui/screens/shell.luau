--!strict
local Metrics = require("../ds/metrics")
local Button = require("../ds/button")
local Action = require("../ds/action")
local IconAction = require("../ds/icon_action")
local Icon = require("../ds/icon")
local Segmented = require("../ds/segmented")
local Home = require("./home")
local StatusCircle = require("../ds/status_circle")
local Sidebar = require("./sidebar")
local Stack = require("./stack")
local progress = require("../ds/progress")
local Width = require("../ds/width")
local Guide = require("./guide")
local RequestStatus = require("../guide/request_status")
local Pane = require("../code/pane")
local Diff = require("../code/diff")
local FilesPane = require("../files/pane")
local Comments = require("../code/comments")
local Tooltip = require("../ds/tooltip")

-- 28 holds the header's controls and centres the 22 px revision box; fixed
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
	base_id: string,
	head_id: string,
	files: number,
	additions: number,
	deletions: number,
	drafts: number,
}

export type Model = {
	comparison: { loading: boolean, stack: Stack.Model?, shown_since_label: string? }?,
	pull_request: { button: { label: string, accessible: string, merged: boolean }? }?,
	theme: "dark" | "light",
	route: "home" | "workspace",
	tab: string?,
	repo_state: "idle" | "loading" | "ready" | "failed",
	needs_project: boolean,
	error: string?,
	notice: string?,
	draft_undo: number?,
	show_hidden: boolean,
	sidebar_width: number?,
	files_width: number?,
	sidebar: { SidebarItem },
	home: HomeModel,
	header: HeaderModel?,
	code: any?,
	review_footer: Pane.Footer?,
	projects: { { root: string, active: boolean } }?,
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
	tab_id: string,
	label: string,
	value: "code" | "guide" | "files",
	active: () -> boolean,
	dispatch: (kind: string, value: any?) -> (),
}

local TabButton = ui.component(function(props: TabProps): Node
	local active = props.active
	local hovered = ui.use_state(false)
	local function ink(): string
		return if active() then "$reviu.primary.text" else "$text.secondary"
	end
	-- A native button darkens under the pointer, which hides the filled pill.
	return ui.row {
		id = props.tab_id,
		h = Metrics.view_pill(),
		px = "$reviu.space.compact",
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
		ui.text {
			props.label,
			text_size = "$font.size.md",
			weight = "$font.weight.regular",
			color = ink,
		},
	}
end)

local function tab_button(
	id: string,
	label: string,
	value: "code" | "guide" | "files",
	active: () -> boolean,
	dispatch: (kind: string, value: any?) -> ()
): Node
	return TabButton {
		tab_id = id,
		label = label,
		value = value,
		active = active,
		dispatch = dispatch,
	}
end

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
		pl = function(): number return Metrics.view_pill_inset() end,
		bg = "$surface.base",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$border",
		ui.row {
			role = "tablist",
			label = "Vistas",
			shrink = 0,
			items = "center",
			gap = "$space.1",
			tab_button("tab-code", "Cambios", "code", function(): boolean
				return current_tab(read) == "code"
			end, dispatch),
			tab_button("tab-guide", "Guía", "guide", function(): boolean
				return current_tab(read) == "guide"
			end, dispatch),
			tab_button("tab-files", "Código", "files", function(): boolean
				return current_tab(read) == "files"
			end, dispatch),
		},
		trailing,
	}
end

local function layout_control(read: () -> Model, dispatch: (kind: string, value: any?) -> ()): Node
	local function wrap(): boolean
		local code = read().code
		return code == nil or code.wrap ~= false
	end
	return Segmented.view {
		id = "workspace-layout",
		label = "Vista",
		value = function(): string
			return current_layout(read)
		end,
		options = {
			{ id = "view-unified", label = "Unificado", value = "unified", icon = "unified" },
			{ id = "view-split", label = "Dividido", value = "split", icon = "split" },
		},
		on_change = function(value: string)
			dispatch("set_layout", value)
		end,
		extra = ui.show(function(): boolean
			return ui.window.size:get().width > WRAP_MIN_W
		end, function(): Node
			return ui.row {
				items = "center",
				gap = "$space.1",
				Segmented.divider(),
				Segmented.toggle {
					id = "view-wrap",
					label = "Ajustar las líneas largas",
					icon = "wrap",
					on = wrap,
					on_toggle = function()
						dispatch("set_wrap_code", not wrap())
					end,
				},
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
	dispatch: (kind: string, value: any?) -> ()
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
		-- The circle sits concentric with the pill's round end: as far from its side as from
		-- its top and bottom.
		pl = ui.raw(3, "(20 pt pill - 2 pt border - 12 pt circle) / 2"),
		pr = "$space.4",
		shrink = 0,
		border = 1,
		border_color = function(): string
			return if display() == "changed" then "$reviu.warn.line" else "$border"
		end,
		bg = function(): string
			return if display() == "changed" then "$reviu.warn.bg" else TRANSPARENT
		end,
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
		label = function(): string
			return if display() == "done" then "Revisada" else "Marcar la tarea como revisada"
		end,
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
				return if display() == "done" then "Revisada" else "Marcar como revisada"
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
		disabled = function(): boolean
			local code = read().code
			return code ~= nil and code.state == "preview"
		end,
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

	local function comparison_label(): string
		local choice = read().comparison
		return if choice and choice.shown_since_label then choice.shown_since_label else "Comparar revisiones"
	end
	local function range_tooltip(): string
		local h = read().header
		if h == nil or h.base_id == "" or h.head_id == "" then
			return comparison_label()
		end
		local choice = read().comparison
		local arrow = if choice and choice.loading then "…" else "→"
		return `{comparison_label()} · {h.base_id} {arrow} {h.head_id}`
	end
	local range = ui.show(function(): boolean
		return loaded(read)
	end, Button {
		id = "workspace-range",
		tooltip = Tooltip.view(range_tooltip),
		label = comparison_label,
		on_click = function()
			dispatch("list_revisions")
		end,
		h = 22,
		cursor = "pointer",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = { outline = 2, outline_color = "$focus.ring", outline_offset = 1 },
		shrink = 1,
		min_w = 0,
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
			shrink = 1,
			min_w = 0,
			truncate = true,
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

	return ui.row {
		id = "workspace-title-row",
		grow = 1,
		basis = 0,
		h = HEADER_LINE,
		shrink = 1,
		items = "center",
		gap = "$space.4",
		-- Inside the row, as in a panel: the actions may use it before they clip.
		pr = "$space.5",
		min_w = 0,
		ui.row {
			shrink = 1,
			min_w = 0,
			items = "center",
			gap = "$space.4",
			title,
			ui.show(function(): boolean
				return display() ~= "new"
			end, chip),
		},
		ui.show(function(): boolean
			return not loaded(read)
		end, files_count),
		range,
		Stack.view(function(): Stack.Model?
			local data = read().comparison
			return if data then data.stack else nil
		end, dispatch),
		ui.show(function(): boolean
			local p = read().pull_request
			return p ~= nil and p.button ~= nil
		end, Button {
			id = "workspace-pr",
			label = function(): string
				local p = read().pull_request
				return if p ~= nil and p.button ~= nil then p.button.accessible else ""
			end,
			on_click = function()
				dispatch("open_pull_request")
			end,
			h = 22,
			cursor = "pointer",
			hover = { bg = "$hover" },
			active = { bg = "$pressed" },
			focus = { outline = 2, outline_color = "$focus.ring", outline_offset = 1 },
			shrink = 0,
			px = "$space.4",
			py = 0,
			gap = "$space.2",
			items = "center",
			justify = "center",
			bg = "$background",
			border = 1,
			border_color = "$border",
			ui.show(function(): boolean
				local p = read().pull_request
				return p ~= nil and p.button ~= nil and p.button.merged
			end, function(): Node
				return Icon.view("git-merge", 12, "$success")
			end, function(): Node
				return Icon.view("git-pull-request", 12, "$text.secondary")
			end),
			ui.text {
				function(): string
					local p = read().pull_request
					return if p ~= nil and p.button ~= nil then p.button.label else ""
				end,
				literal = true,
				shrink = 0,
				font = "$font.mono",
				weight = "$font.weight.light",
				text_size = "$font.size.xs",
				line_height = 14,
				color = "$text.secondary",
			},
		}),
		ui.div { grow = 1, min_w = 0 },
		layout_control(read, dispatch),
		actions,
	}
end

local function workspace_view(
	read: () -> Model,
	peek: () -> Model,
	dispatch: (kind: string, value: any?) -> (),
	wants_tree_focus: () -> boolean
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
						end, function(): Pane.Footer?
							return read().review_footer
						end, wants_tree_focus)
					end,
					files = function(): Node
						return FilesPane.view(read, dispatch, function(): Node
							return workspace_tabs(read, dispatch)
						end)
					end,
				}),
			},
			ui.show(function(): boolean
				local code = read_code()
				return code == nil or code.state ~= "preview"
			end, Comments.panel(read_code, dispatch, Diff.find_clearance)),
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
}

local Shell = ui.component(function(props: ShellProps): Node
	local model = props.model
	local read, peek = reader(model)
	local pending_tree_focus = ui.use_state(nil :: { project: string, workspace: string }?)
	local function wants_tree_focus(): boolean
		local target = pending_tree_focus:get()
		local snapshot = read()
		if not target or not snapshot.code or snapshot.code.workspace ~= target.workspace then
			return false
		end
		for _, project in snapshot.projects or {} do
			if project.active then
				return project.root == target.project
			end
		end
		return false
	end
	local function dispatch(kind: string, value: any?)
		if kind == "open_footer_workspace" and value and value.focus_tree then
			if pending_tree_focus:peek() == nil then
				pending_tree_focus:set({ project = value.project, workspace = value.workspace })
			end
			return
		end
		props.dispatch(kind, value)
	end
	ui.effect(function()
		local snapshot = read()
		Width.set_preferences(snapshot.sidebar_width, snapshot.files_width)
		Width.set_tree_shown(snapshot.route == "workspace")
	end)
	local collapsed = ui.use_state(false)
	local collapse = ui.use_state(0)
	progress(collapse, function(): boolean
		return collapsed:get()
	end)
	ui.effect(function() Width.set_sidebar_fold(collapse:get()) end)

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
	local header_up = function(): boolean
		return ready() and workspace()
	end
	local home_fold: Home.Fold = {
		progress = collapse,
		widens = function(): number
			return Width.sidebar() - Width.rail()
		end,
		shortens = function(): number
			return Sidebar.TITLEBAR_HEIGHT - Metrics.group()
		end,
	}

	local notice = ui.show(function(): boolean
		return read().notice ~= nil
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
			live = "polite",
			role = "status",
			ui.text {
				function(): string
					return read().notice or ""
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
			ui.show(function(): boolean
				return read().draft_undo ~= nil
			end, Action {
				id = "notice-undo-draft",
				tone = "inline",
				text = "Deshacer",
				on_click = function()
					dispatch("undo_draft_delete", read().draft_undo)
				end,
			}),
			IconAction {
				id = "notice-dismiss",
				label = "Cerrar aviso",
				size = DISMISS_SIZE,
				icon = Icon.view("x", 12),
				on_click = function()
					local token = read().draft_undo
					if token ~= nil then
						dispatch("dismiss_draft_undo", token)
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
				-- The workspace header always lives in the title bar, so folding the
				-- sidebar never moves it.
				ui.show(function(): boolean
					return header_up() or collapse:get() > 0 or collapsed:get()
				end, Sidebar.titlebar(collapse, header_up, function()
					collapsed:set(false)
				end, ui.show(header_up, function(): Node
					return header_view(read, peek, dispatch)
				end))),
				ui.column {
					w_full = true,
					grow = 1,
					basis = 0,
					min_h = 0,
					-- Under the title bar the panel starts where the sidebar's search does, so the
					-- header sits as far from the panel as from the window's top.
					pt = function(): number
						local t = if header_up() then 1 else collapse:get()
						return Metrics.group() * (1 - t)
					end,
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
						rounded = function(): number return Metrics.panel_radius() end,
						overflow = "hidden",
						ui.show(failed, function(): Node
							return ui.show(non_repo, function(): Node
								return Home.view(model, dispatch, home_fold, true)
							end, function(): Node
								return error_view(read, dispatch)
							end)
						end, function(): Node
							return ui.show(ready, function(): Node
								return ui.show(workspace, function(): Node
									return workspace_view(read, peek, dispatch, wants_tree_focus)
								end, function(): Node
									return Home.view(model, dispatch, home_fold)
								end)
							end, function(): Node
								return loading_view()
							end)
						end),
					},
				},
			},
		},
		ui.show(function(): boolean
			return pending_tree_focus:get() ~= nil
		end, function(): Node
			return ui.div {
				id = "review-focus-handoff",
				absolute = true,
				w = 1,
				h = 1,
				label = "Abriendo workspace…",
				role = "status",
				focusable = true,
				focus = { outline = 0 },
				pointer_events = "none",
				on_mount = function(el: Element)
					local target = pending_tree_focus:peek()
					if target then
						if not el:focus({ scroll = false }) then
							pending_tree_focus:set(nil)
						end
						props.dispatch("open_footer_workspace", target)
					end
				end,
				on_blur = function()
					pending_tree_focus:set(nil)
				end,
			}
		end),
		notice,
	}
end)

local function view(model: any, dispatch: (kind: string, value: any?) -> ()): Node
	return Shell { model = model, dispatch = dispatch }
end

return {
	view = view,
}
