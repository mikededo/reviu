--!strict
require("./theme")

local HOVER_INITIAL_PROGRESS = 0.1

type Transition = { any }

export type Transitions = {
	bg: Transition?,
	opacity: Transition?,
	border_color: Transition?,
}

local function resolve(value: any): any
	if value == "transparent" then
		return "#00000000"
	end
	if type(value) == "string" and string.sub(value, 1, 1) == "$" then
		return ui.theme.get(string.sub(value, 2))
	end
	return value
end

local function motion(ref: Ref, transitions: Transitions): (boolean) -> ()
	local clip: any = nil
	-- The node's own style already holds the final look.
	local function stop()
		if clip then
			anime.utils.cleanInlineStyles(clip)
			clip:cancel()
			clip = nil
		end
	end
	ui.on_cleanup(stop)
	ui.effect(function()
		local reduced = ui.prefers.reduced_motion:get()
		if reduced then
			stop()
		end
	end)
	local function play(inside: boolean)
		local el = ref:get()
		if not el or ui.prefers.reduced_motion:peek() then
			return
		end
		if clip then
			clip:alternate()
			return
		end
		local function frames(pair: Transition): { any }
			local base = resolve(if type(pair[1]) == "function" then pair[1]() else pair[1])
			local hot = resolve(pair[2])
			return if inside then { base, hot } else { hot, base }
		end
		local duration = ui.theme.get("motion.duration.fast") :: number
		local params: ElementParams = {
			duration = duration,
			ease = ui.theme.get("motion.ease.standard"),
			onComplete = function()
				anime.utils.cleanInlineStyles(clip)
				clip = nil
			end,
			bg = if transitions.bg then frames(transitions.bg) else nil,
			opacity = if transitions.opacity then frames(transitions.opacity) else nil,
			border_color = if transitions.border_color then frames(transitions.border_color) else nil,
		}
		clip = anime.animate(el, params)
		if inside then
			clip:seek(duration * HOVER_INITIAL_PROGRESS)
		end
	end
	return play
end

-- A list row's fill: no fade, as `ds/button`'s rows.
local function row(selected: () -> boolean): (() -> string, (boolean) -> ())
	local over = ui.use_state(false)
	local function background(): string
		if selected() then
			return "$selection.item"
		end
		return if over:get() then "$hover" else "transparent"
	end
	return background, function(inside: boolean)
		over:set(inside)
	end
end

local HEX_DIGITS = { [3] = 1, [4] = 1, [6] = 2, [8] = 2 }

-- A colour as `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`, in 0 to 255.
local function channels(value: any): { number }?
	local hex = resolve(value)
	if type(hex) ~= "string" or not string.match(hex, "^#%x+$") then
		return nil
	end
	local digits = HEX_DIGITS[#hex - 1]
	if not digits then
		return nil
	end
	local out: { number } = {}
	for i = 2, #hex, digits do
		local pair = string.sub(hex, i, i + digits - 1)
		local n = tonumber(pair, 16) or 0
		table.insert(out, if digits == 1 then n * 17 else n)
	end
	if #out == 3 then
		table.insert(out, 255)
	end
	return out
end

-- Whether `blend` can mix this fill: a theme token or a hex colour, not a
-- function, `transparent` or a colour name.
local function blends(value: any): boolean
	if type(value) ~= "string" or value == "transparent" then
		return false
	end
	if string.sub(value, 1, 1) == "$" then
		return true
	end
	return channels(value) ~= nil
end

-- `from` to `to` at `t`, mixed premultiplied as a compositor mixes them: a
-- solid fill fading into a translucent one never shows lighter than either.
local function blend(from: string, to: string, t: number): string
	local a, b = channels(from), channels(to)
	if not a or not b then
		return if t < 0.5 then from else to
	end
	local alpha = a[4] * (1 - t) + b[4] * t
	if alpha <= 0 then
		return "#00000000"
	end
	local function mix(i: number): number
		local value = (a[i] * a[4] * (1 - t) + b[i] * b[4] * t) / alpha
		return math.clamp(math.floor(value + 0.5), 0, 255)
	end
	return string.format("#%02x%02x%02x%02x", mix(1), mix(2), mix(3), math.floor(alpha + 0.5))
end

return {
	motion = motion,
	row = row,
	blend = blend,
	blends = blends,
	INITIAL_PROGRESS = HOVER_INITIAL_PROGRESS,
}
