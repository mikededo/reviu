--!strict
require("./theme")

return function(progress: State<number>, shown: () -> boolean)
	ui.effect(function()
		local goal = if shown() then 1 else 0
		if ui.prefers.reduced_motion:get() then
			progress:set(goal)
			return
		end
		if progress:peek() == goal then
			return
		end
		local clip = anime.animate(progress, {
			value = goal,
			duration = ui.theme.get("motion.duration.normal") :: number,
			ease = ui.theme.get("motion.ease.standard") :: string,
		})
		ui.on_cleanup(function()
			clip:cancel()
		end)
	end)
end
