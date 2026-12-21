--!strict
-- Guide overview: the change title and lead, then a grid of stop cards.

local Button = require("../ds/button")
require("../ds/theme")
local Prose = require("./prose")

type Dispatch = (string, any?) -> ()

export type Props = {
	position: any,
	read: () -> any,
	dispatch: Dispatch,
	width: () -> number,
	block_gap: () -> number,
}

local LEAD_STYLE = {
	text_size = ui.raw(17, "lead size"),
	line_height = ui.raw(26.35, "lead line height 1.55"),
	color = "$text.primary",
}

local StopCard = ui.component(function(props: { card: any, read: () -> any, dispatch: Dispatch }): Node
	local card = props.card
	local has_before = type(card.before) == "string"
	local has_after = type(card.after) == "string"
	local children: { Node } = {}
	if type(card.area) == "string" and card.area ~= "" then
		table.insert(children, ui.text {
			card.area,
			literal = true,
			wrap = true,
			w_full = true,
			mb = "$space.3",
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			weight = "$font.weight.medium",
			color = "$text.secondary",
		})
	end
	table.insert(children, Prose.spans(tostring(card.title or ""), {
		literal = true,
		wrap = true,
		w_full = true,
		text_size = ui.raw(20, "overview card title size"),
		line_height = ui.raw(25, "overview card title line height"),
		weight = "$font.weight.semibold",
	}))
	if has_before or has_after then
		if has_before then
			table.insert(children, ui.text {
				"Antes",
				literal = true,
				mt = "$space.5",
				text_size = "$font.size.sm",
				line_height = "$font.line.sm",
				weight = "$font.weight.semibold",
				color = "$text.secondary",
			})
			table.insert(children, Prose.spans(tostring(card.before or ""), {
				literal = true,
				wrap = true,
				w_full = true,
				mt = "$space.1",
				text_size = ui.raw(15, "overview card body size"),
				line_height = ui.raw(22.5, "overview card body line height"),
				color = "$text.primary",
			}))
		end
		if has_after then
			table.insert(children, ui.text {
				"Ahora",
				literal = true,
				mt = "$space.5",
				text_size = "$font.size.sm",
				line_height = "$font.line.sm",
				weight = "$font.weight.semibold",
				color = "$text.secondary",
			})
			table.insert(children, Prose.spans(tostring(card.after or ""), {
				literal = true,
				wrap = true,
				w_full = true,
				mt = "$space.1",
				text_size = ui.raw(15, "overview card body size"),
				line_height = ui.raw(22.5, "overview card body line height"),
				color = "$text.primary",
			}))
		end
	else
		table.insert(children, Prose.spans(tostring(card.lead or ""), {
			literal = true,
			wrap = true,
			w_full = true,
			mt = "$space.4",
			text_size = ui.raw(15, "overview card body size"),
			line_height = ui.raw(22.5, "overview card body line height"),
			color = "$text.primary",
		}))
	end
	local content_props: { [any]: any } = {
		w_full = true,
		items = "start",
		gap = 0,
	}
	for _, child in children do
		table.insert(content_props, child)
	end
	return Button {
		id = `guide-overview-card-{card.id}`,
		w_full = true,
		shrink = 0,
		p = 0,
		gap = 0,
		items = "start",
		justify = "start",
		rounded = 0,
		bg = "transparent",
		color = "$text.primary",
		cursor = "pointer",
		hover = { color = "$reviu.accent.ink" },
		active = { color = "$reviu.accent.ink" },
		focus = { outline = 2, outline_offset = 2, outline_color = "$focus.ring", border = 0 },
		label = tostring(card.title or ""),
		on_click = function()
			props.dispatch("select_stop", card.id)
		end,
		ui.column(content_props),
	}
end)

local function grid(cards: { any }, props: Props): Node
	local function columns(): number
		local width = props.width()
		if width >= 1300 then
			return 3
		elseif width >= 820 then
			return 2
		end
		return 1
	end
	local function body(): Node
		local count = columns()
		local list: { Node } = {}
		for _, card in cards do
			table.insert(list, StopCard { card = card, read = props.read, dispatch = props.dispatch })
		end
		if count == 1 then
			local props_table: { [any]: any } = { w_full = true, gap = 0 }
			for index, node in list do
				if index > 1 then
					table.insert(props_table, ui.div { w_full = true, h = ui.raw(56, "overview grid row gap") })
				end
				table.insert(props_table, node)
			end
			return ui.column(props_table)
		end
		local rows: { Node } = {}
		local index = 1
		while index <= #list do
			local row_children: { Node } = {}
			for _column = 1, count do
				local node = list[index]
				if node ~= nil then
					table.insert(row_children, ui.column {
						grow = 1,
						shrink = 1,
						basis = 0,
						min_w = 0,
						node,
					})
				else
					table.insert(row_children, ui.column { grow = 1, shrink = 1, basis = 0, min_w = 0 })
				end
				index += 1
			end
			local row_props: { [any]: any } = {
				w_full = true,
				items = "start",
				gap = ui.raw(40, "overview grid column gap"),
			}
			for _, child in row_children do
				table.insert(row_props, child)
			end
			table.insert(rows, ui.row(row_props))
			if index <= #list then
				table.insert(rows, ui.div { w_full = true, h = ui.raw(56, "overview grid row gap") })
			end
		end
		local props_table: { [any]: any } = { w_full = true, gap = 0 }
		for _, row in rows do
			table.insert(props_table, row)
		end
		return ui.column(props_table)
	end
	local content = ui.switch(function(): string
		return tostring(columns())
	end, {
		["1"] = body,
		["2"] = body,
		["3"] = body,
	})
	return content
end

local function view(props: Props): Node
	local position = props.position
	local title = tostring(position.title or "")
	local lead = tostring(position.lead or "")
	local cards: { any } = if type(position.cards) == "table" then position.cards else {}
	local header = Prose.commentable {
		read = props.read,
		dispatch = props.dispatch,
		point = "overview",
		title = title,
		button_top = 6,
		content = ui.column {
			w_full = true,
			items = "start",
			gap = "$space.6",
			ui.column {
				w_full = true,
				max_w = ui.raw(960, "measure of a stop or overview title"),
				Prose.rich(title, {
					text_size = ui.raw(32, "stop and overview title size"),
					line_height = ui.raw(36.8, "stop title line height 1.15"),
					color = "$text.primary",
					weight = "$font.weight.semibold",
				}),
			},
			Prose.measured(Prose.rich(lead, LEAD_STYLE)),
		},
	}
	return ui.column {
		id = "guide-overview",
		w_full = true,
		items = "start",
		gap = props.block_gap,
		header,
		grid(cards, props),
	}
end

return {
	view = view,
}
