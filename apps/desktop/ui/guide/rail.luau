--!strict
-- The guide rail: a strip of read circles that opens over the guide with the title of
-- every stop while the pointer or the keyboard is in it. The guide keeps its place.

local Button = require("../ds/button")
local Progress = require("../ds/progress")
local StatusCircle = require("../ds/status_circle")
require("../ds/theme")

type Dispatch = (string, any?) -> ()

local TRANSPARENT = "#00000000"
local ROW_H = 36
local CIRCLE = 14
-- From the panel to the card, and from the card, border included, to its rows.
local EDGE = 5
local ROW_PAD = 8
local CLOSED_W = CIRCLE + (ROW_PAD + EDGE) * 2
local WIDTH = CLOSED_W + EDGE
local OPEN_W = 336
local TITLE_GAP = 12
-- Long enough that crossing the strip on the way to the guide does not open it.
local OPEN_DELAY = 90
local CLOSE_DELAY = 160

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

local function footer(read: () -> any, shown: State<number>): Node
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
	return ui.show(function(): boolean
		return text() ~= ""
	end, function(): Node
		return ui.row {
			id = "guide-rail-footer",
			w_full = true,
			shrink = 0,
			px = ROW_PAD,
			pt = "$space.4",
			pb = "$space.3",
			opacity = function(): number
				return shown:get()
			end,
			ui.text {
				text,
				literal = true,
				grow = 1,
				basis = 0,
				min_w = 1,
				truncate = true,
				text_size = "$font.size.sm",
				line_height = "$font.line.sm",
				color = "$text.tertiary",
			},
		}
	end)
end

local View = ui.component(function(props: { read: () -> any, dispatch: Dispatch }): Node
	local read = props.read
	local hovered = ui.use_state(false)
	local focused = ui.use_state("")
	local open = ui.use_state(false)
	local shown = ui.use_state(0)
	Progress(shown, function(): boolean
		return open:get()
	end)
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
	return ui.div {
		id = "guide-rail",
		relative = true,
		z = 1,
		w = WIDTH,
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
			p = EDGE - 1,
			gap = 0,
			items = "start",
			overflow = "hidden",
			rounded = "$radius.lg",
			bg = function(): string
				return if shown:get() > 0 then "$surface.overlay" else TRANSPARENT
			end,
			border = 1,
			border_color = function(): string
				return if shown:get() > 0 then "$border" else TRANSPARENT
			end,
			shadow = function(): string?
				return if shown:get() > 0 then "$shadow.md" else nil
			end,
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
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
			footer(read, shown),
		},
	}
end)

return {
	WIDTH = WIDTH,
	view = function(read: () -> any, dispatch: Dispatch): Node
		return View { read = read, dispatch = dispatch }
	end,
}
