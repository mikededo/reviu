--!strict
-- Shared 14-point seen checkbox for file headers and tree rows.

require("./theme")
local Checkbox = require("./checkbox_shape")
local Tooltip = require("./tooltip")

export type Props = {
	seen: boolean | (() -> boolean),
	tooltip: string | (() -> string)?,
	disabled: (() -> boolean)?,
	on_toggle: () -> (),
	on_focus: (() -> ())?,
	on_blur: (() -> ())?,
}

local function reader(value: boolean | (() -> boolean)): () -> boolean
	if type(value) == "function" then
		return value :: () -> boolean
	end
	local fixed = value :: boolean
	return function(): boolean
		return fixed
	end
end

return ui.component(function(props: Props): Node
	local hovered = ui.use_state(false)
	local is_seen = reader(props.seen)
	local disabled = props.disabled
	local function is_disabled(): boolean
		return disabled ~= nil and disabled() == true
	end
	local function toggle()
		if is_disabled() then
			return
		end
		props.on_toggle()
	end
	local function rest_border(): string
		return if not is_disabled() and hovered:get() then "$text.tertiary" else Checkbox.stroke
	end
	local tip = props.tooltip
	local tooltip = if tip ~= nil then Tooltip.view(tip) else nil
	return ui.div {
		w = 14,
		h = 14,
		p = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		role = "checkbox",
		label = "Marcar como visto",
		checked = is_seen,
		focusable = true,
		disabled = is_disabled,
		selectable = false,
		cursor = "pointer",
		rounded = Checkbox.radius,
		border = 1,
		bg = function(): string
			return if is_seen() then Checkbox.checked_fill else "transparent"
		end,
		border_color = function(): string
			return if is_seen() then Checkbox.checked_stroke else rest_border()
		end,
		color = "$reviu.add",
		opacity = function(): number
			return if is_disabled() then 0.45 else 1
		end,
		focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
		tooltip = tooltip,
		tooltip_delay = if tooltip ~= nil then Tooltip.delay else nil,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		on_focus = props.on_focus,
		on_blur = props.on_blur,
		on_click = toggle,
		ui.show(is_seen, function(): Node
			return Checkbox.mark(10)
		end),
	}
end)
