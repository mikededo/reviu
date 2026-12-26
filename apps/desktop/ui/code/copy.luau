--!strict
local Row = require("./row_view")

type Source = (number) -> (string?, string?, string?)

-- The code of the current match carries its own id (rows.luau), which hides
-- the id of its line.
local function is_leaf(found: (string | false)?, leaf: string?): boolean
	if not found or found == leaf then
		return found == leaf
	end
	local line = string.gsub(found, "^find%-code%-unified%-", "code-line-")
	return string.gsub(line, "^find%-code%-", "split-") == leaf
end

local function first_cut(request: SelectionCopy, leaf: string?, mounted: boolean): string
	if mounted and not is_leaf(request.leaves[1], leaf) then
		return ""
	end
	if not mounted and string.find(string.sub(request.html, 1, 80), "<p><br>", 1, true) then
		-- A parked, empty first cut can be absent from the plain text.
		return ""
	end
	return string.match(request.text, "^([^\t\n]*)") or ""
end

local function last_cut(request: SelectionCopy, leaf: string?, mounted: boolean): string
	return if mounted and not is_leaf(request.leaves[#request.leaves], leaf)
		then "" else string.match(request.text, "([^\t\n]*)$") or ""
end

-- zgx separates the selected code cells with tabs and list rows with newlines.
-- It remembers the cuts at both ends even if it recycles those rows. Only the
-- first and last cells can be partial; take the middle directly from source.
local function copy_rows(
	request: SelectionCopy,
	first: number,
	last: number,
	wrap: boolean,
	column: boolean,
	source: Source,
	mounted: (number) -> boolean
): ClipboardContent?
	local lines: { string } = {}
	local indented = false
	for index = first, last do
		local text, leaf, source_indent = source(index)
		if text ~= nil then
			local indent, code = Row.code_parts(text, wrap)
			indent = if wrap then source_indent or indent else ""
			local selected = code
			local from_start = true
			if first == last then
				if indent == "" or (#request.leaves ~= 1 or not is_leaf(request.leaves[1], leaf)) then
					return nil
				end
				local offset: any = ui.call_sync("selection.same_leaf_start")
				if type(offset) ~= "number" or offset ~= 0 then
					return nil
				end
				selected = request.text
			elseif index == first then
				selected = first_cut(request, leaf, mounted(index))
				from_start = #selected == #code
			elseif index == last then
				selected = last_cut(request, leaf, mounted(index))
			end
			indented = indented or indent ~= ""
			table.insert(lines, (if from_start and selected ~= "" then indent else "") .. selected)
		end
	end
	return if #lines > 0 and (indented or column) then { text = table.concat(lines, "\n") } else nil
end

-- A drag between columns selects the intervening cells in reading order.
-- Keep native copy if none needs its source indentation restored.
local function copy_split(
	request: SelectionCopy,
	first: number,
	last: number,
	first_side: string?,
	last_side: string?,
	source: (number) -> Row.RowView?,
	mounted: (number) -> boolean
): ClipboardContent?
	local lines: { string } = {}
	local changed = false
	for index = first, last do
		local row = source(index)
		if row and row.type == "split_line" then
			local cells: { string } = {}
			local function add(side: string, cell: Row.SideLine?)
				if not cell or (index == first and first_side == "right" and side == "left")
					or (index == last and last_side == "left" and side == "right")
				then
					return
				end
				local indent, code = Row.code_parts(cell.text, true)
				indent = cell.source_indent or indent
				local leaf = `split-{side}-{index}`
				local selected = code
				if index == first and first_side == side then
					selected = first_cut(request, leaf, mounted(index))
					if #selected < #code then
						indent = ""
					end
				elseif index == last and last_side == side then
					selected = last_cut(request, leaf, mounted(index))
				end
				if selected ~= "" then
					changed = changed or indent ~= ""
					table.insert(cells, indent .. selected)
				end
			end
			add("left", row.left)
			add("right", row.right)
			if #cells > 0 then
				table.insert(lines, table.concat(cells, "\t"))
			end
		end
	end
	return if changed then { text = table.concat(lines, "\n") } else nil
end

return { rows = copy_rows, split = copy_split }
