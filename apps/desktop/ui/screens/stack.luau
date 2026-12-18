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

local ROW = 36
local CIRCLE = 16
local CENTER = CIRCLE / 2
local RING: Styles = { outline = 2, outline_offset = -2, outline_color = "$focus.ring" }

local function indent(): number
	return Metrics.group() + Metrics.compact()
end

local function marker(first: boolean, trunk: boolean, branch: boolean): Node
	local step = if branch then indent() else 0
	local top = if first then ROW / 2 else 0
	local bottom = if trunk then ROW / 2 else ROW
	return ui.div {
		w = CIRCLE + step,
		h = ROW,
		shrink = 0,
		relative = true,
		aria_hidden = true,
		ui.div {
			absolute = true,
			left = CENTER - 0.5,
			top = top,
			w = 1,
			h = bottom - top,
			bg = "$border.strong",
		},
		if branch then ui.div {
			absolute = true,
			left = CENTER,
			top = ROW / 2 - 0.5,
			w = step - CENTER,
			h = 1,
			bg = "$border.strong",
		} else nil,
		ui.div {
			absolute = true,
			left = step,
			top = (ROW - CIRCLE) / 2,
			size = CIRCLE,
			rounded = "$radius.full",
			items = "center",
			justify = "center",
			bg = if trunk then "transparent" else "$reviu.accent.soft",
			border = if trunk then 1 else 0,
			border_color = "$border.strong",
			if not trunk then ui.div { size = 5, rounded = "$radius.full", bg = "$reviu.accent.ink" } else nil,
		},
	}
end

local function view(read: () -> Model?, dispatch: Dispatch): Node
	local function row(level: Level, first: boolean, open: State<boolean>): Node
		return Button {
			id = `stack-level-{level.index}`,
			label = `Nivel {level.index}, {level.title}`,
			description = if level.active then "Workspace actual" else nil,
			tooltip = level.title,
			h = ui.raw(ROW, "timeline row with space for two short connectors"),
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
			marker(first, false, level.branch),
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

	local function trunk_row(level: Level, first: boolean): Node
		return ui.row {
			id = "stack-trunk",
			h = ui.raw(ROW, "timeline row with space for two short connectors"),
			w_full = true,
			shrink = 0,
			px = "$space.4",
			py = 0,
			items = "center",
			justify = "start",
			gap = "$space.4",
			marker(first, true, false),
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
			w = ui.raw(338, "stack timeline and a single-line subject"),
			p = "$space.2",
			bg = "$surface.overlay",
			border = 1,
			border_color = "$border",
			rounded = ui.raw(12, "same radius as the comparison picker"),
			build = function(): Node
				local data = read()
				local rows: { Node } = {}
				if data then
					for position = #data.levels, 1, -1 do
						local level = data.levels[position]
						local first = position == #data.levels
						if level.index == 0 then
							table.insert(rows, trunk_row(level, first))
						else
							table.insert(rows, row(level, first, open))
						end
					end
				end
				return ui.scroll {
					id = "stack-timeline",
					h = math.min(#rows, 9) * ROW,
					w_full = true,
					scrollbar = false,
					ui.column { w_full = true, gap = 0, rows },
				}
			end,
		}
	end)
end

return { view = view }
