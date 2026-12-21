--!strict
-- Icon-only action over ds/button, shared by the sidebar, comments panel and dialogs.

require("./theme")
local Button = require("./button")

export type Props = {
	id: string?,
	label: string | (() -> string),
	expanded: State<boolean>?,
	icon: Node,
	on_click: Props_on_click,
	size: number | string?,
	tooltip: (string | Node)?,
	description: (string | (() -> string))?,
	disabled: (() -> boolean)?,
	on_focus: (() -> ())?,
	on_blur: (() -> ())?,
	on_key: ((e: KeyEvent) -> boolean)?,
	-- Shown but not clickable: no pointer, hover or press, while focus and
	-- the context menu still work.
	inert: boolean?,
	context_menu: Props_context_menu,
	context_menu_style: Styles?,
}

local FOCUS: Styles = {
	outline = 2,
	outline_color = "$focus.ring",
	outline_offset = 1,
	border = 0,
}

return function(props: Props): Node
	local size = props.size or 24
	local expanded = props.expanded
	return Button {
		id = props.id,
		label = props.label,
		w = size,
		h = size,
		p = 0,
		gap = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		expanded = expanded,
		bg = if expanded then function(): string
			return if expanded:get() then "$hover" else "transparent"
		end else "transparent",
		color = "$text.tertiary",
		cursor = if props.inert then "default" else "pointer",
		disabled = props.disabled,
		on_focus = props.on_focus,
		on_blur = props.on_blur,
		on_key = props.on_key,
		hover = if props.inert then nil else { bg = "$hover", color = "$text.primary" },
		active = if props.inert then nil else { bg = "$pressed", color = "$text.primary" },
		focus = FOCUS,
		tooltip = props.tooltip,
		description = props.description,
		on_click = if props.inert then nil else props.on_click,
		context_menu = props.context_menu,
		context_menu_style = props.context_menu_style,
		props.icon,
	}
end
