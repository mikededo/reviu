--!strict
-- A theme at a glance: its own window, panel and diff lines, drawn from the
-- theme's values instead of the applied ones.

require("../../ds/theme")
local Model = require("./model")

export type Props = {
	base: string,
	tokens: { [string]: string }?,
}

local W = 48
local H = 32
local SIDE = 13

return function(props: Props): Node
	local function paint(name: string): string
		return Model.effective_token(props.base, props.tokens, name)
	end
	local function line(token: string, w: number): Node
		return ui.div { w = w, h = 2, shrink = 0, rounded = "$radius.full", bg = paint(token) }
	end
	return ui.row {
		w = W,
		h = H,
		shrink = 0,
		gap = 0,
		items = "stretch",
		rounded = "$radius.md",
		border = 1,
		border_color = "$border.strong",
		bg = paint("reviu.window"),
		overflow = "hidden",
		aria_hidden = true,
		ui.column {
			w = SIDE,
			shrink = 0,
			pt = 6,
			pl = "$space.2",
			gap = 3,
			items = "start",
			bg = paint("reviu.sidebar"),
			line("reviu.accent", 5),
			line("reviu.text.tertiary", 5),
			line("reviu.text.tertiary", 5),
		},
		ui.column {
			grow = 1,
			mt = 3,
			pt = "$space.2",
			pl = "$space.2",
			gap = 3,
			items = "start",
			border_sides = { 1, 0, 0, 1 },
			border_color = paint("reviu.line"),
			bg = paint("reviu.surface"),
			line("reviu.text.primary", 18),
			line("reviu.del", 12),
			line("reviu.add", 22),
			line("reviu.syntax.keyword", 9),
		},
	}
end
