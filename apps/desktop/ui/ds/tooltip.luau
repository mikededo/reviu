--!strict
require("./theme")

local function view(label: string | (() -> string)): Node
	return ui.column {
		max_w = 320,
		px = "$space.3",
		py = "$space.2",
		bg = "$reviu.tooltip.bg",
		rounded = "$radius.md",
		ui.text {
			label,
			literal = true,
			align = "center",
			font = "$font.sans",
			wrap = true,
			text_size = "$font.size.sm",
			color = "$reviu.tooltip.text",
		},
	}
end

return { view = view, delay = 1000 }
