--!strict
local Metrics = require("../ds/metrics")
local Button = require("../ds/button")
local Elbow = require("../ds/elbow")
local Icon = require("../ds/icon")
local IconAction = require("../ds/icon_action")
local Menu = require("../ds/menu")
local Resize = require("../ds/resize")
local StatusCircle = require("../ds/status_circle")
local UpdateDetails = require("./update_details")

local Width = require("../ds/width")
local Tooltip = require("../ds/tooltip")
local Model = require("./settings/model")

export type Stats = {
	files: number,
	additions: number,
	deletions: number,
	-- Shortened for the row, as `196k`.
	additions_text: string,
	deletions_text: string,
}

-- A bookmark level under a workspace row with two or more of them.
export type Level = {
	workspace: string,
	label: string,
	name: string,
	commit: string,
}

export type Item = {
	name: string,
	path: string?,
	status: string,
	working: boolean,
	active: boolean,
	hidden: boolean,
	visibility_label: string,
	stats: Stats?,
	stacked: boolean,
	more: number,
	open: boolean,
	levels: number,
	levels_open: boolean,
	level: Level?,
}

export type Project = {
	name: string,
	root: string,
	path: string,
	active: boolean,
	removable: boolean,
}

type Connector = {
	name: string,
	row: number,
	start_row: number,
	start: "ring_bottom" | "ring_top" | "elbow_bottom",
	turn: boolean,
	last: boolean,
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
	inert: boolean,
	rows: { Item },
	connectors: { Connector }?,
	rail: { number }?,
	empty: { Item },
	empty_open: boolean,
	bookmark_rows: { Item }?,
	bookmark_connectors: { Connector }?,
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
	home: { inicio_count: string? }?,
	palette: any?,
	update: UpdateDetails.Details?,
}

local TRANSPARENT = "transparent"
local HOVER_STYLE: Styles = { bg = "$hover" }
local PRESSED_STYLE: Styles = { bg = "$pressed" }

local STATUS_LABEL: { [string]: string } = {
	new = "Sin revisar",
	changed = "Nuevos cambios",
	sent = "Feedback enviado",
	working = "Trabajando",
	done = "Revisada",
	empty = "Sin cambios",
}

local RING: Styles = {
	outline = 2,
	outline_color = "$focus.ring",
	outline_offset = 1,
	border = 0,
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
	visibility_label: string,
	dispatch: (kind: string, value: any?) -> (),
	project: string
): { Node }
	local reviewed = status == "reviewed"
	return {
		Menu.title(name),
		Menu.item {
			label = if reviewed then "Marcar como sin revisar" else "Marcar como revisada",
			disabled = working,
			on_click = function()
				dispatch("toggle_project_reviewed", { project = project, workspace = name })
			end,
		},
		Menu.item {
			label = visibility_label,
			on_click = function()
				dispatch("toggle_project_hidden", { project = project, workspace = name })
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
	local items: { Node } = {
		Menu.title(item.name),
		Menu.item {
			label = "Abrir revisión",
			on_click = function()
				dispatch("open_project_workspace", { project = project, workspace = item.name })
			end,
		},
		Menu.item {
			label = if reviewed then "Marcar como sin revisar" else "Marcar como revisada",
			disabled = item.working,
			on_click = function()
				dispatch("toggle_project_reviewed", { project = project, workspace = item.name })
			end,
		},
		Menu.item {
			label = item.visibility_label,
			on_click = function()
				dispatch("toggle_project_hidden", { project = project, workspace = item.name })
			end,
		},
	}
	local editor = item.path ~= nil and launch ~= nil and launch.editor == true
	local terminal = item.path ~= nil and launch ~= nil and launch.terminal == true
	if editor or terminal then
		table.insert(items, Menu.separator())
		if editor then
			table.insert(items, Menu.item {
				label = "Abrir en el editor",
				on_click = function()
					dispatch("open_in", { project = project, workspace = item.name, app = "editor" })
				end,
			})
		end
		if terminal then
			table.insert(items, Menu.item {
				label = "Abrir en la terminal",
				on_click = function()
					dispatch("open_in", { project = project, workspace = item.name, app = "terminal" })
				end,
			})
		end
	end
	table.insert(items, Menu.separator())
	table.insert(items, Menu.item {
		label = "Copiar nombre",
		on_click = function()
			ui.clipboard.write(item.name)
		end,
	})
	local path = item.path
	if path ~= nil then
		table.insert(items, Menu.item {
			label = "Copiar ruta del workspace",
			on_click = function()
				ui.clipboard.write(path)
			end,
		})
	end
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

local function connector_row(suffix: string, connector: State<Connector>): Node
	local geometry = ui.computed(function()
		local edge = connector:get()
		local row = Metrics.sidebar_row()
		local ring = Metrics.status()
		local line = Metrics.connector()
		local indent = stack_indent()
		local start_offset = if edge.start == "ring_bottom" then ring / 2
			elseif edge.start == "ring_top" then -ring / 2 else line / 2
		local start_y = (edge.start_row + 0.5) * row + start_offset
		local end_y = (edge.row + 0.5) * row + (if edge.turn then line / 2 else -ring / 2)
		return {
			x = Metrics.group() + indent + (if edge.turn then 0 else indent) + (ring - line) / 2,
			y = start_y,
			h = end_y - start_y,
			w = if edge.turn then indent - Metrics.group() - (ring - line) / 2 else line,
		}
	end)
	return ui.div {
		id = `stack-connector-{suffix}`,
		absolute = true,
		left = function(): number return geometry:get().x end,
		top = function(): number return geometry:get().y end,
		w = function(): number return geometry:get().w end,
		h = function(): number return geometry:get().h end,
		pointer_events = "none",
		aria_hidden = true,
		ui.div {
			id = `stack-stem-{suffix}`,
			absolute = true,
			left = 0,
			top = 0,
			w = Metrics.connector(),
			h = function(): number
				local radius = if connector:get().last then Metrics.connector_radius() * 2 else 0
				return geometry:get().h - radius
			end,
			bg = "$reviu.stack.connector",
		},
		ui.show(function(): boolean return connector:get().last end, function(): Node
			return Elbow(`stack-tick-{suffix}`, "above", function(): number return 0 end, function(): number
				return geometry:get().h - Metrics.connector_radius() * 2
			end, function(): number
				return geometry:get().w
			end)
		end),
		ui.show(function(): boolean
			local edge = connector:get()
			return edge.turn and not edge.last
		end, function(): Node
			local line = Metrics.connector()
			return ui.div {
				id = `stack-tick-{suffix}`,
				absolute = true,
				left = line,
				top = function(): number return geometry:get().h - line end,
				w = function(): number return geometry:get().w - line end,
				h = line,
				bg = "$reviu.stack.connector",
			}
		end),
	}
end

local function rail_center(data: SidebarProject, index: number): number
	local row = Metrics.sidebar_row()
	local rows = #data.rows
	if index < rows then
		return index * row + row / 2
	end
	local gap = Metrics.empty_gap()
	local empty = Metrics.empty_row()
	if index == rows then
		return rows * row + gap + empty / 2
	end
	local offset = index - rows - 1
	return rows * row + gap + empty + offset * row + row / 2
end

local function project_tree(project: SidebarProject, current: State<SidebarProject>): Node
	local rail = ui.computed(function(): { number }
		local data = current:get()
		if data.folded then
			return {}
		end
		return data.rail or {}
	end)
	local function line_x(): number
		return Metrics.group() + (Metrics.status() - Metrics.connector()) / 2
	end
	local function line_height(): number
		local data = current:get()
		local entries = data.rail or {}
		if #entries == 0 then
			return 0
		end
		return rail_center(data, entries[#entries]) + Metrics.connector() / 2 - Metrics.connector_radius() * 2
	end
	return ui.div {
		absolute = true,
		left = 0,
		top = 0,
		right = 0,
		bottom = 0,
		z = 1,
		pointer_events = "none",
		aria_hidden = true,
		ui.show(function(): boolean
			local data = current:get()
			return not data.folded and data.rail ~= nil and #data.rail > 0
		end, function(): Node
			return ui.div {
				id = `project-line-{project.path}`,
				absolute = true,
				left = line_x,
				top = 0,
				w = function(): number return Metrics.connector() end,
				h = line_height,
				bg = "$reviu.stack.connector",
			}
		end),
		ui.each(rail, function(index: number, _i: number, row: State<number>): Node
			local function tick_left(): number
				return line_x() + Metrics.connector()
			end
			local function tick_top(): number
				return rail_center(current:get(), row:get()) - Metrics.connector() / 2
			end
			local function tick_width(): number
				return stack_indent() - (line_x() + Metrics.connector())
			end
			local function is_last(): boolean
				local entries = current:get().rail or {}
				return entries[#entries] == row:get()
			end
			return ui.div {
				absolute = true,
				left = 0,
				top = 0,
				right = 0,
				bottom = 0,
				ui.show(function(): boolean return not is_last() end, function(): Node
					return ui.div {
						id = `project-tick-{project.path}-{index}`,
						absolute = true,
						left = tick_left,
						top = tick_top,
						w = tick_width,
						h = function(): number return Metrics.connector() end,
						bg = "$reviu.stack.connector",
					}
				end),
				ui.show(is_last, function(): Node
					return Elbow(`project-tick-{project.path}-{index}`, "above", line_x, function(): number
						return tick_top() + Metrics.connector() - Metrics.connector_radius() * 2
					end, function(): number
						return stack_indent() - line_x()
					end)
				end),
			}
		end, {
			key = function(index: number): string
				return tostring(index)
			end,
			direction = "column",
			w_full = false,
			gap = 0,
		}),
	}
end

local function stats_content(row: State<WorkspaceItem>, prefix: string, field: "additions_text" | "deletions_text"): () -> string
	return function(): string
		local stats = row:get().stats
		if stats == nil then
			return ""
		end
		local text = if field == "additions_text" then stats.additions_text else stats.deletions_text
		return `{prefix}{text}`
	end
end

-- The `+additions −deletions` of a row, shown once a read has answered.
local function stats_row(row: State<WorkspaceItem>): Node
	return ui.show(function(): boolean
		return row:get().stats ~= nil
	end, function(): Node
		return ui.row {
			shrink = 0,
			items = "center",
			gap = "$space.3",
			ui.text {
				stats_content(row, "+", "additions_text"),
				literal = true,
				font = "$font.mono",
				weight = "$font.weight.light",
				text_size = "$font.size.sm",
				color = "$success",
				tabular = true,
				shrink = 0,
			},
			ui.text {
				stats_content(row, "−", "deletions_text"),
				literal = true,
				font = "$font.mono",
				weight = "$font.weight.light",
				text_size = "$font.size.sm",
				color = "$danger",
				tabular = true,
				shrink = 0,
			},
		}
	end)
end

-- A bookmark level under its workspace row: it opens the workspace on that
-- level's own range, and reads like a row without a status circle. The row
-- is keyed by its workspace and commit; everything else can change under it.
local function level_row(project: string, row: State<WorkspaceItem>, dispatch: (kind: string, value: any?) -> ()): Node
	local first = row:peek()
	local level = first.level :: Level
	local key = `{level.workspace}/{level.commit}`
	local id = if first.live then `level-{key}` else `level-{project}/{key}`
	return ui.div {
		w_full = true,
		shrink = 0,
		gap = 0,
		items = "stretch",
		pl = function(): number
			return stack_indent() * (if row:get().stacked then 2 else 1)
		end,
		py = Metrics.sidebar_row_gap() / 2,
		Button {
			row = true,
			id = id,
			w_full = true,
			h = Metrics.sidebar_row() - Metrics.sidebar_row_gap(),
			pl = "$space.4",
			pr = "$space.4",
			py = 0,
			gap = "$space.4",
			items = "center",
			justify = "start",
			relative = true,
			rounded = "$radius.md",
			bg = function(): string
				return if row:get().active then "$selection.item" else TRANSPARENT
			end,
			cursor = "pointer",
			hover = HOVER_STYLE,
			active = PRESSED_STYLE,
			focus = RING,
			description = function(): string
				return (row:get().level :: Level).name
			end,
			on_click = function()
				local item = row:peek().level :: Level
				dispatch("open_level", {
					project = project,
					workspace = item.workspace,
					commit = item.commit,
				})
			end,
			ui.div {
				id = `level-circle-{key}`,
				w = Metrics.status(),
				h = Metrics.status(),
				shrink = 0,
				items = "center",
				justify = "center",
				Icon.view("branch", Metrics.status()),
			},
			ui.text {
				id = `level-label-{key}`,
				function(): string
					return (row:get().level :: Level).label
				end,
				literal = true,
				font = if row:peek().path == nil then "$font.mono" else nil,
				grow = 1,
				min_w = 0,
				text_size = "$reviu.font.size.12",
				color = "$text.secondary",
				truncate = true,
			},
			stats_row(row),
		},
	}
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
	local button = Button {
		row = true,
		id = id,
		w_full = true,
		h = Metrics.sidebar_row() - Metrics.sidebar_row_gap(),
		pl = "$space.4",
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
		cursor = function(): Cursor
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
		context_menu_style = Menu.STYLE,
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
			font = if first.path == nil then "$font.mono" else nil,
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
				return (row:get().levels or 0) > 0
			end, function(): Node
				return ui.button {
					id = if first.live then `levels-{first.name}` else `levels-{project}/{first.name}`,
					shrink = 0,
					h = Metrics.stack_more_height(),
					px = "$space.1",
					py = 0,
					gap = "$space.1",
					items = "center",
					rounded = "$radius.sm",
					bg = TRANSPARENT,
					color = "$text.tertiary",
					cursor = "pointer",
					hover = { bg = "$hover" },
					active = { bg = "$pressed" },
					focus = RING,
					description = function(): string
						local item = row:get()
						local count = item.levels or 0
						return if item.levels_open then `Ocultar {count} niveles` else `Mostrar {count} niveles`
					end,
					on_click = function()
						dispatch("toggle_levels", { project = project, workspace = row:peek().name })
					end,
					Icon.view("branch", Metrics.level_toggle_icon()),
					ui.text {
						function(): string
							return `{row:get().levels or 0}`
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
			stats_row(row),
		},
	}
	return ui.div {
		w_full = true,
		shrink = 0,
		gap = 0,
		items = "stretch",
		pl = function(): number
			local stacked = not empty and row:get().stacked == true
			return stack_indent() * (if stacked then 2 else 1)
		end,
		py = Metrics.sidebar_row_gap() / 2,
		button,
	}
end

local function project_menu(project: SidebarProject, dispatch: (kind: string, value: any?) -> ()): { Node }
	return {
		Menu.title(project.name),
		Menu.item {
			label = "Quitar de la lista",
			disabled = not project.removable,
			on_click = function()
				dispatch("forget_project", project.path)
			end,
		},
	}
end

-- A project with nothing to list keeps its menu and tooltip, but neither folds
-- nor reacts to the pointer: there is nothing to show or hide.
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
	local function header(inert: boolean): Node
		return Button {
			id = `project-{project.path}`,
			row = true,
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
			cursor = if inert then "default" else "pointer",
			hover = if inert then nil else HOVER_STYLE,
			active = if inert then nil else PRESSED_STYLE,
			focus = RING,
			tooltip = Tooltip.view(function(): string
				local p = current:get()
				if p.state == "failed" and p.error ~= nil and p.error ~= "" then
					return p.error
				end
				return p.display_path
			end),
			on_click = if inert
				then nil
				else function()
					dispatch("toggle_project", project.path)
				end,
			context_menu = function()
				return project_menu(current:get(), dispatch)
			end,
			context_menu_style = Menu.STYLE,
			ui.div {
				id = `project-chevron-{project.path}`,
				w = Metrics.status(),
				h = Metrics.status(),
				shrink = 0,
				items = "center",
				justify = "center",
				rotate = chevron_rotation(open),
				if inert then nil else Icon.view("chevR", Metrics.chevron()),
			},
			ui.text {
				id = `project-name-{project.path}`,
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
				return current:get().state == "failed"
			end, ui.text {
				id = `project-unavailable-{project.path}`,
				"No disponible",
				text_size = "$reviu.font.size.12",
				color = "$text.tertiary",
				shrink = 0,
			}),
		}
	end
	return ui.show(function(): boolean
		return current:get().inert
	end, function(): Node
		return header(true)
	end, function(): Node
		return header(false)
	end)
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
	local button = Button {
		id = `empty-{project.path}`,
		row = true,
		w_full = true,
		h = Metrics.empty_row(),
		pl = "$space.4",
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
	return ui.div {
		w_full = true,
		shrink = 0,
		gap = 0,
		items = "stretch",
		mt = "$space.3",
		pl = function(): number
			return stack_indent()
		end,
		button,
	}
end

local function titlebar_inset(): number
	local area = ui.window.titlebar_area:get()
	return if area then area.x + Metrics.block() else Metrics.inset()
end

-- Where the reopen button clears the native controls, which float over the rail.
local function collapsed_inset(): number
	local area = ui.window.titlebar_area:get()
	if area then
		return math.max(area.x + Metrics.block() - Width.rail(), Metrics.inset())
	end
	return Metrics.inset()
end

local REOPEN_SIZE = 24
local TITLEBAR_HEIGHT = 44
local PANEL_BORDER = 1

-- The title bar over the panel. `held` keeps it at full height at once while the
-- workspace header lives in it; otherwise it only exists while the sidebar folds.
local function titlebar(collapse: State<number>, held: () -> boolean, on_reopen: () -> (), content: Node): Node
	return ui.row {
		id = "titlebar",
		w_full = true,
		h = function(): number
			return if held() then TITLEBAR_HEIGHT else TITLEBAR_HEIGHT * collapse:get()
		end,
		opacity = function(): number
			return if held() then 1 else collapse:get()
		end,
		overflow = "hidden",
		shrink = 0,
		-- Open, the title lines up with the panel's content, inside its 1 pt border.
		pl = function(): number
			local t = collapse:get()
			return (Metrics.inset() + PANEL_BORDER) * (1 - t) + collapsed_inset() * t
		end,
		gap = 0,
		items = "center",
		window_drag = true,
		ui.show(function(): boolean
			return collapse:get() > 0
		end, function(): Node
			return ui.row {
				w = function(): number
					return (REOPEN_SIZE + Metrics.block()) * collapse:get()
				end,
				h = REOPEN_SIZE,
				shrink = 0,
				overflow = "hidden",
				items = "center",
				IconAction {
					id = "sidebar-reopen",
					label = "Expandir barra lateral",
					tooltip = "Expandir barra lateral",
					size = REOPEN_SIZE,
					icon = Icon.view("sidebar-simple", 14),
					on_click = on_reopen,
				},
			}
		end),
		content,
	}
end

local function rail_button(project: SidebarProject, item: Item, launch: () -> Launch?, dispatch: (kind: string, value: any?) -> ()): Node
	local key = status_key(item.status, item.working)
	local level = if item.path == nil then item.level else nil
	local click: (() -> ())? = nil
	if level ~= nil then
		click = function()
			dispatch("open_level", { project = project.path, workspace = level.workspace, commit = level.commit })
		end
	elseif not item.working then
		click = function()
			dispatch("open_project_workspace", { project = project.path, workspace = item.name })
		end
	end
	return Button {
		id = if project.live then `rail-workspace-{item.name}` else `rail-workspace-{project.path}/{item.name}`,
		row = true,
		w = "$reviu.size.sidebarRow",
		h = "$reviu.size.sidebarRow",
		p = 0,
		gap = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.md",
		bg = if item.active then "$selection.item" else TRANSPARENT,
		cursor = if item.working then "default" else "pointer",
		opacity = if item.working then 0.5 elseif item.hidden then 0.55 else 1,
		hover = if item.working then nil else HOVER_STYLE,
		active = if item.working then nil else PRESSED_STYLE,
		focus = RING,
		label = if level ~= nil then level.label else item.name,
		tooltip = if level ~= nil then level.name else item.name,
		description = STATUS_LABEL[key],
		on_click = click,
		context_menu = if level ~= nil then nil else function()
			return workspace_context_items(item, project.path, launch(), dispatch)
		end,
		context_menu_style = Menu.STYLE,
		StatusCircle.view(function(): StatusCircle.Status
			return key
		end, Metrics.status()),
	}
end

local function rail_project(project: SidebarProject, launch: () -> Launch?, dispatch: (kind: string, value: any?) -> ()): Node
	local folder = IconAction {
		id = `rail-project-{project.path}`,
		label = project.name,
		tooltip = project.display_path,
		size = "$reviu.size.sidebarRow",
		icon = Icon.view(if project.folded then "folder" else "folder-open", 14),
		inert = project.inert,
		on_click = function()
			dispatch("toggle_project", project.path)
		end,
		context_menu = function()
			return project_menu(project, dispatch)
		end,
		context_menu_style = Menu.STYLE,
	}
	-- Folded or open, every project sits in the same full-width column so its icons share one axis.
	local column: { [any]: any } = { w_full = true, items = "center", gap = "$space.2", folder }
	if project.folded then
		return ui.column(column)
	end
	for _, item in project.rows do
		table.insert(column, rail_button(project, item, launch, dispatch))
	end
	for _, item in project.bookmark_rows or {} do
		table.insert(column, rail_button(project, item, launch, dispatch))
	end
	return ui.column(column)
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
		visibility_label = item.visibility_label,
		stats = item.stats,
		stacked = item.stacked == true,
		more = item.more or 0,
		open = item.open == true,
		levels = item.levels or 0,
		levels_open = item.levels_open == true,
		level = item.level,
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
		local connectors = ui.computed(function(): { Connector }
			return current:get().connectors or {}
		end)
		local empty_items = ui.computed(function(): { WorkspaceItem }
			local data = current:get()
			local visible: { WorkspaceItem } = {}
			for _, item in data.empty do
				table.insert(visible, copy_item(item, data.live))
			end
			return visible
		end)
		local bookmark_items = ui.computed(function(): { WorkspaceItem }
			local data = current:get()
			local visible: { WorkspaceItem } = {}
			for _, item in data.bookmark_rows or {} do
				table.insert(visible, copy_item(item, data.live))
			end
			return visible
		end)
		local bookmark_connectors = ui.computed(function(): { Connector }
			return current:get().bookmark_connectors or {}
		end)
		local function connectors_layer(edges: State<{ Connector }>): Node
			return ui.div {
				absolute = true,
				left = 0,
				top = 0,
				right = 0,
				bottom = 0,
				-- A hovered or selected row's translucent fill must not tint the connector.
				z = 1,
				pointer_events = "none",
				aria_hidden = true,
				ui.each(edges, function(edge: Connector, _index: number, row: State<Connector>): Node
					local suffix = if current:peek().live then edge.name else `{project.path}/{edge.name}`
					return connector_row(suffix, row)
				end, {
					key = function(edge: Connector): string
						return edge.name
					end,
					direction = "column",
					w_full = true,
					gap = 0,
				}),
			}
		end
		local function listed_rows(rows: State<{ WorkspaceItem }>): Node
			return ui.each(rows, function(
				_item: WorkspaceItem,
				_index: number,
				row: State<WorkspaceItem>
			): Node
				if row:peek().level ~= nil then
					return level_row(project.path, row, dispatch)
				end
				return workspace_row(project.path, row, launch, dispatch)
			end, {
				key = function(item: WorkspaceItem): string
					return item.name
				end,
				direction = "column",
				w_full = true,
				gap = 0,
			})
		end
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
					project_tree(project, current),
					connectors_layer(connectors),
					listed_rows(items),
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
					ui.show(function(): boolean
						return #bookmark_items:get() > 0
					end, function(): Node
						return ui.column {
							w_full = true,
							gap = 0,
							items = "stretch",
							ui.text {
								"Bookmarks",
								id = `bookmark-section-{project.path}`,
								heading = 3,
								pl = stack_indent(),
								pt = "$space.3",
								pb = "$space.1",
								text_size = "$font.size.sm",
								color = "$text.tertiary",
							},
							ui.div {
								w_full = true,
								relative = true,
								gap = 0,
								items = "stretch",
								connectors_layer(bookmark_connectors),
								listed_rows(bookmark_items),
							},
						}
					end),
				},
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
		h = TITLEBAR_HEIGHT,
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
		row = true,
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
			id = "inicio-count",
			function(): string
				local home = read().home
				return if home then home.inicio_count or "" else ""
			end,
			min_w = "$space.5",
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

	local function update_details(rail: boolean): Node
		return ui.show(function(): boolean
			return is_collapsed() == rail and read().update ~= nil
		end, function(): Node
			return UpdateDetails {
				rail = rail,
				read = function(): UpdateDetails.Details? return read().update end,
				dispatch = dispatch,
			}
		end)
	end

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
		update_details(false),
		settings_button,
	}

	local function reveal(): number
		return 1 - opts.collapse:get()
	end

	-- Folded, the sidebar keeps every way to navigate as icons.
	local rail = ui.column {
		id = "sidebar-rail",
		absolute = true,
		left = 0,
		top = 0,
		bottom = 0,
		w = Width.rail,
		gap = "$space.2",
		items = "center",
		pb = "$space.3",
		opacity = function(): number
			return opts.collapse:get()
		end,
		pointer_events = function(): "none" | "auto"
			return if is_collapsed() then "auto" else "none"
		end,
		ui.div { w_full = true, h = TITLEBAR_HEIGHT, shrink = 0, window_drag = true },
		IconAction {
			id = "rail-search",
			label = "Buscar",
			tooltip = "Abrir la paleta de comandos",
			size = "$reviu.size.sidebarRow",
			icon = Icon.view("search", 14),
			on_click = function()
				dispatch("palette_open")
			end,
		},
		IconAction {
			id = "rail-inicio",
			label = "Inicio",
			tooltip = "Inicio",
			size = "$reviu.size.sidebarRow",
			icon = Icon.view("house", 14),
			on_click = function()
				dispatch("go_home")
			end,
		},
		ui.scroll {
			id = "sidebar-rail-list",
			w_full = true,
			grow = 1,
			basis = 0,
			min_h = 0,
			pt = "$space.4",
			scrollbar = false,
			ui.each(projects, function(project: SidebarProject): Node
				return rail_project(project, launch, dispatch)
			end, {
				key = function(project: SidebarProject): string
					return project.path
				end,
				direction = "column",
				w_full = true,
				items = "center",
				gap = "$space.4",
			}),
		},
		update_details(true),
		IconAction {
			id = "rail-settings",
			label = "Ajustes",
			tooltip = "Ajustes",
			size = "$reviu.size.sidebarRow",
			icon = Icon.view("gear", 14),
			on_click = function()
				dispatch("open_settings")
			end,
		},
	}

	return ui.column {
		id = "sidebar",
		relative = true,
		w = function(): number
			local rail_w = Width.rail()
			return rail_w + (Width.sidebar() - rail_w) * reveal()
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
		ui.show(function(): boolean
			return opts.collapse:get() > 0
		end, rail),
		ui.show(function(): boolean
			return not is_collapsed() and opts.collapse:get() <= 0
		end, Resize {
			id = "sidebar-resize",
			label = "Ancho de la barra lateral",
			side = "right",
			inset = true,
			width = Width.sidebar,
			min = Width.sidebar_min,
			max = Width.sidebar_max,
			focus = RING,
			on_live = Width.set_sidebar_live,
			on_commit = function(width: number)
				dispatch("set_sidebar_width", Width.commit_sidebar(width))
			end,
			on_reset = function()
				dispatch("set_sidebar_width", Width.reset_sidebar())
			end,
		}),
	}
end

return {
	STATUS_LABEL = STATUS_LABEL,
	RING = RING,
	TITLEBAR_HEIGHT = TITLEBAR_HEIGHT,
	status_key = status_key,
	context_items = context_items,
	titlebar = titlebar,
	restore_focus = restore_focus,
	view = view,
}
