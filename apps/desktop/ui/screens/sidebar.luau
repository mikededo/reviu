--!strict
local Metrics = require("../ds/metrics")
local Button = require("../ds/button")
local Icon = require("../ds/icon")
local IconAction = require("../ds/icon_action")
local StatusCircle = require("../ds/status_circle")

local Width = require("../ds/width")
local Tooltip = require("../ds/tooltip")
local Model = require("./settings/model")

export type Stats = {
	files: number,
	additions: number,
	deletions: number,
}

export type Item = {
	name: string,
	path: string,
	status: string,
	working: boolean,
	active: boolean,
	hidden: boolean,
	stats: Stats?,
	stacked: boolean,
	parent: string?,
	more: number,
	open: boolean,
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
	state: string,
	error: string?,
	removable: boolean,
	reviewed: number,
	total: number,
	rows: { Item },
	empty: { Item },
	empty_open: boolean,
}

export type Options = {
	collapse: State<number>,
	on_collapse: (() -> ())?,
}

type Snapshot = {
	theme: "dark" | "light",
	route: string,
	sidebar: { SidebarProject }?,
	launch: { editor: boolean?, terminal: boolean? }?,
	home: { reviewed: number, total: number },
	palette: any?,
}

local TRANSPARENT = "transparent"
local HOVER_STYLE: Styles = { bg = "$hover" }
local PRESSED_STYLE: Styles = { bg = "$pressed" }

local STATUS_LABEL: { [string]: string } = {
	new = "Sin revisar",
	changed = "Nuevos cambios",
	sent = "Feedback enviado",
	working = "Trabajando",
	done = "Revisado",
	empty = "Sin cambios",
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

local function status_key(status: string, working: boolean, empty: boolean?): StatusCircle.Status
	if working then
		return "working"
	end
	if empty then
		return "empty"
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
type Launch = { editor: boolean?, terminal: boolean? }

local function workspace_context_items(
	item: Item,
	project: string,
	launch: Launch?,
	dispatch: (kind: string, value: any?) -> ()
): { Node }
	local reviewed = item.status == "reviewed"
	local toggle = if reviewed then "Marcar como sin revisar" else "Marcar como revisado"
	local hide = if item.hidden then "Mostrar" else "Ocultar"
	local items: { Node } = {
		ui.menu_item {
			"Abrir revisión",
			rounded = "$radius.sm",
			on_click = function()
				dispatch("open_project_workspace", { project = project, workspace = item.name })
			end,
		},
		ui.menu_item {
			toggle,
			disabled = item.working,
			rounded = "$radius.sm",
			on_click = function()
				dispatch(
					"set_project_reviewed",
					{ project = project, workspace = item.name, reviewed = not reviewed }
				)
			end,
		},
		ui.menu_item {
			hide,
			rounded = "$radius.sm",
			on_click = function()
				dispatch("set_project_hidden", { project = project, workspace = item.name, hidden = not item.hidden })
			end,
		},
	}
	local editor = launch ~= nil and launch.editor == true
	local terminal = launch ~= nil and launch.terminal == true
	if editor or terminal then
		table.insert(items, ui.separator {})
		if editor then
			table.insert(items, ui.menu_item {
				"Abrir en el editor",
				rounded = "$radius.sm",
				on_click = function()
					dispatch("open_in", { project = project, workspace = item.name, app = "editor" })
				end,
			})
		end
		if terminal then
			table.insert(items, ui.menu_item {
				"Abrir en la terminal",
				rounded = "$radius.sm",
				on_click = function()
					dispatch("open_in", { project = project, workspace = item.name, app = "terminal" })
				end,
			})
		end
	end
	table.insert(items, ui.separator {})
	table.insert(items, ui.menu_item {
		"Copiar nombre",
		rounded = "$radius.sm",
		on_click = function()
			ui.clipboard.write(item.name)
		end,
	})
	table.insert(items, ui.menu_item {
		"Copiar ruta del workspace",
		rounded = "$radius.sm",
		on_click = function()
			ui.clipboard.write(tostring(item.path or ""))
		end,
	})
	return items
end

local function chevron_rotation(open: State<boolean>): any
	local angle = ui.computed(function(): number
		return if open:get() then 90 else 0
	end)
	if ui.prefers.reduced_motion:get() then
		return angle
	end
	return ui.tween(angle, {
		duration = (ui.theme.get("motion.duration.fast") :: number?) or 120,
		ease = (ui.theme.get("motion.ease.standard") :: string?) or "out(3)",
	})
end

local function stack_indent(): number
	return Metrics.status() + Metrics.group()
end

type Connector = {
	left: number,
	top: number,
	width: number,
	height: number,
	stem: number,
	turn: boolean,
}

local function connector_geometry(item: WorkspaceItem, rows: { WorkspaceItem }): Connector?
	if not item.stacked or item.parent == nil then
		return nil
	end
	local index = nil
	local parent_index = nil
	for i, row in rows do
		if row.name == item.name then
			index = i
		end
		if row.name == item.parent then
			parent_index = i
		end
	end
	if index == nil or parent_index == nil then
		return nil
	end
	local parent = rows[parent_index]
	local row_h = Metrics.sidebar_row()
	local marker = Metrics.status()
	local line = Metrics.connector()
	local root_left = Metrics.group()
	local stacked_left = Metrics.group() + stack_indent()
	local parent_x = (if parent.stacked then stacked_left else root_left) + marker / 2
	local child_x = stacked_left + marker / 2
	local parent_bottom = (parent_index - 1) * row_h + (row_h + marker) / 2
	local child_top = (index - 1) * row_h + (row_h - marker) / 2
	local child_center = (index - 1) * row_h + row_h / 2
	if parent.stacked then
		return {
			left = child_x - line / 2,
			top = parent_bottom,
			width = line,
			height = child_top - parent_bottom,
			stem = child_top - parent_bottom,
			turn = false,
		}
	end
	local left = parent_x - line / 2
	local rel = child_center - parent_bottom
	return {
		left = left,
		top = parent_bottom,
		width = stacked_left - left,
		height = rel + line / 2,
		stem = rel,
		turn = true,
	}
end

local function connector_row(project: string, row: State<WorkspaceItem>, rows: any): Node
	local function geometry(): Connector?
		return connector_geometry(row:get(), rows:get())
	end
	local first = row:peek()
	local suffix = if first.live then first.name else `{project}/{first.name}`
	return ui.show(function(): boolean
		local current = row:get()
		return connector_geometry(current, rows:get()) ~= nil
	end, function(): Node
		return ui.div {
			id = `stack-connector-{suffix}`,
			absolute = true,
			left = function(): number
				local g = geometry()
				return if g then g.left else 0
			end,
			top = function(): number
				local g = geometry()
				return if g then g.top else 0
			end,
			w = function(): number
				local g = geometry()
				return if g then g.width else 0
			end,
			h = function(): number
				local g = geometry()
				return if g then g.height else 0
			end,
			pointer_events = "none",
			aria_hidden = true,
			ui.div {
				absolute = true,
				left = 0,
				top = 0,
				w = function(): number
					return Metrics.connector()
				end,
				h = function(): number
					local g = geometry()
					return if g then g.stem else 0
				end,
				bg = "$border.strong",
			},
			ui.show(function(): boolean
				local g = geometry()
				return g ~= nil and g.turn
			end, function(): Node
				return ui.div {
					absolute = true,
					left = 0,
					top = function(): number
						local g = geometry()
						return if g then g.stem - Metrics.connector() / 2 else 0
					end,
					w = function(): number
						local g = geometry()
						return if g then g.width else 0
					end,
					h = function(): number
						return Metrics.connector()
					end,
					bg = "$border.strong",
				}
			end),
		}
	end)
end

local function workspace_row(
	project: string,
	row: State<WorkspaceItem>,
	launch: () -> Launch?,
	dispatch: (kind: string, value: any?) -> (),
	empty: boolean?
): Node
	local first = row:peek()
	local function key(): StatusCircle.Status
		local item = row:get()
		return status_key(item.status, item.working, empty)
	end
	local id = if first.live then `workspace-{first.name}` else `workspace-{project}/{first.name}`
	local function stats_content(prefix: string, field: "additions" | "deletions"): () -> string
		return function(): string
			local stats = row:get().stats
			if stats == nil then
				return ""
			end
			return `{prefix}{stats[field] or 0}`
		end
	end
	return Button {
		id = id,
		w_full = true,
		h = "$reviu.size.sidebarRow",
		pl = function(): number
			local stacked = not empty and row:get().stacked == true
			return Metrics.group() + (if stacked then stack_indent() else 0)
		end,
		pr = "$space.4",
		py = 0,
		gap = "$space.4",
		items = "center",
		justify = "start",
		relative = true,
		rounded = "$radius.md",
		bg = function(): string
			local item = row:get()
			return if item.active then "$selection.item" else TRANSPARENT
		end,
		cursor = function(): string
			return if row:get().working then "default" else "pointer"
		end,
		opacity = function(): number
			local item = row:get()
			return if item.working then 0.5 elseif item.hidden then 0.55 else 1
		end,
		hover = if first.working then nil else HOVER_STYLE,
		active = if first.working then nil else PRESSED_STYLE,
		focus = RING,
		description = function(): string
			return STATUS_LABEL[key()]
		end,
		on_click = function()
			local item = row:peek()
			if not item.working then
				dispatch("open_project_workspace", { project = project, workspace = item.name })
			end
		end,
		context_menu = function()
			return workspace_context_items(row:peek(), project, launch(), dispatch)
		end,
		context_menu_style = MENU_STYLE,
		ui.div {
			id = if first.live then `workspace-circle-{first.name}` else `workspace-circle-{project}/{first.name}`,
			w = function(): number
				return Metrics.status()
			end,
			h = function(): number
				return Metrics.status()
			end,
			shrink = 0,
			items = "center",
			justify = "center",
			StatusCircle.view(key, Metrics.status()),
		},
		ui.text {
			id = if first.live then `workspace-label-{first.name}` else `workspace-label-{project}/{first.name}`,
			function(): string
				return row:get().name
			end,
			literal = true,
			grow = 1,
			min_w = 0,
			text_size = "$reviu.font.size.12",
			color = function(): string
				return if key() == "done" then "$text.secondary" else "$text.primary"
			end,
			truncate = true,
		},
		ui.row {
			shrink = 0,
			items = "center",
			gap = "$space.3",
			ui.show(function(): boolean
				return (row:get().more or 0) > 0
			end, function(): Node
				return ui.button {
					id = if first.live then `stack-more-{first.name}` else `stack-more-{project}/{first.name}`,
					shrink = 0,
					h = Metrics.stack_more_height(),
					px = "$space.1",
					py = 0,
					rounded = "$radius.sm",
					bg = TRANSPARENT,
					color = "$text.tertiary",
					cursor = "pointer",
					hover = { bg = "$hover" },
					active = { bg = "$pressed" },
					focus = RING,
					label = function(): string
						return `+{row:get().more or 0}`
					end,
					on_click = function()
						dispatch("toggle_stack", { project = project, workspace = row:peek().name })
					end,
					ui.text {
						function(): string
							return `+{row:get().more or 0}`
						end,
						literal = true,
						font = "$font.mono",
						weight = "$font.weight.light",
						text_size = "$font.size.sm",
						color = "$text.tertiary",
						tabular = true,
					},
				}
			end),
			ui.show(function(): boolean
				return row:get().stats ~= nil
			end, function(): Node
				return ui.row {
					shrink = 0,
					items = "center",
					gap = "$space.3",
					ui.text {
						stats_content("+", "additions"),
						literal = true,
						font = "$font.mono",
						weight = "$font.weight.light",
						text_size = "$font.size.sm",
						color = "$success",
						tabular = true,
						shrink = 0,
					},
					ui.text {
						stats_content("−", "deletions"),
						literal = true,
						font = "$font.mono",
						weight = "$font.weight.light",
						text_size = "$font.size.sm",
						color = "$danger",
						tabular = true,
						shrink = 0,
					},
				}
			end),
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
	local open = ui.computed(function(): boolean
		return not current:get().folded
	end)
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
		tooltip = Tooltip.view(function(): string
			local p = current:get()
			if p.state == "failed" and p.error ~= nil and p.error ~= "" then
				return p.error
			end
			return p.display_path
		end),
		on_click = function()
			dispatch("toggle_project", project.path)
		end,
		context_menu = function()
			return project_menu(current:get(), dispatch)
		end,
		context_menu_style = MENU_STYLE,
		ui.div {
			w = Metrics.status(),
			h = Metrics.status(),
			shrink = 0,
			items = "center",
			justify = "center",
			rotate = chevron_rotation(open),
			Icon.view("chevR", Metrics.chevron()),
		},
		ui.text {
			function(): string
				return current:get().name
			end,
			literal = true,
			grow = 1,
			min_w = 0,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$reviu.font.size.12",
			color = function(): string
				return if live() then "$text.primary" else "$text.secondary"
			end,
			truncate = true,
		},
		ui.show(function(): boolean
			return current:get().state ~= "loading"
		end, function(): Node
			return ui.text {
				id = `project-count-{project.path}`,
				function(): string
					local p = current:get()
					if p.state == "failed" then
						return "No disponible"
					end
					return `{p.reviewed}/{p.total} revisados`
				end,
				literal = true,
				text_size = "$reviu.font.size.12",
				color = "$text.tertiary",
				shrink = 0,
			}
		end),
	}
end

local function empty_group_row(
	project: SidebarProject,
	current: State<SidebarProject>,
	dispatch: (kind: string, value: any?) -> ()
): Node
	local open = ui.computed(function(): boolean
		return current:get().empty_open
	end)
	local function label(): string
		return `Sin cambios · {#current:get().empty}`
	end
	return Button {
		id = `empty-{project.path}`,
		w_full = true,
		h = Metrics.empty_row(),
		mt = "$space.3",
		pl = function(): number
			return Metrics.group() + Metrics.status() + Metrics.group()
		end,
		pr = 0,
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
		expanded = open,
		label = label,
		on_click = function()
			dispatch("toggle_empty", project.path)
		end,
		ui.div {
			w = Metrics.chevron(),
			h = Metrics.chevron(),
			shrink = 0,
			items = "center",
			justify = "center",
			rotate = chevron_rotation(open),
			Icon.view("chevR", Metrics.chevron()),
		},
		ui.text {
			label,
			literal = true,
			text_size = "$font.size.sm",
			color = "$text.tertiary",
			shrink = 0,
		},
		ui.div {
			id = `empty-line-{project.path}`,
			grow = 1,
			h = function(): number
				return Metrics.hairline()
			end,
			bg = "$border",
			aria_hidden = true,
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

local function copy_item(item: Item, live: boolean): WorkspaceItem
	return {
		name = item.name,
		path = item.path,
		status = item.status,
		working = item.working,
		active = item.active,
		hidden = item.hidden,
		stats = item.stats,
		stacked = item.stacked == true,
		parent = item.parent,
		more = item.more or 0,
		open = item.open == true,
		live = live,
	}
end

local function view(model: any, dispatch: (kind: string, value: any?) -> (), opts: Options): Node
	local read = reader(model)
	local on_collapse = opts.on_collapse
	local function is_collapsed(): boolean
		return opts.collapse:get() >= 1
	end
	local function launch(): Launch?
		return read().launch
	end

	local projects = ui.computed(function(): { SidebarProject }
		return read().sidebar or {}
	end)

	local function project_group(project: SidebarProject, _index: number, current: State<SidebarProject>): Node
		local items = ui.computed(function(): { WorkspaceItem }
			local data = current:get()
			local visible: { WorkspaceItem } = {}
			for _, item in data.rows do
				table.insert(visible, copy_item(item, data.live))
			end
			return visible
		end)
		local empty_items = ui.computed(function(): { WorkspaceItem }
			local data = current:get()
			local visible: { WorkspaceItem } = {}
			for _, item in data.empty do
				table.insert(visible, copy_item(item, data.live))
			end
			return visible
		end)
		return ui.column {
			w_full = true,
			gap = 0,
			project_row(project, current, dispatch),
			ui.show(function(): boolean
				return not current:get().folded
			end, ui.column {
				w_full = true,
				gap = 0,
				items = "stretch",
				ui.div {
					w_full = true,
					relative = true,
					gap = 0,
					items = "stretch",
					ui.div {
						absolute = true,
						left = 0,
						top = 0,
						right = 0,
						bottom = 0,
						pointer_events = "none",
						aria_hidden = true,
						ui.each(items, function(
							_item: WorkspaceItem,
							_index: number,
							row: State<WorkspaceItem>
						): Node
							return connector_row(project.path, row, items)
						end, {
							key = function(item: WorkspaceItem): string
								return item.name
							end,
							direction = "column",
							w_full = true,
							gap = 0,
						}),
					},
					ui.each(items, function(
						_item: WorkspaceItem,
						_index: number,
						row: State<WorkspaceItem>
					): Node
						return workspace_row(project.path, row, launch, dispatch)
					end, {
						key = function(item: WorkspaceItem): string
							return item.name
						end,
						direction = "column",
						w_full = true,
						gap = 0,
					}),
				},
				ui.show(function(): boolean
					return #current:get().empty > 0
				end, function(): Node
					return ui.column {
						w_full = true,
						gap = 0,
						items = "stretch",
						empty_group_row(project, current, dispatch),
						ui.show(function(): boolean
							return current:get().empty_open
						end, function(): Node
							return ui.each(empty_items, function(
								_item: WorkspaceItem,
								_index: number,
								row: State<WorkspaceItem>
							): Node
								return workspace_row(project.path, row, launch, dispatch, true)
							end, {
								key = function(item: WorkspaceItem): string
									return item.name
								end,
								direction = "column",
								w_full = true,
								gap = 0,
							})
						end),
					}
				end),
			}),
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
			return Metrics.group() - Metrics.hairline()
		end,
		pr = "$space.3",
		gap = "$space.4",
		items = "center",
		justify = "start",
		shrink = 0,
		border = Metrics.hairline(),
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
			gap = "$reviu.space.compact",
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
