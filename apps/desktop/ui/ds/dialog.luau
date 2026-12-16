--!strict
require("./theme")

type Props = {
	id: string,
	label: string,
	open: () -> boolean,
	replaced: () -> boolean,
	close: () -> (),
	after_close: (() -> ())?,
	on_key: (KeyEvent) -> boolean,
	top: (() -> number)?,
	body: (() -> number, () -> number) -> Node,
}

-- Keep the native focus scope until the last frame. Native backdrop dismissal
-- would tear it down immediately, so the scrim handles that press inside it.
return ui.component(function(props: Props): Node
	local progress = ui.use_state(0)
	local open = ui.computed(props.open)
	local replaced = ui.computed(props.replaced)
	local visible = ui.computed(function(): boolean
		return open:get() or (not replaced:get() and progress:get() > 0)
	end)
	local was_visible = false
	ui.effect(function()
		local shown = visible:get()
		if was_visible and not shown and props.after_close then
			props.after_close()
		end
		was_visible = shown
	end)
	ui.effect(function()
		local goal = if open:get() then 1 else 0
		if ui.prefers.reduced_motion:get() or replaced:get() then
			progress:set(goal)
			return
		end
		local distance = math.abs(goal - progress:peek())
		if distance == 0 then
			return
		end
		local clip = anime.animate(progress, {
			value = goal,
			duration = (ui.theme.get("motion.duration.dialog") :: number) * distance,
			ease = ui.theme.get("motion.ease.dialog"),
		})
		ui.on_cleanup(function()
			clip:cancel()
		end)
	end)
	local function opacity(): number
		-- zgx excludes fully transparent nodes from hit testing.
		return math.max(0.01, progress:get())
	end
	local function scale(): number
		return 0.95 + 0.05 * progress:get()
	end
	local function width(): number
		return ui.window.size:get().width
	end
	local function height(): number
		return ui.window.size:get().height
	end
	return ui.modal {
		id = props.id,
		label = props.label,
		open = function(): boolean
			return visible:get()
		end,
		on_close = props.close,
		dismiss_on_backdrop = false,
		w = width,
		h = height,
		max_w = width,
		max_h = height,
		rounded = 0,
		p = 0,
		gap = 0,
		bg = "transparent",
		border = 0,
		color = "$text.primary",
		font = "$font.sans",
		text_size = "$font.size.md",
		on_key = function(e: KeyEvent): boolean
			if e.key == "Escape" then
				props.close()
				return true
			end
			return props.on_key(e)
		end,
		build = function(): Node
			return ui.column {
				w_full = true,
				h_full = true,
				relative = true,
				items = "center",
				justify = if props.top then "start" else "center",
				pt = props.top or 0,
				ui.div {
					id = "dialog-scrim",
					absolute = true,
					top = 0,
					bottom = 0,
					left = 0,
					right = 0,
					bg = "$reviu.scrim",
					opacity = opacity,
					on_press = function(_: PointerEvent)
						props.close()
					end,
				},
				props.body(opacity, scale),
			}
		end,
	}
end)
