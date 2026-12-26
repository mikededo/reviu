--!strict
-- Archivos left column: every file of the checkout, its tree and flat search.

local Metrics = require("../ds/metrics")
local Width = require("../ds/width")
local Hover = require("../ds/hover")
local Action = require("../ds/action")
local Empty = require("../ds/empty")
local Resize = require("../ds/resize")
local CodeTree = require("../code/tree")
local CodePane = require("../code/pane")
local Shortcuts = require("../shortcuts")

export type Dispatch = (kind: string, value: unknown) -> ()

local EMPTY: any = {
	key = "",
	state = "loading",
	error = nil,
	filter = "",
	count = 0,
	rows = {},
	tabs = {},
	file = nil,
}

local LOADING_DELAY = 250
local ICON = CodeTree.ICON
local CHEVRON = CodeTree.CHEVRON

local focus_request = ui.state("files.focus_request", 0)
local seen_focus_request = ui.state("files.focus_seen", 0)

local function snapshot_of(read: () -> any): any
	local snapshot = read()
	return if type(snapshot) == "table" then snapshot else EMPTY
end

local function trimmed(text: any): string
	if type(text) ~= "string" then
		return ""
	end
	return string.match(text, "^%s*(.-)%s*$") or text
end

local function rows_of(snapshot: any): { any }
	local rows = snapshot.rows
	return if type(rows) == "table" then rows else {}
end

local function measure_sans(text: string): number
	local size = ui.theme.get("reviu.font.size.12") :: number
	local family = ui.theme.get("font.sans") :: string
	local weight = ui.theme.get("font.weight.regular") :: number
	return ui.measure_text(text, { size = size, font = family, weight = weight }).w
end

local function char_count(text: string): number
	return utf8.len(text) or #text
end

local function prefix_chars(text: string, count: number): string
	if count <= 0 then
		return ""
	end
	local byte = utf8.offset(text, count + 1)
	if not byte then
		return text
	end
	return string.sub(text, 1, byte - 1)
end

local function suffix_chars(text: string, count: number): string
	if count <= 0 then
		return ""
	end
	local total = char_count(text)
	if count >= total then
		return text
	end
	local byte = utf8.offset(text, total - count + 1)
	if not byte then
		return text
	end
	return string.sub(text, byte)
end

local function truncate_end(text: string, max_width: number): string
	if text == "" or max_width <= 0 then
		return ""
	end
	if measure_sans(text) <= max_width then
		return text
	end
	local lo, hi = 0, char_count(text)
	while lo < hi do
		local mid = (lo + hi + 1) // 2
		if measure_sans(prefix_chars(text, mid) .. "…") <= max_width then
			lo = mid
		else
			hi = mid - 1
		end
	end
	return prefix_chars(text, lo) .. "…"
end

local function truncate_start(text: string, max_width: number): string
	if text == "" or max_width <= 0 then
		return ""
	end
	if measure_sans(text) <= max_width then
		return text
	end
	local total = char_count(text)
	local lo, hi = 0, total
	while lo < hi do
		local mid = (lo + hi + 1) // 2
		if measure_sans("…" .. suffix_chars(text, mid)) <= max_width then
			lo = mid
		else
			hi = mid - 1
		end
	end
	return "…" .. suffix_chars(text, lo)
end

local function flat_labels(row: any): (string, string)
	local name = tostring(row.name or "")
	local folder = tostring(row.folder or "")
	local icon_start = Metrics.block() + CHEVRON + Metrics.icon_gap()
	local available = math.max(0, Width.files() - 1 - icon_start - 6 - ICON - 12)
	if folder == "" then
		return truncate_end(name, available), ""
	end
	local name_width = measure_sans(name)
	if name_width > available then
		return truncate_end(name, available), ""
	end
	local folder_width = available - name_width
	if folder_width < measure_sans("…") then
		return name, ""
	end
	return name, truncate_start(folder, folder_width)
end

local function loading_skeleton(): Node
	local rows = CodePane.tree_skeleton_rows()
	return ui.column {
		id = "files-loading-tree",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		ui.row {
			id = "files-loading-search",
			w_full = true,
			shrink = 0,
			h = "$reviu.size.bar",
			px = "$reviu.size.contentInset",
			items = "center",
			border_sides = { 0, 0, 1, 0 },
			border_color = "$reviu.line",
			CodePane.skeleton_bar(112, 6),
		},
		ui.column {
			w_full = true,
			grow = 1,
			min_h = 0,
			gap = 0,
			overflow = "hidden",
			rows,
		},
	}
end

local function error_actions(dispatch: Dispatch): Node
	return Action {
		tone = "raised",
		id = "files-list-retry",
		text = "Reintentar",
		on_click = function()
			dispatch("reload")
		end,
	}
end

local function listing_error(read: () -> any, dispatch: Dispatch): Node
	local message = ""
	local snapshot = snapshot_of(read)
	if type(snapshot.error) == "string" then
		message = snapshot.error
	end
	return ui.column {
		id = "files-list-error",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "start",
		gap = "$space.4",
		px = "$reviu.size.contentInset",
		pt = "$reviu.space.9",
		Empty { icon = "warning" },
		ui.text {
			"No se pudieron listar los archivos",
			heading = 2,
			text_size = "$font.size.xl",
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
		ui.show(message ~= "", ui.text {
			message,
			literal = true,
			wrap = true,
			max_w = 320,
			text_size = "$font.size.md",
			color = "$text.secondary",
		}),
		error_actions(dispatch),
	}
end

local Tree = ui.component(function(props: { read: () -> any, dispatch: Dispatch, leading: (() -> Node)? }): Node
	local read = props.read
	local dispatch = props.dispatch
	local list_ref = ui.ref()
	local filter_ref = ui.ref()
	local row_refs: { [string]: any } = {}
	local focused_path = ui.use_state(nil :: string?)
	local cursor = ui.use_state("")
	local search_index = ui.use_state(1)
	local hovered = ui.use_state(false)
	local loading_shown = ui.use_state(false)

	local rows = ui.computed(function(): { any }
		return rows_of(snapshot_of(read))
	end)

	local heights = CodeTree.row_heights(rows)

	local state = ui.computed(function(): string
		local value: any = snapshot_of(read).state
		return if type(value) == "string" then value else "loading"
	end)

	local flat = ui.computed(function(): boolean
		return trimmed(snapshot_of(read).filter) ~= ""
	end)

	local active_path = ui.computed(function(): string?
		local snapshot = snapshot_of(read)
		local tabs = snapshot.tabs
		if type(tabs) == "table" then
			for _, tab in tabs do
				if type(tab) == "table" and tab.active == true then
					return tostring(tab.path or "")
				end
			end
		end
		return nil
	end)

	local signature = ui.computed(function(): string
		local snapshot = snapshot_of(read)
		local list = rows:get()
		local first = if list[1] then tostring(list[1].path or "") else ""
		local last = if list[#list] then tostring(list[#list].path or "") else ""
		return `{tostring(snapshot.filter or "")}|{#list}|{first}|{last}`
	end)

	local last_signature = ""
	ui.effect(function()
		local next = signature:get()
		if next ~= last_signature then
			last_signature = next
			search_index:set(1)
		end
	end)

	local highlight_index = ui.computed(function(): number
		local list = rows:get()
		if #list == 0 then
			return 0
		end
		return math.clamp(search_index:get(), 1, #list)
	end)

	local highlighted_path = ui.computed(function(): string?
		local at = highlight_index:get()
		if at < 1 then
			return nil
		end
		local list = rows:get()
		local row = list[at]
		return if row then tostring(row.path or "") else nil
	end)

	ui.effect(function()
		local current = state:get()
		if current ~= "loading" then
			loading_shown:set(false)
			return
		end
		local cancel = ui.after(LOADING_DELAY, function()
			if state:peek() == "loading" then
				loading_shown:set(true)
			end
		end)
		ui.on_cleanup(cancel)
	end)

	local active_index = ui.computed(function(): number?
		local target = active_path:get()
		if target == nil then
			return nil
		end
		for index, row in rows:get() do
			if not row.dir and tostring(row.path or "") == target then
				return index
			end
		end
		return nil
	end)

	ui.effect(function()
		local index = active_index:get()
		if index == nil or flat:get() or focused_path:get() ~= nil then
			return
		end
		if list_ref:get() == nil then
			return
		end
		ui.after(0, function()
			local list = list_ref:peek()
			if list and not flat:peek() and focused_path:peek() == nil and active_index:peek() == index then
				list:scroll_to_row(index, { align = "nearest" })
			end
		end)
	end)

	local function apply_focus(token: number, tries: number)
		ui.after(0, function()
			local field = filter_ref:peek()
			if field then
				seen_focus_request:set(token)
				field:focus()
				if token > 0 and field.select_all then
					field:select_all()
				end
			elseif tries < 8 then
				apply_focus(token, tries + 1)
			end
		end)
	end

	ui.effect(function()
		local token = focus_request:get()
		if token == seen_focus_request:peek() then
			return
		end
		if state:get() ~= "ready" then
			return
		end
		apply_focus(token, 0)
	end)

	local function move_highlight(delta: number)
		local list = rows:peek()
		local count = #list
		if count == 0 then
			return
		end
		local at = highlight_index:peek()
		if at < 1 then
			at = 1
		end
		local next = math.clamp(at + delta, 1, count)
		search_index:set(next)
		local list_el = list_ref:peek()
		if list_el then
			list_el:scroll_to_row(next, { align = "nearest" })
		end
	end


	local function move_tree(delta: number)
		local list = rows:peek()
		local count = #list
		if count == 0 then
			return
		end
		local current_path = cursor:peek()
		local at = 0
		for index, row in list do
			if tostring(row.path or "") == current_path then
				at = index
				break
			end
		end
		if at == 0 then
			local focused = focused_path:peek()
			for index, row in list do
				if tostring(row.path or "") == focused then
					at = index
					break
				end
			end
		end
		if at == 0 then
			CodeTree.focus_index(rows, cursor, list_ref, row_refs, if delta > 0 then 1 else count)
			return
		end
		CodeTree.focus_index(rows, cursor, list_ref, row_refs, at + delta)
	end


	local function open_highlighted(): boolean
		local path = highlighted_path:peek()
		if path == nil or path == "" then
			return false
		end
		dispatch("files_open", path)
		return true
	end

	local function on_search_key(e: any): boolean?
		if e.key == "ArrowDown" then
			if flat:peek() then
				move_highlight(1)
			else
				CodeTree.focus_index(rows, cursor, list_ref, row_refs, 1)
			end
			return true
		elseif e.key == "ArrowUp" then
			if flat:peek() then
				move_highlight(-1)
			else
				local count = #rows:peek()
				if count > 0 then
					CodeTree.focus_index(rows, cursor, list_ref, row_refs, count)
				end
			end
			return true
		elseif e.key == "Enter" then
			if flat:peek() then
				return open_highlighted()
			end
			return false
		elseif e.key == "Escape" then
			local filter = snapshot_of(read).filter
			if type(filter) == "string" and filter ~= "" then
				dispatch("files_filter", "")
			else
				local field = filter_ref:peek()
				if field then
					field:blur()
				end
			end
			return true
		end
		return false
	end

	local function perform(action: string): boolean
		if action == "focus_file_search" then
			local field = filter_ref:peek()
			if not field then
				return false
			end
			field:focus()
		else
			local delta = if action == "next_tree_item" then 1 else -1
			if flat:peek() then
				move_highlight(delta)
			else
				move_tree(delta)
			end
		end
		return true
	end

	Shortcuts.listen("file_tree", perform)

	local function on_tree_key(e: KeyEvent): boolean?
		if e.editing then
			return nil
		end
		local key = e.key
		local action = Shortcuts.resolve("file_tree", e)
		if action then
			return perform(action)
		elseif e.cmd and not e.shift and not e.alt and key == "f" then
			return perform("focus_file_search")
		end
		if e.cmd or e.ctrl or e.meta or e.alt or e.shift then
			return nil
		end
		if key == "ArrowDown" then
			return perform("next_tree_item")
		elseif key == "ArrowUp" then
			return perform("prev_tree_item")
		elseif key == "Home" then
			if flat:peek() then
				move_highlight(-999999)
			else
				CodeTree.focus_index(rows, cursor, list_ref, row_refs, 1)
			end
			return true
		elseif key == "End" then
			local count = #rows:peek()
			if count > 0 then
				if flat:peek() then
					move_highlight(count)
				else
					CodeTree.focus_index(rows, cursor, list_ref, row_refs, count)
				end
			end
			return true
		elseif key == "ArrowRight" then
			return CodeTree.toggle_dir(rows:peek(), focused_path:peek() or cursor:peek(), dispatch, "files_toggle_dir", true)
		elseif key == "ArrowLeft" then
			return CodeTree.toggle_dir(rows:peek(), focused_path:peek() or cursor:peek(), dispatch, "files_toggle_dir", false)
		elseif key == "Enter" then
			local target = if flat:peek() then highlighted_path:peek() else nil
			local row = CodeTree.focused_row(rows:peek(), target or focused_path:peek() or cursor:peek())
			if row == nil then
				return false
			end
			if row.dir then
				dispatch("files_toggle_dir", row.path)
			else
				dispatch("files_open", row.path)
			end
			return true
		elseif key == "Escape" then
			local filter = snapshot_of(read).filter
			if type(filter) == "string" and filter ~= "" then
				dispatch("files_filter", "")
				return true
			end
		end
		return nil
	end

	local function build_row(item: any, index: State<number>, row_state: State<any>): Node
		local path = tostring(item.path or "")
		local focus_ref = ui.ref()
		row_refs[path] = focus_ref
		local function on_focus()
			cursor:set(path)
			focused_path:set(path)
		end
		local function on_blur()
			if focused_path:peek() == path then
				focused_path:set(nil)
			end
		end
		ui.on_cleanup(on_blur)
		local function selected(): boolean
			local row = row_state:get()
			if row.dir then
				return false
			end
			if flat:get() then
				return highlighted_path:get() == path
			end
			return active_path:get() == path
		end
		local background, on_hover = Hover.row(selected)
		if item.dir then
			return CodeTree.dir_row(row_state, focus_ref, background, on_hover, on_focus, on_blur, function()
				dispatch("files_toggle_dir", path)
			end)
		end

		return CodeTree.file_row({
			row = row_state,
			ref = focus_ref,
			background = background,
			on_hover = on_hover,
			on_focus = on_focus,
			on_blur = on_blur,
			selected = selected,
			cursor = "pointer",
			on_click = function()
				dispatch("files_open", path)
			end,
			children = {
			CodeTree.file_icon(row_state),
			ui.row {
				grow = 1,
				shrink = 1,
				basis = 0,
				min_w = 0,
				items = "center",
				gap = "$space.3",
				ui.text {
					function(): string
						if flat:get() then
							local name = flat_labels(row_state:get())
							return name
						end
						return tostring(row_state:get().name or "")
					end,
					literal = true,
					shrink = 1,
					min_w = 0,
					truncate = true,
					text_size = "$reviu.font.size.12",
					color = "$text.primary",
				},
				ui.show(function(): boolean
					if not flat:get() then
						return false
					end
					return tostring(row_state:get().folder or "") ~= ""
				end, ui.text {
					function(): string
						local _, folder = flat_labels(row_state:get())
						return folder
					end,
					literal = true,
					shrink = 1,
					min_w = 0,
					truncate = true,
					text_size = "$reviu.font.size.12",
					color = "$text.tertiary",
				}),
			},
			},
		})
	end

	local leading = props.leading

	return ui.column {
		id = "files-tree",
		relative = true,
		w = Width.files,
		shrink = 0,
		h_full = true,
		min_h = 0,
		bg = "$background",
		color = "$text.primary",
		font = "$font.sans",
		border_sides = { 0, 1, 0, 0 },
		border_color = function(): string
			return if hovered:get() or Width.files_resizing() then "$border.strong" else "$border"
		end,
		role = "tree",
		label = function(): string
			local key: any = snapshot_of(read).key
			return if type(key) == "string" then key else ""
		end,
		on_key = on_tree_key,
		ui.show(leading ~= nil, function(): Node
			return (leading :: () -> Node)()
		end),
		ui.switch(function(): string
			local current = state:get()
			if current == "failed" then
				return "failed"
			end
			if current == "ready" then
				return "ready"
			end
			return if loading_shown:get() then "loading" else "idle"
		end, {
			idle = function(): Node
				return ui.div { w_full = true, grow = 1, basis = 0, min_h = 0 }
			end,
			loading = function(): Node
				return loading_skeleton()
			end,
			failed = function(): Node
				return listing_error(read, dispatch)
			end,
			ready = function(): Node
				return ui.column {
					w_full = true,
					grow = 1,
					basis = 0,
					min_h = 0,
					ui.column {
						w_full = true,
						shrink = 0,
						relative = true,
						CodeTree.search_field({
							id = "files-search",
							input_ref = filter_ref,
							value = function(): string
								local filter: any = snapshot_of(read).filter
								return if type(filter) == "string" then filter else ""
							end,
							on_change = function(text: string)
								dispatch("files_filter", text)
							end,
							label = "Filtrar archivos",
							placeholder = "Filtrar archivos…",
							on_key = on_search_key,
						}),
					},
					ui.div {
						w_full = true,
						grow = 1,
						min_h = 0,
						relative = true,
						CodeTree.tree_list({
							list_ref = list_ref,
							id = "files-list",
							heights = heights,
							rows = rows,
							row = build_row,
						}),
						ui.show(function(): boolean
							return #rows:get() == 0
						end, ui.column {
							absolute = true,
							left = 0,
							right = 0,
							top = 0,
							pt = "$space.5",
							items = "start",
							gap = "$space.4",
							px = "$reviu.size.contentInset",
							ui.show(function(): boolean
								return flat:get()
							end, ui.column {
								id = "files-no-results",
								items = "start",
								gap = "$space.4",
								Empty { icon = "search" },
								ui.text {
									id = "files-no-results-label",
									"Sin resultados",
									text_size = "$font.size.md",
									color = "$text.secondary",
								},
							}, ui.text {
								id = "files-empty-tree",
								"Sin archivos",
								text_size = "$font.size.md",
								color = "$text.secondary",
							}),
						}),
					},
				}
			end,
		}),
		Resize {
			id = "files-resize",
			label = "Ancho de archivos",
			side = "right",
			width = Width.files,
			min = Width.files_min,
			max = Width.files_max,
			focus = { outline = 2, outline_color = "$focus.ring", outline_offset = -2 },
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
			on_live = Width.set_files_live,
			on_commit = function(width: number)
				dispatch("set_files_width", Width.commit_files(width))
			end,
			on_reset = function()
				dispatch("set_files_width", Width.reset_files())
			end,
		},
	}
end)

local M = {}

function M.view(read: () -> any, dispatch: Dispatch, leading: (() -> Node)?): Node
	return Tree { read = read, dispatch = dispatch, leading = leading }
end

M.request_focus = function()
	focus_request:set(focus_request:peek() + 1)
end

return M
