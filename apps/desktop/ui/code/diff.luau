--!strict
-- Continuous virtualized diff: a measured ui.list over every row of the diff,
-- with a sticky file header overlay tracking the top visible row.

local _theme = require("../ds/theme")
local header = require("./header")
local rows = require("./rows")
local rv = require("./row_view")

type Layout = "split" | "unified"
type Dispatch = (string, any) -> ()

export type ScrollTo = {
	id: number,
	row: number,
}

export type Model = {
	workspace: string,
	layout: Layout,
	count: number,
	sticky: { number },
	version: number,
	scroll_to: ScrollTo?,
}

local HEADER_H = 39
local LINE_ESTIMATE = 19

-- View state survives tab switches, workspace switches and model rebuilds.
local scroll_offset = ui.state("diff.scroll", 0)
local row_by_workspace = ui.state("diff.row_by_workspace", {} :: { [string]: number })
local active_workspace = ui.state("diff.active_workspace", "")
local top_row = ui.state("diff.top_row", 0)
local applied_scroll = ui.state("diff.applied_scroll", 0)
local jump = ui.state(
	"diff.jump",
	{ workspace = "", version = 0, row = 0, offset = -1 } :: {
		workspace: string,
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

local function sticky_index_of(rows_sorted: { number }, row: number): number?
	local lo, hi = 1, #rows_sorted
	while lo <= hi do
		local mid = (lo + hi) // 2
		if rows_sorted[mid] == row then
			return mid
		elseif rows_sorted[mid] < row then
			lo = mid + 1
		else
			hi = mid - 1
		end
	end
	return nil
end

local function view(read: () -> Model, dispatch: Dispatch): Node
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

	local workspace = model.workspace
	local saved_row: number? = row_by_workspace:peek()[workspace]
	local restore_row: number? = if model.scroll_to == nil and saved_row ~= nil and saved_row > 1
		then math.floor(saved_row)
		else nil
	local restore_pending = restore_row ~= nil
	local restoring = restore_pending
	local tearing_down = false

	local visible: { [number]: boolean } = {}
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
			top_row:set(current)
		end
		if not restoring and not tearing_down and current >= 1 and current <= count then
			if row_by_workspace:peek()[workspace] ~= current then
				row_by_workspace:set_key(workspace, current)
			end
		end
	end

	local function track_visible(index: number, on: boolean)
		if generation ~= view_generation then
			return
		end
		if on then
			visible[index] = true
		else
			visible[index] = nil
		end
		recompute_top()
	end

	ui.effect(function()
		active_workspace:set(workspace)
		scroll_offset:set(0)
		top_row:set(0)
		jump:set({ workspace = "", version = 0, row = 0, offset = -1 })
		ui.on_cleanup(function()
			tearing_down = true
		end)
	end)

	local function current_row(): number?
		if count <= 0 then
			return nil
		end
		local pending = jump:peek()
		if
			pending.workspace == model.workspace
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
		local ordinal = sticky_index_of(sticky_rows, index)
		if not ordinal then
			return nil
		end
		return ordinal - 1
	end

	local function on_key(e: KeyEvent): boolean
		if e.editing then
			return false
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

	local list_ref = ui.ref()

	local function build_row(index: number): Node
		local payload = fetch_row(index)
		local function on_visible(on: boolean)
			track_visible(index, on)
		end
		ui.on_cleanup(function()
			if generation ~= view_generation then
				return
			end
			visible[index] = nil
			recompute_top()
		end)
		if not payload then
			return ui.div { w_full = true, min_h = "$reviu.font.line.code", on_visible = on_visible }
		end
		if payload.type == "file_header" then
			return header.view(payload, {
				layout = layout,
				dispatch = dispatch,
				on_visible = on_visible,
			})
		end
		local attach_top = index > 1 and sticky_set[index - 1] == true
		local node = rows.render(payload, {
			layout = layout,
			attach_top = attach_top,
			on_visible = on_visible,
		})
		if node then
			return node
		end
		return ui.div { w_full = true, min_h = "$reviu.font.line.code", on_visible = on_visible }
	end

	local function list_row(key: string): Node
		local index = tonumber(string.match(key, ":(%d+)$") or "") or 0
		return build_row(index)
	end

	local function row_text(index: number): string
		local payload = fetch_row(index)
		if not payload then
			return ""
		end
		return rv.row_text(payload)
	end

	local header_cases: { [string]: () -> Node } = {}
	for _, row_index in sticky_rows do
		local index = row_index
		header_cases[`{version}:{index}`] = function(): Node
			local payload = fetch_row(index)
			if payload and payload.type == "file_header" then
				return header.view(payload, { layout = layout, dispatch = dispatch })
			end
			return ui.div { w_full = true, min_h = "$reviu.size.bar" }
		end
	end

	local function sticky_key(): string
		local top = top_row:get()
		if top < 1 then
			top = 1
		end
		local index = sticky_before(sticky_rows, top)
		if index then
			return `{version}:{index}`
		end
		return "none"
	end

	local rows_ready = ui.computed(function(): boolean
		return count <= 0 or top_row:get() >= 1
	end)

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
		local ws = model.workspace
		ui.after(0, function()
			if applied_scroll:peek() ~= id then
				return
			end
			local now = list_ref:peek()
			if not now or active_workspace:peek() ~= ws then
				dispatch("scroll_applied", id)
				return
			end
			now:scroll_to_row(row, { align = "start" })
			if not sticky_set[row] and #sticky_rows > 0 then
				ui.after(0, function()
					if applied_scroll:peek() ~= id then
						return
					end
					if active_workspace:peek() == ws then
						local next_offset = math.max(0, scroll_offset:peek() - HEADER_H)
						scroll_offset:set(next_offset)
						jump:set({ workspace = ws, version = version, row = row, offset = next_offset })
					end
					dispatch("scroll_applied", id)
				end)
			else
				dispatch("scroll_applied", id)
			end
		end)
	end)

	ui.effect(function()
		if not restore_pending then
			return
		end
		if scroll_request:get() ~= nil then
			restore_pending = false
			restoring = false
			return
		end
		if not rows_ready:get() then
			return
		end
		if not list_ref:get() then
			return
		end
		restore_pending = false
		local row = restore_row or 0
		if row < 1 or row > count then
			restoring = false
			return
		end
		ui.after(0, function()
			if active_workspace:peek() ~= workspace then
				restoring = false
				return
			end
			local now = list_ref:peek()
			if not now then
				restoring = false
				return
			end
			now:scroll_to_row(row, { align = "start" })
			ui.after(0, function()
				restoring = false
			end)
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
		height = LINE_ESTIMATE,
		offset = scroll_offset,
		scrollbar = true,
		overscroll = "contain",
		scroll_padding = { top = HEADER_H },
		key = function(index: number): string
			return `{version}:{index}`
		end,
		row = list_row,
		row_text = row_text,
	}

	local overlay = ui.div {
		id = "diff-sticky",
		absolute = true,
		top = 0,
		left = 0,
		right = 0,
		z = 5,
		selectable = false,
		ui.switch(sticky_key, header_cases, function(): Node
			return ui.div {}
		end),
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
		focusable = true,
		focus = { outline = 2, outline_offset = -2, outline_color = "$focus.ring" },
		on_key = on_key,
		list,
		overlay,
	}
end

return {
	view = view,
}
