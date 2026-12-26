--!strict
-- A draggable divider edge: pointer drag, double click reset and keyboard
-- arrows over a width owned by the caller.

export type Props = {
	id: string,
	label: string,
	side: "left" | "right",
	inset: boolean?,
	width: () -> number,
	min: (() -> number) | number,
	max: (() -> number) | number,
	hidden: (() -> boolean)?,
	focus: Styles?,
	on_hover: ((boolean) -> ())?,
	on_live: ((number?) -> ())?,
	on_commit: ((number) -> ())?,
	on_reset: (() -> ())?,
}

local Resize = ui.component(function(props: Props): Node
	local drag: { x: number, width: number }? = nil
	local function bound(value: (() -> number) | number): number
		return if type(value) == "function" then value() else value
	end
	local function clamp(width: number): number
		local lo = bound(props.min)
		local hi = math.max(lo, bound(props.max))
		return math.clamp(width, lo, hi)
	end
	local function direction(): number
		return if props.side == "left" then -1 else 1
	end
	local function notify_live(width: number?)
		if props.on_live then
			props.on_live(width)
		end
	end
	local function cancel()
		if drag ~= nil then
			drag = nil
			notify_live(nil)
		end
		if props.on_hover then
			props.on_hover(false)
		end
	end
	ui.effect(function()
		if not ui.window.active:get() or (props.hidden and props.hidden()) then
			cancel()
		end
	end)
	ui.on_cleanup(cancel)

	local offset = function(): number
		if props.inset then
			return 0
		end
		return -(ui.theme.get("space.3") :: number) / 2
	end

	return ui.div {
		id = props.id,
		absolute = true,
		top = 0,
		bottom = 0,
		left = if props.side == "left" then offset else nil,
		right = if props.side == "right" then offset else nil,
		w = "$space.3",
		hidden = props.hidden,
		cursor = "col_resize",
		focusable = true,
		role = "group",
		label = props.label,
		focus = props.focus,
		on_hover = props.on_hover,
		on_press = function(e: PointerEvent)
			if e.clicks == 2 then
				return
			end
			local width = props.width()
			drag = { x = e.x, width = width }
		end,
		on_pointer_move = function(e: PointerEvent)
			local start = drag
			if start then
				notify_live(if e.x == start.x then nil else clamp(start.width + direction() * (e.x - start.x)))
			end
		end,
		on_release = function(e: PointerEvent)
			local start = drag
			drag = nil
			notify_live(nil)
			if start and e.x ~= start.x then
				local width = clamp(start.width + direction() * (e.x - start.x))
				if width ~= clamp(start.width) and props.on_commit then
					props.on_commit(width)
				end
			end
		end,
		on_double_click = if props.on_reset then function()
			props.on_reset()
		end else nil,
		on_key = function(e: KeyEvent): boolean
			if e.key ~= "ArrowLeft" and e.key ~= "ArrowRight" then
				return false
			end
			local width = props.width()
			local step = ui.theme.get("space.6") :: number
			local grow = if props.side == "left" then e.key == "ArrowLeft" else e.key == "ArrowRight"
			local next_width = clamp(width + (if grow then step else -step))
			if next_width ~= width and props.on_commit then
				props.on_commit(next_width)
			end
			return true
		end,
	}
end)

return function(props: Props): Node
	return Resize(props)
end
