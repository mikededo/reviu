--!strict
-- Database tables and their relations: source tables on the left, targets
-- on the right, and a wrapped layering when the graph is not two levels.

local Common = require("./common")

type Column = { name: string, note: string?, state: string? }
type DbTable = { name: string, state: string?, columns: { Column } }
type Relation = {
	from_table: string,
	from_column: string,
	to_table: string,
	label: string?,
}
type Visual = { type: string, tables: { DbTable }, relations: { Relation } }
type Props = { visual: Visual, width: () -> number }

type TableGeo = {
	x: number,
	y: number,
	w: number,
	h: number,
	header_h: number,
}
type EdgeGeo = {
	sx: number,
	sy: number,
	tx: number,
	ty: number,
	c1x: number,
	c1y: number,
	c2x: number,
	c2y: number,
}
type LabelGeo = { text: string, x: number, y: number, w: number, h: number }
type Geo = {
	H: number,
	tables: { TableGeo },
	edges: { EdgeGeo },
	labels: { LabelGeo },
}

local TABLE_PAD_X = 12
local HEADER_PAD_Y = 8
local HEADER_MIN = 36
local ROW_H = 24
local BOTTOM_PAD = 8
local TABLE_GAP = 24
local GRID_GAP = 24
-- The line that stays visible on each side of a label.
local LABEL_LINE = 14
local TABLE_RADIUS = Common.INSET_RADIUS

local function ref_height(ref: Ref?, fallback: number): number
	if ref == nil then
		return fallback
	end
	local h = ref.height
	if h ~= nil and h > 0 then
		return h :: number
	end
	return fallback
end

local function table_natural(item: DbTable, m: Common.Metrics): number
	local label = Common.state_label(item.state)
	local header = Common.measure(
		item.name,
		m.size13,
		m.mono,
		m.weight_light,
		m.line13
	).w
	if label ~= nil then
		header += 8
			+ Common.measure(label, m.size12, m.sans, m.weight_regular, m.line12).w
	end
	local natural = header + 2 * TABLE_PAD_X
	for _, column in item.columns do
		local row = Common.measure(
			column.name,
			m.size12,
			m.mono,
			m.weight_light,
			m.line12
		).w
		if column.note ~= nil and column.note ~= "" then
			row += 8
				+ Common.measure(
					column.note :: string,
					m.size12,
					m.sans,
					m.weight_regular,
					m.line12
				).w
		end
		natural = math.max(natural, row + 2 * TABLE_PAD_X)
	end
	return math.max(1, natural)
end

type TableSize = { w: number, h: number, header_h: number }

local function table_size(item: DbTable, tw: number, m: Common.Metrics): TableSize
	local inner_w = math.max(1, tw - 2 * TABLE_PAD_X)
	local label = Common.state_label(item.state)
	local label_w = 0
	local label_h = 0
	if label ~= nil then
		local measured = Common.measure(
			label,
			m.size12,
			m.sans,
			m.weight_regular,
			m.line12
		)
		label_w = measured.w
		label_h = measured.h
	end
	local name_w = math.max(1, inner_w - if label ~= nil then label_w + 8 else 0)
	local name_m = Common.measure(
		item.name,
		m.size13,
		m.mono,
		m.weight_light,
		m.line13,
		name_w
	)
	local header_h = math.max(HEADER_MIN, math.max(name_m.h, label_h) + 2 * HEADER_PAD_Y)
	return {
		w = tw,
		h = header_h + #item.columns * ROW_H + BOTTOM_PAD,
		header_h = header_h,
	}
end

local function grid_layout(
	visual: Visual,
	W: number,
	m: Common.Metrics,
	table_refs: { Ref }
): Geo
	local tables = visual.tables
	local n = #tables
	local cols = math.max(1, math.min(3, math.floor((W + GRID_GAP) / 240)))
	local col_w = math.max(1, (W - GRID_GAP * math.max(0, cols - 1)) / cols)
	local geos: { TableGeo } = {}
	for index, item in tables do
		local size = table_size(item, col_w, m)
		geos[index] = {
			x = 0,
			y = 0,
			w = col_w,
			h = ref_height(table_refs[index], size.h),
			header_h = size.header_h,
		}
	end
	local row_y = 0
	local index = 1
	while index <= n do
		local count = math.min(cols, n - index + 1)
		local row_max = 0
		for k = 1, count do
			row_max = math.max(row_max, geos[index + k - 1].h)
		end
		for k = 1, count do
			local item = geos[index + k - 1]
			item.x = (k - 1) * (col_w + GRID_GAP)
			item.y = row_y + (row_max - item.h) / 2
		end
		row_y += row_max + if index + count <= n then GRID_GAP else 0
		index += count
	end
	return {
		H = math.max(1, row_y),
		tables = geos,
		edges = {},
		labels = {},
	}
end

type RawEdge = {
	from: number,
	to: number,
	from_column: string,
	label: string?,
}
type LabelSpec = { text: string, x: number, pref: number, w: number, h: number }

local function column_row(table_item: DbTable, column_name: string): number
	for index, column in table_item.columns do
		if column.name == column_name then
			return index
		end
	end
	return 1
end

local function relational_layout(
	visual: Visual,
	W: number,
	m: Common.Metrics,
	table_refs: { Ref },
	header_refs: { Ref },
	label_refs: { Ref }
): Geo
	local tables = visual.tables
	local n = #tables
	local by_name: { [string]: number } = {}
	for index, item in tables do
		by_name[item.name] = index
	end
	local edges_raw: { RawEdge } = {}
	local has_out: { boolean } = {}
	local has_in: { boolean } = {}
	local adjacency: { { number } } = {}
	for index = 1, n do
		has_out[index] = false
		has_in[index] = false
		adjacency[index] = {}
	end
	for _, relation in visual.relations do
		local from = by_name[relation.from_table]
		local to = by_name[relation.to_table]
		if from ~= nil and to ~= nil then
			has_out[from] = true
			has_in[to] = true
			table.insert(edges_raw, {
				from = from,
				to = to,
				from_column = relation.from_column,
				label = relation.label,
			})
			table.insert(adjacency[from], to)
			table.insert(adjacency[to], from)
		end
	end

	local complex = false
	for index = 1, n do
		if has_out[index] and has_in[index] then
			complex = true
		end
	end

	local col_of: { number } = {}
	if not complex then
		for index = 1, n do
			col_of[index] = if has_out[index] then 1 else 2
		end
	else
		local side: { number? } = {}
		for start = 1, n do
			if side[start] == nil then
				side[start] = 1
				local queue: { number } = { start }
				local head = 1
				while head <= #queue do
					local current = queue[head]
					head += 1
					local current_side = side[current] :: number
					for _, neighbor in adjacency[current] do
						if side[neighbor] == nil then
							side[neighbor] = if current_side == 1 then 2 else 1
							table.insert(queue, neighbor)
						end
					end
				end
			end
		end
		for index = 1, n do
			col_of[index] = side[index] :: number
		end
	end

	local left: { number } = {}
	local right: { number } = {}
	for index = 1, n do
		if col_of[index] == 1 then
			table.insert(left, index)
		else
			table.insert(right, index)
		end
	end

	-- Targets follow the order of the columns that point at them, so relations
	-- do not cross when they need not.
	local arrival: { number } = {}
	for index = 1, n do
		arrival[index] = math.huge
	end
	for _, edge in edges_raw do
		if col_of[edge.from] == 1 and col_of[edge.to] == 2 then
			local row = column_row(tables[edge.from], edge.from_column)
			arrival[edge.to] = math.min(arrival[edge.to], edge.from * 1000 + row)
		end
	end
	table.sort(right, function(a, b)
		if arrival[a] == arrival[b] then
			return a < b
		end
		return arrival[a] < arrival[b]
	end)

	local gap = math.min(144, math.max(48, W * 0.16))
	for _, edge in edges_raw do
		if edge.label ~= nil and edge.label ~= "" then
			local wanted = Common.label_width(edge.label, m) + 2 * LABEL_LINE
			gap = math.max(gap, math.min(wanted, 144, W * 0.25))
		end
	end
	if W - gap < 120 then
		gap = math.max(32, W - 120)
	end
	local usable = math.max(1, W - gap)
	local nat_left = 0
	for _, index in left do
		nat_left = math.max(nat_left, table_natural(tables[index], m))
	end
	local nat_right = 0
	for _, index in right do
		nat_right = math.max(nat_right, table_natural(tables[index], m))
	end
	local left_w = 0
	local right_w = 0
	if #left > 0 and #right > 0 then
		local total = nat_left + nat_right
		local ratio = if total > 0
			then Common.clamp(nat_left / total, 0.4, 0.65)
			else 0.5
		left_w = usable * ratio
		right_w = usable - left_w
	elseif #left > 0 then
		left_w = usable
	elseif #right > 0 then
		right_w = usable
	end
	local right_x = if #left > 0 then left_w + gap else 0

	local sizes: { TableSize } = {}
	local table_h: { number } = {}
	local header_h: { number } = {}
	for index = 1, n do
		local tw = if col_of[index] == 1 then left_w else right_w
		local size = table_size(tables[index], math.max(1, tw), m)
		sizes[index] = size
		table_h[index] = ref_height(table_refs[index], size.h)
		header_h[index] = ref_height(header_refs[index], size.header_h)
	end
	local left_stack = 0
	for i, index in left do
		left_stack += table_h[index] + if i < #left then TABLE_GAP else 0
	end
	local right_stack = 0
	for i, index in right do
		right_stack += table_h[index] + if i < #right then TABLE_GAP else 0
	end
	local base_h = math.max(left_stack, right_stack, 1)

	local label_max_w = math.max(24, gap - 8)

	local function position(H: number): (Geo, number)
		local label_counter = 0
		local table_geos: { TableGeo } = {}
		for index = 1, n do
			local size = sizes[index]
			local x = if col_of[index] == 1 then 0 else right_x
			table_geos[index] = {
				x = x,
				y = 0,
				w = size.w,
				h = table_h[index],
				header_h = header_h[index],
			}
		end
		local y = (H - left_stack) / 2
		for _, index in left do
			table_geos[index].y = y
			y += table_geos[index].h + TABLE_GAP
		end
		y = (H - right_stack) / 2
		for _, index in right do
			table_geos[index].y = y
			y += table_geos[index].h + TABLE_GAP
		end

		local edge_geos: { EdgeGeo } = {}
		local label_specs: { LabelSpec } = {}
		for _, edge in edges_raw do
			local source = table_geos[edge.from]
			local target = table_geos[edge.to]
			local row_index = column_row(tables[edge.from], edge.from_column)
			local sy = source.y + header_h[edge.from] + (row_index - 1) * ROW_H + ROW_H / 2
			local ty = target.y + header_h[edge.to] / 2
			local from_right = col_of[edge.from] == 2
			local to_right = col_of[edge.to] == 2
			local sx = 0
			local tx = 0
			local c1x = 0
			local c2x = 0
			if from_right ~= to_right then
				if from_right then
					sx = right_x
					tx = left_w
				else
					sx = left_w
					tx = right_x
				end
				local span = tx - sx
				c1x = sx + span * 0.45
				c2x = tx - span * 0.45
			elseif not from_right then
				sx = left_w
				tx = left_w
				c1x = left_w + gap * 0.65
				c2x = c1x
			else
				sx = right_x
				tx = right_x
				c1x = right_x - gap * 0.65
				c2x = c1x
			end
			local curve: EdgeGeo = {
				sx = sx,
				sy = sy,
				tx = tx,
				ty = ty,
				c1x = c1x,
				c1y = sy,
				c2x = c2x,
				c2y = ty,
			}
			table.insert(edge_geos, curve)
			local label = edge.label
			if label ~= nil and label ~= "" then
				label_counter += 1
				local label_h = ref_height(label_refs[label_counter], Common.LINE_12)
				local w = math.min(label_max_w, Common.label_width(label, m))
				local middle_x, middle_y = Common.curve_middle(curve)
				table.insert(label_specs, {
					text = label,
					x = middle_x - w / 2,
					pref = middle_y - label_h / 2,
					w = w,
					h = label_h,
				})
			end
		end
		local order: { number } = {}
		for index = 1, #label_specs do
			order[index] = index
		end
		table.sort(order, function(a, b)
			return label_specs[a].pref < label_specs[b].pref
		end)
		local placements: { { y: number } } = {}
		local cursor = 0
		local max_bottom = 0
		for _, label_index in order do
			local spec = label_specs[label_index]
			local label_y = math.max(0, spec.pref, cursor)
			placements[label_index] = { y = label_y }
			cursor = label_y + spec.h + 4
			max_bottom = math.max(max_bottom, label_y + spec.h)
		end
		local labels: { LabelGeo } = {}
		for index, spec in label_specs do
			table.insert(labels, {
				text = spec.text,
				x = spec.x,
				y = placements[index].y,
				w = spec.w,
				h = spec.h,
			})
		end
		return {
			H = H,
			tables = table_geos,
			edges = edge_geos,
			labels = labels,
		}, max_bottom
	end

	local H = base_h
	local result, max_bottom = position(H)
	for _ = 1, 4 do
		if max_bottom <= H + 0.01 then
			break
		end
		local next_h = 2 * max_bottom - H
		if next_h <= H then
			next_h = max_bottom
		end
		H = next_h
		result, max_bottom = position(H)
	end
	result.H = math.max(1, H)
	return result
end

local function layout(
	visual: Visual,
	parent_w: number,
	m: Common.Metrics,
	table_refs: { Ref },
	header_refs: { Ref },
	label_refs: { Ref }
): Geo
	local W = math.max(1, parent_w - 40)
	if #visual.relations == 0 then
		return grid_layout(visual, W, m, table_refs)
	end
	return relational_layout(visual, W, m, table_refs, header_refs, label_refs)
end

local Tables = ui.component(function(props: Props): Node
	local table_refs: { Ref } = {}
	local header_refs: { Ref } = {}
	for index in props.visual.tables do
		table_refs[index] = ui.ref()
		header_refs[index] = ui.ref()
	end
	local label_refs: { Ref } = {}
	for _, relation in props.visual.relations do
		if relation.label ~= nil and relation.label ~= "" then
			table.insert(label_refs, ui.ref())
		end
	end
	local geo = ui.computed(function(): Geo
		return layout(
			props.visual,
			props.width(),
			Common.metrics(),
			table_refs,
			header_refs,
			label_refs
		)
	end)

	local function draw_edges(c: Canvas)
		local g = geo:get()
		for _, edge in g.edges do
			c:stroke(
				ui.path():move(edge.sx, edge.sy):cubic(
					edge.c1x,
					edge.c1y,
					edge.c2x,
					edge.c2y,
					edge.tx,
					edge.ty
				),
				"$text.tertiary",
				1.2,
				{ cap = "round", join = "round" }
			)
			local dx = edge.tx - edge.c2x
			local dy = edge.ty - edge.c2y
			local length = math.sqrt(dx * dx + dy * dy)
			if length > 0.001 then
				local ux = dx / length
				local uy = dy / length
				local back_x = -ux
				local back_y = -uy
				local side_x = -uy
				local side_y = ux
				local arm = 6
				local half = 3.2
				c:line(
					edge.tx,
					edge.ty,
					edge.tx + back_x * arm + side_x * half,
					edge.ty + back_y * arm + side_y * half,
					"$text.tertiary",
					1.2,
					{ cap = "round" }
				)
				c:line(
					edge.tx,
					edge.ty,
					edge.tx + back_x * arm - side_x * half,
					edge.ty + back_y * arm - side_y * half,
					"$text.tertiary",
					1.2,
					{ cap = "round" }
				)
			end
		end
	end

	local function table_node(index: number, item: DbTable): Node
		local box_children: { Node } = {}
		local header_children: { Node } = {}
		local state_ink = Common.state_ink(item.state)
		table.insert(header_children, ui.text {
			item.name,
			literal = true,
			wrap = true,
			grow = 1,
			shrink = 1,
			min_w = 0,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			color = state_ink or "$text.primary",
		})
		local label = Common.state_label(item.state)
		if label ~= nil then
			table.insert(header_children, ui.text {
				label,
				literal = true,
				shrink = 0,
				font = "$font.sans",
				weight = "$font.weight.regular",
				text_size = "$reviu.font.size.12",
				line_height = Common.LINE_12,
				color = state_ink or "$text.secondary",
			})
		end
		local header_props: { [any]: any } = {
			ref = header_refs[index],
			py = HEADER_PAD_Y,
			min_h = HEADER_MIN,
			gap = 8,
			items = "center",
			justify = "between",
			shrink = 0,
		}
		for _, child in header_children do
			table.insert(header_props, child)
		end
		table.insert(box_children, ui.row(header_props))
		for _, column in item.columns do
			local row_children: { Node } = {}
			local column_ink = Common.state_ink(column.state) or "$text.primary"
			table.insert(row_children, ui.text {
				column.name,
				literal = true,
				wrap = false,
				truncate = true,
				grow = 1,
				shrink = 1,
				min_w = 0,
				font = "$font.mono",
				weight = "$font.weight.light",
				text_size = "$reviu.font.size.12",
				line_height = Common.LINE_12,
				color = column_ink,
			})
			if column.note ~= nil and column.note ~= "" then
				table.insert(row_children, ui.text {
					column.note :: string,
					literal = true,
					wrap = false,
					truncate = true,
					shrink = 1,
					min_w = 0,
					align = "right",
					font = "$font.sans",
					weight = "$font.weight.regular",
					text_size = "$reviu.font.size.12",
					line_height = Common.LINE_12,
					color = "$text.tertiary",
				})
			end
			local row_props: { [any]: any } = {
				h = ROW_H,
				gap = 8,
				items = "center",
				justify = "between",
				shrink = 0,
			}
			for _, child in row_children do
				table.insert(row_props, child)
			end
			table.insert(box_children, ui.row(row_props))
		end
		table.insert(box_children, ui.div { h = BOTTOM_PAD, shrink = 0 })
		local box_props: { [any]: any } = {
			ref = table_refs[index],
			absolute = true,
			left = function(): number
				return geo:get().tables[index].x
			end,
			top = function(): number
				return geo:get().tables[index].y
			end,
			w = function(): number
				return geo:get().tables[index].w
			end,
			px = TABLE_PAD_X,
			py = 0,
			gap = 0,
			items = "stretch",
			shrink = 0,
			bg = "$surface.base",
			rounded = TABLE_RADIUS,
		}
		for _, child in box_children do
			table.insert(box_props, child)
		end
		return ui.column(box_props)
	end

	local children: { Node } = {}
	if #props.visual.relations > 0 then
		table.insert(children, ui.canvas {
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			pointer_events = "none",
			draw = function(c: Canvas, _w: number, _h: number)
				draw_edges(c)
			end,
		})
	end
	for index, item in props.visual.tables do
		table.insert(children, table_node(index, item))
	end
	local label_index = 0
	for _, relation in props.visual.relations do
		if relation.label ~= nil and relation.label ~= "" then
			label_index += 1
			local li = label_index
			table.insert(children, ui.text {
				relation.label :: string,
				ref = label_refs[li],
				literal = true,
				absolute = true,
				left = function(): number
					return geo:get().labels[li].x
				end,
				top = function(): number
					return geo:get().labels[li].y
				end,
				w = function(): number
					return geo:get().labels[li].w
				end,
				wrap = true,
				align = "center",
				bg = "$surface.sunken",
				font = "$font.sans",
				text_size = "$reviu.font.size.12",
				weight = "$font.weight.regular",
				line_height = Common.LINE_12,
				color = "$text.secondary",
			})
		end
	end
	return ui.column {
		w_full = true,
		p = Common.INSET_PAD,
		bg = "$surface.sunken",
		rounded = Common.INSET_RADIUS,
		gap = 0,
		shrink = 0,
		ui.div {
			w_full = true,
			relative = true,
			shrink = 0,
			h = function(): number
				return geo:get().H
			end,
			table.unpack(children),
		},
	}
end)

return {
	view = function(visual: Visual, width: () -> number): Node
		return Tables { visual = visual, width = width }
	end,
}
