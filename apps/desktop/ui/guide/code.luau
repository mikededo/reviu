--!strict
-- Guide code blocks: a sunken surface with the path header, paired code rows,
-- added and removed washes, folded line comments and the in-place composer.

local Button = require("../ds/button")
local FileIcon = require("../code/file_icon")
local Hatch = require("../ds/hatch")
local Metrics = require("../ds/metrics")
local Rows = require("../code/rows")
require("../ds/theme")
local Comments = require("./comments")
local Prose = require("./prose")

type Dispatch = (string, any?) -> ()
type Across = Rows.Across

export type Props = {
	reference: any,
	read: () -> any,
	dispatch: Dispatch,
	open_file: (string) -> (),
	-- A folded excerpt already shows its label on the row that opens it.
	folded: boolean?,
}

local LINE_H = "$reviu.font.line.code"
local NUMBER_W = 44
local NUMBER_PAD = 8
-- Code text sits one point lower than its line box; numbers share its baseline.
local INK_Y = 1
local NUMBER_GAP = 8
local BLOCK_PAD_X = 14
local SPLIT_MIN = 760
-- Side by side only while a line this long, or the longest one shown, fits in each
-- half: two halves of wrapped code are harder to follow than one column.
local SPLIT_COLUMNS = 100
-- Past its longest line a block keeps this much, which the unwrapped rows also need.
local END_ROOM = 32

local SYNTAX_CACHE: { [string]: { any } } = {}

local function syntax_for(path: string, cells: { any }): { any }
	if #cells == 0 then
		return {}
	end
	local lines: { string } = {}
	for index, cell in cells do
		lines[index] = tostring(cell.text or "")
	end
	local first_number = tonumber(cells[1].number) or 1
	local cache_key = `{path}\0{first_number}\0{table.concat(lines, "\n")}`
	local cached = SYNTAX_CACHE[cache_key]
	if cached ~= nil then
		return cached
	end
	local ok, result = pcall(ui.call_sync, "guide.syntax", {
		path = path,
		lines = lines,
		start = first_number,
	})
	if not ok or type(result) ~= "table" then
		SYNTAX_CACHE[cache_key] = {}
		return {}
	end
	SYNTAX_CACHE[cache_key] = result
	return result
end

-- Excerpts often start deep inside a file. Dropping the indentation every line
-- shares leaves the width to the code.
local function dedented(rows: { any }): { any }
	local shared: number? = nil
	local function measure(cell: any)
		if type(cell) ~= "table" then
			return
		end
		local text = tostring(cell.text or "")
		local _, last = string.find(text, "^[ \t]*")
		if last == nil or last == #text then
			return
		end
		shared = math.min(shared or last, last)
	end
	for _, row in rows do
		if type(row) == "table" and row.type == "line" then
			measure(row.left)
			measure(row.right)
		end
	end
	if shared == nil or shared == 0 then
		return rows
	end
	local cut = shared + 1
	local function trimmed(cell: any): any
		if type(cell) ~= "table" then
			return nil
		end
		local source = tostring(cell.text or "")
		return { number = cell.number, kind = cell.kind, text = string.sub(source, cut), source = source }
	end
	local out: { any } = {}
	for index, row in rows do
		if type(row) == "table" and row.type == "line" then
			out[index] = { type = "line", left = trimmed(row.left), right = trimmed(row.right) }
		else
			out[index] = row
		end
	end
	return out
end

local function kind_paint(kind: string): (string?, string?, string)
	if kind == "added" then
		return "$reviu.add.bg", "$reviu.add.gut", "$reviu.add"
	elseif kind == "removed" then
		return "$reviu.del.bg", "$reviu.del.gut", "$reviu.del"
	end
	return nil, nil, "$text.disabled"
end

local function find_file(read: () -> any, path: string): number?
	local snapshot = read()
	local code = if type(snapshot) == "table" then snapshot.code else nil
	local tree = if type(code) == "table" and type(code.tree) == "table" then code.tree else {}
	for _, row in tree do
		if type(row) == "table" and row.dir ~= true and row.path == path and type(row.file) == "number" then
			return row.file
		end
	end
	return nil
end

local function open_file(read: () -> any, dispatch: Dispatch, path: string, file: number?)
	local index = if type(file) == "number" then file else find_file(read, path)
	if index == nil then
		return
	end
	dispatch("set_tab", "code")
	dispatch("click_file", { file = index, shift = false, toggle = false })
end

local function header(props: Props, reference: any, file_index: number?): Node
	local path = tostring(reference.path or "")
	local slash = string.find(path, "/[^/]*$")
	local dir = if slash then string.sub(path, 1, slash) else ""
	local name = if slash then string.sub(path, slash + 1) else path
	local label = if reference.saved == true
		then "Extracto guardado"
		elseif props.folded == true then ""
		else tostring(reference.label or "")
	local path_nodes: { Node } = {}
	if dir ~= "" then
		table.insert(path_nodes, ui.text {
			dir,
			literal = true,
			shrink = 3,
			min_w = 0,
			truncate = true,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$reviu.font.size.12",
			color = "$text.tertiary",
		})
	end
	table.insert(path_nodes, ui.text {
		name,
		literal = true,
		shrink = 1,
		min_w = 0,
		truncate = true,
		font = "$font.mono",
		weight = "$font.weight.light",
		text_size = "$reviu.font.size.12",
		color = "$text.primary",
	})
	local path_props: { [any]: any } = {
		relative = true,
		grow = 0,
		shrink = 10,
		min_w = 0,
		h = 30,
		px = 0,
		py = 0,
		gap = 0,
		items = "center",
		justify = "start",
		rounded = "$radius.sm",
		bg = "transparent",
		color = "$text.primary",
		cursor = if file_index ~= nil then "pointer" else "default",
		hover = if file_index ~= nil then { bg = "$hover" } else nil,
		focus = { outline = 2, outline_offset = -2, outline_color = "$focus.ring", border = 0 },
		label = `Abrir {path} en Cambios`,
		on_click = function()
			open_file(props.read, props.dispatch, path, file_index)
		end,
	}
	for _, child in path_nodes do
		table.insert(path_props, child)
	end
	local path_node: Node = if file_index ~= nil
		then Button(path_props)
		else ui.row(path_props)
	return ui.row {
		id = `guide-code-header-{Comments.key_string(reference.key)}`,
		w_full = true,
		h = 38,
		shrink = 0,
		items = "center",
		gap = NUMBER_GAP,
		px = BLOCK_PAD_X,
		FileIcon.view(path, 14),
		path_node,
		ui.text {
			label,
			literal = true,
			shrink = 1,
			min_w = 0,
			truncate = true,
			text_size = "$font.size.sm",
			line_height = "$font.line.sm",
			color = "$text.secondary",
		},
	}
end

local function number_width(reference: any): number
	return Metrics.number_width(NUMBER_W, reference.digits or 1, NUMBER_PAD)
end

local function number_button(props: Props, reference: any, side: string, cell: any): Node
	local _, gutter, ink = kind_paint(tostring(cell.kind or "context"))
	return Button {
		id = `guide-{Comments.line_slot(reference.key, side, cell.number)}`,
		w = function(): number return number_width(reference) end,
		h = LINE_H,
		shrink = 0,
		p = 0,
		gap = 0,
		items = "center",
		justify = "end",
		rounded = 0,
		bg = gutter or "transparent",
		color = ink,
		cursor = "pointer",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = { outline = 2, outline_offset = -2, outline_color = "$focus.ring", border = 0 },
		label = `Comentar línea {cell.number}`,
		on_click = function()
			Comments.open_line(props.read, reference.key, side, cell.number, tostring(reference.path or ""), tostring(cell.source or cell.text or ""))
		end,
		ui.text {
			tostring(cell.number),
			literal = true,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$reviu.font.size.12",
			line_height = LINE_H,
			y = INK_Y,
			pr = NUMBER_PAD,
			tabular = true,
			align = "right",
			selectable = false,
		},
	}
end

local function cell_row(props: Props, reference: any, side: string, cell: any, spans: any, across: Across?): Node
	local row_bg = kind_paint(tostring(cell.kind or "context"))
	return ui.row {
		w_full = true,
		min_h = LINE_H,
		items = "start",
		gap = NUMBER_GAP,
		bg = row_bg,
		number_button(props, reference, side, cell),
		Rows.render_code(tostring(cell.text or ""), spans, 0, across),
	}
end

local function split_side(props: Props, reference: any, side: string, cell: any, spans: any, across: Across?): Node
	if cell == nil then
		return ui.row(Hatch.fill {
			grow = 1,
			shrink = 1,
			basis = 0,
			min_w = 0,
			min_h = LINE_H,
		})
	end
	local row_bg = kind_paint(tostring(cell.kind or "context"))
	return ui.row {
		grow = 1,
		shrink = 1,
		basis = 0,
		min_w = 0,
		min_h = LINE_H,
		items = "start",
		gap = NUMBER_GAP,
		bg = row_bg,
		number_button(props, reference, side, cell),
		Rows.render_code(tostring(cell.text or ""), spans, 0, across),
	}
end

local function gap_row(): Node
	return ui.row {
		w_full = true,
		h = 24,
		shrink = 0,
		items = "center",
		pl = BLOCK_PAD_X,
		ui.text {
			"···",
			literal = true,
			text_size = "$font.size.sm",
			color = "$text.tertiary",
		},
	}
end

local function cell_area(
	props: Props,
	reference: any,
	side: string,
	number: number,
	drafts: any
): Node
	local slot = Comments.line_slot(reference.key, side, number)
	local cell_drafts = ui.computed(function(): { any }
		local out: { any } = {}
		for _, draft in drafts:get() do
			if draft.side == side and draft.start == number then
				table.insert(out, draft)
			end
		end
		return out
	end)
	local function wet(): boolean
		return #cell_drafts:get() > 0 or Comments.is_active(props.read, slot)
	end
	return ui.show(wet, function(): Node
		return ui.column {
			w_full = true,
			gap = "$space.2",
			pt = "$space.2",
			pb = "$space.2",
			pl = BLOCK_PAD_X,
			pr = BLOCK_PAD_X,
			ui.show(function(): boolean
				return #cell_drafts:get() > 0
			end, function(): Node
				return Comments.list(props.read, props.dispatch, cell_drafts, slot, 0)
			end),
			ui.show(function(): boolean
				return Comments.is_active(props.read, slot)
			end, function(): Node
				return Comments.composer(props.read, props.dispatch, slot)
			end),
		}
	end)
end

local function row_area(props: Props, reference: any, cells: { any }, drafts: any): Node
	local parts: { Node } = {}
	for _, entry in cells do
		table.insert(parts, cell_area(props, reference, entry.side, entry.number, drafts))
	end
	local props_table: { [any]: any } = {
		w_full = true,
		gap = 0,
	}
	for _, part in parts do
		table.insert(props_table, part)
	end
	return ui.column(props_table)
end

local function collect_spans(path: string, rows: { any }, pick: (any) -> any): { [number]: any }
	local cells: { any } = {}
	local indices: { number } = {}
	for index, row in rows do
		if type(row) == "table" and row.type == "line" then
			local cell = pick(row)
			if type(cell) == "table" then
				table.insert(cells, cell)
				table.insert(indices, index)
			end
		end
	end
	local spans = syntax_for(path, cells)
	local out: { [number]: any } = {}
	for position, index in indices do
		out[index] = spans[position]
	end
	return out
end

local Block = ui.component(function(props: Props): Node
	local reference = props.reference
	local rows: { any } =
		if type(reference) == "table" and type(reference.rows) == "table" then dedented(reference.rows) else {}
	local path = tostring(reference.path or "")
	local has_left = false
	local has_right = false
	for _, row in rows do
		if type(row) == "table" and row.type == "line" then
			if type(row.left) == "table" then
				has_left = true
			end
			if type(row.right) == "table" then
				has_right = true
			end
		end
	end
	local left_spans = collect_spans(path, rows, function(row: any): any
		return row.left
	end)
	local right_spans = collect_spans(path, rows, function(row: any): any
		return row.right
	end)
	local drafts = ui.computed(function(): { any }
		return Comments.line_drafts(props.read, reference)
	end)
	local available = ui.use_state(0)
	local file_index = find_file(props.read, path)

	local columns = 0
	for _, row in rows do
		if type(row) == "table" and row.type == "line" then
			for _, cell in { row.left or false, row.right or false } do
				if type(cell) == "table" then
					columns = math.max(columns, Rows.columns_of(tostring(cell.text or "")))
				end
			end
		end
	end
	local shared: Across = { offset = ui.use_state(0), columns = columns }
	local across: Across? = nil

	local function cell_slot(side: string, cell: any): any
		return { side = side, number = cell.number }
	end

	local function split_body(): Node
		local children: { Node } = {}
		table.insert(children, ui.row {
			w_full = true,
			shrink = 0,
			items = "start",
			gap = 0,
			ui.column {
				grow = 1,
				basis = 0,
				min_w = 0,
				pl = function(): number return number_width(reference) + NUMBER_GAP end,
				pb = "$space.3",
				ui.text { "Antes", text_size = "$font.size.sm", weight = "$font.weight.semibold", color = "$text.secondary" },
			},
			ui.column {
				grow = 1,
				basis = 0,
				min_w = 0,
				pl = function(): number return number_width(reference) + NUMBER_GAP end,
				pb = "$space.3",
				ui.text { "Ahora", text_size = "$font.size.sm", weight = "$font.weight.semibold", color = "$text.secondary" },
			},
		})
		for index, row in rows do
			if type(row) == "table" then
				if row.type == "gap" then
					table.insert(children, gap_row())
				elseif row.type == "line" then
					local left = row.left
					local right = row.right
					table.insert(children, ui.row {
						w_full = true,
						items = "stretch",
						gap = 0,
						split_side(props, reference, "old", left, left_spans[index], across),
						split_side(props, reference, "new", right, right_spans[index], across),
					})
					local cells: { any } = {}
					if type(left) == "table" then
						table.insert(cells, cell_slot("old", left))
					end
					if type(right) == "table" then
						table.insert(cells, cell_slot("new", right))
					end
					if #cells > 0 then
						table.insert(children, row_area(props, reference, cells, drafts))
					end
				end
			end
		end
		local props_table: { [any]: any } = { w_full = true, gap = 0 }
		for _, child in children do
			table.insert(props_table, child)
		end
		return ui.column(props_table)
	end

	local function unified_body(): Node
		local children: { Node } = {}
		-- A run of changed lines reads as what was there and then what replaces it.
		local added: { Node } = {}
		local function flush()
			for _, node in added do
				table.insert(children, node)
			end
			table.clear(added)
		end
		for index, row in rows do
			if type(row) == "table" then
				if row.type == "gap" then
					flush()
					table.insert(children, gap_row())
				elseif row.type == "line" then
					local left = row.left
					local right = row.right
					if type(left) == "table" and type(right) == "table" and left.kind == "context" and right.kind == "context" then
						flush()
						table.insert(children, cell_row(props, reference, "new", right, right_spans[index], across))
						table.insert(children, row_area(props, reference, { cell_slot("old", left), cell_slot("new", right) }, drafts))
					else
						if type(left) == "table" then
							table.insert(children, cell_row(props, reference, "old", left, left_spans[index], across))
							table.insert(children, row_area(props, reference, { cell_slot("old", left) }, drafts))
						end
						if type(right) == "table" then
							table.insert(added, cell_row(props, reference, "new", right, right_spans[index], across))
							table.insert(added, row_area(props, reference, { cell_slot("new", right) }, drafts))
						end
					end
				end
			end
		end
		flush()
		local props_table: { [any]: any } = { w_full = true, gap = 0 }
		for _, child in children do
			table.insert(props_table, child)
		end
		return ui.column(props_table)
	end

	local function single_body(): Node
		local children: { Node } = {}
		for index, row in rows do
			if type(row) == "table" then
				if row.type == "gap" then
					table.insert(children, gap_row())
				elseif row.type == "line" then
					local cell = if type(row.right) == "table" then row.right else row.left
					local side = if type(row.right) == "table" then "new" else "old"
					local spans = if side == "new" then right_spans[index] else left_spans[index]
					if type(cell) == "table" then
						table.insert(children, cell_row(props, reference, side, cell, spans, across))
						table.insert(children, row_area(props, reference, { cell_slot(side, cell) }, drafts))
					end
				end
			end
		end
		local props_table: { [any]: any } = { w_full = true, gap = 0 }
		for _, child in children do
			table.insert(props_table, child)
		end
		return ui.column(props_table)
	end

	local function split_min(): number
		local pad = (ui.theme.get("space.6") :: number?) or 16
		local half = NUMBER_W + NUMBER_GAP + math.min(columns, SPLIT_COLUMNS) * Rows.char_w() + pad
		return math.max(SPLIT_MIN, math.ceil(half * 2))
	end
	local function mode(): string
		if has_left and has_right then
			return if available:get() >= split_min() then "split" else "unified"
		end
		return "single"
	end

	local function needed(): number
		local sides = if mode() == "split" then 2 else 1
		local side = NUMBER_W + NUMBER_GAP + math.ceil(columns * Rows.char_w()) + END_ROOM
		return math.max(Prose.MEASURE_W, sides * side)
	end

	local bodies: { [string]: () -> Node } = { split = split_body, unified = unified_body, single = single_body }
	local function wrap(): boolean
		local snapshot = props.read()
		local code = if type(snapshot) == "table" then snapshot.code else nil
		return type(code) ~= "table" or code.wrap ~= false
	end
	local body = ui.presence(function(): string
		return `{mode()}|{if wrap() then "wrap" else "across"}`
	end, function(key: string): Node
		local parts = string.split(key, "|")
		across = if parts[2] == "across" then shared else nil
		return bodies[parts[1]]()
	end)
	return ui.column {
		w_full = true,
		shrink = 0,
		items = "start",
		on_resize = function(size: Size)
			local next_width = math.floor(size.w + 0.5)
			if next_width ~= available:peek() then
				available:set(next_width)
			end
		end,
		ui.column {
			id = `guide-code-{Comments.key_string(reference.key)}`,
			w_full = true,
			max_w = needed,
			shrink = 0,
			items = "stretch",
			gap = 0,
			bg = "$surface.sunken",
			rounded = ui.raw(8, "code inset radius"),
			overflow = "hidden",
			header(props, reference, file_index),
			body,
		},
	}
end)

return {
	view = function(props: Props): Node
		return Block(props)
	end,
	open_file = open_file,
}
