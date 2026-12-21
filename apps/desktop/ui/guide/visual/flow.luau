--!strict
-- Layered flow diagrams: boxes in columns (or rows when narrow), with
-- connectors drawn from the boxes' measured heights.

local Common = require("./common")

type NodeData = {
	id: string,
	text: string,
	detail: string?,
	tone: string?,
	question: boolean?,
}
type EdgeData = { from: string, to: string, label: string? }
type Graph = { label: string?, nodes: { NodeData }, edges: { EdgeData }, layers: { { number } }? }
type Visual = { type: string, graphs: { Graph } }
type Props = { visual: Visual, width: () -> number }

type NodeGeo = { x: number, y: number, w: number, h: number }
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
type GraphGeo = {
	h: number,
	nodes: { NodeGeo },
	edges: { EdgeGeo },
	labels: { LabelGeo },
}

local NODE_MIN_H = 44
local NODE_PAD_X = 12
local NODE_PAD_Y = 10
local NODE_GAP = 12
local DETAIL_GAP = 2
local LAYER_GAP = 48
local LABEL_GAP = 4
local LABELLED_GAP_MAX = 136
-- The line that stays visible on each side of a label.
local LABEL_LINE = 14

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

local function resolve_layers(graph: Graph, nodes: { NodeData }): { { number } }
	local layers = graph.layers
	if type(layers) == "table" and #layers > 0 then
		local out: { { number } } = {}
		local seen: { [number]: boolean } = {}
		for _, raw_layer in layers do
			local row: { number } = {}
			for _, raw_index in raw_layer do
				-- The published model carries zero-based node indices.
				local index = math.floor((raw_index :: number) + 1)
				if index >= 1 and index <= #nodes and not seen[index] then
					seen[index] = true
					table.insert(row, index)
				end
			end
			if #row > 0 then
				table.insert(out, row)
			end
		end
		if #out > 0 then
			return out
		end
	end

	local n = #nodes
	local index_of: { [string]: number } = {}
	for i, node in nodes do
		index_of[node.id] = i
	end
	local outgoing: { { number } } = {}
	local indegree: { number } = {}
	for i = 1, n do
		outgoing[i] = {}
		indegree[i] = 0
	end
	for _, edge in graph.edges do
		local from = index_of[edge.from]
		local to = index_of[edge.to]
		if from ~= nil and to ~= nil and from ~= to then
			table.insert(outgoing[from], to)
			indegree[to] += 1
		end
	end
	local level: { number } = {}
	for i = 1, n do
		level[i] = 0
	end
	local queue: { number } = {}
	for i = 1, n do
		if indegree[i] == 0 then
			table.insert(queue, i)
		end
	end
	local head = 1
	local processed = 0
	while head <= #queue do
		local from = queue[head]
		head += 1
		processed += 1
		for _, to in outgoing[from] do
			level[to] = math.max(level[to], level[from] + 1)
			indegree[to] -= 1
			if indegree[to] == 0 then
				table.insert(queue, to)
			end
		end
	end
	if processed ~= n then
		local all: { number } = {}
		for i = 1, n do
			table.insert(all, i)
		end
		return { all }
	end
	local depth = 1
	for i = 1, n do
		depth = math.max(depth, level[i] + 1)
	end
	local computed: { { number } } = {}
	for i = 1, depth do
		computed[i] = {}
	end
	for i = 1, n do
		table.insert(computed[level[i] + 1], i)
	end
	return computed
end

type EdgeInfo = { from: number, to: number, label: string? }

local function edge_list(graph: Graph, nodes: { NodeData }): { EdgeInfo }
	local index_of: { [string]: number } = {}
	for i, node in nodes do
		index_of[node.id] = i
	end
	local edges: { EdgeInfo } = {}
	for _, edge in graph.edges do
		local from = index_of[edge.from]
		local to = index_of[edge.to]
		if from ~= nil and to ~= nil then
			table.insert(edges, { from = from, to = to, label = edge.label })
		end
	end
	return edges
end

type LabelSpec = {
	text: string,
	edge: number,
	band: number,
	x: number,
	w: number,
	h: number,
	label_index: number,
}

local function layer_gap(edges: { EdgeInfo }, metrics: Common.Metrics): number
	local gap = LAYER_GAP
	for _, edge in edges do
		if edge.label ~= nil and edge.label ~= "" then
			gap = math.max(gap, Common.label_width(edge.label, metrics) + 2 * LABEL_LINE)
		end
	end
	return math.min(gap, LABELLED_GAP_MAX)
end

local function graph_min_width(graph: Graph): number
	local metrics = Common.metrics()
	local word = 0
	for _, node in graph.nodes do
		word = math.max(word, Common.word_width(node.text, metrics.size13, metrics.sans, metrics.weight_medium))
		if node.detail ~= nil then
			word = math.max(word, Common.word_width(node.detail, metrics.size12, metrics.mono, metrics.weight_light))
		end
	end
	local layers = #resolve_layers(graph, graph.nodes)
	local gap = layer_gap(edge_list(graph, graph.nodes), metrics)
	return layers * (word + 2 * NODE_PAD_X) + (layers - 1) * gap + Common.INSET_W
end

local function horizontal_layout(
	nodes: { NodeData },
	edges: { EdgeInfo },
	layers: { { number } },
	W: number,
	node_refs: { Ref },
	label_refs: { Ref }
): GraphGeo
	local n_layers = #layers
	local metrics = Common.metrics()
	local gap = layer_gap(edges, metrics)
	local col_w = math.max(1, (W - gap * math.max(0, n_layers - 1)) / n_layers)
	local node_h: { number } = {}
	local layer_h: { number } = {}
	local layer_of: { number } = {}
	for li, layer in layers do
		local height = 0
		for k, index in layer do
			node_h[index] = ref_height(node_refs[index], NODE_MIN_H)
			layer_of[index] = li
			height += node_h[index] + if k < #layer then NODE_GAP else 0
		end
		layer_h[li] = height
	end
	local node_area_h = 0
	for li = 1, n_layers do
		node_area_h = math.max(node_area_h, layer_h[li])
	end

	local label_specs: { LabelSpec } = {}
	for edge_index, edge in edges do
		local label = edge.label
		if label ~= nil and label ~= "" then
			local label_index = #label_specs + 1
			local band = math.min(layer_of[edge.from], math.max(1, n_layers - 1))
			local w = math.min(gap - 8, Common.label_width(label, metrics))
			table.insert(label_specs, {
				text = label,
				edge = edge_index,
				band = band,
				x = band * col_w + (band - 1) * gap + (gap - w) / 2,
				w = w,
				h = ref_height(label_refs[label_index], Common.LINE_12),
				label_index = label_index,
			})
		end
	end

	local function node_ys(H: number): { number }
		local ys: { number } = {}
		for li, layer in layers do
			local y = (H - layer_h[li]) / 2
			for _, index in layer do
				ys[index] = y
				y += node_h[index] + NODE_GAP
			end
		end
		return ys
	end

	local function edge_geo(edge: EdgeInfo, node_ys_table: { number }): EdgeGeo
		local sx = (layer_of[edge.from] - 1) * (col_w + gap) + col_w
		local sy = node_ys_table[edge.from] + node_h[edge.from] / 2
		local tx = (layer_of[edge.to] - 1) * (col_w + gap)
		local ty = node_ys_table[edge.to] + node_h[edge.to] / 2
		local mid = math.max(8, tx - sx) * 0.5
		return {
			sx = sx,
			sy = sy,
			tx = tx,
			ty = ty,
			c1x = sx + mid,
			c1y = sy,
			c2x = tx - mid,
			c2y = ty,
		}
	end

	local function place_labels(
		node_ys_table: { number }
	): ({ { x: number, y: number } }, number)
		type PreferredLabel = { spec: number, pref: number }
		local groups: { { PreferredLabel } } = {}
		for band = 1, math.max(1, n_layers - 1) do
			groups[band] = {}
		end
		for spec_index, spec in label_specs do
			local curve = edge_geo(edges[spec.edge], node_ys_table)
			local pref = Common.curve_y_at(curve, spec.x + spec.w / 2) - spec.h / 2
			local group = groups[spec.band]
			if group ~= nil then
				table.insert(group, { spec = spec_index, pref = pref })
			end
		end
		local placements: { { x: number, y: number } } = {}
		local max_bottom = 0
		for _, group in groups do
			table.sort(group, function(a: PreferredLabel, b: PreferredLabel)
				return a.pref < b.pref
			end)
			local cursor = 0
			for _, item in group do
				local spec = label_specs[item.spec]
				local y = math.max(0, item.pref, cursor)
				placements[item.spec] = { x = spec.x, y = y }
				cursor = y + spec.h + LABEL_GAP
				max_bottom = math.max(max_bottom, y + spec.h)
			end
		end
		return placements, max_bottom
	end

	local H = node_area_h
	local ys = node_ys(H)
	local placements, max_bottom = place_labels(ys)
	for _ = 1, 4 do
		if max_bottom <= H + 0.01 then
			break
		end
		local next_h = 2 * max_bottom - H
		if next_h <= H then
			next_h = max_bottom
		end
		H = next_h
		ys = node_ys(H)
		placements, max_bottom = place_labels(ys)
	end

	local node_geos: { NodeGeo } = {}
	for index = 1, #nodes do
		local li = layer_of[index]
		node_geos[index] = {
			x = (li - 1) * (col_w + gap),
			y = ys[index],
			w = col_w,
			h = node_h[index],
		}
	end
	local edge_geos: { EdgeGeo } = {}
	for _, edge in edges do
		table.insert(edge_geos, edge_geo(edge, ys))
	end
	local labels: { LabelGeo } = {}
	for spec_index, spec in label_specs do
		local place = placements[spec_index]
		labels[spec.label_index] = {
			text = spec.text,
			x = place.x,
			y = place.y,
			w = spec.w,
			h = spec.h,
		}
	end
	return { h = H, nodes = node_geos, edges = edge_geos, labels = labels }
end

local function vertical_layout(
	nodes: { NodeData },
	edges: { EdgeInfo },
	layers: { { number } },
	W: number,
	node_refs: { Ref },
	label_refs: { Ref }
): GraphGeo
	local n_layers = #layers
	local max_in_layer = 1
	for _, layer in layers do
		max_in_layer = math.max(max_in_layer, #layer)
	end
	local node_w = math.max(1, (W - NODE_GAP * math.max(0, max_in_layer - 1)) / max_in_layer)
	local node_x: { number } = {}
	local node_h: { number } = {}
	local row_h: { number } = {}
	local layer_of: { number } = {}
	for li, layer in layers do
		local row_width = #layer * node_w + NODE_GAP * math.max(0, #layer - 1)
		local start_x = math.max(0, (W - row_width) / 2)
		local tallest = 0
		for k, index in layer do
			node_x[index] = start_x + (k - 1) * (node_w + NODE_GAP)
			node_h[index] = ref_height(node_refs[index], NODE_MIN_H)
			layer_of[index] = li
			tallest = math.max(tallest, node_h[index])
		end
		row_h[li] = tallest
	end

	local metrics = Common.metrics()
	local max_label_w = math.min(160, math.max(40, W - 8))
	type BandLabel = {
		text: string,
		label_index: number,
		w: number,
		h: number,
		pref_x: number,
		x: number,
		y: number,
	}
	local bands: { { BandLabel } } = {}
	for li = 1, math.max(1, n_layers - 1) do
		bands[li] = {}
	end
	local label_index = 0
	for _, edge in edges do
		local label = edge.label
		if label ~= nil and label ~= "" then
			label_index += 1
			local source_layer = layer_of[edge.from]
			if source_layer < n_layers then
				local h = ref_height(label_refs[label_index], Common.LINE_12)
				local box_w = math.min(max_label_w, Common.label_width(label, metrics))
				-- A connector to the next layer is half way across in the middle of
				-- the band. A longer one has barely left its source by then.
				local source_x = node_x[edge.from]
				local target_x = node_x[edge.to]
				local center = node_w / 2
					+ if layer_of[edge.to] == source_layer + 1
						then (source_x + target_x) / 2
						else source_x
				local pref_x =
					Common.clamp(center - box_w / 2, 4, math.max(4, W - 4 - box_w))
				table.insert(bands[source_layer], {
					text = label,
					label_index = label_index,
					w = box_w,
					h = h,
					pref_x = pref_x,
					x = pref_x,
					y = 4,
				})
			end
		end
	end
	local band_h: { number } = {}
	for li = 1, math.max(1, n_layers - 1) do
		local entry: { BandLabel } = bands[li] or {}
		local order: { number } = {}
		for index = 1, #entry do
			order[index] = index
		end
		table.sort(order, function(a, b)
			return entry[a].pref_x < entry[b].pref_x
		end)
		local cursor_x = 4
		local cursor_y = 4
		local line_h = 0
		local max_y = 0
		for _, item_index in order do
			local label = entry[item_index]
			local x = math.max(cursor_x, label.pref_x)
			if x + label.w > W - 4 then
				cursor_x = 4
				cursor_y += line_h + 4
				line_h = 0
				x = 4
			end
			label.x = x
			label.y = cursor_y
			cursor_x = x + label.w + 8
			line_h = math.max(line_h, label.h)
			max_y = math.max(max_y, cursor_y + label.h)
		end
		band_h[li] = if #entry > 0 then math.max(LAYER_GAP, max_y + 4) else LAYER_GAP
		local centering = (band_h[li] - max_y - 4) / 2
		for _, label in entry do
			label.y += centering
		end
	end

	local layer_top: { number } = {}
	local y = 0
	for li = 1, n_layers do
		layer_top[li] = y
		y += row_h[li]
		if li < n_layers then
			local band_index = math.min(li, #band_h)
			y += if band_h[band_index] ~= nil then band_h[band_index] else LAYER_GAP
		end
	end
	local H = math.max(1, y)
	local node_geos: { NodeGeo } = {}
	for index = 1, #nodes do
		local li = layer_of[index]
		node_geos[index] = {
			x = node_x[index],
			y = layer_top[li] + (row_h[li] - node_h[index]) / 2,
			w = node_w,
			h = node_h[index],
		}
	end
	local edge_geos: { EdgeGeo } = {}
	for _, edge in edges do
		local source = node_geos[edge.from]
		local target = node_geos[edge.to]
		local sx = source.x + source.w / 2
		local sy = source.y + source.h
		local tx = target.x + target.w / 2
		local ty = target.y
		local dy = math.max(8, ty - sy) * 0.5
		table.insert(edge_geos, {
			sx = sx,
			sy = sy,
			tx = tx,
			ty = ty,
			c1x = sx,
			c1y = sy + dy,
			c2x = tx,
			c2y = ty - dy,
		})
	end
	local labels: { LabelGeo } = {}
	for li = 1, math.max(1, n_layers - 1) do
		for _, entry in bands[li] do
			labels[entry.label_index] = {
				text = entry.text,
				x = entry.x,
				y = layer_top[li] + row_h[li] + entry.y,
				w = entry.w,
				h = entry.h,
			}
		end
	end
	return { h = H, nodes = node_geos, edges = edge_geos, labels = labels }
end

local function layout_graph(
	graph: Graph,
	parent_w: number,
	node_refs: { Ref },
	label_refs: { Ref }
): GraphGeo
	local W = math.max(1, parent_w - Common.INSET_W)
	local nodes = graph.nodes
	local edges = edge_list(graph, nodes)
	local layers = resolve_layers(graph, nodes)
	if parent_w < graph_min_width(graph) then
		return vertical_layout(nodes, edges, layers, W, node_refs, label_refs)
	end
	return horizontal_layout(nodes, edges, layers, W, node_refs, label_refs)
end

local Flow = ui.component(function(props: Props): Node
	local node_refs: { { Ref } } = {}
	local label_refs: { { Ref } } = {}
	for gi, graph in props.visual.graphs do
		local by_node: { Ref } = {}
		for ni in graph.nodes do
			by_node[ni] = ui.ref()
		end
		node_refs[gi] = by_node
		local by_label: { Ref } = {}
		for _, edge in graph.edges do
			if edge.label ~= nil and edge.label ~= "" then
				table.insert(by_label, ui.ref())
			end
		end
		label_refs[gi] = by_label
	end

	local geos = ui.computed(function(): { GraphGeo }
		local parent_w = props.width()
		local result: { GraphGeo } = {}
		for i, graph in props.visual.graphs do
			result[i] = layout_graph(graph, parent_w, node_refs[i], label_refs[i])
		end
		return result
	end)

	local function draw_edges(c: Canvas, graph_index: number)
		local graph_geo = geos:get()[graph_index]
		for _, edge in graph_geo.edges do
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

	local function graph_view(graph_index: number, graph: Graph): Node
		local gi = graph_index
		local children: { Node } = {
			ui.canvas {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				pointer_events = "none",
				draw = function(c: Canvas, _w: number, _h: number)
					draw_edges(c, gi)
				end,
			},
		}
		for index, node in graph.nodes do
			local ni = index
			local detail = node.detail
			local has_detail = detail ~= nil and detail ~= ""
			local tone = Common.tone_ink(node.tone)
			local question = node.question == true
			local text_color = if not has_detail and tone ~= nil then tone else "$text.primary"
			local detail_color = tone or "$text.primary"
			local box_props: { [any]: any } = {
				id = `guide-flow-{gi}-{node.id}`,
				ref = node_refs[gi][ni],
				absolute = true,
				left = function(): number
					return geos:get()[gi].nodes[ni].x
				end,
				top = function(): number
					return geos:get()[gi].nodes[ni].y
				end,
				w = function(): number
					return geos:get()[gi].nodes[ni].w
				end,
				min_h = NODE_MIN_H,
				px = NODE_PAD_X,
				py = NODE_PAD_Y,
				gap = DETAIL_GAP,
				items = "stretch",
				justify = "center",
				shrink = 0,
				bg = if question then "transparent" else "$surface.base",
				rounded = "$radius.md",
				border = if question then 1 else 0,
				border_color = if question then "$border.strong" else nil,
			}
			table.insert(box_props, ui.text {
				node.text,
				literal = true,
				w_full = true,
				wrap = true,
				align = "center",
				font = "$font.sans",
				text_size = "$font.size.md",
				weight = "$font.weight.medium",
				line_height = "$font.line.md",
				color = text_color,
			})
			if has_detail then
				table.insert(box_props, ui.text {
					detail :: string,
					literal = true,
					w_full = true,
					wrap = true,
					align = "center",
					font = "$font.mono",
					text_size = "$reviu.font.size.12",
					weight = "$font.weight.light",
					line_height = Common.LINE_12,
					color = detail_color,
				})
			end
			table.insert(children, ui.column(box_props))
		end
		local label_index = 0
		for _, edge in graph.edges do
			if edge.label ~= nil and edge.label ~= "" then
				label_index += 1
				local li = label_index
				table.insert(children, ui.text {
					edge.label :: string,
					ref = label_refs[gi][li],
					literal = true,
					absolute = true,
					left = function(): number
						return geos:get()[gi].labels[li].x
					end,
					top = function(): number
						return geos:get()[gi].labels[li].y
					end,
					w = function(): number
						return geos:get()[gi].labels[li].w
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
		local wrapper_children: { Node } = {}
		if graph.label ~= nil and graph.label ~= "" then
			table.insert(wrapper_children, ui.text {
				graph.label :: string,
				literal = true,
				wrap = true,
				shrink = 0,
				text_size = "$reviu.font.size.12",
				weight = "$font.weight.semibold",
				color = "$text.secondary",
			})
		end
		table.insert(wrapper_children, ui.div {
			w_full = true,
			relative = true,
			shrink = 0,
			h = function(): number
				return geos:get()[gi].h
			end,
			table.unpack(children),
		})
		return ui.column {
			w_full = true,
			gap = "$space.4",
			shrink = 0,
			items = "stretch",
			table.unpack(wrapper_children),
		}
	end

	local graph_nodes: { Node } = {}
	for index, graph in props.visual.graphs do
		table.insert(graph_nodes, graph_view(index, graph))
	end
	return ui.column {
		w_full = true,
		p = Common.INSET_PAD,
		bg = "$surface.sunken",
		rounded = Common.INSET_RADIUS,
		gap = 28,
		shrink = 0,
		items = "stretch",
		table.unpack(graph_nodes),
	}
end)

return {
	view = function(visual: Visual, width: () -> number): Node
		return Flow { visual = visual, width = width }
	end,
}
