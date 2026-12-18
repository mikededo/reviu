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
	status = function(): number
		return 14
	end,
	chevron = function(): number
		return 10
	end,
	connector = function(): number
		return 1
	end,
	connector_radius = function(): number
		return 3
	end,
	sidebar_row = function(): number
		return measure("reviu.size.sidebarRow")
	end,
	stack_more_height = function(): number
		return 20
	end,
	empty_row = function(): number
		return 24
	end,
	empty_gap = function(): number
		return measure("reviu.space.3")
	end,
	hairline = function(): number
		return 1
	end,
	stack_row = function(): number
		return measure("reviu.size.bar")
	end,
	stack_marker = function(): number
		return 16
	end,
	stack_marker_dot = function(): number
		return 5
	end,
	stack_width = function(): number
		return 338
	end,
	stack_radius = function(): number
		return 12
	end,
	-- Feedback notices scroll past this, so the send row stays on screen at
	-- the minimum window height.
	notices = function(): number
		return measure("reviu.space.10") * 2
	end,
}
