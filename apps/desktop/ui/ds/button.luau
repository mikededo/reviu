--!strict
require("./theme")

-- `row`: a list row, whose hover fill shows and clears on the pointer's frame.
-- A row is crossed by the pointer on its way elsewhere; a fade trails behind it.
export type Props = Merge<ContainerProps, { [number]: Child, row: boolean? }>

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
	-- A solid fill fading into a translucent wash flashes under `ds/hover`, whose
	-- anime tween mixes straight RGBA: the early frames are nearly opaque and far
	-- lighter than either end. This one mixes premultiplied colours, so no frame
	-- can flash. A fill that is a function or a colour name, or a hover that
	-- also moves the border or the opacity, stays with `ds/hover`.
	if
		Hover.blends(p.bg)
		and Hover.blends(p.hover.bg)
		and p.hover.border_color == nil
		and p.hover.opacity == nil
	then
		-- One plain button, as the other branches return: a wrapper that swaps
		-- on a preference or a token would rebuild the button whenever its
		-- props change, and drop the focus it holds. `anime` runs the progress,
		-- so each hover reads the motion tokens and reduced motion as `ds/hover`
		-- does; the ends are the tokens themselves, which follow the theme.
		local progress = ui.use_state(0)
		local goal = 0
		local clip: any = nil
		-- Which run is current, by number: a clip its own callback held would
		-- keep itself alive.
		local run = 0
		local function stop()
			run += 1
			if clip then
				clip:cancel()
				clip = nil
			end
		end
		ui.on_cleanup(stop)
		ui.effect(function()
			if ui.prefers.reduced_motion:get() then
				stop()
				progress:set(goal)
			end
		end)
		local hot = p.hover.bg
		p.hover = table.clone(p.hover)
		p.hover.bg = nil
		p.on_hover = function(inside: boolean)
			goal = if inside then 1 else 0
			if ui.prefers.reduced_motion:peek() then
				stop()
				progress:set(goal)
				return
			end
			-- A reversal plays the running fade back from where it is.
			if clip then
				clip:alternate()
				return
			end
			local duration = (ui.theme.get("motion.duration.fast") :: number?) or 120
			if duration <= 0 then
				progress:set(goal)
				return
			end
			local own = run
			clip = anime.animate(progress, {
				value = goal,
				duration = duration,
				ease = ui.theme.get("motion.ease.standard"),
				onComplete = function()
					if run == own then
						clip = nil
					end
				end,
			})
			-- The pointer's frame already shows the hover start, as `ds/hover`.
			if inside then
				clip:seek(duration * Hover.INITIAL_PROGRESS)
			end
		end
		local base = p.bg
		p.bg = function(): string
			local t = progress:get()
			if t <= 0 then
				return base
			elseif t >= 1 then
				return hot
			end
			return Hover.blend(base, hot, t)
		end
		return ui.button(p)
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
