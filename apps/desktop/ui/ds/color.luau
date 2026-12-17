--!strict
-- Pure colour conversions shared by the theme editor and colour picker.

export type Rgba = {
	r: number,
	g: number,
	b: number,
	a: number,
}

local M = {}

local function clamp01(value: number): number
	return math.clamp(value, 0, 1)
end

local function channel(value: number): number
	return math.clamp(math.floor(value * 255 + 0.5), 0, 255)
end

local function byte_text(value: number): string
	return string.format("%02x", channel(value))
end

local function parse_hex_digits(text: string): string?
	local trimmed = string.match(text, "^%s*(.-)%s*$") or text
	local digits = if string.sub(trimmed, 1, 1) == "#" then string.sub(trimmed, 2) else trimmed
	if not string.match(digits, "^[%da-fA-F]+$") then
		return nil
	end
	local length = #digits
	if length == 3 or length == 4 then
		local out = {}
		for i = 1, length do
			local c = string.sub(digits, i, i)
			out[i] = c .. c
		end
		return table.concat(out)
	end
	if length == 6 or length == 8 then
		return string.lower(digits)
	end
	return nil
end

function M.parse(text: string): Rgba?
	local digits = parse_hex_digits(text)
	if digits == nil then
		return nil
	end
	local r = tonumber(string.sub(digits, 1, 2), 16) :: number
	local g = tonumber(string.sub(digits, 3, 4), 16) :: number
	local b = tonumber(string.sub(digits, 5, 6), 16) :: number
	local a = if #digits == 8 then tonumber(string.sub(digits, 7, 8), 16) :: number else 255
	return { r = r / 255, g = g / 255, b = b / 255, a = a / 255 }
end

function M.valid(text: string): boolean
	return parse_hex_digits(text) ~= nil
end

function M.format(r: number, g: number, b: number, a: number?): string
	local alpha = clamp01(a or 1)
	local hex = "#" .. byte_text(r) .. byte_text(g) .. byte_text(b)
	if channel(alpha) >= 255 then
		return hex
	end
	return hex .. byte_text(alpha)
end

function M.normalize(text: string): string?
	local digits = parse_hex_digits(text)
	if digits == nil then
		return nil
	end
	return "#" .. digits
end

function M.same(left: string, right: string): boolean
	local a = M.parse(left)
	local b = M.parse(right)
	if a == nil or b == nil then
		return left == right
	end
	local epsilon = 1 / 1020
	return math.abs(a.r - b.r) <= epsilon
		and math.abs(a.g - b.g) <= epsilon
		and math.abs(a.b - b.b) <= epsilon
		and math.abs(a.a - b.a) <= epsilon
end

function M.rgb_to_hsv(r: number, g: number, b: number, previous_hue: number?): (number, number, number)
	local max_value = math.max(r, g, b)
	local min_value = math.min(r, g, b)
	local delta = max_value - min_value
	local hue = previous_hue or 0
	if delta > 0 and max_value > 0 then
		if max_value == r then
			hue = ((g - b) / delta) % 6
		elseif max_value == g then
			hue = (b - r) / delta + 2
		else
			hue = (r - g) / delta + 4
		end
		hue = (hue * 60) % 360
		if hue < 0 then
			hue += 360
		end
	end
	local saturation = if max_value == 0 then 0 else delta / max_value
	return hue, saturation, max_value
end

function M.hsv_to_rgb(hue: number, saturation: number, value: number): (number, number, number)
	local h = (hue % 360) / 60
	local s = clamp01(saturation)
	local v = clamp01(value)
	local chroma = v * s
	local x = chroma * (1 - math.abs((h % 2) - 1))
	local r, g, b = 0, 0, 0
	if h < 1 then
		r, g, b = chroma, x, 0
	elseif h < 2 then
		r, g, b = x, chroma, 0
	elseif h < 3 then
		r, g, b = 0, chroma, x
	elseif h < 4 then
		r, g, b = 0, x, chroma
	elseif h < 5 then
		r, g, b = x, 0, chroma
	else
		r, g, b = chroma, 0, x
	end
	local m = v - chroma
	return clamp01(r + m), clamp01(g + m), clamp01(b + m)
end

function M.from_hsv(hue: number, saturation: number, value: number, alpha: number?): string
	local r, g, b = M.hsv_to_rgb(hue, saturation, value)
	return M.format(r, g, b, alpha)
end

function M.hue_color(hue: number): string
	return M.from_hsv(hue, 1, 1, 1)
end

function M.white(alpha: number?): string
	return M.format(1, 1, 1, alpha or 1)
end

function M.black(alpha: number?): string
	return M.format(0, 0, 0, alpha or 1)
end

function M.luma(text: string): number
	local c = M.parse(text)
	if c == nil then
		return 0
	end
	return 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
end

return M
