--!strict
-- Token parsing rules mirrored from the core catalog for fields that must
-- keep invalid text in place without dispatching it.

local Color = require("../../ds/color")

export type ShadowParts = {
	x: string,
	y: string,
	blur: string,
	spread: string,
	color: string,
}

local M = {}

local CHOICE_LABELS: { [string]: string } = {
	linear = "Lineal",
	["out(2)"] = "Salida 2",
	["out(3)"] = "Salida 3",
	["inOut(2)"] = "Entrada y salida 2",
	["inOut(3)"] = "Entrada y salida 3",
	["cubicBezier(0.25, 0.1, 0.25, 1)"] = "Cúbica estándar",
}

function M.trim(text: string): string
	return string.match(text, "^%s*(.-)%s*$") or ""
end

function M.choice_label(choice: string): string
	return CHOICE_LABELS[choice] or choice
end

function M.choice_options(choices: { string }?): { { label: string, value: string } }
	local out = {}
	for _, choice in choices or {} do
		table.insert(out, { label = M.choice_label(choice), value = choice })
	end
	return out
end

function M.parse_number(text: string): number?
	local trimmed = M.trim(text)
	if trimmed == "" then
		return nil
	end
	local plain = string.match(trimmed, "^[+-]?%d+%.?%d*$")
		or string.match(trimmed, "^[+-]?%.%d+$")
		or string.match(trimmed, "^[+-]?%d+%.?%d*[eE][+-]?%d+$")
	if plain == nil then
		return nil
	end
	local value = tonumber(trimmed)
	if value == nil or value ~= value or value == math.huge or value == -math.huge then
		return nil
	end
	return value
end

function M.number(text: string, min: number?, max: number?): (boolean, number?)
	local value = M.parse_number(text)
	if value == nil then
		return false, nil
	end
	if min ~= nil and value < min then
		return false, nil
	end
	if max ~= nil and value > max then
		return false, nil
	end
	return true, value
end

function M.format_number(value: number, step: number?): string
	local decimals = 0
	if step ~= nil and step > 0 then
		if step < 0.01 then
			decimals = 4
		elseif step < 0.1 then
			decimals = 2
		elseif step < 1 then
			decimals = 1
		end
	end
	local text = string.format(`%.{decimals}f`, value)
	if decimals > 0 then
		text = string.gsub(text, "0+$", "")
		text = string.gsub(text, "%.$", "")
	end
	if text == "-0" then
		return "0"
	end
	return text
end

function M.colour(text: string): string?
	return Color.normalize(text)
end

function M.font(text: string): (boolean, string?)
	local trimmed = M.trim(text)
	if trimmed == "" or #trimmed > 100 then
		return false, nil
	end
	if string.find(trimmed, "[%c${}()]") ~= nil then
		return false, nil
	end
	return true, trimmed
end

function M.shadow(text: string): ShadowParts?
	local parts = {}
	for part in string.gmatch(text, "%S+") do
		table.insert(parts, part)
	end
	if #parts ~= 5 then
		return nil
	end
	return {
		x = parts[1],
		y = parts[2],
		blur = parts[3],
		spread = parts[4],
		color = parts[5],
	}
end

function M.shadow_number(which: string, text: string): (boolean, string?)
	local value = M.parse_number(text)
	if value == nil or math.abs(value) > 200 then
		return false, nil
	end
	if which == "blur" and value < 0 then
		return false, nil
	end
	return true, M.trim(text)
end

function M.shadow_text(parts: ShadowParts): string
	return `{parts.x} {parts.y} {parts.blur} {parts.spread} {parts.color}`
end

return M
