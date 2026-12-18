--!strict
-- What takes the place of something that left shows by opacity alone: no slide.

local DURATION = 120

return function(from: number): State<number>
	local opacity = ui.use_state(from)
	ui.effect(function()
		if opacity:peek() == 1 then
			return
		end
		if ui.prefers.reduced_motion:get() then
			opacity:set(1)
			return
		end
		local clip = anime.animate(opacity, { value = 1, duration = DURATION, ease = "linear" })
		ui.on_cleanup(function()
			clip:cancel()
		end)
	end)
	return opacity
end
