--!strict
-- An action in a line of text about the guide.

local Button = require("../ds/button")
require("../ds/theme")

local function inline_action(id: string, label: string | (() -> string), on_click: () -> ()): Node
	return Button {
		id = id,
		h = 24,
		px = "$space.3",
		py = 0,
		gap = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.full",
		bg = "transparent",
		color = "$reviu.accent.ink",
		cursor = "pointer",
		hover = { bg = "$reviu.accent.soft" },
		active = { bg = "$pressed" },
		focus = { outline = 2, outline_offset = 1, outline_color = "$focus.ring", border = 0 },
		on_click = on_click,
		ui.text {
			label,
			literal = true,
			text_size = "$font.size.md",
			weight = "$font.weight.medium",
		},
	}
end

return inline_action
