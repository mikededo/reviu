--!strict
require("./theme")

local HOVER_INITIAL_PROGRESS = 0.1

local function resolve(value: any): any
	if value == "transparent" then
		return "#00000000"
	end
	if type(value) == "string" and string.sub(value, 1, 1) == "$" then
		return ui.theme.get(string.sub(value, 2))
	end
	return value
end

local function motion(ref: any, transitions: { [string]: { any } }, selected: (() -> boolean)?): (boolean) -> ()
	local clip: any = nil
	local function stop()
		if clip then
			clip:revert()
			clip = nil
		end
	end
	ui.on_cleanup(stop)
	ui.effect(function()
		local reduced = ui.prefers.reduced_motion:get()
		if reduced or (selected and selected()) then
			stop()
		end
	end)
	return function(inside: boolean)
		local el = ref:get()
		if not el or ui.prefers.reduced_motion:peek() or (selected and selected()) then
			return
		end
		if clip then
			clip:alternate()
			return
		end
		local params: any = {
			duration = ui.theme.get("motion.duration.fast"),
			ease = ui.theme.get("motion.ease.standard"),
			onComplete = function()
				anime.utils.cleanInlineStyles(clip)
				clip = nil
			end,
		}
		for key, pair in transitions do
			local base = resolve(if type(pair[1]) == "function" then pair[1]() else pair[1])
			local hot = resolve(pair[2])
			params[key] = if inside then { base, hot } else { hot, base }
		end
		clip = anime.animate(el, params)
		if inside then
			clip:seek(params.duration * HOVER_INITIAL_PROGRESS)
		end
	end
end

local function row(ref: any, selected: () -> boolean): (() -> string, (boolean) -> ())
	local over = ui.use_state(false)
	local animate = motion(ref, { bg = { "transparent", "$hover" } }, selected)
	local function background(): string
		if selected() then
			return "$selection.item"
		end
		return if over:get() then "$hover" else "transparent"
	end
	return background, function(inside: boolean)
		if inside ~= over:peek() then
			over:set(inside)
			animate(inside)
		end
	end
end

return { motion = motion, row = row }
