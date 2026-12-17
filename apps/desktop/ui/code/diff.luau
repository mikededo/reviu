--!strict
-- Continuous virtualized diff: a measured ui.list over every row of the diff,
-- with a sticky file header overlay tracking the top visible row.

local Metrics = require("../ds/metrics")
local header = require("./header")
local rows = require("./rows")
local rv = require("./row_view")
local Comments = require("./comments")

type Layout = "split" | "unified"
type Dispatch = (string, any) -> ()

export type ScrollTo = {
	id: number,
	row: number,
}

export type Model = {
	workspace: string,
	workspace_key: string,
	reading_key: string?,
	head: string?,
	base: string?,
	drafts: { any }?,
	review_error: string?,
	layout: Layout,
	compact_headers: boolean?,
	count: number,
	sticky: { number },
	version: number,
	scroll_to: ScrollTo?,
}

local HEADER_H = Metrics.bar
local LINE_ESTIMATE = 19
local LIST_PADDING: ScrollPadding = { top = HEADER_H }

-- View state survives tab switches, workspace switches and model rebuilds.
local inset_by_key: { [string]: number } = {}
local row_by_key = ui.shared("diff.row_by_workspace_key", {} :: { [string]: number })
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

local view_generation = 0

local function fetch_row(index: number): rv.RowView?
	local value: any = ui.call_sync("diff.row", index)
	if type(value) ~= "table" then
		return nil
	end
	return value :: rv.RowView
end

local function sticky_before(rows_sorted: { number }, row: number): number?
	local lo, hi = 1, #rows_sorted
	local found: number? = nil
	while lo <= hi do
		local mid = (lo + hi) // 2
		if rows_sorted[mid] <= row then
			found = rows_sorted[mid]
			lo = mid + 1
		else
			hi = mid - 1
		end
	end
	return found
end

local function view(read: () -> Model, dispatch: Dispatch, on_file: (number) -> ()): Node
	local model = read()
	view_generation += 1
	local generation = view_generation

	local version = model.version
	local layout: Layout = model.layout
	local count = math.max(0, model.count)
	local raw_sticky = model.sticky or {}
	local sticky_rows: { number } = {}
	local sticky_set: { [number]: boolean } = {}
	for _, row_index in raw_sticky do
		local n = math.floor(row_index)
		if n >= 1 and n <= count and not sticky_set[n] then
			sticky_set[n] = true
			table.insert(sticky_rows, n)
		end
	end
	table.sort(sticky_rows)
	local next_sticky: { [number]: number } = {}
	for i, row_index in sticky_rows do
		next_sticky[row_index] = sticky_rows[i + 1]
	end

	local function sticky_for_top(top: number): number?
		if top < 1 then
			top = 1
		end
		return sticky_before(sticky_rows, top)
	end

	local workspace_key = model.reading_key or model.workspace_key
	local saved_row: number? = if workspace_key ~= ""
		then row_by_key:peek()[workspace_key]
		else nil
	local restore_row = if model.scroll_to == nil and saved_row and saved_row <= count then saved_row else nil
	local inset = if restore_row then inset_by_key[workspace_key] or 0 else 0
	-- Estimate only the rows before the anchor. A wrapped row's inset can
	-- exceed the estimate and would otherwise land in the following file.
	local scroll_offset = ui.use_state(if restore_row then (restore_row - 1) * LINE_ESTIMATE else 0)
	local top_row = ui.use_state(0)
	local list_ref = ui.ref()
	local tearing_down = false
	local cancel_sticky_shift: (() -> ())? = nil

	local visible: { [number]: Element } = {}
	local row_start = 0
	ui.effect(function()
		local offset = scroll_offset:get()
		if top_row:get() > 0 then
			inset_by_key[workspace_key] = math.max(0, offset - row_start)
		end
	end)

	local function measure_top(index: number)
		local row = visible[index]
		local list = list_ref:peek()
		if row and list and row.y and list.y then
			row_start = scroll_offset:peek() + row.y - list.y
			inset_by_key[workspace_key] = math.max(0, list.y - row.y)
		end
	end

	local function recompute_top()
		if generation ~= view_generation then
			return
		end
		local min = math.huge
		for index in visible do
			if index < min then
				min = index
			end
		end
		local current = if min == math.huge then 0 else min
		if current ~= top_row:peek() then
			measure_top(current)
			top_row:set(current)
		end
		if not tearing_down and current >= 1 and current <= count then
			if workspace_key ~= "" and row_by_key:peek()[workspace_key] ~= current then
				row_by_key:set_key(workspace_key, current)
			end
		end
	end

	local function track_visible(index: number, on: boolean, el: Element?)
		if generation ~= view_generation then
			return
		end
		visible[index] = if on then el else nil
		local top = top_row:peek()
		if (on and (top == 0 or index < top)) or (not on and index == top) then
			recompute_top()
		end
		if on and index == restore_row and el then
			restore_row = nil
			local list = list_ref:peek()
			if list and list.y and el.y then
				local delta = el.y - list.y + math.min(inset, math.max(0, (el.height or LINE_ESTIMATE) - 1))
				if math.abs(delta) >= 0.5 then
					scroll_offset:set(math.max(0, scroll_offset:peek() + delta))
				end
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

	local function current_row(): number?
		if count <= 0 then
			return nil
		end
		local pending = jump:peek()
		if
			pending.key == workspace_key
			and pending.version == version
			and pending.row >= 1
			and pending.row <= count
			and math.abs(scroll_offset:peek() - pending.offset) < 0.5
		then
			return pending.row
		end
		local row = math.floor(top_row:peek())
		if row < 1 then
			row = 1
		elseif row > count then
			row = count
		end
		return row
	end

	local function current_file(): number?
		local row = current_row()
		if not row or #sticky_rows == 0 then
			return nil
		end
		local index = sticky_before(sticky_rows, row)
		if not index then
			return nil
		end
		local payload = fetch_row(index)
		if payload and payload.type == "file_header" then
			return math.floor(payload.file)
		end
		return nil
	end

	local anchor: string? = nil
	local focus: string? = nil
	local function on_key(e: KeyEvent): boolean
		if e.editing then
			return false
		end
		-- The native keyboard selection can move across columns without
		-- another pointer event. Let zgx copy those extended ranges.
		if e.shift and (string.sub(e.key, 1, 5) == "Arrow" or e.key == "Home" or e.key == "End") then
			focus = nil
		end
		if e.cmd or e.ctrl or e.meta or e.alt or e.shift then
			return false
		end
		local key = string.lower(e.key)
		if key == "j" then
			local row = current_row()
			if row then
				dispatch("next_file", row)
			end
			return true
		elseif key == "k" then
			local row = current_row()
			if row then
				dispatch("prev_file", row)
			end
			return true
		elseif key == "n" then
			local row = current_row()
			if row then
				dispatch("next_change", row)
			end
			return true
		elseif key == "p" then
			local row = current_row()
			if row then
				dispatch("prev_change", row)
			end
			return true
		elseif key == "v" then
			local file = current_file()
			if file then
				dispatch("toggle_seen", file)
			end
			return true
		elseif key == "d" then
			dispatch("set_layout", if layout == "split" then "unified" else "split")
			return true
		end
		return false
	end

	local compact = ui.computed(function(): boolean
		local snapshot: any = read()
		return snapshot ~= nil and snapshot.compact_headers == true
	end)
	local function is_compact(): boolean
		return compact:get()
	end

	local function comment_disabled(): boolean
		return read().review_error ~= nil
	end
	local function comment_file(path: string)
		Comments.compose_file(read(), path)
	end

	local header_elements: { [number]: any } = {}

	local function sticky_shift_for_top(top: number): number
		local active = sticky_for_top(top)
		if not active then
			return 0
		end
		local following = next_sticky[active]
		if not following then
			return 0
		end
		local el = header_elements[following]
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
			height = HEADER_H
		end
		return math.min(0, (top_y - list_y) - height)
	end

	ui.effect(function()
		local top = top_row:get()
		local _ = header_tick:get()
		local active = sticky_for_top(math.floor(top))
		local following = if active then next_sticky[active] else nil
		local el = if following then header_elements[following] else nil
		if not el or not el.mounted then
			if cancel_sticky_shift then
				cancel_sticky_shift()
				cancel_sticky_shift = nil
			end
			if sticky_shift:peek() ~= 0 then
				sticky_shift:set(0)
			end
			return
		end
		local _offset = scroll_offset:get()
		if cancel_sticky_shift then
			cancel_sticky_shift()
		end
		cancel_sticky_shift = ui.after(0, function()
			cancel_sticky_shift = nil
			if generation ~= view_generation then
				return
			end
			local current_top = math.floor(top_row:peek())
			local current_active = sticky_for_top(current_top)
			local current_following = if current_active then next_sticky[current_active] else nil
			local current_el = if current_following then header_elements[current_following] else nil
			local value = if current_el and current_el.mounted then sticky_shift_for_top(current_top) else 0
			if sticky_shift:peek() ~= value then
				sticky_shift:set(value)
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

	local function copy_column(request: SelectionCopy): ClipboardContent?
		local side = anchor
		local span = request.rows[1]
		if not side or side ~= focus or #request.rows ~= 1 or span.list ~= "diff-list" or span.first >= span.last then
			return nil
		end
		local start = fetch_row(span.first)
		local finish = fetch_row(span.last)
		if not start or start.type ~= "split_line" or not finish or finish.type ~= "split_line" then
			return nil
		end

		-- Tabs in code are expanded before rendering. The outer fields
		-- keep native character cuts even when zgx parks a row with gutters.
		local leaves = request.leaves
		local lines: { string } = {}
		local first = if side == "left" then start.left else start.right
		if first then
			local head = string.match(request.text, "^([^\t\n]*)") or ""
			if mounted[span.first] then
				if leaves[1] ~= `split-{side}-{span.first}` then
					head = ""
				end
			elseif string.find(string.sub(request.html, 1, 80), "<p><br>", 1, true) then
				-- zgx keeps an empty parked first row in selected_html even
				-- when selected_text skips its leading newline.
				head = ""
			end
			table.insert(lines, head)
		end
		for index = span.first + 1, span.last - 1 do
			local row = fetch_row(index)
			if row and row.type == "split_line" then
				local cell = if side == "left" then row.left else row.right
				if cell then
					table.insert(lines, rv.expand_tabs(cell.text))
				end
			end
		end
		local last = if side == "left" then finish.left else finish.right
		if last then
			local tail = if mounted[span.last] and leaves[#leaves] ~= `split-{side}-{span.last}`
				then "" else string.match(request.text, "^.*[\t\n](.*)$") or request.text
			table.insert(lines, tail)
		end
		return { text = table.concat(lines, "\n") }
	end

	local function build_row(index: number): Node
		local payload = fetch_row(index)
		if layout == "split" then
			mounted[index] = true
		end
		-- zgx can deliver a queued visibility change after recycling the row.
		local disposed = false
		local row_element: any = nil
		local function on_row_visible(on: boolean, element: Element)
			if not disposed then
				track_visible(index, on, element)
			end
		end
		local function on_header_visible(on: boolean, element: any?)
			if disposed or generation ~= view_generation then
				return
			end
			track_visible(index, on, element)
			if on and element ~= nil then
				row_element = element
				header_elements[index] = element
			elseif header_elements[index] == row_element then
				header_elements[index] = nil
			end
			header_tick:set(header_tick:peek() + 1)
		end
		ui.on_cleanup(function()
			disposed = true
			mounted[index] = nil
			if generation ~= view_generation then
				return
			end
			track_visible(index, false, nil)
			if row_element ~= nil and header_elements[index] == row_element then
				header_elements[index] = nil
				header_tick:set(header_tick:peek() + 1)
			end
		end)
		if not payload then
			return ui.div { w_full = true, min_h = "$reviu.font.line.code", on_visible = on_row_visible }
		end
		if payload.type == "file_header" then
			return header.view(payload, {
				compact = is_compact,
				comment_file = comment_file,
				comment_disabled = comment_disabled,
				dispatch = dispatch,
				on_visible = on_header_visible,
			})
		end
		local attach_top = index > 1 and sticky_set[index - 1] == true
		if payload.type == "line" or payload.type == "split_line" then
			local old, new
			if payload.type == "line" then
				old, new = payload.old_no, payload.new_no
			else
				old = if payload.left then payload.left.no else nil
				new = if payload.right then payload.right.no else nil
			end
			local line_ref = ui.ref()
			local node = rows.render(payload, {
				generation = generation,
				layout = layout,
				attach_top = attach_top,
				line_ref = line_ref,
				on_gutter = function(_row: number?, side: string, shift: boolean)
					Comments.gutter_click(index, side, shift)
				end,
				old_selected = Comments.selected_reader(index, "old", old),
				new_selected = Comments.selected_reader(index, "new", new),
			})
			if node then
				local inline = Comments.inline(read, drafts, index, old, new, layout, dispatch)
				Comments.place_composer(index, old, new, layout, line_ref, list_ref, scroll_offset)
				return ui.column { w_full = true, gap = 0, on_visible = on_row_visible, node, inline }
			end
		else
			local node = rows.render(payload, {
				generation = generation,
				layout = layout,
				attach_top = attach_top,
				on_visible = on_row_visible,
				on_expand = function()
					dispatch("expand_context", index)
				end,
			})
			if node then
				return node
			end
		end
		return ui.div { w_full = true, min_h = "$reviu.font.line.code", on_visible = on_row_visible }
	end

	local function row_text(index: number): string
		local payload = fetch_row(index)
		if not payload then
			return ""
		end
		return rv.row_text(payload)
	end

	local header_cases: { [CaseKey]: Node | (() -> Node) } = {}
	for _, row_index in sticky_rows do
		local index = row_index
		header_cases[`{version}:{index}`] = function(): Node
			local payload = fetch_row(index)
			if payload and payload.type == "file_header" then
				-- Follow the mounted header, not every line that passes under it.
				local file = payload.file
				ui.effect(function()
					if not tearing_down and generation == view_generation then
						on_file(file)
					end
				end)
				return header.view(payload, {
					compact = is_compact,
					dispatch = dispatch,
					comment_file = comment_file,
					comment_disabled = comment_disabled,
				})
			end
			return ui.div { w_full = true, min_h = "$reviu.size.bar" }
		end
	end

	local function sticky_key(): string
		local index = sticky_for_top(math.floor(top_row:get()))
		if index then
			return `{version}:{index}`
		end
		return "none"
	end

	local rows_ready = ui.computed(function(): boolean
		return count <= 0 or top_row:get() >= 1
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

	local scroll_request = ui.computed(function(): any
		local snapshot = read()
		if snapshot.version ~= version then
			return nil
		end
		return snapshot.scroll_to
	end)

	ui.effect(function()
		local request: any = scroll_request:get()
		if request == nil then
			return
		end
		restore_row = nil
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
		applied_scroll:set(id)
		if row < 1 or row > count then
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
			now:scroll_to_row(row, { align = "start" })
			if not sticky_set[row] and #sticky_rows > 0 then
				ui.after(0, function()
					if applied_scroll:peek() ~= id then
						return
					end
					if active_key:peek() == workspace_key then
						local next_offset = math.max(0, scroll_offset:peek() - HEADER_H)
						scroll_offset:set(next_offset)
						jump:set({
							key = workspace_key,
							version = version,
							row = row,
							offset = next_offset,
						})
					end
					dispatch("scroll_applied", id)
				end)
			else
				dispatch("scroll_applied", id)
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
		count = count,
		measured = true,
		-- Measure a fixed margin with the viewport. In a short window a
		-- flick can skip wrapped lines before spare-time work reaches them.
		ahead = 0,
		overscan = 36,
		height = LINE_ESTIMATE,
		offset = scroll_offset,
		on_wheel = function(): boolean?
			restore_row = nil
			return nil
		end,
		scrollbar = false,
		overscroll = "contain",
		scroll_padding = LIST_PADDING,
		row = build_row,
		row_text = row_text,
	}

	local overlay = ui.div {
		id = "diff-sticky",
		absolute = true,
		top = 0,
		left = 0,
		right = 0,
		h = HEADER_H,
		z = 5,
		selectable = false,
		overflow = "hidden",
		ui.div {
			w_full = true,
			y = function(): number
				return sticky_shift:get()
			end,
			ui.switch(sticky_key, header_cases, function(): Node
				return ui.div {}
			end),
		},
	}

	return ui.row {
		w_full = true,
		h_full = true,
		grow = 1,
		basis = 0,
		min_w = 0,
		min_h = 0,
		direction = "column",
		bg = "$reviu.surface",
		relative = true,
		selectable = true,
		on_press = if layout == "split" then function(e: PointerEvent)
			if not e.shift then
				anchor = column(e)
			end
			focus = column(e)
		end else nil,
		on_release = if layout == "split" then function(e: PointerEvent)
			focus = column(e)
		end else nil,
		on_copy = if layout == "split" then copy_column else nil,
		focusable = true,
		focus = { outline = 0 },
		on_key = on_key,
		on_resize = function()
			-- The measured list adjusts its offset after the resize callback
			-- when earlier rows rewrap, even if the top row stays the same.
			ui.after(0, function()
				if not tearing_down and generation == view_generation then
					measure_top(top_row:peek())
				end
			end)
		end,
		list,
		overlay,
	}
end

return {
	view = view,
}
