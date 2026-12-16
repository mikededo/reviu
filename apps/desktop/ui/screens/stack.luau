--!strict
local Button = require("../ds/button")
local Icon = require("../ds/icon")

type Level = { index: number, title: string, active: boolean, base: string, head: string? }
export type Model = { label: string, levels: { Level } }
type Dispatch = (string, any?) -> ()

local ROW = 36
local RING: Styles = { outline = 2, outline_offset = -2, outline_color = "$focus.ring" }

local function marker(first: boolean, trunk: boolean): Node
	local function connector(visible: boolean): Node
		return ui.div { w = 1, h = ROW / 2 - 8, bg = if visible then "$border.strong" else "transparent" }
	end
	return ui.column {
		items = "center",
		justify = "center",
		gap = 0,
		shrink = 0,
		aria_hidden = true,
		connector(not first),
		ui.div {
			size = 16,
			rounded = "$radius.full",
			items = "center",
			justify = "center",
			bg = if trunk then "transparent" else "$reviu.accent.soft",
			border = if trunk then 1 else 0,
			border_color = "$border.strong",
			if not trunk then ui.div { size = 5, rounded = "$radius.full", bg = "$reviu.accent.ink" } else nil,
		},
		connector(not trunk),
	}
end

local function view(read: () -> Model?, dispatch: Dispatch): Node
	local function label(): string
		local data = read()
		return if data then data.label else ""
	end
	local function row(level: Level, first: boolean, open: State<boolean>): Node
		local trunk = level.index == 0
		return Button {
			id = `stack-level-{level.index}`,
			label = if trunk then `Base {level.title}` else `Nivel {level.index}, {level.title}`,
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
				dispatch("list_revisions", { kind = "range", base = level.base, head = level.head })
			end,
			marker(first, trunk),
			if not trunk then ui.text {
				tostring(level.index),
				color = if level.active then "$text.primary" else "$text.tertiary",
				text_size = "$font.size.md",
				shrink = 0,
			} else nil,
			ui.text {
				level.title,
				literal = true,
				font = if trunk then "$font.mono" else "$font.sans",
				text_size = "$font.size.md",
				weight = if level.active then "$font.weight.medium" else "$font.weight.regular",
				color = if level.active then "$text.primary" else "$text.secondary",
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
				label = function(): string
					return `Stack, {label()}`
				end,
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
				ui.text { label, text_size = "$font.size.md", weight = "$font.weight.medium" },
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
					for i, level in data.levels do
						table.insert(rows, row(level, i == 1, open))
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
