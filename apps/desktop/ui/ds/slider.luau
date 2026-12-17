--!strict
-- A range control with a round thumb. zgx's own slider paints a square one
-- that takes no style.

require("./theme")

export type Props = {
	id: string,
	label: string,
	value: () -> number,
	min: number,
	max: number,
	step: number,
	w: number,
	value_text: () -> string,
	on_change: (number) -> (),
}

local H = 20
local TRACK = 4
local THUMB = 14

return ui.component(function(props: Props): Node
	local dragging = false
	local travel = props.w - THUMB

	-- Losing the window cancels a press without a release.
	ui.effect(function()
		if not ui.window.active:get() then
			dragging = false
		end
	end)

	local function offset(): number
		local fraction = (props.value() - props.min) / (props.max - props.min)
		return math.clamp(fraction, 0, 1) * travel
	end
	local function move_to(x: number)
		local fraction = math.clamp((x - THUMB / 2) / travel, 0, 1)
		local steps = math.round(fraction * (props.max - props.min) / props.step)
		local value = math.min(props.min + steps * props.step, props.max)
		if math.abs(value - props.value()) > props.step / 2 then
			props.on_change(value)
		end
	end

	return ui.div {
		id = props.id,
		role = "slider",
		label = props.label,
		value = props.value,
		value_text = props.value_text,
		min = props.min,
		max = props.max,
		step = props.step,
		keyboard = true,
		focusable = true,
		relative = true,
		w = props.w,
		h = H,
		shrink = 0,
		cursor = "pointer",
		rounded = "$radius.full",
		focus = { outline = 2, outline_offset = 1, outline_color = "$focus.ring" },
		on_change = props.on_change,
		on_press = function(e: PointerEvent)
			dragging = true
			move_to(e.local_x)
		end,
		on_pointer_move = function(e: PointerEvent)
			if dragging then
				move_to(e.local_x)
			end
		end,
		on_release = function()
			dragging = false
		end,
		ui.div {
			absolute = true,
			left = 0,
			top = (H - TRACK) / 2,
			w = props.w,
			h = TRACK,
			rounded = "$radius.full",
			bg = "$border",
			pointer_events = "none",
		},
		ui.div {
			absolute = true,
			left = 0,
			top = (H - TRACK) / 2,
			w = function(): number
				return offset() + THUMB / 2
			end,
			h = TRACK,
			rounded = "$radius.full",
			bg = "$accent",
			pointer_events = "none",
		},
		ui.div {
			absolute = true,
			left = 0,
			top = (H - THUMB) / 2,
			w = THUMB,
			h = THUMB,
			rounded = "$radius.full",
			border = 2,
			border_color = "$accent",
			bg = "$surface.raised",
			x = offset,
			pointer_events = "none",
		},
	}
end)
