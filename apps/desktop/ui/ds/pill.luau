--!strict
-- The guide's round commands: one dark primary per view and quiet ghosts beside it.

local Button = require("./button")

export type Props = {
	id: string,
	text: string | (() -> string),
	tone: ("primary" | "ghost")?,
	disabled: (() -> boolean)?,
	on_key: ((e: KeyEvent) -> boolean)?,
	on_click: () -> (),
	-- Drawn before the text.
	leading: Node?,
}

return function(props: Props): Node
	local ghost = props.tone == "ghost"
	local pill: { [any]: any } = {
		id = props.id,
		h = ui.raw(32, "guide action button height"),
		px = "$space.6",
		py = 0,
		gap = "$space.3",
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.full",
		border = 0,
		bg = if ghost then "transparent" else "$reviu.primary.bg",
		color = if ghost then "$text.secondary" else "$reviu.primary.text",
		cursor = "pointer",
		hover = if ghost then { bg = "$hover", color = "$text.primary" } else { bg = "$reviu.primary.hover" },
		active = if ghost then { bg = "$pressed", color = "$text.primary" } else { bg = "$reviu.primary.hover" },
		focus = { outline = 2, outline_offset = 1, outline_color = "$focus.ring", border = 0 },
		disabled = props.disabled,
		on_key = props.on_key,
		on_click = props.on_click,
	}
	if props.leading ~= nil then
		table.insert(pill, props.leading)
	end
	table.insert(pill, ui.text {
		props.text,
		literal = true,
		text_size = ui.raw(13, "guide action label size"),
		weight = "$font.weight.medium",
	})
	return Button(pill)
end
