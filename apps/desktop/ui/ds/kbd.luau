--!strict
-- A key hint as the palette and the menus draw it.
return function(text: string, id: string?): Node
	return ui.row {
		items = "center",
		justify = "center",
		h = 18,
		min_w = 18,
		px = "$space.2",
		shrink = 0,
		border = 1,
		border_color = "$border.strong",
		rounded = "$radius.sm",
		aria_hidden = true,
		ui.text {
			id = id,
			text,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.xs",
			color = "$text.secondary",
		},
	}
end

