--!strict
-- A theme at a glance: its own window, sidebar and sheet with diff bands,
-- drawn from the theme's values instead of the applied ones.

require("../../ds/theme")
local Model = require("./model")

export type Props = {
	base: string,
	tokens: { [string]: string }?,
}

return function(props: Props): Node
	local function paint(name: string): string
		return Model.effective_token(props.base, props.tokens, name)
	end
	local function bar(token: string, w: number): Node
		return ui.div { w = w, h = 3, shrink = 0, rounded = "$radius.full", bg = paint(token) }
	end
	local function code_row(bars: { Node }): Node
		return ui.row {
			w_full = true,
			h = 3,
			shrink = 0,
			pl = 9,
			gap = 4,
			items = "center",
			table.unpack(bars),
		}
	end
	local function band(token: string, background: string, w: number): Node
		return ui.row {
			w_full = true,
			h = 9,
			shrink = 0,
			pl = 9,
			items = "center",
			bg = paint(background),
			bar(token, w),
		}
	end
	return ui.row {
		w_full = true,
		h_full = true,
		gap = 0,
		items = "stretch",
		bg = paint("reviu.window"),
		overflow = "hidden",
		aria_hidden = true,
		ui.column {
			w = 36,
			shrink = 0,
			pt = 12,
			pl = 9,
			gap = 6,
			items = "start",
			bg = paint("reviu.sidebar"),
			bar("reviu.accent", 16),
			bar("reviu.text.tertiary", 18),
			bar("reviu.text.tertiary", 12),
			bar("reviu.text.tertiary", 15),
		},
		ui.column {
			grow = 1,
			shrink = 1,
			min_w = 0,
			mt = 8,
			pt = 10,
			gap = 5,
			items = "stretch",
			border_sides = { 1, 0, 0, 1 },
			border_color = paint("reviu.line"),
			bg = paint("reviu.surface"),
			code_row({
				bar("reviu.syntax.keyword", 14),
				bar("reviu.syntax.function", 24),
				bar("reviu.syntax.text", 10),
			}),
			code_row({ bar("reviu.syntax.text", 8), bar("reviu.syntax.string", 28) }),
			ui.column {
				w_full = true,
				gap = 0,
				items = "stretch",
				band("reviu.del", "reviu.del.bg", 34),
				band("reviu.add", "reviu.add.bg", 46),
			},
			code_row({
				bar("reviu.syntax.type", 18),
				bar("reviu.syntax.number", 8),
				bar("reviu.syntax.comment", 26),
			}),
		},
	}
end
