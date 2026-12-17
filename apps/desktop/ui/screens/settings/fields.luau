--!strict
-- Validated text and numeric fields used by the theme editor. Invalid text stays in the focused field with an error border
-- and is not dispatched; blurring restores the last valid value.

require("../../ds/theme")
local Tokens = require("./tokens")

export type FieldProps = {
	id: string,
	label: string?,
	value: () -> string,
	validate: (string) -> (boolean, any?),
	on_valid: (string, any?) -> (),
	w: number?,
	w_full: boolean?,
	h: number?,
	mono: boolean?,
	align: string?,
	placeholder: string?,
	inputmode: string?,
	role: string?,
	select_on_focus: boolean?,
	on_key: ((KeyEvent) -> boolean)?,
}

local Field = ui.component(function(props: FieldProps): Node
	local invalid = ui.use_state(false)
	local props_table: { [any]: any } = {
		id = props.id,
		label = props.label or "",
		value = function(): string
			return props.value()
		end,
		on_change = function(text: string)
			local ok, parsed = props.validate(text)
			invalid:set(not ok)
			if ok then
				props.on_valid(text, parsed)
			end
		end,
		on_blur = function()
			invalid:set(false)
		end,
		on_key = props.on_key,
		w = props.w,
		w_full = props.w_full,
		h = props.h or 28,
		px = "$space.3",
		py = 0,
		shrink = 0,
		bg = "$surface.sunken",
		border = 1,
		border_color = function(): string
			if invalid:get() then
				return "$danger"
			end
			return "$border.subtle"
		end,
		rounded = "$radius.md",
		color = "$text.primary",
		font = if props.mono then "$font.mono" else "$font.sans",
		text_size = "$font.size.md",
		align = props.align,
		placeholder = props.placeholder,
		placeholder_color = "$text.tertiary",
		inputmode = props.inputmode,
		role = props.role,
		select_on_focus = props.select_on_focus,
		error = function(): string?
			if invalid:get() then
				return "Valor no válido"
			end
			return nil
		end,
		focus = { outline = 2, outline_offset = 1, outline_color = "$focus.ring" },
	}
	for key, value in props_table do
		if value == nil then
			props_table[key] = nil
		end
	end
	return ui.input(props_table)
end)

export type NumberProps = {
	id: string,
	label: string?,
	value: () -> string,
	min: number,
	max: number,
	step: number,
	on_valid: (string) -> (),
	w: number?,
	align: string?,
}

local NumberField = function(props: NumberProps): Node
	local function set(value: number)
		props.on_valid(Tokens.format_number(math.clamp(value, props.min, props.max), props.step))
	end
	local function move(steps: number)
		set((Tokens.parse_number(props.value()) or props.min) + props.step * steps)
	end
	return Field {
		id = props.id,
		label = props.label,
		value = props.value,
		validate = function(text: string): (boolean, number?)
			return Tokens.number(text, props.min, props.max)
		end,
		on_valid = function(text: string): ()
			props.on_valid(Tokens.trim(text))
		end,
		w = props.w,
		align = props.align,
		role = "spinbutton",
		inputmode = "decimal",
		on_key = function(e: KeyEvent): boolean
			if e.key == "ArrowUp" then
				move(if e.shift then 10 else 1)
			elseif e.key == "ArrowDown" then
				move(if e.shift then -10 else -1)
			elseif e.key == "PageUp" then
				move(10)
			elseif e.key == "PageDown" then
				move(-10)
			else
				return false
			end
			return true
		end,
	}
end

return {
	Field = Field,
	NumberField = NumberField,
}
