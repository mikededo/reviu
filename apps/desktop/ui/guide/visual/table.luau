--!strict
-- A table of cases or values, on the surface the other figures share: as wide as
-- what it holds, with a hairline under each row.

local Common = require("./common")
local Prose = require("../prose")

type Column = { title: string, tone: string? }
type Visual = { type: string, columns: { Column }, rows: { { string } } }
type Props = { visual: Visual, width: () -> number }

type Geo = {
	slots: { number },
	outer: number,
}

local COLUMN_GAP = 24
local ROW_PAD_Y = 9
local SURFACE_PAD_Y = "$space.3"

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
		return table.clone(natural)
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

local function text_width(text: string, m: Common.Metrics, size: number, weight: number, line: number): number
	local segments = Prose.segments(text)
	if #segments == 0 then
		return math.ceil(Common.measure(text, size, m.sans, weight, line).w)
	end
	local widest = 0
	local width = 0
	for _, segment in segments do
		local font = if segment.code then Prose.code_family() else m.sans
		local set = if segment.code
			then m.weight_light
			else if segment.strong then m.weight_semibold else weight
		for index, piece in string.split(segment.text, "\n") do
			if index > 1 then
				widest = math.max(widest, width)
				width = 0
			end
			width += Common.measure(piece, size, font, set, line).w
		end
	end
	return math.ceil(math.max(widest, width))
end

local function layout(visual: Visual, parent_w: number): Geo
	local m = Common.metrics()
	local W = math.max(1, parent_w)
	local columns = visual.columns
	local n = #columns
	local available = math.max(1, W - Common.INSET_W - COLUMN_GAP * math.max(0, n - 1))
	local natural: { number } = {}
	for j = 1, n do
		local column = columns[j]
		local widest = text_width(column.title, m, m.size12, m.weight_semibold, m.line12)
		for _, row in visual.rows do
			local text = row[j]
			if text ~= nil and text ~= "" then
				widest = math.max(widest, text_width(text, m, m.size14, m.weight_regular, m.line14))
			end
		end
		natural[j] = math.max(1, widest)
	end
	local widths = fit_columns(natural, available)
	local slots: { number } = {}
	local outer = Common.INSET_W
	for j = 1, n do
		slots[j] = widths[j] + if j < n then COLUMN_GAP else 0
		outer += slots[j]
	end
	return { slots = slots, outer = math.min(W, outer) }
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

	local function row(cells: { Node }): Node
		return ui.row {
			w_full = true,
			px = Common.INSET_PAD,
			py = ROW_PAD_Y,
			gap = 0,
			items = "start",
			shrink = 0,
			table.unpack(cells),
		}
	end

	local header_cells: { Node } = {}
	for j = 1, #props.visual.columns do
		table.insert(header_cells, cell(props.visual.columns[j].title, j, true))
	end
	local children: { Node } = { row(header_cells) }
	for _, values in props.visual.rows do
		local cells: { Node } = {}
		for j = 1, #props.visual.columns do
			local text = values[j]
			table.insert(cells, cell(if text then text else "", j, false))
		end
		table.insert(children, ui.div { h = 1, w_full = true, shrink = 0, bg = "$border" })
		table.insert(children, row(cells))
	end
	return ui.column {
		w = function(): number
			return geo:get().outer
		end,
		py = SURFACE_PAD_Y,
		bg = "$surface.sunken",
		rounded = Common.INSET_RADIUS,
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
