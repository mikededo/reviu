--!strict
-- One stop of the guide: header, context, changes, decisions and folded code,
-- all built from the published position.

local Button = require("../ds/button")
local Icon = require("../ds/icon")
local StatusCircle = require("../ds/status_circle")
require("../ds/theme")
local Prose = require("./prose")
local Code = require("./code")
local Pill = require("../ds/pill")
local Visual = require("./visual")
local ImageOverlay = require("./image_overlay")

type Dispatch = (string, any?) -> ()

export type Props = {
	position: any,
	read: () -> any,
	dispatch: Dispatch,
	-- The page's width without its margins.
	inner: () -> number,
	block_gap: () -> number,
}

-- Wider than this, the boxes of a diagram drift apart.
local FIGURE_MAX_W = 1120

local BODY = {
	text_size = ui.raw(15, "guide body size"),
	line_height = ui.raw(24, "guide body line height 1.6"),
	color = "$text.primary",
	max_w = ui.raw(660, "body measure"),
}

local BODY_SECONDARY = {
	text_size = ui.raw(15, "guide body size"),
	line_height = ui.raw(24, "guide body line height 1.6"),
	color = "$text.secondary",
	max_w = ui.raw(660, "body measure"),
}

local LEAD = {
	text_size = ui.raw(17, "lead size"),
	line_height = ui.raw(26.35, "lead line height 1.55"),
	color = "$text.primary",
	max_w = ui.raw(600, "lead measure"),
}

local BLOCK_TITLE = {
	text_size = ui.raw(20, "guide block title size"),
	line_height = ui.raw(25, "guide block title line height"),
	color = "$text.primary",
	weight = "$font.weight.semibold",
	wrap = true,
}

local DECISION_TITLE = {
	text_size = ui.raw(15, "decision and question title size"),
	line_height = ui.raw(21.75, "decision title line height 1.45"),
	color = "$text.primary",
	weight = "$font.weight.semibold",
	wrap = true,
}

local DECISION_BODY = {
	text_size = ui.raw(14, "decision body size"),
	line_height = ui.raw(22.4, "decision body line height 1.6"),
	color = "$text.secondary",
	max_w = ui.raw(660, "decision measure"),
}

local REASON = {
	text_size = "$font.size.md",
	line_height = ui.raw(19, "reason line height"),
	color = "$text.tertiary",
	max_w = ui.raw(660, "decision measure"),
}

local SOURCE = {
	text_size = "$font.size.md",
	line_height = ui.raw(19, "source line height"),
	color = "$text.tertiary",
	max_w = ui.raw(660, "context measure"),
}

local function open_images(visual: any, index: number)
	if type(visual) == "table" and type(visual.items) == "table" then
		ImageOverlay.open(visual.items, index)
	end
end

local function visual_block(visual: any, props: Props, point: string?, title: string?, width_fn: () -> number): Node
	local node = Visual.view {
		visual = visual,
		width = width_fn,
		on_open_image = function(index: number)
			open_images(visual, index)
		end,
	}
	if point == nil then
		return node
	end
	return Prose.commentable {
		read = props.read,
		dispatch = props.dispatch,
		point = point,
		title = title or "",
		content = node,
	}
end

local FoldedCode = ui.component(function(props: {
	reference: any,
	read: () -> any,
	dispatch: Dispatch,
	row_id: string,
}): Node
	local open = ui.use_state(false)
	local reference = props.reference
	local path = tostring(reference.path or "")
	local start = tonumber(reference.start) or 0
	local finish = tonumber(reference["end"]) or start
	local range = if finish ~= start then `L{math.floor(start)}–L{math.floor(finish)}` else `L{math.floor(start)}`
	local meta = `{string.match(path, "[^/]+$") or path} · {range}`
	local duration = (ui.theme.get("motion.duration.fast") :: number?) or 120
	local ease = (ui.theme.get("motion.ease.standard") :: string?) or "out(3)"
	return ui.column {
		id = props.row_id,
		w_full = true,
		gap = 0,
		items = "stretch",
		Button {
			id = `{props.row_id}-toggle`,
			-- The hover surface reaches past the text so the row's chevron stays
			-- on the same left edge as the headings above it.
			mx = -8,
			h = ui.raw(34, "folded code row height"),
			px = "$space.4",
			py = 0,
			gap = "$space.4",
			shrink = 0,
			items = "center",
			justify = "start",
			rounded = "$radius.md",
			bg = "transparent",
			color = "$text.primary",
			cursor = "pointer",
			hover = { bg = "$hover" },
			active = { bg = "$pressed" },
			focus = { outline = 2, outline_offset = -2, outline_color = "$focus.ring", border = 0 },
			expanded = open,
			label = tostring(reference.label or ""),
			on_click = function()
				open:set(not open:peek())
			end,
			ui.row {
				w = 12,
				h = 12,
				shrink = 0,
				items = "center",
				justify = "center",
				rotate = ui.tween(open, {
					from = 0,
					to = 90,
					duration = duration,
					ease = ease,
				}),
				Icon.view("chevR", 12, "$text.tertiary"),
			},
			ui.text {
				tostring(reference.label or ""),
				literal = true,
				grow = 1,
				min_w = 0,
				truncate = true,
				text_size = ui.raw(14, "folded code label size"),
				line_height = ui.raw(20, "folded code label line height"),
				color = "$text.primary",
			},
			ui.text {
				meta,
				literal = true,
				shrink = 1,
				min_w = 0,
				max_w = ui.raw(420, "folded row metadata measure"),
				truncate = true,
				align = "right",
				text_size = "$font.size.sm",
				line_height = "$font.line.sm",
				color = "$text.tertiary",
			},
		},
		ui.show(open, function(): Node
			return ui.column {
				w_full = true,
				pt = "$space.2",
				pb = "$space.4",
				Code.view {
					reference = reference,
					read = props.read,
					dispatch = props.dispatch,
					folded = true,
					open_file = function(path_now: string)
						Code.open_file(props.read, props.dispatch, path_now, nil)
					end,
				},
			}
		end),
	}
end)

-- Text first, then its figure: one order to read, and the whole width for the figure.
local function with_figure(props: Props, text: Node, visual: any, point: string?, title: string?): Node
	return ui.column {
		w_full = true,
		max_w = FIGURE_MAX_W,
		items = "stretch",
		gap = ui.raw(28, "space between a text and its figure"),
		text,
		visual_block(visual, props, point, title, function(): number
			return math.min(props.inner(), FIGURE_MAX_W)
		end),
	}
end

local function header(stop: any, props: Props): Node
	local title = tostring(stop.title or "")
	local lead = tostring(stop.lead or "")
	local text = Prose.commentable {
		read = props.read,
		dispatch = props.dispatch,
		point = tostring(stop.point or stop.id or ""),
		title = tostring(stop.point_title or stop.title or ""),
		max_w = ui.raw(820, "header title measure"),
		content = ui.column {
			w_full = true,
			items = "start",
			gap = "$space.6",
			Prose.rich(title, {
				text_size = ui.raw(32, "stop and overview title size"),
				line_height = ui.raw(36.8, "stop title line height 1.15"),
				color = "$text.primary",
				weight = "$font.weight.semibold",
				max_w = ui.raw(820, "header title measure"),
			}),
			Prose.rich(lead, LEAD),
		},
	}
	if stop.visual == nil then
		return text
	end
	return with_figure(
		props,
		text,
		stop.visual,
		tostring(stop.visual_point or ""),
		tostring(stop.point_title or stop.title or "")
	)
end

local function context_section(stop: any, props: Props): Node?
	local context = stop.context
	if type(context) ~= "table" then
		return nil
	end
	local source = context.source
	local body_children: { Node } = {
		Prose.rich(tostring(context.title or ""), BLOCK_TITLE),
		ui.column {
			w_full = true,
			mt = "$space.5",
			Prose.prose(tostring(context.body or ""), BODY, 10),
		},
	}
	if type(source) == "string" and source ~= "" then
		table.insert(body_children, ui.column {
			w_full = true,
			mt = "$space.4",
			Prose.rich(source, SOURCE),
		})
	end
	local text_props: { [any]: any } = {
		w_full = true,
		items = "start",
		gap = 0,
	}
	for _, child in body_children do
		table.insert(text_props, child)
	end
	local text = Prose.commentable {
		read = props.read,
		dispatch = props.dispatch,
		point = tostring(context.point or ""),
		title = tostring(context.title or stop.point_title or stop.title or ""),
		max_w = ui.raw(660, "context measure"),
		content = ui.column(text_props),
	}
	if context.visual == nil then
		return text
	end
	return with_figure(props, text, context.visual)
end

local function change_section(change: any, props: Props): Node
	local text = Prose.commentable {
		read = props.read,
		dispatch = props.dispatch,
		point = tostring(change.id or ""),
		title = tostring(change.title or ""),
		max_w = ui.raw(660, "change text measure"),
		content = ui.column {
			w_full = true,
			items = "start",
			gap = "$space.4",
			Prose.rich(tostring(change.title or ""), BLOCK_TITLE),
			Prose.prose(tostring(change.body or ""), BODY_SECONDARY, 10),
		},
	}
	local children: { Node } = { text }
	if type(change.code) == "table" then
		for _, reference in change.code do
			table.insert(children, Code.view {
				reference = reference,
				read = props.read,
				dispatch = props.dispatch,
				open_file = function(path: string)
					Code.open_file(props.read, props.dispatch, path, nil)
				end,
			})
		end
	end
	local props_table: { [any]: any } = {
		w_full = true,
		items = "stretch",
		gap = "$space.6",
	}
	for _, child in children do
		table.insert(props_table, child)
	end
	return ui.column(props_table)
end

local function decision_block(decision: any, props: Props): Node
	local reason = decision.reason
	local children: { Node } = {
		Prose.rich(tostring(decision.title or ""), DECISION_TITLE),
		ui.column {
			w_full = true,
			mt = "$space.1",
			Prose.prose(tostring(decision.body or ""), DECISION_BODY, 10),
		},
	}
	if type(reason) == "string" and reason ~= "" then
		table.insert(children, ui.column {
			w_full = true,
			mt = "$space.1",
			Prose.rich(reason, REASON),
		})
	else
		table.insert(children, ui.text {
			"No consta el motivo.",
			literal = true,
			mt = "$space.1",
			text_size = "$font.size.md",
			line_height = ui.raw(19, "reason line height"),
			color = "$text.tertiary",
		})
	end
	local props_table: { [any]: any } = {
		w_full = true,
		items = "start",
		gap = 0,
	}
	for _, child in children do
		table.insert(props_table, child)
	end
	return Prose.commentable {
		read = props.read,
		dispatch = props.dispatch,
		point = tostring(decision.id or ""),
		title = tostring(decision.title or ""),
		max_w = ui.raw(660, "decision measure"),
		content = ui.column(props_table),
	}
end

local function question_block(question: any, props: Props): Node
	return Prose.commentable {
		read = props.read,
		dispatch = props.dispatch,
		point = tostring(question.id or ""),
		title = tostring(question.title or ""),
		max_w = ui.raw(660, "question measure"),
		content = ui.column {
			w_full = true,
			items = "start",
			gap = 0,
			Prose.rich(tostring(question.title or ""), DECISION_TITLE),
			ui.column {
				w_full = true,
				mt = "$space.1",
				Prose.prose(tostring(question.body or ""), DECISION_BODY, 10),
			},
		},
	}
end

local function group_heading(text: string, color: string?): Node
	return ui.text {
		text,
		literal = true,
		wrap = true,
		text_size = ui.raw(20, "guide block title size"),
		line_height = ui.raw(25, "guide block title line height"),
		weight = "$font.weight.semibold",
		color = color or "$text.primary",
	}
end

local function folded_group(id: string, title: string, refs: { any }, props: Props): Node?
	if type(refs) ~= "table" or #refs == 0 then
		return nil
	end
	local children: { Node } = { group_heading(title) }
	for index, reference in refs do
		table.insert(children, FoldedCode {
			row_id = `guide-fold-{id}-{index}`,
			reference = reference,
			read = props.read,
			dispatch = props.dispatch,
		})
	end
	local props_table: { [any]: any } = {
		w_full = true,
		items = "stretch",
		gap = "$space.2",
	}
	for _, child in children do
		table.insert(props_table, child)
	end
	return ui.column(props_table)
end

local function decisions_section(stop: any, props: Props): Node?
	local decisions: { any } = if type(stop.decisions) == "table" then stop.decisions else {}
	local questions: { any } = if type(stop.questions) == "table" then stop.questions else {}
	local tests: { any } = if type(stop.tests) == "table" then stop.tests else {}
	local more: { any } = if type(stop.more) == "table" then stop.more else {}
	if #decisions + #questions + #tests + #more == 0 then
		return nil
	end
	local groups: { Node } = {}
	if #decisions > 0 then
		local children: { Node } = { group_heading("Decisiones del agente") }
		for _, decision in decisions do
			table.insert(children, decision_block(decision, props))
		end
		local props_table: { [any]: any } = {
			w_full = true,
			items = "stretch",
			gap = ui.raw(22, "decisions rhythm"),
		}
		for _, child in children do
			table.insert(props_table, child)
		end
		table.insert(groups, ui.column(props_table))
	end
	if #questions > 0 then
		local q_children: { Node } = { group_heading("Preguntas del agente", "$warning") }
		for _, question in questions do
			table.insert(q_children, question_block(question, props))
		end
		local q_props: { [any]: any } = {
			w_full = true,
			items = "stretch",
			gap = ui.raw(22, "questions rhythm"),
		}
		for _, child in q_children do
			table.insert(q_props, child)
		end
		table.insert(groups, ui.column(q_props))
	end
	local tests_group = folded_group("tests", "Tests", tests, props)
	if tests_group ~= nil then
		table.insert(groups, tests_group)
	end
	local more_group = folded_group("more", "Más código", more, props)
	if more_group ~= nil then
		table.insert(groups, more_group)
	end
	local props_table: { [any]: any } = {
		w_full = true,
		items = "stretch",
		gap = ui.raw(40, "space between decisions, questions, tests and more code"),
	}
	for _, group in groups do
		table.insert(props_table, group)
	end
	return ui.column(props_table)
end

local function view(props: Props): Node
	local stop = props.position
	local children: { Node } = {
		header(stop, props),
	}
	local context = context_section(stop, props)
	if context ~= nil then
		table.insert(children, context)
	end
	if type(stop.changes) == "table" then
		for _, change in stop.changes do
			table.insert(children, change_section(change, props))
		end
	end
	local decisions = decisions_section(stop, props)
	if decisions ~= nil then
		table.insert(children, decisions)
	end
	local props_table: { [any]: any } = {
		id = "guide-stop",
		w_full = true,
		items = "stretch",
		gap = props.block_gap(),
	}
	for _, child in children do
		table.insert(props_table, child)
	end
	return ui.column(props_table)
end

local function actions(read: () -> any, dispatch: Dispatch): Node
	local function rail(): { any }
		local snapshot = read()
		local guide = if type(snapshot) == "table" then snapshot.guide else nil
		return if type(guide) == "table" and type(guide.rail) == "table" then guide.rail else {}
	end
	local function current_index(): number
		local list = rail()
		for index, item in list do
			if type(item) == "table" and item.current == true then
				return index
			end
		end
		return 1
	end
	local function is_last(): boolean
		return current_index() >= #rail()
	end
	local function last_guide(): any
		local snapshot = read()
		return if type(snapshot) == "table" then snapshot.guide else nil
	end
	local function reviewed(): boolean
		local guide = last_guide()
		return type(guide) == "table" and guide.reviewed == true
	end
	local function can_review(): boolean
		local guide = last_guide()
		return type(guide) == "table" and guide.can_review == true
	end
	local primary = Pill {
		id = "guide-read",
		text = function(): string
			return if is_last() then "Marcar leída" else "Leída y siguiente"
		end,
		on_click = function()
			dispatch("read_and_next")
		end,
	}
	local previous = ui.show(function(): boolean
		return current_index() > 1
	end, function(): Node
		return Pill {
			id = "guide-previous",
			text = "Anterior",
			tone = "ghost",
			on_click = function()
				dispatch("prev_stop")
			end,
		}
	end)
	local review = ui.show(function(): boolean
		return is_last() and can_review()
	end, function(): Node
		return Pill {
			id = "guide-review",
			text = function(): string
				return if reviewed() then "Revisada" else "Marcar revisada"
			end,
			tone = "ghost",
			leading = ui.show(reviewed, function(): Node
				return StatusCircle.view(function(): StatusCircle.Status
					return if reviewed() then "done" else "new"
				end, 14)
			end),
			on_click = function()
				dispatch("toggle_displayed_review")
			end,
		}
	end)
	return ui.row {
		id = "guide-actions",
		w_full = true,
		shrink = 0,
		items = "center",
		justify = "start",
		gap = "$space.3",
		flex_wrap = true,
		primary,
		previous,
		review,
	}
end

return {
	view = view,
	actions = actions,
}
