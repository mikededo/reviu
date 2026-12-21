--!strict
local Button = require("./button")
local Icon = require("./icon")

-- An option with an icon shows only the icon, square, and names itself in its tooltip.
export type Option = { label: string, value: string, id: string?, icon: Icon.Name? }

type Props = {
	id: string,
	label: string,
	value: () -> string,
	options: { Option },
	on_change: (string) -> (),
	disabled: (() -> boolean)?,
	-- Shares the track after the options, outside their radio group: `divider` and `toggle`.
	extra: Node?,
}

export type ToggleProps = {
	id: string,
	label: string,
	icon: Icon.Name,
	on: () -> boolean,
	on_toggle: () -> (),
}

local OPTION_H = ui.raw(22, "28 pt track minus border and inset")
local ICON = 14
local FOCUS: Styles = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" }

local function fill(on: () -> boolean): () -> string
	return function(): string
		return if on() then "$surface.raised" else "transparent"
	end
end

local function ink(on: () -> boolean): () -> string
	return function(): string
		return if on() then "$text.primary" else "$text.secondary"
	end
end

-- zgx's built-in segmented control fixes the inner buttons at a 5 pt radius.
local function view(props: Props): Node
	local buttons: { Node } = {}
	for _, option in props.options do
		local function selected(): boolean
			return props.value() == option.value
		end
		local function choose()
			if not selected() and not (props.disabled and props.disabled()) then
				props.on_change(option.value)
			end
		end
		local icon = option.icon
		table.insert(buttons, Button {
			id = option.id,
			role = "radio",
			label = option.label,
			tooltip = if icon then option.label else nil,
			checked = selected,
			disabled = props.disabled,
			selected = selected,
			w = if icon then OPTION_H else nil,
			px = if icon then 0 else "$space.5",
			py = 0,
			h = OPTION_H,
			shrink = 0,
			border = 0,
			items = "center",
			justify = "center",
			cursor = "pointer",
			bg = fill(selected),
			color = ink(selected),
			hover = { color = "$text.primary" },
			active = { bg = "$pressed" },
			focus = FOCUS,
			on_focus = choose,
			on_click = choose,
			if icon
				then Icon.view(icon, ICON)
				else ui.text { option.label, literal = true, text_size = "$font.size.md" },
		})
	end
	-- With an extra the radio group stays the options alone, so arrows never land on it.
	local alone = props.extra == nil
	return ui.row {
		id = props.id,
		label = props.label,
		role = if alone then "radiogroup" else "group",
		focus_group = if alone then "horizontal" else nil,
		rounded = "$radius.full",
		shrink = 0,
		items = "center",
		p = "$space.1",
		gap = "$space.1",
		bg = "$surface.sunken",
		border = 1,
		border_color = "$border.subtle",
		selectable = false,
		if alone
			then buttons
			else ui.row {
				role = "radiogroup",
				label = props.label,
				focus_group = "horizontal",
				items = "center",
				gap = "$space.1",
				buttons,
			},
		props.extra,
	}
end

-- A hairline between the options and an extra.
local function divider(): Node
	return ui.div { w = 1, h = 12, shrink = 0, bg = "$border" }
end

-- An icon option that turns on and off on its own, styled as the options.
local function toggle(props: ToggleProps): Node
	return Button {
		id = props.id,
		label = props.label,
		tooltip = props.label,
		pressed = props.on,
		w = OPTION_H,
		h = OPTION_H,
		p = 0,
		shrink = 0,
		border = 0,
		items = "center",
		justify = "center",
		cursor = "pointer",
		bg = fill(props.on),
		color = ink(props.on),
		hover = { color = "$text.primary" },
		active = { bg = "$pressed" },
		focus = FOCUS,
		on_click = props.on_toggle,
		Icon.view(props.icon, ICON),
	}
end

return { view = view, divider = divider, toggle = toggle }
