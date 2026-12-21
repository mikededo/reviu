--!strict
-- Context menus: a titled panel of quiet rows. Rows take the ghost button's
-- hover and pressed fills; zgx's default menu focus adds a ring and its own
-- fill, which read as a second, coloured selection.

local M = {}

local PANEL_PADDING = ui.raw(5, "menu panel padding")
local ROW_HEIGHT = ui.raw(28, "menu row height")
local ROW_X = "$reviu.space.compact"

local STYLE: Styles = {
	bg = "$surface.overlay",
	border = 1,
	border_color = "$border",
	p = PANEL_PADDING,
	w = ui.raw(264, "menu panel width"),
	-- Concentric with the rows: their 5 pt corners, the 5 pt padding and the
	-- 1 pt border.
	rounded = ui.raw(11, "menu panel radius"),
	shadow = "$shadow.md",
}

-- What the menu acts on, in mono, above its rows.
function M.title(text: string): Node
	return ui.div {
		w_full = true,
		shrink = 0,
		px = ROW_X,
		pt = "$space.3",
		pb = ui.raw(7, "menu title bottom padding"),
		aria_hidden = true,
		ui.text {
			text,
			literal = true,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
			truncate = true,
		},
	}
end

function M.item(props: {
	label: string,
	on_click: () -> (),
	disabled: boolean?,
}): Node
	return ui.menu_item {
		props.label,
		disabled = props.disabled,
		h = ROW_HEIGHT,
		px = ROW_X,
		rounded = "$radius.md",
		text_size = "$font.size.md",
		color = "$text.primary",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = { bg = "$hover", border = 0 },
		on_click = props.on_click,
	}
end

function M.separator(): Node
	return ui.div {
		w_full = true,
		shrink = 0,
		px = "$space.3",
		py = PANEL_PADDING,
		aria_hidden = true,
		ui.div { h = 1, w_full = true, bg = "$border" },
	}
end

M.STYLE = STYLE

return M
