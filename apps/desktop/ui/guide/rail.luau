--!strict
-- The guide rail: a strip of read circles that opens over the guide with the title of
-- every stop while the pointer or the keyboard is in it. The guide keeps its place.
-- The reader can also pin it open: then it takes its own room beside the guide.

local Button = require("../ds/button")
local Icon = require("../ds/icon")
local Progress = require("../ds/progress")
local StatusCircle = require("../ds/status_circle")
local Tooltip = require("../ds/tooltip")
require("../ds/theme")

type Dispatch = (string, any?) -> ()

local TRANSPARENT = "#00000000"
local ROW_H = 36
local CIRCLE = 14
local PIN = 24
-- From the panel to the card, and from the card, border included, to its rows.
local EDGE = 5
local ROW_PAD = 8
local CLOSED_W = CIRCLE + (ROW_PAD + EDGE) * 2
local WIDTH = CLOSED_W + EDGE
local OPEN_W = 336
local TITLE_GAP = 12
-- A pinned rail leaves at least this to the guide. With less room it goes back to the strip.
local GUIDE_MIN_W = 560
-- Long enough that crossing the strip on the way to the guide does not open it.
local OPEN_DELAY = 90
local CLOSE_DELAY = 160

-- Whether there is room to pin the rail in `area`, the width of the rail and the guide.
local function fits(area: number): boolean
	return area >= OPEN_W + EDGE + GUIDE_MIN_W
end

local function pinned(read: () -> any): boolean
	local snapshot = read()
	return type(snapshot) == "table" and snapshot.guide_rail_open == true
end

local function rail_of(read: () -> any): { any }
	local snapshot = read()
	local guide = if type(snapshot) == "table" then snapshot.guide else nil
	return if type(guide) == "table" and type(guide.rail) == "table" then guide.rail else {}
end

local function item_by_id(read: () -> any, id: string): any
	for _, item in rail_of(read) do
		if type(item) == "table" and item.id == id then
			return item
		end
	end
	return {}
end

local function row(
	read: () -> any,
	dispatch: Dispatch,
	id: string,
	on_focus: (string, boolean) -> (),
	shown: State<number>
): Node
	local function live(): any
		return item_by_id(read, id)
	end
	local function current(): boolean
		return live().current == true
	end
	local function is_read(): boolean
		return live().read == true
	end
	return Button {
		id = `guide-rail-{id}`,
		w_full = true,
		h = ROW_H,
		px = ROW_PAD,
		py = 0,
		gap = TITLE_GAP,
		shrink = 0,
		items = "center",
		justify = "start",
		rounded = "$radius.md",
		bg = function(): string
			return if current() then "$pressed" else TRANSPARENT
		end,
		color = "$text.primary",
		cursor = "pointer",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = { outline = 2, outline_offset = -2, outline_color = "$focus.ring", border = 0 },
		role = "button",
		label = function(): string
			local row_now = live()
			return `{tostring(row_now.title or "")} · {tostring(row_now.area or "")}`
		end,
		selected = current,
		on_click = function()
			dispatch("select_stop", id)
			-- The click left the focus here: only the pointer keeps the card open now.
			on_focus(id, false)
		end,
		on_focus = function()
			on_focus(id, true)
		end,
		on_blur = function()
			on_focus(id, false)
		end,
		StatusCircle.view(function(): StatusCircle.Status
			return if is_read() then "done" else "new"
		end, CIRCLE),
		ui.text {
			function(): string
				return tostring(live().title or "")
			end,
			literal = true,
			grow = 1,
			basis = 0,
			min_w = 1,
			truncate = true,
			opacity = function(): number
				return shown:get()
			end,
			text_size = ui.raw(13.5, "rail stop title size from the approved layout"),
			line_height = ui.raw(19, "rail stop title line height"),
			weight = "$font.weight.medium",
			color = function(): string
				return if is_read() and not current() then "$text.secondary" else "$text.primary"
			end,
		},
	}
end

local function footer(read: () -> any, shown: State<number>, pin: Node): Node
	local function text(): string
		local snapshot = read()
		local guide = if type(snapshot) == "table" then snapshot.guide else nil
		local header = if type(snapshot) == "table" then snapshot.header else nil
		local total = if type(header) == "table" and type(header.files) == "number" then math.floor(header.files) else 0
		local other = 0
		if type(guide) == "table" and type(guide.rail) == "table" then
			for _, item in guide.rail do
				if type(item) == "table" and item.id == "files" and type(item.area) == "string" then
					other = tonumber(string.match(item.area, "^%d+")) or 0
				end
			end
		end
		-- The counts arrive with the diff, after the guide itself. A stale guide does not
		-- know which of today's files it explains.
		if total == 0 or (type(guide) == "table" and guide.stale == true) then
			return ""
		end
		local explained = math.max(0, total - other)
		return `{explained} de {total} archivos explicados`
	end
	return ui.row {
		id = "guide-rail-footer",
		w_full = true,
		h = ROW_H,
		shrink = 0,
		mt = "$space.2",
		-- The icon keeps the column of the circles.
		pl = ROW_PAD + CIRCLE / 2 - PIN / 2,
		pr = ROW_PAD,
		gap = TITLE_GAP + CIRCLE / 2 - PIN / 2,
		items = "center",
		ui.div { w = PIN, h = PIN, shrink = 0, pin },
		ui.text {
			text,
			literal = true,
			grow = 1,
			basis = 0,
			min_w = 1,
			truncate = true,
			opacity = function(): number
				return shown:get()
			end,
			text_size = "$font.size.sm",
			line_height = "$font.line.sm",
			color = "$text.tertiary",
		},
	}
end

local PIN_ID = "guide-rail-pin"

local View = ui.component(function(props: { read: () -> any, dispatch: Dispatch, area: () -> number }): Node
	local read = props.read
	local function docked_now(): boolean
		return pinned(read) and fits(props.area())
	end
	local hovered = ui.use_state(false)
	local focused = ui.use_state("")
	local open = ui.use_state(false)
	local shown = ui.use_state(if docked_now() then 1 else 0)
	-- How much of its own room beside the guide the rail has taken.
	local docked = ui.use_state(if docked_now() then 1 else 0)
	Progress(shown, function(): boolean
		return open:get() or docked_now()
	end)
	Progress(docked, docked_now)
	ui.effect(function()
		local goal = hovered:get() or focused:get() ~= ""
		if goal == open:peek() then
			return
		end
		local cancel = ui.after(if goal then OPEN_DELAY else CLOSE_DELAY, function()
			open:set(goal)
		end)
		ui.on_cleanup(cancel)
	end)
	-- Only the ids: a row rebuilt because its stop was read would lose the focus.
	local ids = ui.computed(function(): { string }
		local out: { string } = {}
		for _, item in rail_of(read) do
			table.insert(out, tostring(item.id))
		end
		return out
	end)
	-- The next row can take the focus before the last one reports losing it.
	local function on_focus(id: string, inside: boolean)
		if inside then
			focused:set(id)
		elseif focused:peek() == id then
			focused:set("")
		end
	end
	local function toggle_pin()
		local pin = not pinned(read)
		props.dispatch("set_guide_rail_open", pin)
		on_focus(PIN_ID, false)
		if not pin then
			-- The pointer is still on the icon: without this the card would stay open.
			hovered:set(false)
			open:set(false)
		end
	end
	local function pin_label(): string
		return if docked_now() then "Contraer las paradas" else "Mantener abiertas las paradas"
	end
	local pin = ui.show(function(): boolean
		return fits(props.area())
	end, function(): Node
		return Button {
			id = PIN_ID,
			w = PIN,
			h = PIN,
			p = 0,
			gap = 0,
			shrink = 0,
			items = "center",
			justify = "center",
			rounded = "$radius.md",
			bg = TRANSPARENT,
			color = function(): string
				return if docked_now() then "$text.secondary" else "$text.tertiary"
			end,
			cursor = "pointer",
			hover = { bg = "$hover", color = "$text.primary" },
			active = { bg = "$pressed", color = "$text.primary" },
			focus = { outline = 2, outline_offset = -2, outline_color = "$focus.ring", border = 0 },
			label = pin_label,
			tooltip = Tooltip.view(pin_label),
			pressed = docked_now,
			on_click = toggle_pin,
			on_focus = function()
				on_focus(PIN_ID, true)
			end,
			on_blur = function()
				on_focus(PIN_ID, false)
			end,
			Icon.view("sidebar-simple", 14),
		}
	end)
	return ui.div {
		id = "guide-rail",
		relative = true,
		z = 1,
		w = function(): number
			return WIDTH + (OPEN_W + EDGE - WIDTH) * docked:get()
		end,
		shrink = 0,
		h_full = true,
		min_h = 0,
		ui.column {
			id = "guide-rail-panel",
			absolute = true,
			left = EDGE,
			top = EDGE,
			max_h = "98%",
			w = function(): number
				return CLOSED_W + (OPEN_W - CLOSED_W) * shown:get()
			end,
			items = "stretch",
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
			-- The card fades away as the guide makes room for the rail.
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				rounded = "$radius.lg",
				bg = "$surface.overlay",
				border = 1,
				border_color = "$border",
				shadow = "$shadow.md",
				opacity = function(): number
					return if shown:get() > 0 then 1 - docked:get() ^ 3 else 0
				end,
			},
			ui.column {
				w_full = true,
				shrink = 1,
				min_h = 0,
				p = EDGE,
				items = "start",
				overflow = "hidden",
				ui.scroll {
					id = "guide-rail-scroll",
					w_full = true,
					shrink = 1,
					min_h = 0,
					scrollbar = false,
					ui.each(ids, function(id: string): Node
						return row(read, props.dispatch, id, on_focus, shown)
					end, {
						w_full = true,
						gap = 0,
						key = function(id: string): string
							return id
						end,
					}),
				},
				footer(read, shown, pin),
			},
		},
	}
end)

return {
	-- The room the rail takes from `area`.
	width = function(read: () -> any, area: number): number
		return if pinned(read) and fits(area) then OPEN_W + EDGE else WIDTH
	end,
	-- The room the closed rail leaves beside the page.
	strip = function(read: () -> any, area: number): number
		return if pinned(read) and fits(area) then 0 else WIDTH
	end,
	view = function(read: () -> any, dispatch: Dispatch, area: () -> number): Node
		return View { read = read, dispatch = dispatch, area = area }
	end,
}
