--!strict
require("../ds/theme")

local function app_number(name: string): number
	return ui.raw(ui.theme.get(name) :: number, `theme token {name} is not in the standard scale aliases`)
end

local SPACE_9 = app_number("reviu.space.9")
local SPACE_10 = app_number("reviu.space.10")

local function view(): Node
	return ui.column {
		id = "guide",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "start",
		gap = 0,
		px = SPACE_9,
		pt = SPACE_10,
		bg = "$surface.base",
		ui.text {
			"Guía no disponible",
			heading = 2,
			text_size = "$font.size.xl",
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
	}
end

return {
	view = view,
}
