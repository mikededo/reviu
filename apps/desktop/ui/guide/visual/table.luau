--!strict
-- A table of cases or values: a measured grid with no rules.

local Common = require("./common")
local Prose = require("../prose")

type Column = { title: string, tone: string? }
type Visual = { type: string, columns: { Column }, rows: { { string } } }
type Props = { visual: Visual, width: () -> number }

type Geo = {
	slots: { number },
}

local COLUMN_GAP = 24
local ROW_PAD_Y = 7

local function fit_columns(natural: { number }, available: number): { number }
	local n = #natural
	local widths: { number } = {}
	if n == 0 then
		return widths
	end
	local sum = 0
	for j = 1, n do
		sum += natural[j]
	end
	if sum <= available then
		local extra = available - sum
		for j = 1, n do
			local share = if sum > 0 then natural[j] / sum else 1 / n
			widths[j] = natural[j] + extra * share
		end
		return widths
	end
	local floor = math.min(available / n, 48)
	local active: { boolean } = {}
	local active_count = n
	for j = 1, n do
		active[j] = true
	end
	local remaining = available
	while active_count > 0 do
		local active_sum = 0
		for j = 1, n do
			if active[j] then
				active_sum += natural[j]
			end
		end
		local scale = if active_sum > 0 then remaining / active_sum else 0
		local fixed_any = false
		local next_active: { boolean } = {}
		local next_remaining = remaining
		local next_count = active_count
		for j = 1, n do
			if active[j] then
				local want = if active_sum > 0 then natural[j] * scale else remaining / active_count
				if want <= floor and active_count > 1 then
					widths[j] = floor
					next_remaining -= floor
					next_count -= 1
					fixed_any = true
				else
					next_active[j] = true
				end
			end
		end
		if not fixed_any then
			for j = 1, n do
				if active[j] then
					widths[j] = if active_sum > 0 then natural[j] * scale else remaining / active_count
				end
			end
			break
		end
		active = next_active
		remaining = next_remaining
		active_count = next_count
		if active_count == 1 then
			for j = 1, n do
				if active[j] then
					widths[j] = math.max(1, remaining)
				end
			end
			break
		end
	end
	return widths
end

local function layout(visual: Visual, parent_w: number): Geo
	local m = Common.metrics()
	local W = math.max(1, parent_w)
	local columns = visual.columns
	local n = #columns
	local available = math.max(1, W - COLUMN_GAP * math.max(0, n - 1))
	local natural: { number } = {}
	for j = 1, n do
		local column = columns[j]
		local widest = Common.measure(column.title, m.size12, m.sans, m.weight_semibold, 17).w
		for _, row in visual.rows do
			local text = row[j]
			if text ~= nil and text ~= "" then
				local w = Common.measure(text, m.size14, m.sans, m.weight_regular, m.line14).w
				widest = math.max(widest, w)
			end
		end
		natural[j] = math.max(1, widest)
	end
	local widths = fit_columns(natural, available)
	local slots: { number } = {}
	for j = 1, n do
		slots[j] = widths[j] + if j < n then COLUMN_GAP else 0
	end
	return { slots = slots }
end

local Table = ui.component(function(props: Props): Node
	local geo = ui.computed(function(): Geo
		return layout(props.visual, props.width())
	end)

	local function cell_text(text: string, column_index: number, header: boolean): Node
		local column = props.visual.columns[column_index]
		local color = if header
			then "$text.secondary"
			else if Common.tone_ink(column.tone) ~= nil then Common.tone_ink(column.tone) else "$text.primary"
		local props_text: { [any]: any } = {
			literal = true,
			w = function(): number
				return geo:get().slots[column_index]
			end,
			pr = if column_index < #props.visual.columns then COLUMN_GAP else 0,
			shrink = 0,
			wrap = true,
			align = "start",
			text_size = if header then "$reviu.font.size.12" else "$font.size.lg",
			weight = if header then "$font.weight.semibold" else "$font.weight.regular",
			line_height = if header then Common.LINE_12 else "$font.line.xl",
			color = color,
		}
		return Prose.spans(text, props_text)
	end

	local function cell(text: string, column_index: number, header: boolean): Node
		local pr = if column_index < #props.visual.columns then COLUMN_GAP else 0
		if text == "" then
			return ui.div {
				w = function(): number
					return geo:get().slots[column_index]
				end,
				pr = pr,
				shrink = 0,
			}
		end
		return cell_text(text, column_index, header)
	end

	local children: { Node } = {}
	local header_cells: { Node } = {}
	for j = 1, #props.visual.columns do
		table.insert(header_cells, cell(props.visual.columns[j].title, j, true))
	end
	table.insert(children, ui.row {
		w_full = true,
		pt = ROW_PAD_Y,
		pb = ROW_PAD_Y,
		gap = 0,
		items = "start",
		shrink = 0,
		table.unpack(header_cells),
	})
	for _, row in props.visual.rows do
		local cells: { Node } = {}
		for j = 1, #props.visual.columns do
			local text = row[j]
			table.insert(cells, cell(if text then text else "", j, false))
		end
		table.insert(children, ui.row {
			w_full = true,
			pt = ROW_PAD_Y,
			pb = ROW_PAD_Y,
			gap = 0,
			items = "start",
			shrink = 0,
			table.unpack(cells),
		})
	end
	return ui.column {
		w_full = true,
		gap = 0,
		items = "stretch",
		shrink = 0,
		table.unpack(children),
	}
end)

return {
	view = function(visual: Visual, width: () -> number): Node
		return Table { visual = visual, width = width }
	end,
}
