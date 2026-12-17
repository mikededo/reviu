--!strict
-- Shared 14-point seen checkbox for file headers and tree rows.

require("./theme")
local Icon = require("./icon")
local Tooltip = require("./tooltip")

-- Slower than the shared tokens: on a 10-point glyph 180 ms passes unnoticed.
local DRAW_ON = 260
local DRAW_OFF = 160
local DRAW_EASE = "out(1.5)"
local SQUEEZE = 0.14

export type Props = {
	seen: boolean | (() -> boolean),
	-- What the box belongs to: when it changes, `seen` is another file's and
	-- shows at once.
	scope: (() -> string)?,
	tooltip: string | (() -> string)?,
	disabled: (() -> boolean)?,
	on_toggle: () -> (),
	on_focus: (() -> ())?,
	on_blur: (() -> ())?,
}

local function reader(value: boolean | (() -> boolean)): () -> boolean
	if type(value) == "function" then
		return value :: () -> boolean
	end
	local fixed = value :: boolean
	return function(): boolean
		return fixed
	end
end

local function channels(token: string): { number }
	local hex = ui.theme.get(string.sub(token, 2)) :: string
	local out = {}
	for i = 2, 8, 2 do
		table.insert(out, tonumber(string.sub(hex, i, i + 1), 16) or 255)
	end
	return out
end

local function blend(from: string, to: string, amount: number): string
	if amount <= 0 then
		return from
	elseif amount >= 1 then
		return to
	end
	local b = channels(to)
	local a = if from == "transparent" then { b[1], b[2], b[3], 0 } else channels(from)
	local hex = "#"
	for i = 1, 4 do
		hex ..= string.format("%02x", math.round(a[i] + (b[i] - a[i]) * amount))
	end
	return hex
end

return ui.component(function(props: Props): Node
	local hovered = ui.use_state(false)
	local is_seen = reader(props.seen)
	local scope = props.scope
	local disabled = props.disabled
	local function is_disabled(): boolean
		return disabled ~= nil and disabled() == true
	end
	local function toggle()
		if is_disabled() then
			return
		end
		props.on_toggle()
	end
	local function rest_border(): string
		return if not is_disabled() and hovered:get() then "$text.tertiary" else "$reviu.line.strong"
	end
	-- Everything that moves follows how much of the check is drawn, so a run
	-- reversed midway never jumps.
	local seen = ui.computed(is_seen)
	local drawn = ui.use_state(if seen:peek() then 1 else 0)
	local shown_scope = if scope then scope() else nil
	ui.effect(function()
		local now = seen:get()
		local goal = if now then 1 else 0
		local now_scope = if scope then scope() else nil
		local at_once = now_scope ~= shown_scope or ui.prefers.reduced_motion:get()
		shown_scope = now_scope
		if at_once then
			drawn:set(goal)
			return
		end
		local distance = math.abs(goal - drawn:peek())
		if distance == 0 then
			return
		end
		local clip = anime.animate(drawn, {
			value = goal,
			duration = (if now then DRAW_ON else DRAW_OFF) * distance,
			ease = DRAW_EASE,
		})
		ui.on_cleanup(function()
			clip:cancel()
		end)
	end)
	-- The tint is whole by the time half the check is drawn.
	local function tint(from: string, to: string): string
		return blend(from, to, math.min(1, drawn:get() * 2))
	end
	local tip = props.tooltip
	local tooltip = if tip ~= nil then Tooltip.view(tip) else nil
	return ui.div {
		w = 14,
		h = 14,
		p = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		role = "checkbox",
		label = "Marcar como visto",
		checked = is_seen,
		focusable = true,
		disabled = is_disabled,
		selectable = false,
		cursor = "pointer",
		rounded = "$radius.sm",
		border = 1,
		bg = function(): string
			return tint("transparent", "$reviu.add.gut")
		end,
		border_color = function(): string
			return tint(rest_border(), "$reviu.add.line")
		end,
		color = "$reviu.add",
		scale = function(): number
			return 1 - SQUEEZE * math.sin(math.pi * drawn:get())
		end,
		opacity = function(): number
			return if is_disabled() then 0.45 else 1
		end,
		focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
		tooltip = tooltip,
		tooltip_delay = if tooltip ~= nil then Tooltip.delay else nil,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		on_focus = props.on_focus,
		on_blur = props.on_blur,
		on_click = toggle,
		ui.div {
			clip_inset_percent = function(): Sides
				return { 0, (1 - drawn:get()) * 100, 0, 0 }
			end,
			Icon.view("check", 10),
		},
	}
end)
