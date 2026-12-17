--!strict
-- Icon-only action over ds/button, shared by the sidebar, comments panel and dialogs.

require("./theme")
local Button = require("./button")

export type Props = {
	id: string?,
	label: string,
	icon: Node,
	on_click: (() -> ())?,
	size: number | string?,
	tooltip: (string | Node)?,
	description: (string | (() -> string))?,
	disabled: (() -> boolean)?,
	on_focus: (() -> ())?,
	on_blur: (() -> ())?,
	on_key: ((e: KeyEvent) -> boolean)?,
}

local FOCUS: Styles = {
	outline = 2,
	outline_color = "$focus.ring",
	outline_offset = 1,
	border = 0,
}

return function(props: Props): Node
	local size = props.size or 24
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
		bg = "transparent",
		color = "$text.tertiary",
		cursor = "pointer",
		disabled = props.disabled,
		on_focus = props.on_focus,
		on_blur = props.on_blur,
		on_key = props.on_key,
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed", color = "$text.primary" },
		focus = FOCUS,
		tooltip = props.tooltip,
		description = props.description,
		on_click = props.on_click,
		props.icon,
	}
end
