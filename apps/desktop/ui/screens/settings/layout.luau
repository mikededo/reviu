--!strict
-- Settings page geometry: group titles line up with the row labels of the
-- bordered card below them, and rows divide with 1 pt rules.

require("../../ds/theme")
local Button = require("../../ds/button")
local Switch = require("../../ds/switch")

local M = {}

M.ROW_H = 44
local DESCRIBED_ROW_H = 52

-- Where a row's label starts, from the card's outer edge: its 1 pt border and
-- the rows' 12 pt inset. Titles and help text around a card start here too.
M.LABEL_INSET = 13

M.FOCUS = {
	outline = 2,
	outline_color = "$focus.ring",
	outline_offset = -2,
	border = 0,
} :: Styles

function M.rule(): Node
	return ui.div {
		w_full = true,
		h = 1,
		shrink = 0,
		bg = "$border",
		aria_hidden = true,
	}
end

function M.card(children: { Node }): Node
	return ui.column {
		w_full = true,
		rounded = "$radius.xl",
		border = 1,
		border_color = "$border",
		bg = "$surface.raised",
		overflow = "hidden",
		gap = 0,
		items = "stretch",
		table.unpack(children),
	}
end

function M.rows(rows: { Node }): Node
	local children: { Node } = {}
	for i, row in rows do
		if i > 1 then
			table.insert(children, M.rule())
		end
		table.insert(children, row)
	end
	return M.card(children)
end

function M.label(text: string): Node
	return ui.text {
		text,
		literal = true,
		grow = 1,
		shrink = 1,
		min_w = 0,
		truncate = true,
		text_size = "$font.size.md",
		color = "$text.primary",
	}
end

function M.section(title: string, card: Node, trailing: Node?): Node
	return ui.column {
		w_full = true,
		gap = "$space.3",
		items = "stretch",
		ui.row {
			w_full = true,
			h = "$control.height",
			shrink = 0,
			pl = M.LABEL_INSET,
			gap = "$space.4",
			items = "center",
			justify = "between",
			ui.text {
				title,
				literal = true,
				heading = 3,
				text_size = "$font.size.md",
				weight = "$font.weight.semibold",
				color = "$text.primary",
			},
			trailing,
		},
		card,
	}
end

function M.row(label: string, control: Node): Node
	return ui.row {
		w_full = true,
		min_h = M.ROW_H,
		px = "$space.5",
		py = "$space.2",
		gap = "$space.4",
		items = "center",
		M.label(label),
		control,
	}
end

export type SwitchRowProps = {
	id: string,
	label: string,
	description: string?,
	-- The description lists file patterns, which read in mono as paths do.
	patterns: boolean?,
	on: () -> boolean,
	on_toggle: () -> (),
}

function M.switch_row(props: SwitchRowProps): Node
	return Button {
		id = props.id,
		role = "switch",
		label = props.label,
		checked = props.on,
		w_full = true,
		min_h = if props.description then DESCRIBED_ROW_H else M.ROW_H,
		px = "$space.5",
		-- With the line's leading, 8 pt reads as the 12 pt inset at the sides.
		py = if props.description then "$space.4" else "$space.2",
		gap = "$space.4",
		items = "center",
		rounded = 0,
		bg = "transparent",
		color = "$text.primary",
		cursor = "pointer",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = M.FOCUS,
		on_click = props.on_toggle,
		if props.description then ui.column {
			grow = 1,
			shrink = 1,
			min_w = 0,
			gap = "$space.1",
			M.label(props.label),
			-- Wrapped detail as in Zeron's ds/split_button.luau, at the top of the
			-- Label scale: 11 pt under a 13 pt label reads as a footnote.
			ui.text {
				props.description,
				literal = true,
				font = if props.patterns then "$font.mono" else nil,
				weight = if props.patterns then "$font.weight.light" else nil,
				text_size = "$reviu.font.size.12",
				color = "$text.tertiary",
				wrap = true,
			},
		} else M.label(props.label),
		Switch { switch_id = props.id, on = props.on },
	}
end

return M
