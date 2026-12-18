--!strict
local Button = require("../ds/button")
local Icon = require("../ds/icon")
local Metrics = require("../ds/metrics")

type Level = {
	index: number,
	title: string,
	active: boolean,
	base: string,
	head: string?,
	parent: number?,
	branch: boolean,
}
export type Model = { levels: { Level } }
type Dispatch = (string, any?) -> ()

type LevelLayout = {
	branch: boolean,
	parent_branch: boolean,
}

local RING: Styles = { outline = 2, outline_offset = -2, outline_color = "$focus.ring" }

local function row_height(): number
	return Metrics.stack_row()
end

local function marker_size(): number
	return Metrics.stack_marker()
end

local function indent(): number
	return marker_size() + Metrics.group()
end

local function level_layouts(levels: { Level }): { [number]: LevelLayout }
	local layouts: { [number]: LevelLayout } = {}
	for _, level in levels do
		local parent = if level.parent ~= nil then levels[level.parent + 1] else nil
		layouts[level.index] = {
			branch = level.branch == true,
			parent_branch = parent ~= nil and parent.branch == true,
		}
	end
	return layouts
end

local function marker(level: Level, layout: LevelLayout, first: boolean, trunk: boolean): Node
	local row = row_height()
	local circle = marker_size()
	local line = Metrics.connector()
	local step = if layout.branch then indent() else 0
	local top = if first then row / 2 else 0
	local bottom = if trunk then row / 2 else row
	local parts: { Node } = {
		ui.div {
			id = `stack-spine-{level.index}`,
			absolute = true,
			left = circle / 2 - line / 2,
			top = top,
			w = line,
			h = bottom - top,
			bg = "$border.strong",
		},
	}
	if layout.branch and layout.parent_branch then
		local rows = level.index - (level.parent or level.index)
		table.insert(parts, ui.div {
			id = `stack-connector-{level.index}`,
			absolute = true,
			left = indent() + circle / 2 - line / 2,
			top = row / 2,
			w = line,
			h = rows * row,
			bg = "$border.strong",
		})
	elseif layout.branch then
		table.insert(parts, ui.div {
			id = `stack-connector-{level.index}`,
			absolute = true,
			left = circle / 2 - line / 2,
			top = row / 2 - line / 2,
			w = indent() - circle / 2 + line / 2,
			h = line,
			bg = "$border.strong",
		})
	end
	table.insert(parts, ui.div {
		id = `stack-marker-{level.index}`,
		absolute = true,
		left = step,
		top = (row - circle) / 2,
		size = circle,
		rounded = "$radius.full",
		items = "center",
		justify = "center",
		bg = if trunk then "transparent" else "$reviu.accent.soft",
		border = if trunk then 1 else 0,
		border_color = "$border.strong",
		if not trunk then ui.div { size = Metrics.stack_marker_dot(), rounded = "$radius.full", bg = "$reviu.accent.ink" } else nil,
	})
	return ui.div {
		w = circle + step,
		h = row,
		shrink = 0,
		relative = true,
		aria_hidden = true,
		table.unpack(parts),
	}
end

local function view(read: () -> Model?, dispatch: Dispatch): Node
	local function row(level: Level, layout: LevelLayout, first: boolean, open: State<boolean>): Node
		return Button {
			id = `stack-level-{level.index}`,
			label = `Nivel {level.index}, {level.title}`,
			description = if level.active then "Workspace actual" else nil,
			tooltip = level.title,
			h = row_height(),
			w_full = true,
			shrink = 0,
			px = "$space.4",
			py = 0,
			items = "center",
			justify = "start",
			gap = "$space.4",
			bg = "transparent",
			cursor = "pointer",
			hover = { bg = "$hover" },
			active = { bg = "$pressed" },
			focus = RING,
			on_click = function()
				open:set(false)
				dispatch("select_comparison", {
					kind = "range",
					base = level.base,
					head = level.head,
				})
			end,
			marker(level, layout, first, false),
			ui.text {
				level.title,
				literal = true,
				font = "$font.sans",
				text_size = "$font.size.md",
				weight = if level.active then "$font.weight.medium" else "$font.weight.regular",
				color = if level.active then "$text.primary" else "$text.secondary",
				truncate = true,
				min_w = 0,
				grow = 1,
			},
		}
	end

	local function trunk_row(level: Level, layout: LevelLayout, first: boolean): Node
		return ui.row {
			id = "stack-trunk",
			h = row_height(),
			w_full = true,
			shrink = 0,
			px = "$space.4",
			py = 0,
			items = "center",
			justify = "start",
			gap = "$space.4",
			marker(level, layout, first, true),
			ui.text {
				level.title,
				literal = true,
				font = "$font.mono",
				text_size = "$font.size.md",
				color = "$text.secondary",
				truncate = true,
				min_w = 0,
				grow = 1,
			},
		}
	end

	return ui.show(function(): boolean
		return read() ~= nil
	end, function(): Node
		local open = ui.use_state(false)
		return ui.popover {
			open = open,
			anchor = Button {
				id = "workspace-stack",
				label = "Pila",
				tooltip = "Pila",
				expanded = open,
				h = "$control.height",
				shrink = 0,
				px = "$space.3",
				py = 0,
				gap = "$space.3",
				items = "center",
				cursor = "pointer",
				bg = "transparent",
				color = "$text.secondary",
				hover = { bg = "$hover", color = "$text.primary" },
				active = { bg = "$pressed" },
				focus = RING,
				on_click = ui.toggle(open),
				Icon.view("branch", 14),
			},
			placement = { side = "bottom", align = "start", offset = 6 },
			w = Metrics.stack_width(),
			p = "$space.2",
			bg = "$surface.overlay",
			border = 1,
			border_color = "$border",
			rounded = Metrics.stack_radius(),
			build = function(): Node
				local data = read()
				local rows: { Node } = {}
				if data then
					local layouts = level_layouts(data.levels)
					for position = #data.levels, 1, -1 do
						local level = data.levels[position]
						local layout = layouts[level.index]
						local first = position == #data.levels
						if level.index == 0 then
							table.insert(rows, trunk_row(level, layout, first))
						else
							table.insert(rows, row(level, layout, first, open))
						end
					end
				end
				return ui.scroll {
					id = "stack-timeline",
					h = math.min(#rows, 9) * row_height(),
					w_full = true,
					scrollbar = false,
					ui.column { w_full = true, gap = 0, rows },
				}
			end,
		}
	end)
end

return { view = view }
