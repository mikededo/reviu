--!strict
require("./theme")

-- Both themes use the same geometry. Resolve numeric values here for layout
-- calculations and for tokens outside zgx's standard aliases.
local function measure(name: string): number
	return ui.theme.get(name) :: number
end

return {
	body = function(): number
		return measure("reviu.font.size.12")
	end,
	bar = function(): number
		return measure("reviu.size.bar")
	end,
	row = function(): number
		return measure("reviu.size.row")
	end,
	inset = function(): number
		return measure("reviu.size.contentInset")
	end,
	icon_gap = function(): number
		return measure("reviu.space.3")
	end,
	group = function(): number
		return measure("reviu.space.4")
	end,
	compact = function(): number
		return measure("reviu.space.compact")
	end,
	unified_start = function(): number
		return measure("reviu.size.unifiedGutter") + measure("reviu.space.3")
	end,
	split_start = function(): number
		return measure("reviu.size.gutter") + measure("reviu.space.compact")
	end,
	block = function(): number
		return measure("reviu.space.5")
	end,
	section = function(): number
		return measure("reviu.space.9")
	end,
	page = function(): number
		return measure("reviu.space.10")
	end,
}
