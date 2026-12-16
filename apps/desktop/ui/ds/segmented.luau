--!strict
local Button = require("./button")

type Props = {
	id: string,
	label: string,
	value: () -> string,
	options: { { label: string, value: string } },
	on_change: (string) -> (),
}

-- zgx's built-in segmented control fixes the inner buttons at a 5 pt radius.
return function(props: Props): Node
	local buttons: { Node } = {}
	for _, option in props.options do
		local function selected(): boolean
			return props.value() == option.value
		end
		local function choose()
			if not selected() then
				props.on_change(option.value)
			end
		end
		table.insert(buttons, Button {
			role = "radio",
			label = option.label,
			checked = selected,
			selected = selected,
			px = "$space.5",
			py = 0,
			h = ui.raw(22, "28 pt track minus border and inset"),
			border = 0,
			items = "center",
			justify = "center",
			cursor = "pointer",
			bg = function(): string
				return if selected() then "$surface.raised" else "transparent"
			end,
			color = function(): string
				return if selected() then "$text.primary" else "$text.secondary"
			end,
			hover = { color = "$text.primary" },
			active = { bg = "$pressed" },
			focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
			on_focus = choose,
			on_click = choose,
			ui.text { option.label, literal = true, text_size = "$font.size.md" },
		})
	end
	return ui.row {
		id = props.id,
		label = props.label,
		role = "radiogroup",
		focus_group = "horizontal",
		rounded = "$radius.full",
		shrink = 0,
		p = "$space.1",
		gap = "$space.1",
		bg = "$surface.sunken",
		border = 1,
		border_color = "$border.subtle",
		buttons,
	}
end
