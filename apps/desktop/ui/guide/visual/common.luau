--!strict
-- Shared measurements and tokens for the guide figures.

local M = {}

M.INSET_RADIUS = ui.raw(8, "guide figures share the code surface's 8 pt radius")
M.INSET_PAD = "$space.7"
-- Both sides of `INSET_PAD`.
M.INSET_W = 40
M.LINE_12 = 17

export type Metrics = {
	sans: string,
	mono: string,
	size12: number,
	size13: number,
	size14: number,
	line12: number,
	line13: number,
	line14: number,
	weight_light: number,
	weight_regular: number,
	weight_medium: number,
	weight_semibold: number,
}

function M.metrics(): Metrics
	return {
		sans = ui.theme.get("font.sans") :: string,
		mono = ui.theme.get("font.mono") :: string,
		size12 = ui.theme.get("reviu.font.size.12") :: number,
		size13 = ui.theme.get("font.size.md") :: number,
		size14 = ui.theme.get("font.size.lg") :: number,
		line12 = M.LINE_12,
		line13 = ui.theme.get("font.line.md") :: number,
		line14 = ui.theme.get("font.line.xl") :: number,
		weight_light = ui.theme.get("font.weight.light") :: number,
		weight_regular = ui.theme.get("font.weight.regular") :: number,
		weight_medium = ui.theme.get("font.weight.medium") :: number,
		weight_semibold = ui.theme.get("font.weight.semibold") :: number,
	}
end

export type MeasureResult = { w: number, h: number }

function M.measure(
	text: string,
	size: number,
	font: string,
	weight: number,
	line_height: number,
	max_w: number?
): MeasureResult
	local opts: MeasureTextStyle = {
		size = size,
		font = font,
		weight = weight,
		line_height = line_height,
		max_w = if max_w then math.max(1, max_w) else nil,
	}
	local result = ui.measure_text(text, opts)
	return { w = result.w, h = result.h }
end

-- The narrowest box that does not break a word of `text`.
function M.word_width(text: string, size: number, font: string, weight: number): number
	local widest = 0
	for word in string.gmatch(text, "%S+") do
		widest = math.max(widest, M.measure(word, size, font, weight, size).w)
	end
	return math.ceil(widest)
end

function M.clamp(value: number, low: number, high: number): number
	return math.max(low, math.min(high, value))
end

export type Curve = {
	sx: number,
	sy: number,
	tx: number,
	ty: number,
	c1x: number,
	c1y: number,
	c2x: number,
	c2y: number,
}

local function bezier(a: number, b: number, c: number, d: number, t: number): number
	local u = 1 - t
	return u * u * u * a + 3 * u * u * t * b + 3 * u * t * t * c + t * t * t * d
end

-- Where a left-to-right connector crosses `x`, so its label sits on its own
-- line even when the connector spans several layers.
function M.curve_y_at(curve: Curve, x: number): number
	local low, high = 0, 1
	for _ = 1, 20 do
		local mid = (low + high) / 2
		if bezier(curve.sx, curve.c1x, curve.c2x, curve.tx, mid) < x then
			low = mid
		else
			high = mid
		end
	end
	return bezier(curve.sy, curve.c1y, curve.c2y, curve.ty, (low + high) / 2)
end

function M.curve_middle(curve: Curve): (number, number)
	return bezier(curve.sx, curve.c1x, curve.c2x, curve.tx, 0.5),
		bezier(curve.sy, curve.c1y, curve.c2y, curve.ty, 0.5)
end

-- Labels interrupt their connector, so each one is only as wide as its text
-- plus a little air on both sides.
M.LABEL_AIR = 4

function M.label_width(text: string, m: Metrics): number
	return math.ceil(M.measure(text, m.size12, m.sans, m.weight_regular, m.line12).w)
		+ 2 * M.LABEL_AIR
end

function M.tone_ink(tone: string?): string?
	if tone == "before" then
		return "$reviu.del"
	elseif tone == "after" then
		return "$reviu.add"
	end
	return nil
end

function M.state_ink(state: string?): string?
	if state == "new" then
		return "$reviu.add"
	elseif state == "changed" then
		return "$reviu.warn"
	elseif state == "removed" then
		return "$reviu.del"
	end
	return nil
end

function M.state_label(state: string?): string?
	if state == "new" then
		return "nueva"
	elseif state == "changed" then
		return "cambia"
	elseif state == "removed" then
		return "se quita"
	end
	return nil
end

return M
