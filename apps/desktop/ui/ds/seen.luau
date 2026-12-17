--!strict
-- Shared 14-point seen checkbox for file headers and tree rows.

require("./theme")
local Hover = require("./hover")
local Icon = require("./icon")
local Tooltip = require("./tooltip")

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
	-- The box tints as the check draws on from its left; unmarking runs back.
	local box = ui.ref()
	local tint, stop_tint = Hover.motion(box, {
		bg = { "transparent", "$reviu.add.gut" },
		border_color = { rest_border, "$reviu.add.line" },
	})
	local seen = ui.computed(is_seen)
	local shown = seen:peek()
	local shown_scope = if scope then scope() else nil
	local drawn = ui.use_state(if shown then 1 else 0)
	ui.effect(function()
		local now = seen:get()
		local goal = if now then 1 else 0
		local now_scope = if scope then scope() else nil
		local at_once = now_scope ~= shown_scope or ui.prefers.reduced_motion:get()
		local toggled = now ~= shown
		shown, shown_scope = now, now_scope
		if at_once then
			stop_tint()
			drawn:set(goal)
			return
		end
		if toggled then
			tint(now)
		end
		local distance = math.abs(goal - drawn:peek())
		if distance == 0 then
			return
		end
		local duration = if now then "motion.duration.normal" else "motion.duration.fast"
		local clip = anime.animate(drawn, {
			value = goal,
			duration = (ui.theme.get(duration) :: number) * distance,
			ease = ui.theme.get("motion.ease.standard") :: string,
		})
		ui.on_cleanup(function()
			clip:cancel()
		end)
	end)
	local tip = props.tooltip
	local tooltip = if tip ~= nil then Tooltip.view(tip) else nil
	return ui.div {
		ref = box,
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
			return if is_seen() then "$reviu.add.gut" else "transparent"
		end,
		border_color = function(): string
			return if is_seen() then "$reviu.add.line" else rest_border()
		end,
		color = "$reviu.add",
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
