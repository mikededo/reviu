--!strict
require("./theme")

local HOVER_INITIAL_PROGRESS = 0.1

type Transition = { any }

export type Transitions = {
	bg: Transition?,
	opacity: Transition?,
	border_color: Transition?,
}

local function resolve(value: any): any
	if value == "transparent" then
		return "#00000000"
	end
	if type(value) == "string" and string.sub(value, 1, 1) == "$" then
		return ui.theme.get(string.sub(value, 2))
	end
	return value
end

local function motion(ref: Ref, transitions: Transitions, selected: (() -> boolean)?): ((boolean) -> (), () -> ())
	local clip: any = nil
	-- The node's own style already holds the final look.
	local function stop()
		if clip then
			anime.utils.cleanInlineStyles(clip)
			clip:cancel()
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
	local function play(inside: boolean)
		local el = ref:get()
		if not el or ui.prefers.reduced_motion:peek() or (selected and selected()) then
			return
		end
		if clip then
			clip:alternate()
			return
		end
		local function frames(pair: Transition): { any }
			local base = resolve(if type(pair[1]) == "function" then pair[1]() else pair[1])
			local hot = resolve(pair[2])
			return if inside then { base, hot } else { hot, base }
		end
		local duration = ui.theme.get("motion.duration.fast") :: number
		local params: ElementParams = {
			duration = duration,
			ease = ui.theme.get("motion.ease.standard"),
			onComplete = function()
				anime.utils.cleanInlineStyles(clip)
				clip = nil
			end,
			bg = if transitions.bg then frames(transitions.bg) else nil,
			opacity = if transitions.opacity then frames(transitions.opacity) else nil,
			border_color = if transitions.border_color then frames(transitions.border_color) else nil,
		}
		clip = anime.animate(el, params)
		if inside then
			clip:seek(duration * HOVER_INITIAL_PROGRESS)
		end
	end
	return play, stop
end

local function row(ref: Ref, selected: () -> boolean): (() -> string, (boolean) -> ())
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
