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
	branch: boolean,
	spine: { starts_at_marker: boolean, ends_at_marker: boolean }?,
	elbow: boolean,
	branch_rows: number,
}
export type Model = { levels: { Level } }
type Dispatch = (string, any?) -> ()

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

local function marker(level: Level, trunk: boolean): Node
	local row = row_height()
	local circle = marker_size()
	local line = Metrics.connector()
	local step = if level.branch then indent() else 0
	local parts: { Node } = {}
	local function segment(id: string, left: number, top: number, bottom: number)
		if bottom - top <= 0 then
			return
		end
		table.insert(parts, ui.div {
			id = id,
			absolute = true,
			left = left - line / 2,
			top = top,
			w = line,
			h = bottom - top,
			bg = "$reviu.stack.connector",
		})
	end
	-- Lines meet a ring at its edge and never cross it: a hollow trunk or a soft marker
	-- would show them through.
	local ring_top = (row - circle) / 2
	local ring_bottom = ring_top + circle
	local spine = level.spine
	if spine then
		if level.branch then
			-- The marker sits off the spine: the spine runs on to meet the elbow at the centre.
			local top = if spine.starts_at_marker then row / 2 else 0
			local bottom = if spine.ends_at_marker then row / 2 else row
			segment(`stack-spine-{level.index}`, circle / 2, top, bottom)
		else
			if not spine.starts_at_marker then
				segment(`stack-spine-{level.index}-above`, circle / 2, 0, ring_top)
			end
			if not spine.ends_at_marker then
				segment(`stack-spine-{level.index}-below`, circle / 2, ring_bottom, row)
			end
		end
	end
	if level.branch_rows > 0 then
		-- From this branch's ring down to its parent's ring, in the same column.
		segment(
			`stack-connector-{level.index}`,
			indent() + circle / 2,
			ring_bottom,
			level.branch_rows * row + ring_top
		)
	elseif level.elbow then
		table.insert(parts, ui.div {
			id = `stack-connector-{level.index}`,
			absolute = true,
			left = circle / 2 + line / 2,
			top = row / 2 - line / 2,
			w = indent() - circle / 2 - line / 2,
			h = line,
			bg = "$reviu.stack.connector",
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
	local function row(level: Level, open: State<boolean>): Node
		return Button {
			id = `stack-level-{level.index}`,
			row = true,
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
			marker(level, false),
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

	local function trunk_row(level: Level): Node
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
			marker(level, true),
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
				label = "Stack",
				tooltip = "Stack",
				-- The title bar leaves no room above, and below the tip would cover the open
				-- stack: beside the button it stays clear of it.
				tooltip_placement = { side = "right", align = "center", offset = 6 },
				expanded = open,
				-- A square of the control height, so the full radius makes a circle.
				w = "$control.height",
				h = "$control.height",
				shrink = 0,
				p = 0,
				items = "center",
				justify = "center",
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
					for position = #data.levels, 1, -1 do
						local level = data.levels[position]
						if level.index == 0 then
							table.insert(rows, trunk_row(level))
						else
							table.insert(rows, row(level, open))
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
