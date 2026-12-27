--!strict
local Names = require("./names")
local NamePeek = require("./name_peek")

type Dispatch = (string, any) -> ()
type Box = { x: number, y: number, w: number, h: number }
type Target = { row: number, side: string?, version: number, column: number, name: string, boxes: { Box }? }
type Press = { target: Target, x: number, y: number }

local MOVES: { [string]: string } = {
	ArrowLeft = "left", h = "left", ArrowRight = "right", l = "right",
	ArrowUp = "up", k = "up", ArrowDown = "down", j = "down",
}
local DRAG_SLOP = 3

local function same(a: Target?, b: Target?): boolean
	if a == nil or b == nil then return a == b end
	return a.row == b.row and a.side == b.side and a.column == b.column and a.version == b.version and a.name == b.name
end

local function moved(press: Press, event: PointerEvent): boolean
	return (press.x - event.x)^2 + (press.y - event.y)^2 >= DRAG_SLOP^2
end

local function view_target(boxes: { Box }?, root: any, id: string): Node
	local element = root:peek()
	if not element or not element.x or not element.y or not boxes then return ui.div { pointer_events = "none" } end
	local left, top = element.x, element.y
	local lines: { Node } = {}
	for _, box in boxes do
		table.insert(lines, ui.div {
			absolute = true,
			left = box.x - left,
			top = box.y - top + math.max(0, box.h - 2),
			w = box.w,
			h = 1,
			bg = "$reviu.accent",
			pointer_events = "none",
		})
	end
	return ui.div {
		id = id,
		absolute = true,
		top = 0,
		left = 0,
		right = 0,
		bottom = 0,
		z = 6,
		pointer_events = "none",
		table.unpack(lines),
	}
end

local function attach(
	read: () -> any,
	dispatch: Dispatch,
	root: any,
	list: any,
	row_at: (number) -> number?,
	row_box: (number, string?) -> Box?,
	geometry: () -> (),
	current_row: () -> number?,
	reveal: (any) -> ()
)
	local hover = ui.use_state(nil :: Target?)
	local cursor = ui.use_state(nil :: Target?)
	local pressed: Press? = nil

	local function leave()
		dispatch("names_escape")
		local element = root:peek()
		-- Closing the whole file leaves its box, which takes the focus back.
		if element and not Names.answer:peek() then element:focus({ scroll = false }) end
	end
	local peek = NamePeek.attach {
		dispatch = dispatch,
		version = function(): number return read().version end,
		wrap = function(): boolean return read().wrap ~= false end,
		reveal = reveal,
		leave = leave,
	}

	local function clear()
		pressed = nil
		if hover:peek() then
			hover:set(nil)
			ui.call_sync("names.clear_pointer")
		end
	end

	local function at(e: PointerEvent): Target?
		if (Names.answer:peek() or {}).expanded then return nil end
		local index = row_at(e.y)
		local element = list:peek()
		local before = root:peek()
		if not index or not before or not element or not element.x or not element.width then return nil end
		local side = if read().layout ~= "split" then nil elseif e.x < element.x + element.width / 2 then "old" else "new"
		local hit: any = ui.call_sync("names.pointer", { row = index, side = side, x = e.x, y = e.y })
		return if type(hit) == "table" then hit :: Target else nil
	end

	local function ask(target: Target, uses: boolean)
		dispatch("names_ask", { row = target.row, side = target.side, column = target.column, version = target.version, name = target.name, uses = uses })
	end

	local function move_cursor(direction: string, start: number, previous: Target?)
		local target: any = ui.call_sync("names.cursor", {
			row = start,
			move = direction,
			side = if previous then previous.side else nil,
			column = if previous then previous.column else nil,
		})
		if type(target) ~= "table" then return end
		cursor:set(target :: Target)
		if target.row ~= start then
			local element = list:peek()
			if element then element:scroll_to_row(target.row, { align = "nearest" }) end
		end
	end

	local function start(): boolean
		local row = current_row()
		if not row then return false end
		clear()
		move_cursor("start", row, nil)
		local element = root:peek()
		if element then element:focus({ scroll = false }) end
		return true
	end

	local function on_key(e: KeyEvent): boolean
		if e.editing or e.cmd or e.ctrl or e.meta or e.alt then return false end
		if e.key == "Escape" and Names.answer:peek() then
			leave()
			return true
		end
		local target = cursor:peek()
		if not target then return false end
		if e.key == "Escape" then
			cursor:set(nil)
		elseif e.key == "Enter" then
			ask(target, e.shift)
		else
			local direction = MOVES[e.key]
			if not direction then return false end
			move_cursor(direction, target.row, target)
		end
		return true
	end

	local function on_move(e: PointerEvent)
		if not e.cmd then return end
		local down = pressed
		if down and moved(down, e) then pressed = nil end
		local target = at(e)
		if not target and hover:peek() then
			clear()
		elseif not same(hover:peek(), target) then
			hover:set(target)
		end
	end

	local function on_press(e: PointerEvent)
		if not e.cmd or e.alt or (e.clicks or 1) ~= 1 then return end
		local target = at(e)
		if target then
			pressed = { target = target, x = e.x, y = e.y }
			hover:set(target)
		end
	end

	local function on_release(e: PointerEvent)
		local down = pressed
		pressed = nil
		if not e.cmd or not down or moved(down, e) then return end
		local target = at(e)
		if target and same(down.target, target) then
			clear()
			ask(target, e.shift)
		end
	end

	local function layers(): { Node }
		return {
			ui.presence(function(): Target? return hover:get() end, function(target: Target): Node
				local initial = read()
				local held = ui.modifiers.meta:peek() or ui.modifiers.control:peek()
				local watched = false
				ui.effect(function()
					geometry()
					local current = read()
					local command = ui.modifiers.meta:get() or ui.modifiers.control:get()
					if (held and not command) or watched or current.version ~= initial.version then clear() end
					watched = true
				end)
				return view_target(target.boxes, root, "name-hover")
			end),
			ui.presence(function(): Target? return cursor:get() end, function(target: Target): Node
				local ink = ui.use_state(nil :: { Box }?)
				ui.effect(function()
					geometry()
					if target.version ~= read().version then cursor:set(nil); return end
					local bounds = row_box(target.row, target.side)
					if bounds then
						local boxes: any = ui.call_sync("names.paint", { target = target, bounds = bounds })
						ink:set(if type(boxes) == "table" then boxes :: { Box } else nil)
					else
						ink:set(nil)
					end
				end)
				return ui.div {
					absolute = true, left = 0, right = 0, top = 0, bottom = 0, z = 7, pointer_events = "none",
					ui.presence(ink, function(boxes: { Box }): Node return view_target(boxes, root, "name-keyboard-cursor") end),
					ui.show(function(): boolean return Names.answer:get() == nil end, ui.text {
						`{target.name}  ·  ← → nombres  ↑ ↓ líneas  ↵ definición  ⇧↵ usos  Esc salir`,
						id = "name-keyboard-hint",
						literal = true,
						absolute = true,
						bottom = 8,
						right = 8,
						pointer_events = "none",
						bg = "$surface.raised",
						border = 1,
						border_color = "$reviu.line",
						px = "$space.4",
						py = "$space.3",
						text_size = "$font.size.xs",
						color = "$text.secondary",
					}),
				}
			end),
			Names.layer(function(): boolean return read().wrap ~= false end, leave),
		}
	end

	return { clear = clear, start = start, on_key = on_key, on_move = on_move, on_press = on_press, on_release = on_release, layers = layers, peek = peek }
end

return { attach = attach }
