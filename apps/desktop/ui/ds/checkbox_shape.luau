--!strict

local Icon = require("./icon")

local M = {}

M.radius = "$radius.sm"
M.stroke = "$reviu.line.strong"
M.checked_stroke = "$reviu.add.line"
M.checked_fill = "$reviu.add.gut"

function M.mark(size: number): Node
	return Icon.view("check", size, "$reviu.add")
end

function M.static(checked: boolean, size: number): Node
	return ui.div {
		w = size,
		h = size,
		shrink = 0,
		items = "center",
		justify = "center",
		role = "checkbox",
		checked = checked,
		focusable = false,
		selectable = false,
		rounded = M.radius,
		border = 1,
		border_color = if checked then M.checked_stroke else M.stroke,
		bg = if checked then M.checked_fill else "transparent",
		if checked then M.mark(size - 4) else nil,
	}
end

return M
