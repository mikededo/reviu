--!strict
-- Decorative diff motif for empty states: the state's icon beside faint
-- added, removed and context lines. Visual only, never interactive.

local Icon = require("./icon")
require("./theme")

export type Props = {
	icon: Icon.Name,
}

local ICON = 18
local BAR_H = ui.raw(3, "the empty motif's diff line thickness")
local TICK_W = ui.raw(2, "the empty motif's diff gutter tick width")
local TICK_H = ui.raw(6, "the empty motif's diff gutter tick height")

local function diff_line(width: number, ink: string): Node
	return ui.row {
		items = "center",
		gap = "$space.2",
		ui.div {
			w = TICK_W,
			h = TICK_H,
			shrink = 0,
			rounded = "$radius.full",
			bg = ink,
		},
		ui.div {
			w = ui.raw(width, "the empty motif's diff line length"),
			h = BAR_H,
			shrink = 0,
			rounded = "$radius.full",
			bg = ink,
		},
	}
end

return function(props: Props): Node
	return ui.row {
		pointer_events = "none",
		selectable = false,
		aria_hidden = true,
		shrink = 0,
		items = "center",
		gap = "$space.4",
		Icon.view(props.icon, ICON, "$text.tertiary"),
		ui.column {
			items = "start",
			gap = "$space.2",
			diff_line(46, "$border"),
			diff_line(66, "$reviu.del.line"),
			diff_line(78, "$reviu.add.line"),
		},
	}
end
