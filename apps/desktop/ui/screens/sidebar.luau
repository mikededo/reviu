--!strict
local Metrics = require("../ds/metrics")
local Button = require("../ds/button")
local Icon = require("../ds/icon")
local IconAction = require("../ds/icon_action")
local StatusCircle = require("../ds/status_circle")

local Width = require("../ds/width")
local Tooltip = require("../ds/tooltip")
local Model = require("./settings/model")

export type Item = {
	name: string,
	status: string,
	working: boolean,
	active: boolean,
	hidden: boolean,
}

export type Project = {
	name: string,
	root: string,
	path: string,
	active: boolean,
	removable: boolean,
}

type SidebarProject = {
	name: string,
	path: string,
	display_path: string,
	live: boolean,
	folded: boolean,
	removable: boolean,
	rows: { Item },
	empty: { Item },
}

export type Options = {
	collapse: State<number>,
	on_collapse: (() -> ())?,
}

type Snapshot = {
	theme: "dark" | "light",
	route: string,
	sidebar: { SidebarProject }?,
	home: { reviewed: number, total: number },
	palette: any?,
}

local TRANSPARENT = "#00000000"
local SEARCH_BORDER = 1
local HOVER_STYLE: Styles = { bg = "$hover" }
local PRESSED_STYLE: Styles = { bg = "$pressed" }

local STATUS_LABEL: { [string]: string } = {
	new = "Sin revisar",
	changed = "Nuevos cambios",
	sent = "Feedback enviado",
	working = "Trabajando",
	done = "Revisado",
}

local RING: Styles = {
	outline = 2,
	outline_color = "$focus.ring",
	outline_offset = 1,
	border = 0,
}

local MENU_STYLE: Styles = {
	bg = "$surface.raised",
	border = 1,
	border_color = "$border",
	p = "$space.2",
	rounded = "$radius.lg",
	shadow = "$shadow.md",
}

local function status_key(status: string, working: boolean): StatusCircle.Status
	if working then
		return "working"
	end
	if status == "unreviewed" then
		return "new"
	elseif status == "new_changes" then
		return "changed"
	elseif status == "feedback_sent" then
		return "sent"
	elseif status == "reviewed" then
		return "done"
	end
	return "new"
end

local function context_items(
	name: string,
	status: string,
	working: boolean,
	hidden: boolean,
	dispatch: (kind: string, value: any?) -> (),
	project: string?
): { Node }
	local reviewed = status == "reviewed"
	local toggle = if reviewed then "No revisado" else "Revisado"
	local hide = if hidden then "Mostrar" else "Ocultar"
	return {
		ui.menu_item {
			toggle,
			disabled = working,
			rounded = "$radius.sm",
			on_click = function()
				local kind = if project then "set_project_reviewed" else "set_reviewed"
				dispatch(kind, { project = project, workspace = name, reviewed = not reviewed })
			end,
		},
		ui.menu_item {
			hide,
			rounded = "$radius.sm",
			on_click = function()
				local kind = if project then "set_project_hidden" else "set_hidden"
				dispatch(kind, { project = project, workspace = name, hidden = not hidden })
			end,
		},
	}
end

local function reader(model: any): () -> Snapshot
	if type(model) == "function" then
		return model :: () -> Snapshot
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
		end
	end
	local fixed = model :: Snapshot
	local function same(): Snapshot
		return fixed
	end
	return same
end

type WorkspaceItem = Item & { live: boolean }

local function workspace_row(project: string, item: WorkspaceItem, dispatch: (kind: string, value: any?) -> ()): Node
	local key = status_key(item.status, item.working)
	local click: (() -> ())? = nil
	if not item.working then
		click = function()
			dispatch("open_project_workspace", { project = project, workspace = item.name })
		end
	end
	local hover: Styles? = if item.working then nil elseif item.active then PRESSED_STYLE else HOVER_STYLE
	local active: Styles? = if item.working then nil else PRESSED_STYLE
	return Button {
		id = if item.live then `workspace-{item.name}` else `workspace-{project}/{item.name}`,
		w_full = true,
		h = "$reviu.size.sidebarRow",
		px = "$space.4",
		py = 0,
		gap = "$space.4",
		items = "center",
		justify = "start",
		rounded = "$radius.md",
		bg = if item.active then "$selection.item" else TRANSPARENT,
		cursor = if item.working then "default" else "pointer",
		opacity = if item.working then 0.5 elseif item.hidden then 0.55 else 1,
		hover = hover,
		active = active,
		focus = RING,
		description = STATUS_LABEL[key],
		on_click = click,
		context_menu = function()
			return context_items(item.name, item.status, item.working, item.hidden, dispatch, project)
		end,
		context_menu_style = MENU_STYLE,
		StatusCircle.view(function(): StatusCircle.Status
			return key
		end),
		ui.text {
			item.name,
			literal = true,
			text_size = "$reviu.font.size.12",
			color = if key == "done" then "$text.secondary" else "$text.primary",
			truncate = true,
			min_w = 0,
		},
	}
end

local function project_menu(project: SidebarProject, dispatch: (kind: string, value: any?) -> ()): { Node }
	return {
		ui.menu_item {
			"Quitar de la lista",
			disabled = not project.removable,
			rounded = "$radius.sm",
			on_click = function()
				dispatch("forget_project", project.path)
			end,
		},
	}
end

local function project_row(
	project: SidebarProject,
	current: State<SidebarProject>,
	dispatch: (kind: string, value: any?) -> ()
): Node
	local function live(): boolean
		return current:get().live
	end
	return Button {
		id = `project-{project.path}`,
		w_full = true,
		h = "$reviu.size.sidebarRow",
		px = "$space.4",
		py = 0,
		gap = "$space.4",
		items = "center",
		justify = "start",
		rounded = "$radius.md",
		bg = TRANSPARENT,
		color = "$text.tertiary",
		cursor = "pointer",
		hover = HOVER_STYLE,
		active = PRESSED_STYLE,
		focus = RING,
		tooltip = project.display_path,
		on_click = function()
			dispatch("toggle_project", project.path)
		end,
		context_menu = function()
			return project_menu(current:get(), dispatch)
		end,
		context_menu_style = MENU_STYLE,
		ui.show(live, Icon.view("folder-open", 14), Icon.view("folder", 14)),
		ui.text {
			function(): string
				return current:get().name
			end,
			literal = true,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$reviu.font.size.12",
			color = function(): string
				return if live() then "$text.primary" else "$text.secondary"
			end,
			truncate = true,
			min_w = 0,
		},
	}
end

local function titlebar_inset(): number
	local area = ui.window.titlebar_area:get()
	return if area then area.x + Metrics.block() else Metrics.inset()
end

-- `pinned` is nil where the bar follows the sidebar's slide. In a workspace it
-- holds the header, which changes place at once and only fades.
local function collapsed_titlebar(
	collapse: State<number>,
	pinned: () -> boolean?,
	on_reopen: () -> (),
	content: Node
): Node
	return ui.row {
		id = "collapsed-titlebar",
		w_full = true,
		h = function(): number
			local held = pinned()
			if held == nil then
				return 44 * collapse:get()
			end
			return if held then 44 else 0
		end,
		opacity = function(): number
			return if pinned() == nil then collapse:get() else 1
		end,
		overflow = "hidden",
		shrink = 0,
		pl = titlebar_inset,
		pr = "$space.5",
		gap = "$space.5",
		items = "center",
		window_drag = true,
		IconAction {
			id = "sidebar-reopen",
			label = "Expandir barra lateral",
			tooltip = "Expandir barra lateral",
			icon = Icon.view("sidebar-simple", 14),
			on_click = on_reopen,
		},
		content,
	}
end

local search_ref = ui.ref()
local inicio_ref = ui.ref()

-- A command can remove the control the modal would normally return focus to.
local function restore_focus()
	ui.after(0, function()
		if ui.focus_snapshot() == nil then
			local target = inicio_ref:peek() or search_ref:peek()
			if target ~= nil then
				target:focus()
			end
		end
	end)
end

local function view(model: any, dispatch: (kind: string, value: any?) -> (), opts: Options): Node
	local read = reader(model)
	local on_collapse = opts.on_collapse
	local function is_collapsed(): boolean
		return opts.collapse:get() >= 1
	end

	local projects = ui.computed(function(): { SidebarProject }
		return read().sidebar or {}
	end)

	local function project_group(project: SidebarProject, _index: number, current: State<SidebarProject>): Node
		local items = ui.computed(function(): { WorkspaceItem }
			local data = current:get()
			local visible: { WorkspaceItem } = {}
			-- Stats are not drawn yet; a stats-only reply must keep the mounted row.
			for _, group in { data.rows, data.empty } do
				for _, item in group do
					table.insert(visible, {
						name = item.name,
						status = item.status,
						working = item.working,
						active = item.active,
						hidden = item.hidden,
						live = data.live,
					})
				end
			end
			return visible
		end)
		return ui.column {
			w_full = true,
			gap = 0,
			project_row(project, current, dispatch),
			ui.show(function(): boolean
				return not current:get().folded
			end, ui.each(items, function(item: WorkspaceItem): Node
				return workspace_row(project.path, item, dispatch)
			end, {
				key = function(item: WorkspaceItem): string
					return item.name
				end,
				direction = "column",
				w_full = true,
				gap = 0,
			})),
		}
	end

	local function worn_name(): string
		return Model.worn_name(Model.snapshot(read))
	end
	local function draft_open(): boolean
		local snapshot = Model.snapshot(read)
		local themes = snapshot.themes
		return type(themes) == "table" and type(themes.draft) == "table"
	end
	local theme_button = IconAction {
		id = "theme-btn",
		label = "Tema",
		tooltip = Tooltip.view(function(): string
			return `Tema: {worn_name()}`
		end),
		icon = ui.row {
			items = "center",
			ui.show(function(): boolean
				return ui.theme.kind() == "light"
			end, Icon.view("sun", 14), Icon.view("moon", 14)),
		},
		on_click = function()
			if draft_open() then
				return
			end
			local mode = ui.theme.kind()
			dispatch("set_theme", if mode == "light" then "dark" else "light")
		end,
		description = function(): string
			return `Tema: {worn_name()}`
		end,
	}

	local top_props: { [any]: any } = {
		w_full = true,
		h = 44,
		pl = titlebar_inset,
		pr = "$space.5",
		gap = "$space.5",
		items = "center",
		shrink = 0,
		window_drag = true,
		theme_button,
		ui.div { grow = 1 },
	}
	if on_collapse ~= nil then
		table.insert(
			top_props,
			IconAction {
				id = "sidebar-collapse",
				label = "Contraer barra lateral",
				tooltip = "Contraer barra lateral",
				icon = Icon.view("sidebar-simple", 14),
				on_click = on_collapse,
			}
		)
	end
	local top = ui.row(top_props)

	local search = Button {
		id = "sidebar-search",
		ref = search_ref,
		w = function(): number
			return Width.sidebar() - Metrics.group() * 2
		end,
		mx = "$space.4",
		mb = "$space.4",
		h = "$control.height",
		py = 0,
		pl = function(): number
			return Metrics.group() - SEARCH_BORDER
		end,
		pr = "$space.3",
		gap = "$space.4",
		items = "center",
		justify = "start",
		shrink = 0,
		border = SEARCH_BORDER,
		border_color = "$border",
		bg = "$hover",
		color = "$text.tertiary",
		cursor = "pointer",
		hover = { bg = "$pressed", border_color = "$border.strong", color = "$text.secondary" },
		active = { bg = "$pressed", border_color = "$border.strong", color = "$text.secondary" },
		focus = RING,
		tooltip = "Abrir la paleta de comandos",
		on_click = function()
			dispatch("palette_open")
		end,
		Icon.view("search", 14),
		ui.text {
			"Buscar…",
			grow = 1,
			min_w = 0,
			text_size = "$reviu.font.size.12",
			color = "$text.tertiary",
			truncate = true,
		},
	}

	local list = ui.scroll {
		id = "sidebar-list",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		px = "$space.4",
		pb = "$space.5",
		scrollbar = false,
		ui.each(projects, project_group, {
			key = function(project: SidebarProject): string
				return project.path
			end,
			direction = "column",
			w_full = true,
			gap = "$space.4",
		}),
	}

	local inicio = Button {
		id = "inicio",
		ref = inicio_ref,
		grow = 1,
		shrink = 1,
		min_w = 0,
		h = "$reviu.size.sidebarRow",
		py = 0,
		px = "$space.4",
		gap = "$space.3",
		items = "center",
		justify = "start",
		rounded = "$radius.md",
		bg = TRANSPARENT,
		color = "$text.secondary",
		cursor = "pointer",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = RING,
		on_click = function()
			dispatch("go_home")
		end,
		ui.text {
			"Inicio",
			text_size = "$reviu.font.size.12",
			color = "$text.secondary",
		},
		ui.text {
			function(): string
				local m = read()
				if m.home == nil then
					return "0/0"
				end
				return `{m.home.reviewed}/{m.home.total}`
			end,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
			tabular = true,
		},
	}

	local settings_button = IconAction {
		id = "settings-btn",
		label = "Ajustes",
		tooltip = "Ajustes",
		size = "$reviu.size.sidebarRow",
		icon = Icon.view("gear", 14),
		on_click = function()
			dispatch("open_settings")
		end,
	}

	local footer = ui.row {
		id = "sidebar-footer",
		w_full = true,
		shrink = 0,
		items = "center",
		gap = "$space.3",
		px = "$space.4",
		pt = "$space.2",
		pb = "$space.3",
		inicio,
		settings_button,
	}

	local function reveal(): number
		return 1 - opts.collapse:get()
	end

	return ui.column {
		id = "sidebar",
		w = function(): number
			return Width.sidebar() * reveal()
		end,
		shrink = 0,
		h_full = true,
		gap = 0,
		items = "stretch",
		overflow = "hidden",
		ui.column {
			w = Width.sidebar,
			h_full = true,
			gap = 0,
			items = "stretch",
			shrink = 0,
			invisible = is_collapsed,
			pointer_events = function(): "none" | "auto"
				return if is_collapsed() then "none" else "auto"
			end,
			opacity = reveal,
			top,
			search,
			list,
			footer,
		},
	}
end

return {
	STATUS_LABEL = STATUS_LABEL,
	RING = RING,
	MENU_STYLE = MENU_STYLE,
	status_key = status_key,
	context_items = context_items,
	collapsed_titlebar = collapsed_titlebar,
	restore_focus = restore_focus,
	view = view,
}
