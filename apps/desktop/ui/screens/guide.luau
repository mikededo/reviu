--!strict
local Empty = require("../guide/empty")

local function view(): Node
	return ui.column {
		id = "guide",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "stretch",
		gap = 0,
		bg = "$surface.base",
		Empty.view(),
	}
end

return {
	view = view,
}
