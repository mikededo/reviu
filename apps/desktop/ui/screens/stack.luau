--!strict
local Button = require("../ds/button")
local Elbow = require("../ds/elbow")
local Icon = require("../ds/icon")
local Menu = require("../ds/menu")
local Metrics = require("../ds/metrics")

type Level = {
	index: number,
	-- Its identity: a refresh can insert or reorder levels.
	commit: string,
	title: string,
	active: boolean,
	-- The level the open comparison shows.
	shown: boolean,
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
			-- The marker sits off the spine: the spine runs on to meet the elbow, and where it
			-- starts there it starts below the elbow's arc.
			local top = if not spine.starts_at_marker then 0
				elseif level.elbow then row / 2 - line / 2 + Metrics.connector_radius() * 2
				else row / 2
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
		-- The parent sits below on the spine: its line comes up and turns right into this ring.
		table.insert(parts, Elbow(`stack-connector-{level.index}`, "below", function(): number
			return circle / 2 - line / 2
		end, function(): number
			return row / 2 - line / 2
		end, function(): number
			return indent() - (circle / 2 - line / 2)
		end))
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
	local function row(level: Level, live: State<Level>, open: State<boolean>): Node
		return Button {
			id = `stack-level-{level.index}`,
			row = true,
			label = `Nivel {level.index}, {level.title}`,
			description = if level.active then "Workspace actual" else nil,
			h = row_height(),
			w_full = true,
			shrink = 0,
			px = "$reviu.space.compact",
			py = 0,
			items = "center",
			justify = "start",
			gap = "$space.4",
			-- Concentric with the panel, as a context menu's rows.
			rounded = "$radius.md",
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
				weight = function(): string
					return if live:get().shown then "$font.weight.medium" else "$font.weight.regular"
				end,
				color = function(): string
					return if live:get().shown then "$text.primary" else "$text.secondary"
				end,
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
			px = "$reviu.space.compact",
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
				bg = function(): string
					return if open:get() then "$hover" else "transparent"
				end,
				color = function(): string
					return if open:get() then "$text.primary" else "$text.secondary"
				end,
				hover = { bg = "$hover", color = "$text.primary" },
				active = { bg = "$pressed" },
				focus = RING,
				on_click = ui.toggle(open),
				Icon.view("branch", 14),
			},
			placement = { side = "bottom", align = "start", offset = 6 },
			-- The context menu's panel: the same width, padding, corner and shadow.
			w = Menu.STYLE.w,
			p = Menu.STYLE.p,
			bg = Menu.STYLE.bg,
			border = Menu.STYLE.border,
			border_color = Menu.STYLE.border_color,
			rounded = Menu.STYLE.rounded,
			shadow = Menu.STYLE.shadow,
			build = function(): Node
				-- Top level first. The rows follow the model while the stack is
				-- open: a read that lands moves the mark, a refresh may add or
				-- reorder levels. As `code/feedback.luau`'s thread menu.
				local levels = ui.computed(function(): { Level }
					local data = read()
					local rows: { Level } = {}
					if data then
						for position = #data.levels, 1, -1 do
							table.insert(rows, data.levels[position])
						end
					end
					return rows
				end)
				return ui.scroll {
					id = "stack-timeline",
					h = function(): number
						return math.min(#levels:get(), 9) * row_height()
					end,
					w_full = true,
					scrollbar = false,
					ui.each(levels, function(level: Level, _: number, live: State<Level>): Node
						return if level.index == 0 then trunk_row(level) else row(level, live, open)
					end, {
						-- Everything a row draws but its mark: a level that only gains
						-- or loses the mark keeps its button, and the focus with it.
						-- Any other change builds the row again.
						key = function(level: Level): string
							local spine = level.spine
							return table.concat({
								tostring(level.index),
								level.commit,
								level.title,
								tostring(level.active),
								level.base,
								level.head or "",
								tostring(level.branch),
								if spine then `{spine.starts_at_marker}{spine.ends_at_marker}` else "",
								tostring(level.elbow),
								tostring(level.branch_rows),
							}, "\0")
						end,
						direction = "column",
						w_full = true,
						gap = 0,
					}),
				}
			end,
		}
	end)
end

return { view = view }
