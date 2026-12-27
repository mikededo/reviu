--!strict
-- Text actions over ds/button: raised and ghost for standalone commands, inline and
-- primary for inline actions, link for bare underlined text, and note
-- for saving the reader's feedback.

local Button = require("./button")

export type Tone = "raised" | "ghost" | "inline" | "primary" | "link" | "note"

export type Props = {
	id: string?,
	text: string | (() -> string),
	tone: Tone?,
	rounded: string?,
	label: string?,
	color: string?,
	disabled: (() -> boolean)?,
	on_key: ((e: KeyEvent) -> boolean)?,
	on_click: (() -> ())?,
	ref: any?,
}

local FOCUS: Styles = {
	outline = 2,
	outline_color = "$focus.ring",
	outline_offset = 1,
	border = 0,
}

return function(props: Props): Node
	local tone = props.tone or "raised"
	local raised = tone == "raised"
	local primary = tone == "primary"
	local note = tone == "note"
	local link = tone == "link"
	local inline = tone == "inline" or primary or note
	local color = if primary then "$reviu.primary.text"
		elseif note then "$reviu.mine.text"
		elseif raised or link then "$text.primary"
		else props.color or "$text.secondary"
	local hover: Styles = { bg = "$hover" }
	local active: Styles = { bg = "$pressed" }
	if raised then
		hover.bg = "$pressed"
		active.bg = "$selection.item"
	elseif primary then
		hover.bg = "$reviu.primary.hover"
		active.bg = "$reviu.primary.hover"
		active.scale = 0.97
	elseif link then
		hover.bg = nil
		hover.opacity = 0.7
		active.bg = nil
		active.opacity = 0.5
	elseif note then
		hover.bg = "$reviu.mine.line"
		hover.border_color = "$reviu.mine"
		active.border_color = "$reviu.mine"
		active.scale = 0.97
	end
	local control: Button.Props = {
		id = props.id,
		ref = props.ref,
		label = props.label,
		rounded = props.rounded,
		h = "$control.height",
		px = if link then 0 else "$reviu.space.compact",
		py = 0,
		gap = if inline then 0 else "$space.3",
		shrink = 0,
		items = "center",
		justify = "center",
		border = if link then 0 else 1,
		border_color = if raised then "$border.strong" elseif note then "$reviu.mine.line" else "transparent",
		bg = if raised then "$surface.raised"
			elseif primary then "$reviu.primary.bg"
			elseif note then "$reviu.mine.bg"
			else "transparent",
		color = color,
		cursor = if props.on_click then "pointer" else nil,
		disabled = props.disabled,
		on_key = props.on_key,
		hover = if props.on_click then hover else nil,
		active = if props.on_click then active else nil,
		focus = if props.on_click then FOCUS else nil,
		on_click = props.on_click,
		ui.text {
			props.text,
			literal = true,
			text_size = if inline then "$font.size.sm" else "$reviu.font.size.12",
			weight = "$font.weight.medium",
			color = color,
			underline = link,
			underline_offset = if link then 2 else nil,
		},
	}
	return if props.on_click then Button(control) else ui.row(control)
end
