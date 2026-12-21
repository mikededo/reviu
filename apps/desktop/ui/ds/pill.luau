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
	-- The key that does the same, drawn quietly after the text.
	key: string?,
	-- Another text the pill keeps room for, so it stays as wide when its text
	-- changes to it.
	room: string?,
}

return function(props: Props): Node
	local ghost = props.tone == "ghost"
	local pill: { [any]: any } = {
		id = props.id,
		h = "$control.height",
		px = "$space.5",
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
		-- Read as a hint after the name, not as part of it.
		description = if props.key ~= nil then `Atajo: {props.key}` else nil,
		on_key = props.on_key,
		on_click = props.on_click,
	}
	if props.leading ~= nil then
		table.insert(pill, props.leading)
	end
	-- The text and its key; the key goes in with the text so the pair
	-- centres as one when `room` keeps the pill wider than it.
	local function content(text: string | (() -> string), invisible: boolean?): { Node }
		local nodes: { Node } = {
			ui.text {
				text,
				literal = true,
				invisible = invisible,
				aria_hidden = invisible,
				text_size = ui.raw(13, "guide action label size"),
				weight = "$font.weight.medium",
			},
		}
		if props.key ~= nil then
			table.insert(nodes, ui.text {
				props.key,
				literal = true,
				invisible = invisible,
				aria_hidden = true,
				font = "$font.mono",
				text_size = "$font.size.sm",
				opacity = 0.6,
			})
		end
		return nodes
	end
	if props.room == nil then
		for _, node in content(props.text) do
			table.insert(pill, node)
		end
	else
		table.insert(pill, ui.overlay {
			items = "center",
			ui.row { gap = "$space.3", items = "center", content(props.text) },
			ui.row { gap = "$space.3", items = "center", content(props.room, true) },
		})
	end
	return Button(pill)
end
