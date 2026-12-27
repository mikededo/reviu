--!strict
-- Continuous virtualized diff: a measured ui.list over every row of the diff,
-- with a sticky file header overlay tracking the top visible row.

local Metrics = require("../ds/metrics")
local Icon = require("../ds/icon")
local IconAction = require("../ds/icon_action")
local header = require("./header")
local rows = require("./rows")
local Tests = require("./tests")
local rv = require("./row_view")
local CodeCopy = require("./copy")
local Comments = require("./comments")
local Shortcuts = require("../shortcuts")
local CollapseMotion = require("./collapse_motion")
local NamePointing = require("./name_pointing")
local Map = require("./map")

type Layout = "split" | "unified"
type Dispatch = (string, any) -> ()

export type ScrollTo = {
	id: number,
	row: number,
	align: string?,
	delta: number?,
}

export type FindModel = {
	query: string,
	count: string?,
	current: number,
	total: number,
	capped: boolean,
	has_matches: boolean,
	pending: boolean,
	focus_token: number,
	select_all: boolean,
	version: number,
	jump: number?,
}

export type Model = {
	workspace: string,
	workspace_key: string,
	reading_key: string?,
	head: string?,
	base: string?,
	drafts: { any }?,
	preview: boolean?,
	review_error: string?,
	layout: Layout,
	compact_headers: boolean?,
	wrap: boolean?,
	strip_test_indent: boolean?,
	state: string,
	count: number,
	sticky: { number },
	version: number,
	scroll_to: ScrollTo?,
}

-- A file or a test that opened or closed between two models: its own row
-- before and after, and the last row its body can reach on the side it shows.
type Section = { kind: "file" | "test", before: number, after: number, last: number }

local LANDING_PASSES = 8

-- The mounted diff's reading row, for actions outside the list (the header's
-- collapse-all) that must keep the reader's file in view.
local reading_row: (() -> number?)? = nil

local function header_height(): number
	return Metrics.bar()
end

local function line_height(): number
	return (ui.theme.get("reviu.font.line.code") :: number?) or 19
end

-- View state survives tab switches, workspace switches and model rebuilds.
local inset_by_key: { [string]: number } = {}
local row_by_key = ui.shared("diff.row_by_workspace_key", {} :: { [string]: number })
local row_projection = ui.shared("diff.rows", {} :: any)
local rows_active = ui.shared("diff.rows_active", "")
local restore_signal = ui.shared("diff.restore", { token = 0, key = "", row = 0, keep_inset = true } :: any)
local active_key = ui.state("diff.active_workspace_key", "")
local applied_scroll = ui.state("diff.applied_scroll", 0)
local sticky_shift = ui.state("diff.sticky_shift", 0)
local header_tick = ui.state("diff.header_tick", 0)
local jump = ui.state(
	"diff.jump_key",
	{ key = "", version = 0, row = 0, offset = -1 } :: {
		key: string,
		version: number,
		row: number,
		offset: number,
	}
)
local focus_request = ui.state("diff.focus_request", 0)
local applied_focus = 0
local applied_find_focus = 0
local find_model = ui.shared("diff.find.model", nil :: FindModel?)
local find_mark_version = ui.computed(function(): number?
	local find = find_model:get()
	return if find and find.has_matches then find.version else nil
end)
local palette_visible = ui.shared("palette.visible", false)

local function request_diff_focus()
	focus_request:set(focus_request:peek() + 1)
end

local FIND_BAR_WIDTH = 414
local FIND_INSET = 8
local FIND_HEIGHT = 32

local function find_clearance(): number
	return if find_model:get() then header_height() + FIND_INSET + FIND_HEIGHT else 0
end

local FindBar = ui.component(function(props: { dispatch: Dispatch, width: () -> number, ref: Ref }): Node
	local dispatch = props.dispatch
	local input_ref = ui.ref()
	local function close()
		dispatch("find_close", nil)
		request_diff_focus()
	end
	local function step(delta: number)
		dispatch(if delta > 0 then "find_next" else "find_prev", nil)
	end
	local function on_key(e: KeyEvent): boolean
		if e.key == "Escape" then
			if not e["repeat"] then
				close()
			end
			return true
		elseif e.key == "Enter" then
			if not e["repeat"] then
				step(if e.shift then -1 else 1)
			end
			return true
		elseif e.cmd and not e.alt and string.lower(e.key) == "g" then
			if not e["repeat"] then
				step(if e.shift then -1 else 1)
			end
			return true
		end
		return false
	end
	ui.effect(function()
		local info = find_model:get()
		if info == nil or info.focus_token == applied_find_focus or palette_visible:get() or not input_ref:get() then
			return
		end
		local token = info.focus_token
		ui.after(0, function()
			local current = find_model:peek()
			local field = input_ref:peek()
			if current and current.focus_token == token and applied_find_focus ~= token and not palette_visible:peek() and field then
				applied_find_focus = token
				field:focus({ scroll = false })
				if current.select_all then
					field:select_all()
				end
			end
		end)
	end)
	local function count_text(): string
		local info = find_model:get()
		if info == nil or type(info.count) ~= "string" then
			return ""
		end
		return info.count
	end
	local function has_matches(): boolean
		local info = find_model:get()
		return info ~= nil and info.has_matches == true
	end
	return ui.row {
		id = "diff-find",
		absolute = true,
		top = header_height() + FIND_INSET,
		right = FIND_INSET,
		ref = props.ref,
		w = props.width,
		h = FIND_HEIGHT,
		px = "$space.1",
		gap = "$space.1",
		items = "center",
		bg = "$surface.overlay",
		border = 1,
		border_color = "$border.strong",
		rounded = "$radius.md",
		z = 6,
		selectable = false,
		ui.input {
			id = "diff-find-input",
			ref = input_ref,
			value = function(): string
				local info = find_model:get()
				return if info ~= nil and type(info.query) == "string" then info.query else ""
			end,
			on_change = function(text: string)
				dispatch("find_query", text)
			end,
			label = "Buscar en los cambios",
			placeholder = "Buscar…",
			placeholder_color = "$text.tertiary",
			grow = 1,
			basis = 0,
			min_w = 0,
			h = 26,
			px = "$space.2",
			py = 0,
			bg = "transparent",
			border = 0,
			rounded = "$radius.sm",
			color = "$text.primary",
			font = "$font.sans",
			text_size = "$font.size.md",
			focus = { border = 0, outline = 0 },
			on_key = on_key,
		},
		ui.text {
			id = "diff-find-count",
			count_text,
			w = ui.raw(92, "reserves the count width so the buttons never move"),
			shrink = 0,
			align = "right",
			truncate = true,
			text_size = "$font.size.sm",
			color = "$text.secondary",
			tabular = true,
		},
		IconAction {
			id = "diff-find-prev",
			label = "Coincidencia anterior",
			tooltip = "Coincidencia anterior",
			icon = Icon.view("up", 14),
			disabled = function(): boolean
				return not has_matches()
			end,
			on_click = function()
				step(-1)
			end,
		},
		IconAction {
			id = "diff-find-next",
			label = "Coincidencia siguiente",
			tooltip = "Coincidencia siguiente",
			icon = Icon.view("down", 14),
			disabled = function(): boolean
				return not has_matches()
			end,
			on_click = function()
				step(1)
			end,
		},
		IconAction {
			id = "diff-find-close",
			label = "Cerrar búsqueda",
			tooltip = "Cerrar",
			icon = Icon.view("x", 14),
			on_click = close,
		},
	}
end)

local view_generation = 0

local function fetch_row(index: number): rv.RowView?
	local value: any = ui.call_sync("diff.row", index)
	if type(value) ~= "table" then
		return nil
	end
	return value :: rv.RowView
end

local function sticky_position(rows_sorted: { number }, row: number): number
	local lo, hi = 1, #rows_sorted
	while lo <= hi do
		local mid = (lo + hi) // 2
		if rows_sorted[mid] <= row then
			lo = mid + 1
		else
			hi = mid - 1
		end
	end
	return hi
end

local function sticky_before(rows_sorted: { number }, row: number): number?
	return rows_sorted[sticky_position(rows_sorted, row)]
end

local function view(
	read: () -> Model,
	dispatch: Dispatch,
	on_file: (number) -> (),
	bulk_scroll_id: () -> number?
): Node
	local initial = read()
	view_generation += 1
	local generation = view_generation
	local rows_generation = generation
	local function current_version(): number
		local value: any = read().version
		return if type(value) == "number" then value else 0
	end
	local function current_layout(): Layout
		return if read().layout == "split" then "split" else "unified"
	end
	local function current_count(): number
		local value: any = read().count
		return if type(value) == "number" and value > 0 then math.floor(value) else 0
	end
	local function current_compact(): boolean
		return read().compact_headers == true
	end

	local workspace_key = initial.reading_key or initial.workspace_key
	local function projection_entry_peek(): any
		local map = row_projection:peek()
		if type(map) == "table" then
			return map[workspace_key]
		end
		return nil
	end
	local function projection_count_peek(): number
		local entry = projection_entry_peek()
		local value: any = if type(entry) == "table" then entry.count else nil
		return if type(value) == "number" and value > 0 then math.floor(value) else 0
	end
	local current_keys: any = {}
	local function row_key_at(index: number): number?
		local entry = projection_entry_peek()
		local keys = if type(entry) == "table" then entry.keys else nil
		local key = if type(keys) == "table" then keys[index] else nil
		if type(key) == "number" then
			return key
		end
		return nil
	end
	local shared_value: any = if workspace_key ~= "" then row_by_key:peek()[workspace_key] else nil
	local saved_row: number? = if type(shared_value) == "number" then math.floor(shared_value) else nil
	local initial_count = if type(initial.count) == "number" and initial.count > 0
		then math.floor(initial.count)
		else 0
	local restore_row: number? = if initial.scroll_to == nil and saved_row and saved_row <= initial_count
		then saved_row
		else nil
	local restore_inset = if restore_row then inset_by_key[workspace_key] or 0 else 0
	-- Estimate only the rows before the anchor. A wrapped row's inset can
	-- exceed the estimate and would otherwise land in the following file.
	local scroll_offset = ui.use_state(if restore_row then (restore_row - 1) * line_height() else 0)
	local top_row = ui.use_state(0)
	-- The top row as the next paint shows it, for the pinned header only.
	-- `top_row` is what the reader left and is saved; it follows `on_visible`,
	-- after the paint. This one also follows each layout, before the paint,
	-- and saves nothing, so it cannot race a restore.
	local paint_top = ui.use_state(0)
	local function set_top(row: number)
		top_row:set(row)
		paint_top:set(row)
	end
	local list_ref = ui.ref()
	local diff_ref = ui.ref()
	local pane_ref = ui.ref()
	local scroll_at_end = ui.use_state(false)
	local map_viewport = ui.use_state({ first = 0, last = 0, overflowing = false } :: Map.Viewport)
	local find_bar_ref = ui.ref()
	ui.effect(function()
		local token = focus_request:get()
		local root = diff_ref:get()
		if root == nil or token == applied_focus then
			return
		end
		applied_focus = token
		ui.after(0, function()
			if focus_request:peek() ~= token then
				return
			end
			local element = diff_ref:peek()
			if element then
				element:focus({ scroll = false })
			end
		end)
	end)
	ui.effect(function()
		local width = list_ref.width
		Comments.set_list_width(if type(width) == "number" and width > 0 then width else nil)
	end)
	local tearing_down = false
	local cancel_sticky_shift: (() -> ())? = nil
	-- `on_visible` and `ui.after(0)` come after the paint, too late to place a
	-- restored row or push the pinned header. A followed size changes between
	-- layout and paint, so this box's height is bumped to hear when the rows
	-- are laid out.
	local layout_ref = ui.ref()
	local layout_pass = ui.use_state(0)
	-- The pinned header's push waits for the layout of the scroll it follows.
	local sticky_due = false

	local sticky_info: any
	local function compute_sticky(model: any): any
		local limit: any = model.count
		limit = if type(limit) == "number" and limit > 0 then math.floor(limit) else 0
		local raw: any = model.sticky or {}
		local list: { number } = {}
		local seen: { [number]: boolean } = {}
		for _, row_index in raw do
			local n = math.floor(row_index)
			if n >= 1 and n <= limit and not seen[n] then
				seen[n] = true
				table.insert(list, n)
			end
		end
		table.sort(list)
		return { rows = list }
	end
	local function sticky_data(): any
		local info = sticky_info:peek()
		if info ~= nil then
			return info
		end
		return compute_sticky(read())
	end
	sticky_info = ui.computed(function(): any
		return compute_sticky(read())
	end)

	local function sticky_contains(rows_list: { number }, row: number): boolean
		local found = sticky_before(rows_list, row)
		return found ~= nil and found == row
	end
	local function sticky_next_after(rows_list: { number }, current: number): number?
		local lo, hi = 1, #rows_list
		while lo <= hi do
			local mid = (lo + hi) // 2
			if rows_list[mid] == current then
				return rows_list[mid + 1]
			elseif rows_list[mid] < current then
				lo = mid + 1
			else
				hi = mid - 1
			end
		end
		return nil
	end

	local visible_rows: { [string]: any } = {}
	local row_start = 0
	local built_rows: { [any]: boolean } = {}
	-- The row a restore is landing on, from the restore until it is laid out.
	-- Meanwhile `visible_rows` holds the old rows: they would name the wrong
	-- file in the pinned header and measure a wrong inset.
	local landing_row: number? = nil
	-- Layouts left to settle in. Zero until the list has the new rows.
	local landing_passes = 0
	local function projection_is_current(): boolean
		return rows_active:peek() == workspace_key
	end
	ui.effect(function()
		local offset = scroll_offset:get()
		if top_row:get() > 0 and projection_is_current() and not landing_row then
			inset_by_key[workspace_key] = math.max(0, offset - row_start)
		end
	end)

	local function measure_top(index: number)
		local element = nil
		for _, entry in visible_rows do
			if entry.index:peek() == index then
				element = entry.element
				break
			end
		end
		local list = list_ref:peek()
		if element and list and element.y and list.y and projection_is_current() then
			row_start = scroll_offset:peek() + element.y - list.y
			inset_by_key[workspace_key] = math.max(0, list.y - element.y)
		end
	end

	local function recompute_top()
		if generation ~= view_generation or landing_row then
			return
		end
		local min = math.huge
		for _, entry in visible_rows do
			local at = entry.index:peek()
			if at < min then
				min = at
			end
		end
		local current = if min == math.huge then 0 else math.floor(min)
		if current ~= top_row:peek() then
			measure_top(current)
			set_top(current)
		end
		if not tearing_down and current >= 1 and workspace_key ~= "" then
			local stored: any = row_by_key:peek()[workspace_key]
			if stored ~= current and projection_is_current() then
				row_by_key:set_key(workspace_key, current)
			end
		end
	end

	local function remove_visible(key: string, entry: any)
		if visible_rows[key] == entry then
			visible_rows[key] = nil
			recompute_top()
			if entry.header then
				header_tick:set(header_tick:peek() + 1)
			end
		end
	end

	ui.effect(function()
		active_key:set(workspace_key)
		sticky_shift:set(0)
		jump:set({ key = "", version = 0, row = 0, offset = -1 })
		ui.on_cleanup(function()
			tearing_down = true
			Comments.clear_preview()
			if cancel_sticky_shift then
				cancel_sticky_shift()
				cancel_sticky_shift = nil
			end
		end)
	end)

	local map_landing = ui.use_state(nil :: { version: number, row: number }?)
	local function map_landing_row(): number?
		local landing = map_landing:get()
		-- At the end of the scroll the row asked for may sit lower than the top.
		if not landing or landing.version ~= current_version() or scroll_at_end:get() then
			return nil
		end
		return landing.row
	end

	local function current_row(): number?
		local limit = current_count()
		if limit <= 0 then
			return nil
		end
		local landed = map_landing_row()
		if landed then
			return landed
		end
		local pending = jump:peek()
		if
			pending.key == workspace_key
			and pending.version == current_version()
			and pending.row >= 1
			and pending.row <= limit
			and math.abs(scroll_offset:peek() - pending.offset) < 0.5
		then
			return pending.row
		end
		local row = math.floor(top_row:peek())
		if row < 1 then
			row = 1
		elseif row > limit then
			row = limit
		end
		return row
	end

	local function current_file(): number?
		local row = current_row()
		if not row then
			return nil
		end
		local info = sticky_data()
		if #info.rows == 0 then
			return nil
		end
		local index = sticky_before(info.rows, row)
		if not index then
			return nil
		end
		local payload = fetch_row(index)
		if payload and payload.type == "file_header" then
			return math.floor(payload.file)
		end
		return nil
	end

	ui.effect(function()
		reading_row = current_row
		ui.on_cleanup(function()
			if reading_row == current_row then
				reading_row = nil
			end
		end)
	end)

	local function name_row_at(y: number): number?
		local list = list_ref:peek()
		if not list or not list.y or not list.height or y < list.y + header_height() or y >= list.y + list.height then return nil end
		for entry in built_rows do
			local line = if entry.line_ref then entry.line_ref:peek() else nil
			if line and line.y and line.height and y >= line.y and y < line.y + line.height then
				return math.floor(entry.index:peek())
			end
		end
		return nil
	end
	local function name_row_box(index: number, side: string?): any
		for entry in built_rows do
			if entry.index:peek() == index and entry.line_ref then
				local line = entry.line_ref:get()
				if line and line.x and line.y and line.width and line.height then
					local width = if side then line.width / 2 else line.width
					return { x = line.x + (if side == "new" then width else 0), y = line.y, w = width, h = line.height }
				end
			end
		end
		return nil
	end
	local name_pointing = NamePointing.attach(read, dispatch, diff_ref, list_ref, name_row_at, name_row_box, function()
		local _ = scroll_offset:get()
		local _ = layout_pass:get()
	end, current_row, function(element: any)
		local list = list_ref:peek()
		if not list or not list.y or not list.height or not element.y or not element.height then
			return
		end
		local below = element.y + element.height - (list.y + list.height)
		local above = element.y - (list.y + header_height())
		local delta = math.min(below, above)
		if delta > 0 then
			scroll_offset:set(scroll_offset:peek() + delta)
		end
	end)
	ui.on_cleanup(name_pointing.clear)

	local anchor: string? = nil
	local focus: string? = nil
	local anchor_y, focus_y = 0, 0
	local function perform(action: string): boolean
		if action == "point_name" then
			return name_pointing.start()
		elseif action == "comment_line" then
			Comments.compose_at_cursor(read(), current_row())
		elseif action == "grow_comment" or action == "shrink_comment" then
			return Comments.resize_range(action == "grow_comment")
		elseif action == "toggle_layout" then
			dispatch(action)
		elseif action == "find" then
			dispatch("find_open", nil)
		else
			local at = if action == "toggle_seen" then current_file() else current_row()
			if at then
				dispatch(action, at)
			end
		end
		return true
	end

	Shortcuts.listen("code", perform)

	local function on_key(e: KeyEvent): boolean
		if e.editing then
			return false
		end
		if name_pointing.on_key(e) then return true end
		-- The native keyboard selection can move across columns without
		-- another pointer event. Let zgx copy those extended ranges.
		if e.shift and (string.sub(e.key, 1, 5) == "Arrow" or e.key == "Home" or e.key == "End") then
			focus = nil
		end
		local action = Shortcuts.resolve("code", e)
		return action ~= nil and perform(action)
	end

	local function comment_disabled(): boolean
		local snapshot = read()
		return snapshot.preview == true or snapshot.review_error ~= nil
	end
	local function comment_file(path: string)
		Comments.compose_file(read(), path)
	end

	-- What this layout shows, read from the rows' refs rather than from what
	-- `on_visible` last said: the top row and the headers in view. Nil
	-- without a laid-out list.
	local function laid_view(): { top: number, headers: { [number]: any } }?
		local list = list_ref:peek()
		if not list or not list.y or not list.height then
			return nil
		end
		local top_y, bottom_y = list.y, list.y + list.height
		local top, headers = math.huge, {}
		for entry in built_rows do
			local el = entry.ref:peek()
			if el and el.mounted and el.y and el.height and el.y + el.height > top_y and el.y < bottom_y then
				local at = math.floor(entry.index:peek())
				top = math.min(top, at)
				if entry.header then
					headers[at] = el
				end
			end
		end
		return { top = if top == math.huge then 0 else top, headers = headers }
	end

	local function sticky_shift_for_top(top: number, info: any, header_at: (number) -> any?): number
		local active = sticky_before(info.rows, top)
		if not active then
			return 0
		end
		local following = sticky_next_after(info.rows, active)
		if not following then
			return 0
		end
		local el = header_at(following)
		if not el or not el.mounted then
			return 0
		end
		local list_el = list_ref:peek()
		if not list_el or not list_el.mounted then
			return 0
		end
		local top_y = el.y
		local list_y = list_el.y
		if top_y == nil or list_y == nil then
			return 0
		end
		local height = el.height
		if height == nil or height <= 0 then
			height = header_height()
		end
		return math.min(0, (top_y - list_y) - height)
	end

	-- Pin and push the header for this layout, before it is painted.
	local function measure_map(shift: number)
		local list = list_ref:peek()
		if not list or not list.y or not list.height then
			return
		end
		local first, last = math.huge, 0
		local top, bottom = list.y + header_height() + shift, list.y + list.height
		for entry in built_rows do
			local row = entry.ref:peek()
			if row and row.mounted and row.y and row.height and row.y < bottom and row.y + row.height > top then
				local index = math.floor(entry.index:peek())
				first = math.min(first, index)
				last = math.max(last, index)
			end
		end
		local scroll = list:scroll_info()
		local overflowing = scroll ~= nil and scroll.range > 0.5
		first = if last == 0 then 0 else first
		local previous = map_viewport:peek()
		if first ~= previous.first or last ~= previous.last or overflowing ~= previous.overflowing then
			map_viewport:set({ first = first, last = last, overflowing = overflowing })
		end
	end

	local function place_sticky()
		local view = laid_view()
		if not view then
			return
		end
		if view.top >= 1 and paint_top:peek() ~= view.top then
			paint_top:set(view.top)
		end
		local current = map_landing_row() or math.floor(paint_top:peek())
		local value = sticky_shift_for_top(current, sticky_data(), function(index: number): any?
			return view.headers[index]
		end)
		if sticky_shift:peek() ~= value then
			sticky_shift:set(value)
		end
		measure_map(value)
	end

	ui.effect(function()
		local _top = paint_top:get()
		local _ = header_tick:get()
		local _bar = header_height()
		local _info = sticky_info:get()
		local _offset = scroll_offset:get()
		local _height = list_ref.height
		-- Until the list lays out this scroll, the rows stand where the last
		-- layout put them: a header pinned from them shows a frame over the
		-- next one. Place it in that layout, before it is painted.
		if not landing_row then
			sticky_due = true
			layout_pass:set(layout_pass:peek() + 1)
		end
		-- Rows measured in that layout may still move the next header.
		if cancel_sticky_shift then
			cancel_sticky_shift()
		end
		cancel_sticky_shift = ui.after(0, function()
			cancel_sticky_shift = nil
			if generation == view_generation and not landing_row then
				place_sticky()
			end
		end)
	end)

	local drafts = ui.computed(function(): { any }
		return read().drafts or {}
	end)

	-- A zero-length endpoint has no selected leaf. Keep the gesture's
	-- column independently of which cells are visible when Copy runs.
	local mounted: { [number]: boolean } = {}
	local function column(e: PointerEvent): string?
		local list = list_ref:peek()
		if not list or not list.width then
			return nil
		end
		return if e.local_x < list.width / 2 then "left" else "right"
	end

	local function row_is_mounted(index: number): boolean
		return mounted[index] == true
	end

	local function copy_code(request: SelectionCopy): ClipboardContent?
		local span = request.rows[1]
		if not span or #request.rows ~= 1 or span.list ~= "diff-list" then
			return nil
		end
		local wrap = read().wrap ~= false
		local side = if anchor == focus then anchor else nil
		local split = current_layout() == "split"
		if split then
			local all = span.first == 1 and span.last == current_count()
			if not side or all then
				if not wrap or (not all and (not anchor or not focus)) then
					return nil
				end
				local first_side: string?, last_side: string? = nil, nil
				if not all and anchor and focus then
					if span.first == span.last then
						first_side, last_side = "left", "right"
					elseif anchor_y <= focus_y then
						first_side, last_side = anchor, focus
					else
						first_side, last_side = focus, anchor
					end
				end
				return CodeCopy.split(request, span.first, span.last, first_side, last_side, fetch_row, row_is_mounted)
			end
		end
		return CodeCopy.rows(request, span.first, span.last, wrap, split and span.first < span.last,
			function(index: number): (string?, string?, string?)
				local row = fetch_row(index)
				if row and row.type == "line" then
					return row.text, `code-line-{index}`, row.source_indent
				elseif row and row.type == "split_line" then
					local cell = if side == "left" then row.left else row.right
					return if cell then cell.text else nil, `split-{side}-{index}`, if cell then cell.source_indent else nil
				end
				return nil, nil, nil
			end,
			row_is_mounted
		)
	end

	local function build_row(key: string, index: State<number>): Node
		local function row_now(): number
			return math.floor(index:get())
		end
		local function row_now_peek(): number
			return math.floor(index:peek())
		end
		local at = row_now_peek()
		local payload = fetch_row(at)
		local layout = current_layout()
		local entry = {
			index = index,
			visible = false,
			element = nil :: any,
			header = false,
			key = key,
			ref = ui.ref(),
			laid_y = nil :: number?,
			laid_height = nil :: number?,
			payload = payload,
			live = nil :: (() -> any)?,
			inline_drafts = nil :: (() -> { any })?,
			syntax = nil :: rows.SyntaxPaint?,
			line_ref = nil :: any,
		}
		built_rows[entry] = true
		-- zgx can deliver a queued visibility change after recycling the row.
		local disposed = false
		local mounted_index: number? = nil
		local function set_visible(on: boolean, element: any?)
			if disposed or generation ~= view_generation then
				return
			end
			entry.visible = on and element ~= nil
			entry.element = if on then element else nil
			if entry.visible then
				visible_rows[key] = entry
			else
				visible_rows[key] = nil
			end
			recompute_top()
			if entry.header then
				header_tick:set(header_tick:peek() + 1)
			end
			local current = row_now_peek()
			if on and not landing_row and restore_row ~= nil and current == restore_row and element ~= nil then
				restore_row = nil
				local list = list_ref:peek()
				if list and list.y and element.y then
					local delta = element.y - list.y
						+ math.min(restore_inset, math.max(0, (element.height or line_height()) - 1))
					if math.abs(delta) >= 0.5 then
						scroll_offset:set(math.max(0, scroll_offset:peek() + delta))
					end
				end
			end
		end
		ui.on_cleanup(function()
			disposed = true
			built_rows[entry] = nil
			remove_visible(key, entry)
			if mounted_index ~= nil and mounted[mounted_index] == true then
				mounted[mounted_index] = nil
			end
		end)
		ui.effect(function()
			local current = math.floor(index:get())
			if disposed or generation ~= view_generation then
				return
			end
			if mounted_index ~= nil and mounted_index ~= current and mounted[mounted_index] == true then
				mounted[mounted_index] = nil
			end
			mounted_index = current
			mounted[current] = true
			if visible_rows[key] == entry then
				recompute_top()
				if entry.header then
					header_tick:set(header_tick:peek() + 1)
				end
			end
		end)
		local payload_version = -1
		local payload_cache = payload
		local function live_payload(): any
			local version = read().version
			if version ~= payload_version then
				payload_version = version
				payload_cache = fetch_row(row_now_peek()) or payload_cache
			end
			return payload_cache
		end
		if not payload then
			return ui.div { ref = entry.ref, w_full = true, min_h = "$reviu.font.line.code", on_visible = set_visible }
		end
		if payload.type == "file_header" then
			entry.header = true
			-- The payload it last drew. Not live_payload(): a capture can run once the
			-- next model is in, whose row at this index may be another.
			entry.live = function(): any
				return payload_cache
			end
			return header.view(payload, {
				compact = current_compact,
				comment_file = comment_file,
				comment_disabled = comment_disabled,
				dispatch = dispatch,
				on_visible = set_visible,
				ref = entry.ref,
			}, live_payload)
		end
		if payload.type == "test" or payload.type == "test_header" then
			entry.live = function(): any
				return payload_cache
			end
			return ui.column {
				ref = entry.ref, w_full = true, on_visible = set_visible,
				Tests.view(payload, row_now, dispatch, live_payload),
			}
		end
		local function render_content(current_payload: rv.RowView, current_at: number): Node
			local attach_top = current_at > 1 and sticky_contains(sticky_data().rows, current_at - 1)
			if current_payload.type == "line" or current_payload.type == "split_line" then
				local old, new
				if current_payload.type == "line" then
					old, new = current_payload.old_no, current_payload.new_no
				else
					local left, right = current_payload.left, current_payload.right
					old = if left then left.no else nil
					new = if right then right.no else nil
				end
				local line_ref = ui.ref()
				entry.line_ref = line_ref
				local syntax: rows.SyntaxPaint = {}
				entry.syntax = syntax
				local marks_version: number? = nil
				local marks: rows.FindMarks? = nil
				local function find(): rows.FindMarks?
					local version = find_mark_version:get()
					if version ~= marks_version then
						marks_version = version
						marks = if version then ui.call_sync("diff.find", current_at) else nil
					end
					return marks
				end
				local node = rows.render(current_payload, {
					syntax = syntax,
					find = find,
					generation = function(): number
						return rows_generation
					end,
					dispatch = dispatch,
					row_index = row_now,
					layout = layout,
					scope = workspace_key,
					attach_top = attach_top,
					line_ref = line_ref,
					viewport_width = function(): number? return list_ref.width end,
					on_gutter = function(row_number: number?, side: string, shift: boolean)
						if read().preview then
							return
						end
						Comments.gutter_click(
							if type(row_number) == "number" then row_number else row_now_peek(),
							side,
							shift
						)
					end,
					old_selected = Comments.selected_reader(row_now, "old", old),
					new_selected = Comments.selected_reader(row_now, "new", new),
				})
				if node then
					local indent = rows.code_start(current_payload, layout)
					local inline, shown_drafts = Comments.inline(read, drafts, row_now, old, new, indent, dispatch)
					entry.inline_drafts = shown_drafts
					local composer = Comments.composer_slot(read, dispatch, row_now, old, new, current_payload.one_sided, current_payload.digits, list_ref)
					return ui.column {
						w_full = true,
						gap = 0,
						node,
						name_pointing.peek(row_now, indent),
						inline,
						composer,
					}
				end
			else
				local node = rows.render(current_payload, {
					generation = function(): number
						return rows_generation
					end,
					row_index = row_now,
					layout = layout,
					scope = workspace_key,
					attach_top = attach_top,
					dispatch = dispatch,
					on_expand = function(kind: string, identity: rv.FoldId)
						dispatch(if kind == "seen" then "expand_seen" else "expand_context", {
							row = current_at, identity = identity,
						})
					end,
				})
				if node then
					return node
				end
			end
			return ui.div { w_full = true, min_h = "$reviu.font.line.code" }
		end
		return ui.column {
			w_full = true,
			gap = 0,
			ref = entry.ref,
			on_visible = set_visible,
			ui.presence(function(): string
				local at = row_now()
				local fold_version = if table.find({ "fold", "seen_gap", "tail", "hunk_header" }, payload.type)
					then current_version() else 0
				return `{at}|{if read().wrap == false then "across" else "wrap"}|{read().strip_test_indent == true}|{fold_version}`
			end, function(_key: string): Node
				local current_at = row_now_peek()
				local current_payload = fetch_row(current_at) or payload
				entry.payload = current_payload
				return render_content(current_payload, current_at)
			end),
		}
	end

	local function row_text(index: number): string
		local payload = fetch_row(index)
		if not payload then
			return ""
		end
		return rv.row_text(payload, read().wrap ~= false)
	end

	local active_sticky = ui.computed(function(): number?
		local info = sticky_info:get()
		local top = map_landing_row() or math.floor(paint_top:get())
		return sticky_before(info.rows, top)
	end)
	local sticky_presence_key = ui.computed(function(): number?
		local _ = current_version()
		local index = active_sticky:get()
		if not index then
			return nil
		end
		return row_key_at(index)
	end)

	local function sticky_header(_key: number): Node
		local index = active_sticky:peek()
		if not index then
			return ui.div {}
		end
		local payload = fetch_row(index)
		if payload and payload.type == "file_header" then
			-- Follow the mounted header, not every line that passes under it.
			local file = math.floor(payload.file)
			ui.effect(function()
				if not tearing_down and generation == view_generation then
					on_file(file)
				end
			end)
			local payload_version = -1
			local payload_cache = payload
			local function live_payload(): any
				local version = read().version
				if version ~= payload_version then
					payload_version = version
					local current = active_sticky:peek()
					payload_cache = if current then fetch_row(current) or payload_cache else payload_cache
				end
				return payload_cache
			end
			return header.view(payload, {
				compact = current_compact,
				dispatch = dispatch,
				comment_file = comment_file,
				comment_disabled = comment_disabled,
			}, live_payload)
		end
		return ui.div { w_full = true, min_h = "$reviu.size.bar" }
	end

	local rows_ready = ui.computed(function(): boolean
		return current_count() <= 0 or top_row:get() >= 1
	end)

	-- Near the end the estimated offset may be clamped before wrapped rows
	-- are measured. Seek once if the first layout missed the saved row.
	if restore_row then
		local sought = false
		ui.effect(function()
			if sought or not rows_ready:get() then
				return
			end
			sought = true
			ui.after(0, function()
				local list = list_ref:peek()
				if generation ~= view_generation or not restore_row or not list then
					return
				end
				if not list:scroll_to_row(restore_row, { align = "start" }) then
					restore_row = nil
				end
			end)
		end)
	end

	local tracked_version = current_version()
	ui.effect(function()
		local version = current_version()
		if version ~= tracked_version then
			tracked_version = version
			rows_generation += 1
			Comments.clear_preview()
		end
	end)

	local laid_count = -1

	-- Which rows show and which is on top, from this layout. `on_visible`
	-- tells the same after the paint. False without a laid-out list.
	local function sync_visible(): boolean
		local list = list_ref:peek()
		if not list or not list.y or not list.height then
			recompute_top()
			return false
		end
		local top, bottom = list.y, list.y + list.height
		for entry in built_rows do
			local el = entry.ref:peek()
			if el and el.y and el.height then
				local shown = el.y + el.height > top and el.y < bottom
				entry.visible = shown
				entry.element = if shown then el else nil
				if shown then
					visible_rows[entry.key] = entry
				elseif visible_rows[entry.key] == entry then
					visible_rows[entry.key] = nil
				end
			end
		end
		recompute_top()
		return true
	end

	local function finish_landing()
		if restore_row == landing_row then
			restore_row = nil
		end
		landing_row = nil
		landing_passes = 0
		if not sync_visible() then
			return
		end
		-- Rows above may have come or gone: the saved inset counts from here.
		measure_top(top_row:peek())
		place_sticky()
	end

	ui.effect(function()
		local _ = layout_ref.height
		if not sticky_due or landing_row or generation ~= view_generation then
			return
		end
		sticky_due = false
		place_sticky()
	end)

	ui.effect(function()
		local _ = layout_ref.height
		if not landing_row or landing_passes == 0 or generation ~= view_generation then
			return
		end
		landing_passes -= 1
		-- The list applies the heights measured in this layout after this runs.
		-- Once a layout repeats the last one, it has nothing left to apply.
		local settled, count = true, 0
		for entry in built_rows do
			local el = entry.ref:peek()
			local y, height = if el then el.y else nil, if el then el.height else nil
			if entry.laid_y ~= y or entry.laid_height ~= height then
				entry.laid_y, entry.laid_height = y, height
				settled = false
			end
			count += 1
		end
		if count ~= laid_count then
			laid_count = count
			settled = false
		end
		if settled or landing_passes == 0 then
			finish_landing()
			return
		end
		-- Near the end the list can't scroll as far as asked. The next layout
		-- then repeats this one, and the landing ends there.
		local list = list_ref:peek()
		if restore_row == landing_row and list and list.y then
			for entry in built_rows do
				if entry.index:peek() == landing_row and entry.laid_y and entry.laid_height then
					local inset = math.min(restore_inset, math.max(0, entry.laid_height - 1))
					local delta = entry.laid_y - list.y + inset
					if math.abs(delta) >= 0.5 then
						scroll_offset:set(math.max(0, scroll_offset:peek() + delta))
					end
					break
				end
			end
		end
		layout_pass:set(layout_pass:peek() + 1)
	end)

	-- The host publishes the restore before the rows it belongs to. Effects run
	-- oldest first, so one made once the list is mounted runs after the list
	-- took those rows.
	ui.effect(function()
		local list = list_ref:get()
		if not list then
			return
		end
		ui.effect(function()
			local _ = row_projection:get()
			local row = landing_row
			if not row or row > projection_count_peek() then
				return
			end
			landing_passes = LANDING_PASSES
			laid_count = -1
			set_top(row)
			list:scroll_to_row(row, { align = "start" })
			layout_pass:set(layout_pass:peek() + 1)
		end)
	end)

	local last_restore_token = restore_signal:peek().token or 0
	ui.effect(function()
		local signal = restore_signal:get()
		local token = if type(signal.token) == "number" then signal.token else 0
		if token == last_restore_token then
			return
		end
		last_restore_token = token
		if signal.key ~= workspace_key then
			return
		end
		local row = if type(signal.row) == "number" then math.floor(signal.row) else 0
		if row < 1 then
			return
		end
		restore_inset = if signal.keep_inset == true then inset_by_key[workspace_key] or 0 else 0
		restore_row = row
		if not list_ref:peek() then
			return
		end
		-- A second restore before this one is laid out starts from its inset.
		inset_by_key[workspace_key] = restore_inset
		landing_row = row
		landing_passes = 0
		ui.after(0, function()
			-- The rows never came: nothing will be laid out. Otherwise wait
			-- for the layout, since a timer can run ahead of it.
			if landing_row and landing_passes == 0 and not tearing_down and generation == view_generation then
				finish_landing()
			end
		end)
	end)

	local fold = ui.use_state(nil :: number?)
	-- A body opening under its header: the rows that showed under the closed
	-- header, captured before the rows change, then the opening itself once
	-- the first layout measured the body.
	local unfold_pending: { section: Section, below: { CollapseMotion.Piece } }? = nil
	local unfolding: CollapseMotion.Unfold? = nil
	local unfold_live = ui.use_state(nil :: number?)
	local unfold_count = 0
	local unfold_progress = ui.use_state(0)
	local fold_scroll_id: number? = nil
	-- The folds the presence shows, for the rows that ride up with them.
	local folding_now: { CollapseMotion.Fold } = {}
	local folding: { CollapseMotion.Fold } = {}
	local fold_remaining = ui.use_state(0)
	-- How far the list moved the folded header down, when it could no longer
	-- keep its scroll: the end of the diff came into view.
	local fold_drift = ui.use_state(0)
	-- The first folded header's row and where it sat before, until the new
	-- layout says where it went.
	local drift_probe: { row: number, y: number }? = nil
	-- The file header pinned when the fold began: its row now, and where the
	-- drift leaves it. It rides down from the top, never from above it.
	local fold_pinned = ui.use_state({ row = 0, y = 0 })
	-- How far the wheel scrolled the list since the fold began. A scroll keeps
	-- the fold going: macOS coasts on for up to two seconds after the fingers
	-- lift, and the click that folds a file often lands in it. Only the
	-- wheel's moves count: the offset also moves as the new rows land.
	local fold_scroll = ui.use_state(0)
	local wheeled = false
	local last_offset = scroll_offset:peek()
	local seek_serial = 0
	local function cancel_map_seek()
		seek_serial += 1
		map_landing:set(nil)
	end
	local function heard_wheel()
		cancel_map_seek()
		Comments.cancel_composer_reveal()
		name_pointing.clear()
		wheeled = true
	end
	ui.effect(function()
		local offset = scroll_offset:get()
		local moved = offset - last_offset
		last_offset = offset
		if wheeled and moved ~= 0 then
			wheeled = false
			if fold:peek() ~= nil then
				fold_scroll:set(fold_scroll:peek() + moved)
			end
		end
	end)
	-- The rows that showed before the keys last changed, and those keys.
	local captured: { CollapseMotion.Piece } = {}
	local old_keys: any = {}
	local previous = initial

	-- Every row in the window, headers included, as it shows.
	local function capture_rows(model: Model): { CollapseMotion.Piece }
		local pieces: { CollapseMotion.Piece } = {}
		local list = list_ref:peek()
		if not list or not list.y or not list.height then
			return pieces
		end
		for _, entry in visible_rows do
			-- A header or a test shows as it last drew, not as it was first mounted.
			local live = entry.live
			local el, payload = entry.element, if live then live() else entry.payload
			if el and el.y and el.height and payload then
				local y = el.y - list.y
				if y + el.height > 0 and y < list.height then
					local index = math.floor(entry.index:peek())
					local slot = sticky_position(model.sticky, index)
					local inline_drafts = entry.inline_drafts :: (() -> { any })?
					table.insert(pieces, {
						y = y,
						height = el.height,
						payload = payload,
						index = index,
						header = entry.header,
						attach_top = model.sticky[slot] == index - 1,
						drafts = if inline_drafts then inline_drafts() else {},
						syntax = if entry.syntax then table.clone(entry.syntax) else nil,
					})
				end
			end
		end
		return pieces
	end

	-- The test that opened or closed between two models, and whether it opened.
	-- Its key and its place in the file stay. Other rows of the file may change
	-- with it, so its body ends at the next test, not by how many came or went.
	local function toggled_test(old: Model, model: Model, shown: { CollapseMotion.Piece }, keys: any): (Section?, boolean)
		for _, piece in shown do
			local before, payload = piece.index, piece.payload
			if not before or payload.type ~= "test" then
				continue
			end
			local slot = sticky_position(old.sticky, before)
			local old_file, file = old.sticky[slot], model.sticky[slot]
			if not old_file or not file then
				continue
			end
			local after = file + before - old_file
			local row = if keys[before] == row_key_at(after) then fetch_row(after) else nil
			if row and row.type == "test" and row.open ~= payload.open then
				if row.open then
					local last = (model.sticky[slot + 1] or (model.count + 1)) - 1
					return { kind = "test", before = before, after = after, last = last }, true
				end
				local last = (old.sticky[slot + 1] or (old.count + 1)) - 1
				for _, other in shown do
					local index = other.index or 0
					if index > before and other.payload.type == "test" then
						last = math.min(last, index - 1)
					end
				end
				return { kind = "test", before = before, after = after, last = last }, false
			end
		end
		return nil, false
	end

	local function opened_file(old: Model, model: Model): Section?
		for slot, after in model.sticky do
			local before = old.sticky[slot]
			local old_last = (old.sticky[slot + 1] or (old.count + 1)) - 1
			local last = (model.sticky[slot + 1] or (model.count + 1)) - 1
			if old_last == before and last > after then
				return { kind = "file", before = before, after = after, last = last }
			end
		end
		return nil
	end

	local function closed_files(old: Model, model: Model, shown: { CollapseMotion.Piece }, keys: any): { Section }
		local sections: { Section } = {}
		local checked: { [number]: boolean } = {}
		for _, piece in shown do
			local slot = sticky_position(old.sticky, piece.index or 0)
			local before, after = old.sticky[slot], model.sticky[slot]
			if checked[slot] or not before or not after then
				continue
			end
			checked[slot] = true
			local file = if keys[before] == row_key_at(after) then fetch_row(after) else nil
			if file and file.type == "file_header" and file.collapsed then
				local last = (old.sticky[slot + 1] or (old.count + 1)) - 1
				table.insert(sections, { kind = "file", before = before, after = after, last = last } :: Section)
			end
		end
		return sections
	end

	-- The part of a closed section's body that showed, as a fold.
	local function fold_of(section: Section, shown: { CollapseMotion.Piece }, bottom: number): CollapseMotion.Fold?
		local pieces: { CollapseMotion.Piece } = {}
		local first, last = math.huge, 0
		for _, piece in shown do
			local index = piece.index or 0
			if index > section.before and index <= section.last then
				first = math.min(first, piece.y)
				last = math.max(last, math.min(bottom, piece.y + piece.height))
				table.insert(pieces, piece)
			end
		end
		-- The pinned header covers the top of its own body.
		local start = math.max(first, header_height())
		if last <= start then
			return nil
		end
		return { after = section.after, start = start, height = last - start, above = 0, pieces = pieces }
	end

	ui.effect(function()
		local map = row_projection:get()
		local entry = if type(map) == "table" then map[workspace_key] else nil
		local keys = if type(entry) == "table" and type(entry.keys) == "table" then entry.keys else {}
		-- Capture before updating the list keys: surviving rows can be recycled
		-- into indices vacated by a fold before the new model reaches this pane.
		local reduced = ui.prefers.reduced_motion:peek()
		captured = if keys ~= current_keys and not reduced then capture_rows(previous) else {}
		old_keys = current_keys
		current_keys = keys
	end)

	ui.effect(function()
		local model = read()
		local reduced = ui.prefers.reduced_motion:get()
		if reduced then
			fold:set(nil)
		end
		if model.version == previous.version then
			return
		end
		local old, shown, keys = previous, captured, old_keys
		previous, captured, old_keys = model, {}, {}
		fold:set(nil)
		unfold_live:set(nil)
		unfold_pending = nil

		if reduced or old.workspace_key ~= model.workspace_key
			or old.head ~= model.head or old.base ~= model.base
			or old.layout ~= model.layout or #old.sticky ~= #model.sticky
			or #shown == 0
		then
			return
		end
		local request = model.scroll_to
		if request and request.id ~= bulk_scroll_id() then
			return
		end
		local test, test_opened = toggled_test(old, model, shown, keys)
		-- A file or a test that opens on its own. Opening every file moves the
		-- reader as well, so it doesn't animate.
		local opened: Section? = nil
		local closed: { Section } = {}
		if test then
			if test_opened then
				opened = test
			else
				closed = { test }
			end
		elseif model.count > old.count then
			opened = opened_file(old, model)
		elseif model.count < old.count then
			closed = closed_files(old, model, shown, keys)
		end
		if not request and opened then
			unfold_pending = { section = opened, below = shown }
			layout_pass:set(layout_pass:peek() + 1)
		end
		local list = list_ref:peek()
		local bottom: number = if list and list.height then list.height else 0
		local folds: { CollapseMotion.Fold } = {}
		for _, section in closed do
			local item = fold_of(section, shown, bottom)
			if item then
				table.insert(folds, item)
			end
		end
		table.sort(folds, function(a: CollapseMotion.Fold, b: CollapseMotion.Fold): boolean
			return a.after < b.after
		end)
		local above = 0
		for _, item in folds do
			item.above = above
			above += item.height
		end
		if #folds > 0 then
			folding = folds
			folding_now = folds
			fold_remaining:set(1)
			fold_drift:set(0)
			fold_scroll:set(0)
			-- A wheel the list didn't move for must not claim the new rows' move.
			wheeled = false
			-- A header scrolled under the pinned one sat at the top.
			local top, probe_y = math.huge, 0
			for _, piece in shown do
				local index = piece.index or 0
				top = math.min(top, index)
				if keys[index] == row_key_at(folds[1].after) then
					probe_y = math.max(0, piece.y)
				end
			end
			drift_probe = { row = folds[1].after, y = probe_y }
			fold_pinned:set({ row = model.sticky[sticky_position(old.sticky, top)] or 0, y = 0 })
			layout_pass:set(layout_pass:peek() + 1)
			fold_scroll_id = if request then request.id else nil
			fold:set(model.version)
		end
	end)

	-- Runs between the fold's first layout and its paint, like the landing
	-- above: the rows above the fold start where they were.
	ui.effect(function()
		local _ = layout_ref.height
		local probe = drift_probe
		if not probe or fold:peek() == nil then
			return
		end
		local list = list_ref:peek()
		if not list or not list.y then
			return
		end
		local pinned = fold_pinned:peek().row
		local probe_y: number?, pinned_y: number? = nil, nil
		for entry in built_rows do
			local el = entry.ref:peek()
			if el and el.y then
				local at = entry.index:peek()
				if at == probe.row then
					probe_y = el.y - list.y
				end
				if at == pinned then
					pinned_y = el.y - list.y
				end
			end
		end
		if not probe_y then
			return
		end
		drift_probe = nil
		local drift = (probe_y :: number) - probe.y
		-- The first layout can sit a point off while the measured list
		-- re-anchors; the end of the diff moves rows much further.
		if drift >= 4 then
			fold_pinned:set({ row = pinned, y = math.max(0, pinned_y or 0) })
			fold_drift:set(drift)
		end
	end)

	-- Between the first layout of the opened rows and their paint: measure the
	-- body, so the first frame already shows it closed.
	ui.effect(function()
		local _ = layout_ref.height
		local pending = unfold_pending
		if not pending then
			return
		end
		local list = list_ref:peek()
		if not list or not list.y or not list.height then
			return
		end
		unfold_pending = nil
		local section = pending.section
		local laid: { [number]: any } = {}
		local last = section.last
		for entry in built_rows do
			local el, payload = entry.ref:peek(), entry.payload
			if el and el.y and el.height then
				local at = math.floor(entry.index:peek())
				laid[at] = el
				if section.kind == "test" and at > section.after and payload and payload.type == "test" then
					last = math.min(last, at - 1)
				end
			end
		end
		local head = laid[section.after]
		local opened: CollapseMotion.Piece? = nil
		for _, piece in pending.below do
			if piece.index == section.before then
				opened = piece
				break
			end
		end
		if not head or not opened then
			return
		end
		local old_start = opened.y + opened.height
		local below: { CollapseMotion.Piece } = {}
		for _, piece in pending.below do
			if (piece.index or 0) > section.before and piece.y + piece.height > old_start then
				table.insert(below, piece)
			end
		end
		local start = head.y + head.height - list.y
		local room = list.height - start
		-- From the rows' own heights: their places in this first layout still
		-- count rows the list hasn't measured yet. A body past the built rows
		-- runs past the window.
		local total = 0
		local index = section.after + 1
		while total < room and index <= last and laid[index] do
			total += laid[index].height
			index += 1
		end
		local shown = math.min(total, room)
		if shown <= 0 then
			return
		end
		unfolding = { start = start, shown = shown, old_start = old_start, below = below }
		unfold_count += 1
		unfold_progress:set(0)
		unfold_live:set(unfold_count)
	end)

	local find_jump = ui.computed(function(): number?
		local find = find_model:get()
		return if find then find.jump else nil
	end)

	local function land_find(id: number, attempt: number)
		local list = list_ref:peek()
		local bar = find_bar_ref:peek()
		if generation ~= view_generation or find_jump:peek() ~= id or not list then
			return
		end
		local row: any = ui.call_sync("diff.find.row", id)
		local function retry()
			if attempt < LANDING_PASSES then
				ui.after(16, function() land_find(id, attempt + 1) end)
			else
				dispatch("scroll_applied", id)
			end
		end
		if type(row) ~= "number" or not bar then
			retry()
			return
		end
		local x, y, width, height = list.x, list.y, list.width, list.height
		local bar_y, bar_height = bar.y, bar.height
		if not x or not y or not width or not height or not bar_y or not bar_height or bar_height <= 0 then
			retry()
			return
		end
		local marks: any = ui.call_sync("diff.find", row)
		local right = x + width - Comments.covered(read())
		local box: any = rows.match_box(row, marks, right, fetch_row(row))
		if type(box) ~= "table" then
			list:scroll_to_row(row, { align = "nearest" })
			retry()
			return
		end
		local top = math.max(y + header_height(), bar_y + bar_height)
		local bottom = y + height
		local dy = if box.y < top or box.height > bottom - top then box.y - top - 2
			elseif box.y + box.height > bottom then box.y + box.height - bottom + 2 else 0
		local payload = fetch_row(row)
		local across = if payload and (payload.type == "line" or payload.type == "split_line") then payload.across else nil
		local shifted = across and rows.reveal_match_across(workspace_key, across.path, box, right)
		local before = scroll_offset:peek()
		if math.abs(dy) > 0.5 and attempt < LANDING_PASSES then
			scroll_offset:set(math.max(0, before + dy))
		end
		if shifted or before ~= scroll_offset:peek() then
			retry()
		else
			dispatch("scroll_applied", id)
		end
	end

	ui.effect(function()
		local id = find_jump:get()
		if id and rows_ready:get() and list_ref:get() then
			restore_row = nil
			unfold_live:set(nil)
			fold:set(nil)
			ui.after(0, function() land_find(id, 0) end)
		end
	end)

	local scroll_request = ui.computed(function(): ScrollTo? return read().scroll_to end)

	ui.effect(function()
		local request: any = scroll_request:get()
		if request == nil then
			return
		end
		restore_row = nil
		unfold_live:set(nil)
		if request.id ~= fold_scroll_id then
			fold:set(nil)
		end
		if not rows_ready:get() then
			return
		end
		local el = list_ref:get()
		if not el then
			return
		end
		if applied_scroll:peek() == request.id then
			return
		end
		local row = math.floor(request.row)
		local id = request.id
		cancel_map_seek()
		applied_scroll:set(id)
		if row < 1 or row > current_count() then
			dispatch("scroll_applied", id)
			return
		end
		ui.after(0, function()
			if applied_scroll:peek() ~= id then
				return
			end
			local now = list_ref:peek()
			if not now or active_key:peek() ~= workspace_key then
				dispatch("scroll_applied", id)
				return
			end
			local active: ScrollTo? = scroll_request:peek()
			if type(active) ~= "table" or active.id ~= id then
				return
			end
			local delta = active.delta
			if type(delta) == "number" then
				if delta == delta and delta ~= 0 and not Comments.composer_reveal_cancelled() then
					scroll_offset:set(math.max(0, scroll_offset:peek() + delta))
				end
				dispatch("scroll_applied", id)
				return
			end
			local nearest = active.align == "nearest" or request.align == "nearest"
			now:scroll_to_row(row, { align = if nearest then "nearest" else "start" })
			if nearest then
				dispatch("scroll_applied", id)
			else
				local info = sticky_data()
				if not sticky_contains(info.rows, row) and #info.rows > 0 then
					ui.after(0, function()
						if applied_scroll:peek() ~= id then
							return
						end
						local current = scroll_request:peek()
						if type(current) ~= "table" or current.id ~= id then
							return
						end
						if active_key:peek() == workspace_key then
							local next_offset = math.max(0, scroll_offset:peek() - header_height())
							scroll_offset:set(next_offset)
							jump:set({
								key = workspace_key,
								version = current_version(),
								row = row,
								offset = next_offset,
							})
						end
						dispatch("scroll_applied", id)
					end)
				else
					dispatch("scroll_applied", id)
				end
			end
		end)
	end)

	local list = ui.list {
		ref = list_ref,
		id = "diff-list",
		w_full = true,
		h_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		min_w = 0,
		count = function(): number
			local map = row_projection:get()
			local entry = if type(map) == "table" then map[workspace_key] else nil
			local value: any = if type(entry) == "table" then entry.count else nil
			return if type(value) == "number" and value > 0 then math.floor(value) else 0
		end,
		key = function(index: number): number
			local key = if type(current_keys) == "table" then current_keys[index] else nil
			if type(key) == "number" then
				return key
			end
			return index
		end,
		measured = true,
		-- Measure a fixed margin with the viewport. In a short window a
		-- flick can skip wrapped lines before spare-time work reaches them.
		ahead = 0,
		overscan = 36,
		height = line_height(),
		offset = scroll_offset,
		at_end = scroll_at_end,
		on_wheel = function(): boolean?
			restore_row = nil
			heard_wheel()
			return nil
		end,
		scrollbar = false,
		overscroll = "contain",
		scroll_padding = function(): ScrollPadding
			return { top = header_height() }
		end,
		row = function(key: string, index: State<number>): Node
			local function pinned(): boolean
				return fold:get() ~= nil and fold_drift:get() > 0 and math.floor(index:get()) == fold_pinned:get().row
			end
			-- Rows after a folding body ride up with its bottom edge.
			return ui.column {
				w_full = true,
				z = function(): number
					return if pinned() then 1 else 0
				end,
				y = function(): number
					if fold:get() == nil then
						return 0
					end
					local shift = CollapseMotion.shift(folding_now, math.floor(index:get()), fold_drift:get())
					local y = shift * fold_remaining:get()
					return if pinned() then math.max(y, -fold_pinned:get().y) else y
				end,
				build_row(key, index),
				-- Give the first source lines room even at offset zero.
				ui.presence(function(): boolean?
					return if index:get() == 1 and find_model:get() then true else nil
				end, function(): Node
					return ui.div { h = FIND_INSET + FIND_HEIGHT, shrink = 0 }
				end),
			}
		end,
		row_text = row_text,
	}

	local function seek_map(fraction: number)
		local list = list_ref:peek()
		local count = projection_count_peek()
		if not list or count == 0 then
			return
		end
		restore_row = nil
		heard_wheel()
		fold:set(nil)
		unfold_live:set(nil)
		local row = math.min(count, math.floor(fraction * count) + 1)
		local version = current_version()
		if fraction < 1 then
			map_landing:set({ version = version, row = row })
		end
		list:scroll_to_row(row, { align = if fraction == 1 then "end" else "start" })
		if fraction < 1 and not sticky_contains(sticky_data().rows, row) then
			local serial = seek_serial
			ui.after(0, function()
				if serial ~= seek_serial or tearing_down or generation ~= view_generation or version ~= current_version() then
					return
				end
				for entry in built_rows do
					if entry.index:peek() == row then
						local element = entry.ref:peek()
						local y = if element then element.y else nil
						local top = list.y
						if y and top then
							local covered = top + header_height() - y
							if covered > 0 then
								scroll_offset:set(math.max(0, scroll_offset:peek() - covered))
							end
						end
						break
					end
				end
			end)
		end
	end
	local function wheel_list(e: WheelEvent): boolean
		restore_row = nil
		heard_wheel()
		local list = list_ref:peek()
		local scroll = if list then list:scroll_info() else nil
		if list and scroll then
			local next_offset = scroll_offset:peek() + e.dy
			if next_offset >= scroll.range and e.dy > 0 then
				list:scroll_to_row(projection_count_peek(), { align = "end" })
			else
				scroll_offset:set(math.max(0, next_offset))
			end
		end
		return true
	end

	local overlay = ui.div {
		id = "diff-sticky",
		absolute = true,
		top = 0,
		left = 0,
		right = 0,
		h = header_height,
		z = 5,
		selectable = false,
		overflow = "hidden",
		-- While the list drifts, the header pinned before still sits at the top,
		-- below the one the new scroll pins: that one fades in as the rows settle.
		opacity = function(): number
			if fold:get() == nil or fold_drift:get() < 0.5 or active_sticky:get() == fold_pinned:get().row then
				return 1
			end
			return 1 - fold_remaining:get()
		end,
		ui.div {
			w_full = true,
			y = function(): number
				return sticky_shift:get()
			end,
			ui.presence(function(): number?
				return sticky_presence_key:get()
			end, sticky_header),
		},
	}

	local content = ui.row {
		id = "diff-surface",
		ref = diff_ref,
		h_full = true,
		grow = 1,
		basis = 0,
		min_w = 0,
		min_h = 0,
		direction = "column",
		overflow = "hidden",
		bg = "$reviu.surface",
		relative = true,
		selectable = true,
		-- zgx joins a selection's lines into one rounded shape only inside one
		-- text node, and each code line is its own: rounded, every line would
		-- notch where it meets the next. Square, they read as one block.
		selection_radius = 0,
		on_pointer_move = name_pointing.on_move,
		on_hover = function(inside: boolean)
			if not inside then name_pointing.clear() end
		end,
		on_key_up = function(key: string)
			if key == "Meta" or key == "Control" then name_pointing.clear() end
		end,
		on_press = function(e: PointerEvent)
			name_pointing.on_press(e)
			cancel_map_seek()
			if current_layout() ~= "split" then
				return
			end
			if not e.shift then
				anchor = column(e)
				anchor_y = e.local_y + scroll_offset:peek()
			end
			focus = column(e)
			focus_y = e.local_y + scroll_offset:peek()
		end,
		on_release = function(e: PointerEvent)
			name_pointing.on_release(e)
			if current_layout() ~= "split" then
				return
			end
			focus = column(e)
			focus_y = e.local_y + scroll_offset:peek()
		end,
		on_copy = copy_code,
		focusable = true,
		focus = { outline = 0 },
		on_key = on_key,
		on_resize = function()
			name_pointing.clear()
			fold:set(nil)
			unfold_live:set(nil)
			-- The measured list adjusts its offset after the resize callback
			-- when earlier rows rewrap, even if the top row stays the same.
			ui.after(0, function()
				if not tearing_down and generation == view_generation then
					measure_top(top_row:peek())
				end
			end)
		end,
		list,
		ui.presence(function(): number?
			return fold:get()
		end, function(version: number): Node
			local folds = folding
			folding = {}
			return CollapseMotion.view(folds, current_layout(), fold_remaining, fold_drift, function(): number
				return fold_scroll:get()
			end, workspace_key, function()
				if fold:peek() == version then
					fold:set(nil)
				end
			end, function(e: WheelEvent): boolean
				restore_row = nil
				heard_wheel()
				scroll_offset:set(math.max(0, scroll_offset:peek() + e.dy))
				return true
			end)
		end),
		ui.presence(function(): number?
			return unfold_live:get()
		end, function(count: number): Node
			local unfold = unfolding
			if not unfold then
				return ui.div {}
			end
			return CollapseMotion.unfold_view(unfold, current_layout(), unfold_progress, workspace_key, function(payload: any): Node
				return header.view(payload, {
					preview = true,
					compact = current_compact,
					dispatch = function() end,
					comment_file = function() end,
					comment_disabled = function(): boolean
						return true
					end,
				})
			end, function()
				if unfold_live:peek() == count then
					unfold_live:set(nil)
				end
			end, function(e: WheelEvent): boolean
				restore_row = nil
				Comments.cancel_composer_reveal()
				scroll_offset:set(math.max(0, scroll_offset:peek() + e.dy))
				return true
			end)
		end),
		overlay,
		ui.presence(function(): string?
			return if find_model:get() then "find" else nil
		end, function(): Node
			return FindBar {
				dispatch = dispatch,
				ref = find_bar_ref,
				width = function(): number
					return math.clamp((list_ref.width or 0) - 2 * FIND_INSET, 0, FIND_BAR_WIDTH)
				end,
			}
		end),
		ui.div {
			ref = layout_ref,
			absolute = true,
			top = 0,
			left = 0,
			w = 1,
			h = function(): number
				return 1 + layout_pass:get() % 64
			end,
			pointer_events = "none",
		},
		table.unpack(name_pointing.layers()),
	}
	return ui.row {
		ref = pane_ref,
		id = "diff-reading-pane",
		w_full = true,
		h_full = true,
		grow = 1,
		basis = 0,
		min_w = 0,
		min_h = 0,
		bg = "$reviu.surface",
		content,
		Map.view(workspace_key, function(): number
			return pane_ref.width or 0
		end, function(): boolean
			return read().state == "ready"
		end, map_viewport, scroll_at_end, seek_map, wheel_list),
	}
end

local function current_row(): number?
	local read = reading_row
	return if read then read() else nil
end

return {
	view = view,
	current_row = current_row,
	find_clearance = find_clearance,
	request_focus = request_diff_focus,
}
