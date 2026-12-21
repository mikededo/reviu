--!strict
-- One token row in the editor: label, kind-specific control and a reset
-- action whose slot is always kept.

require("../../ds/theme")
local Button = require("../../ds/button")
local Color = require("../../ds/color")
local ColorPicker = require("../../ds/color_picker")
local Icon = require("../../ds/icon")
local Layout = require("./layout")
local Slider = require("../../ds/slider")
local Model = require("./model")
local Fields = require("./fields")
local Tokens = require("./tokens")

export type Props = {
	read: () -> any,
	dispatch: (string, any?) -> (),
	id: string,
	name: string,
	label: string,
	kind: string,
	min: number?,
	max: number?,
	step: number?,
	choices: { string }?,
}

local RESET_FOCUS: Styles = {
	outline = 2,
	outline_color = "$focus.ring",
	outline_offset = 1,
	border = 0,
}

local view = ui.component(function(props: Props): Node
	local function current_text(): string
		return Model.draft_token_text(Model.draft(props.read), props.name)
	end
	local function overridden(): boolean
		return Model.is_overridden(Model.draft(props.read), props.name)
	end
	local function set_token(value: string)
		props.dispatch("theme_set_token", { token = props.name, value = value })
	end
	local function reset_token()
		props.dispatch("theme_reset_token", props.name)
	end

	local function shadow_parts(): Tokens.ShadowParts
		local parts = Tokens.shadow(current_text())
		if parts ~= nil then
			return parts
		end
		return { x = "0", y = "0", blur = "0", spread = "0", color = Color.black(0) }
	end

	local function control(): Node
		if props.kind == "color" then
			return ColorPicker {
				id = props.id,
				label = props.label,
				value = current_text,
				on_change = set_token,
				hex_w = 84,
			}
		elseif props.kind == "font" then
			return Fields.Field {
				id = props.id .. "-input",
				label = props.label,
				value = current_text,
				validate = Tokens.font,
				on_valid = function(_text: string, trimmed: string?): ()
					if trimmed ~= nil then
						set_token(trimmed)
					end
				end,
				w = 190,
			}
		elseif props.kind == "choice" then
			local options = Tokens.choice_options(props.choices)
			return ui.select {
				id = props.id .. "-select",
				label = props.label,
				options = options,
				value = current_text,
				on_change = set_token,
				w = 190,
			}
		elseif props.kind == "number" then
			local min = props.min or 0
			local max = props.max or 1
			local step = if props.step ~= nil and props.step > 0 then props.step else (max - min) / 100
			return ui.row {
				gap = "$space.5",
				items = "center",
				shrink = 0,
				Slider {
					id = props.id .. "-slider",
					label = props.label,
					value = function(): number
						return Tokens.parse_number(current_text()) or min
					end,
					min = min,
					max = max,
					step = step,
					w = 132,
					value_text = current_text,
					on_change = function(value: number)
						set_token(Tokens.format_number(value, step))
					end,
				},
				Fields.NumberField {
					id = props.id .. "-value",
					label = props.label,
					value = current_text,
					min = min,
					max = max,
					step = step,
					w = 56,
					align = "right",
					on_valid = set_token,
				},
			}
		elseif props.kind == "shadow" then
			local function shadow_number(which: string, suffix: string, min_number: number): Node
				return Fields.NumberField {
					id = props.id .. "-" .. suffix,
					label = `{props.label} {suffix}`,
					value = function(): string
						local parts = shadow_parts()
						return (parts :: any)[which]
					end,
					min = min_number,
					max = 200,
					step = 1,
					w = 40,
					align = "center",
					on_valid = function(text: string)
						local ok, canonical = Tokens.shadow_number(which, text)
						if not ok or canonical == nil then
							return
						end
						local parts = shadow_parts()
						local updated: Tokens.ShadowParts = {
							x = parts.x,
							y = parts.y,
							blur = parts.blur,
							spread = parts.spread,
							color = parts.color,
						}
						(updated :: any)[which] = canonical
						set_token(Tokens.shadow_text(updated))
					end,
				}
			end
			return ui.row {
				gap = "$space.2",
				items = "center",
				shrink = 0,
				shadow_number("x", "x", -200),
				shadow_number("y", "y", -200),
				shadow_number("blur", "blur", 0),
				shadow_number("spread", "spread", -200),
				ColorPicker {
					id = props.id .. "-color",
					label = "Color de la sombra",
					value = function(): string
						return shadow_parts().color
					end,
					on_change = function(hex: string)
						local parts = shadow_parts()
						set_token(Tokens.shadow_text({
							x = parts.x,
							y = parts.y,
							blur = parts.blur,
							spread = parts.spread,
							color = hex,
						}))
					end,
					hex_w = 84,
				},
			}
		end
		return ui.div {}
	end

	return ui.row {
		id = props.id,
		w_full = true,
		h = Layout.ROW_H,
		pl = "$space.5",
		pr = "$space.5",
		gap = "$space.3",
		items = "center",
		justify = "between",
		ui.text {
			props.label,
			literal = true,
			grow = 1,
			shrink = 1,
			min_w = 0,
			truncate = true,
			text_size = "$font.size.md",
			color = "$text.primary",
		},
		ui.div {
			shrink = 0,
			opacity = function(): number
				return if overridden() then 1 else 0
			end,
			Button {
				id = props.id .. "-reset",
				label = "Restablecer",
				tooltip = "Restablecer",
				w = 24,
				h = 24,
				p = 0,
				gap = 0,
				shrink = 0,
				items = "center",
				justify = "center",
				rounded = "$radius.full",
				bg = "transparent",
				color = "$text.tertiary",
				cursor = "pointer",
				disabled = function(): boolean
					return not overridden()
				end,
				hover = { bg = "$hover", color = "$text.primary" },
				active = { bg = "$pressed", color = "$text.primary" },
				focus = RESET_FOCUS,
				on_click = reset_token,
				Icon.view("arrow-counter-clockwise", 14),
			},
		},
		control(),
	}
end)

return { view = view }
