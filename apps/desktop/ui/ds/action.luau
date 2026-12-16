--!strict
-- Text actions over ds/button: raised and ghost for standalone commands, inline and
-- primary for inline actions.

require("./theme")
local Button = require("./button")

export type Tone = "raised" | "ghost" | "inline" | "primary"

export type Props = {
	id: string,
	text: string | (() -> string),
	tone: Tone?,
	label: string?,
	color: string?,
	disabled: (() -> boolean)?,
	on_key: ((e: KeyEvent) -> boolean)?,
	on_click: () -> (),
}

local FOCUS: Styles = {
	outline = 2,
	outline_color = "$focus.ring",
	outline_offset = 1,
	border = 0,
}

local PX = ui.raw(10, "mockup button inset")

local TEXT_SIZE = ui.raw(ui.theme.get("reviu.font.size.12") :: number, "mockup action text")

return function(props: Props): Node
	local tone = props.tone or "raised"
	local raised = tone == "raised"
	local primary = tone == "primary"
	local inline = tone == "inline" or primary
	local color = if primary then "$reviu.mine.text" elseif raised then "$text.primary" else props.color or "$text.secondary"
	local hover: Styles = { bg = "$hover" }
	local active: Styles = { bg = "$pressed" }
	if raised then
		hover.bg = "$pressed"
		active.bg = "$selection.item"
	elseif primary then
		hover.bg = "$reviu.mine.line"
		hover.border_color = "$reviu.mine"
		active.border_color = "$reviu.mine"
		active.scale = 0.97
	elseif not inline then
		hover.color = "$text.primary"
		active.color = "$text.primary"
	end
	return Button {
		id = props.id,
		label = props.label,
		h = "$control.height",
		px = PX,
		py = 0,
		gap = if inline then 0 else "$space.3",
		shrink = 0,
		items = "center",
		justify = "center",
		border = 1,
		border_color = if raised then "$border.strong" elseif primary then "$reviu.mine.line" else "transparent",
		bg = if raised then "$surface.raised" elseif primary then "$reviu.mine.bg" else "transparent",
		color = color,
		cursor = "pointer",
		disabled = props.disabled,
		on_key = props.on_key,
		hover = hover,
		active = active,
		focus = FOCUS,
		on_click = props.on_click,
		ui.text {
			props.text,
			literal = true,
			text_size = if inline then "$font.size.sm" else TEXT_SIZE,
			weight = "$font.weight.medium",
			color = if inline then color else nil,
		},
	}
end
