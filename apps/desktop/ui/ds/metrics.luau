--!strict
require("./theme")

-- Both themes use the same geometry. Resolve numeric values here for layout
-- calculations and for tokens outside zgx's standard aliases.
local function measure(name: string): number
	return ui.theme.get(name) :: number
end

local code_char = ui.computed(function(): number
	local sample = string.rep("0", 100)
	return ui.measure_text(sample, {
		size = measure("reviu.font.size.12"),
		font = ui.theme.get("font.mono"),
		weight = measure("font.weight.light"),
	}).w / #sample
end)

local function number_width(minimum: number, digits: number, pad: number): number
	return if digits > 5 then math.max(minimum, math.ceil(digits * code_char:get()) + pad) else minimum
end

local function gutter(digits: number?): number
	return number_width(measure("reviu.size.gutter"), digits or 1, measure("space.1"))
end

return {
	code_char = code_char,
	number_width = number_width,
	gutter = gutter,
	body = function(): number
		return measure("reviu.font.size.12")
	end,
	bar = function(): number
		return measure("reviu.size.bar")
	end,
	-- The view pills (Cambios, Guía, Código) inside the 36 pt tab bar.
	view_pill = function(): number
		return 26
	end,
	-- How far the first view pill sits from the panel's inner edges, on both
	-- axes, so its round end can share the panel corner's centre. The pill is
	-- centred above the bar's 1 pt bottom border.
	view_pill_inset = function(): number
		return (measure("reviu.size.bar") - 1 - 26) / 2
	end,
	-- The main panel's corner, concentric with the first view pill: the pill's
	-- radius, its inset and the panel's 1 pt border.
	panel_radius = function(): number
		return 26 / 2 + (measure("reviu.size.bar") - 1 - 26) / 2 + 1
	end,
	row = function(): number
		return measure("reviu.size.row")
	end,
	inset = function(): number
		return measure("reviu.size.contentInset")
	end,
	-- From the window's edge to the sidebar's rows.
	sidebar_inset = function(): number
		return measure("space.4")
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
	-- Where a diff line's code starts. A file on one side only has one number column.
	code_start = function(layout: string, one_sided: boolean, digits: number?): number
		local width = gutter(digits)
		if layout == "split" then
			return width + measure("reviu.space.compact")
		end
		return width * (if one_sided then 1 else 2) + measure("reviu.size.sign") + measure("reviu.space.3")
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
	-- Adjacent sidebar rows keep this much between their fills, so a hovered
	-- row never merges with the selected one. The row's pitch stays the same.
	sidebar_row_gap = function(): number
		return 1
	end,
	stack_more_height = function(): number
		return 20
	end,
	-- The branch icon inside a workspace row's level toggle, beside its count.
	level_toggle_icon = function(): number
		return 12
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
	-- The stack popover reads as a context menu's panel, but its rows are denser
	-- than a menu's: it lists a chain to scan at a glance, not actions to aim at.
	-- Its rings are the sidebar's status ring.
	stack_row = function(): number
		return 24
	end,
	stack_marker = function(): number
		return 14
	end,
	stack_marker_dot = function(): number
		return 4
	end,
	-- Feedback notices scroll past this, so the send row stays on screen at
	-- the minimum window height.
	notices = function(): number
		return measure("reviu.space.10") * 2
	end,
}
