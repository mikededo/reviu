--!strict
require("./theme")

-- Both themes use the same geometry. Resolve numeric values here for layout
-- calculations and for tokens outside zgx's standard aliases.
local function measure(name: string): number
	return ui.theme.get(name) :: number
end

local icon_gap = measure("reviu.space.3")
local compact = measure("reviu.space.compact")

return {
	body = measure("reviu.font.size.12"),
	bar = measure("reviu.size.bar"),
	row = measure("reviu.size.row"),
	inset = measure("reviu.size.contentInset"),
	icon_gap = icon_gap,
	group = measure("reviu.space.4"),
	compact = compact,
	unified_start = measure("reviu.size.unifiedGutter") + icon_gap,
	split_start = measure("reviu.size.gutter") + compact,
	block = measure("reviu.space.5"),
	section = measure("reviu.space.9"),
	page = measure("reviu.space.10"),
}
