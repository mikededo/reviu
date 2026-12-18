--!strict
require("./theme")

-- `row`: a list row, whose hover fill shows and clears on the pointer's frame.
-- A row is crossed by the pointer on its way elsewhere; a fade trails behind it.
type Props = Merge<ContainerProps, { [number]: Child, row: boolean? }>

type StyleBase = string | number | (() -> string | number) | nil

local Hover = require("./hover")
local Tooltip = require("./tooltip")

local Control = ui.component(function(props: { control: Props }): Node
	local p = table.clone(props.control) :: any
	local row = p.row == true
	p.row = nil
	p.rounded = p.rounded or "$radius.full"
	if type(p.tooltip) == "string" then
		p.description = p.description or p.tooltip
		p.tooltip = Tooltip.view(p.tooltip)
	end
	if p.tooltip ~= nil then
		p.tooltip_delay = p.tooltip_delay or Tooltip.delay
	end
	if not p.hover or row then
		return ui.button(p)
	end
	-- A raised surface fades into a translucent wash. The native tween mixes
	-- premultiplied colours, so the intermediate frames cannot flash.
	if p.bg == "$surface.raised" and p.hover.bg == "$pressed" then
		return ui.show(ui.prefers.reduced_motion, ui.button(p), function(): Node
			local over = ui.use_state(false)
			local animated = table.clone(p)
			animated.hover = table.clone(p.hover)
			animated.hover.bg = nil
			animated.on_hover = function(inside: boolean)
				over:set(inside)
			end
			return ui.presence(function(): string
				local duration = (ui.theme.get("motion.duration.fast") :: number?) or 120
				local ease = (ui.theme.get("motion.ease.standard") :: string?) or "out(3)"
				return `{duration}|{ease}`
			end, function(key: string): Node
				local separator = string.find(key, "|", 1, true) or #key
				local duration = tonumber(string.sub(key, 1, separator - 1)) or 120
				local ease = string.sub(key, separator + 1)
				local copy = table.clone(animated)
				copy.bg = ui.tween(over, {
					from = p.bg,
					to = p.hover.bg,
					duration = duration,
					ease = ease,
				})
				return ui.button(copy)
			end)
		end)
	end
	local ref = p.ref or ui.ref()
	p.ref = ref
	local over = ui.use_state(false)
	local hover = table.clone(p.hover)
	local transitions: Hover.Transitions = {}
	local function bind(key: "bg" | "opacity" | "border_color", base: StyleBase, hot: any)
		if hot == nil or base == hot or base == nil then
			return
		end
		local pair = { base, hot }
		if key == "bg" then
			transitions.bg = pair
		elseif key == "opacity" then
			transitions.opacity = pair
		else
			transitions.border_color = pair
		end
		hover[key] = nil
		p[key] = function(): any
			if over:get() then
				return hot
			end
			return if type(base) == "function" then base() else base
		end
	end
	bind("bg", p.bg, hover.bg)
	bind("opacity", p.opacity or 1, hover.opacity)
	bind("border_color", p.border_color, hover.border_color)
	p.hover = hover
	if transitions.bg or transitions.opacity or transitions.border_color then
		local animate = Hover.motion(ref, transitions)
		p.on_hover = function(inside: boolean)
			if inside ~= over:peek() then
				over:set(inside)
				animate(inside)
			end
		end
	end
	return ui.button(p)
end)

return function(props: Props): Node
	return Control { control = props }
end
