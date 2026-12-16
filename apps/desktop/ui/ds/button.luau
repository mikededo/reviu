--!strict
require("./theme")

type Props = Merge<ContainerProps, { [number]: Child }>

type StyleBase = string | number | (() -> string | number) | nil

local Hover = require("./hover")
local Tooltip = require("./tooltip")

local Control = ui.component(function(props: { control: Props }): Node
	local p = table.clone(props.control) :: any
	p.rounded = p.rounded or "$radius.full"
	if type(p.tooltip) == "string" then
		p.description = p.description or p.tooltip
		p.tooltip = Tooltip.view(p.tooltip)
		p.tooltip_delay = p.tooltip_delay or Tooltip.delay
	end
	if not p.hover then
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
			animated.bg = ui.tween(over, {
				from = p.bg,
				to = p.hover.bg,
				duration = ui.theme.get("motion.duration.fast") :: number,
				ease = ui.theme.get("motion.ease.standard") :: string,
			})
			animated.on_hover = function(inside: boolean)
				over:set(inside)
			end
			return ui.button(animated)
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
		local animate = Hover.motion(ref, transitions, nil)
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
