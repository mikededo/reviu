--!strict
-- Switch visual: a 32 by 18 track with a 14 pt knob inset 2 pt at either end,
-- sliding and tinting over motion.duration.fast, or jumping with reduced motion.

require("./theme")

export type Props = {
	switch_id: string,
	on: () -> boolean,
}

local SWITCH_W = 32
local SWITCH_H = 18
local SWITCH_KNOB = 14
local SWITCH_BORDER = 1
local SWITCH_INSET = (SWITCH_H - SWITCH_KNOB) / 2
local SWITCH_TRAVEL = SWITCH_W - SWITCH_KNOB - SWITCH_INSET * 2

local function motion_fast(): number
	return (ui.theme.get("motion.duration.fast") :: number?) or 120
end

local function motion_ease(): string
	return (ui.theme.get("motion.ease.standard") :: string?) or "out(3)"
end

return ui.component(function(props: Props): Node
	local on_state = ui.computed(function(): boolean
		return props.on()
	end)
	local function track_bg(): string
		return if on_state:get() then "$accent" else "$surface.sunken"
	end
	local function knob_x(): number
		return if on_state:get() then SWITCH_TRAVEL else 0
	end
	local track_ref = ui.ref()
	local knob_ref = ui.ref()
	local track_animation: any = nil
	local knob_animation: any = nil
	local shown = on_state:get()
	local function stop_track()
		if track_animation ~= nil then
			anime.utils.cleanInlineStyles(track_animation)
			track_animation:cancel()
			track_animation = nil
		end
	end
	local function stop_knob()
		if knob_animation ~= nil then
			anime.utils.cleanInlineStyles(knob_animation)
			knob_animation:cancel()
			knob_animation = nil
		end
	end
	ui.effect(function()
		local reduced = ui.prefers.reduced_motion:get()
		local on = on_state:get()
		if reduced then
			stop_track()
			stop_knob()
			shown = on
			return
		end
		if on == shown then
			return
		end
		local before = shown
		shown = on
		local track = track_ref:get()
		local knob = knob_ref:get()
		if track == nil or knob == nil then
			return
		end
		stop_track()
		stop_knob()
		local from_color = ui.theme.get(if before then "accent" else "surface.sunken") :: string
		local to_color = ui.theme.get(if on then "accent" else "surface.sunken") :: string
		local duration = motion_fast()
		local ease = motion_ease()
		local track_clip: any
		track_clip = anime.animate(track, {
			backgroundColor = {
				from = from_color,
				to = to_color,
				duration = duration,
				ease = ease,
			},
			onComplete = function()
				if track_animation == track_clip then
					anime.utils.cleanInlineStyles(track_clip)
					track_animation = nil
				end
			end,
		})
		track_animation = track_clip
		local knob_clip: any
		knob_clip = anime.animate(knob, {
			x = {
				from = if before then SWITCH_TRAVEL else 0,
				to = if on then SWITCH_TRAVEL else 0,
				duration = duration,
				ease = ease,
			},
			onComplete = function()
				if knob_animation == knob_clip then
					anime.utils.cleanInlineStyles(knob_clip)
					knob_animation = nil
				end
			end,
		})
		knob_animation = knob_clip
	end)
	ui.on_cleanup(function()
		if track_animation ~= nil then
			track_animation:cancel()
			track_animation = nil
		end
		if knob_animation ~= nil then
			knob_animation:cancel()
			knob_animation = nil
		end
	end)
	return ui.row {
		id = props.switch_id .. "-track",
		ref = track_ref,
		w = SWITCH_W,
		h = SWITCH_H,
		shrink = 0,
		relative = true,
		rounded = "$radius.full",
		border = SWITCH_BORDER,
		border_color = function(): string
			return if on_state:get() then "$accent" else "$border.strong"
		end,
		bg = track_bg,
		ui.div {
			id = props.switch_id .. "-knob",
			ref = knob_ref,
			absolute = true,
			top = SWITCH_INSET - SWITCH_BORDER,
			left = SWITCH_INSET - SWITCH_BORDER,
			w = SWITCH_KNOB,
			h = SWITCH_KNOB,
			rounded = "$radius.full",
			bg = function(): string
				return if on_state:get() then "$reviu.accent.on" else "$text.secondary"
			end,
			x = knob_x,
		},
	}
end)
