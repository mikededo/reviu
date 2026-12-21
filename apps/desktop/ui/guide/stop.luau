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

-- Past this the boxes of a diagram drift apart and images lose their detail. A table is
-- text, and text takes the whole page.
local FIGURE_MAX_W = 1120

-- Decisions and questions are short notes: past these widths they sit side by side.
local NOTES_GAP_X = 64
local NOTES_GAP_Y = 22
local NOTES_GROUP_GAP = 40

-- How many columns of notes fit in the page.
local function columns(inner: number): number
	if inner >= 1400 then
		return 3
	elseif inner >= 880 then
		return 2
	end
	return 1
end

local BODY = {
	text_size = ui.raw(15, "guide body size"),
	line_height = ui.raw(24, "guide body line height 1.6"),
	color = "$text.primary",
}

local BODY_SECONDARY = {
	text_size = ui.raw(15, "guide body size"),
	line_height = ui.raw(24, "guide body line height 1.6"),
	color = "$text.secondary",
}

local LEAD = {
	text_size = ui.raw(17, "lead size"),
	line_height = ui.raw(26.35, "lead line height 1.55"),
	color = "$text.primary",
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
}

local REASON = {
	text_size = "$font.size.md",
	line_height = ui.raw(19, "reason line height"),
	color = "$text.tertiary",
}

local SOURCE = {
	text_size = "$font.size.md",
	line_height = ui.raw(19, "source line height"),
	color = "$text.tertiary",
}

local function open_images(visual: any, index: number)
	if type(visual) == "table" and type(visual.items) == "table" then
		ImageOverlay.open(visual.items, index)
	end
end

local function visual_block(visual: any, props: Props, point: string?, title: string?): Node
	local limit = if type(visual) == "table" and visual.type == "table" then math.huge else FIGURE_MAX_W
	local node = ui.column {
		w_full = true,
		max_w = if limit < math.huge then limit else nil,
		items = "stretch",
		Visual.view {
			visual = visual,
			width = function(): number
				return math.min(props.inner(), limit)
			end,
			on_open_image = function(index: number)
				open_images(visual, index)
			end,
		},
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
				font = "$font.mono",
				weight = "$font.weight.light",
				text_size = "$reviu.font.size.12",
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
		items = "stretch",
		gap = ui.raw(28, "space between a text and its figure"),
		text,
		visual_block(visual, props, point, title),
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
		button_top = 6,
		content = ui.column {
			w_full = true,
			items = "start",
			gap = "$space.6",
			Prose.rich(title, {
				text_size = ui.raw(32, "stop and overview title size"),
				line_height = ui.raw(36.8, "stop title line height 1.15"),
				color = "$text.primary",
				weight = "$font.weight.semibold",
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
		content = ui.column(props_table),
	}
end

local function question_block(question: any, props: Props): Node
	return Prose.commentable {
		read = props.read,
		dispatch = props.dispatch,
		point = tostring(question.id or ""),
		title = tostring(question.title or ""),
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

-- A titled group of notes, laid out in rows of `count`.
local function notes_group(title: string, color: string?, blocks: { Node }, count: number): Node
	local group: { [any]: any } = {
		w_full = true,
		items = "stretch",
		gap = NOTES_GAP_Y,
		group_heading(title, color),
	}
	for first = 1, #blocks, count do
		local row: { [any]: any } = { w_full = true, items = "start", gap = NOTES_GAP_X }
		for index = first, first + count - 1 do
			table.insert(row, ui.column { grow = 1, shrink = 1, basis = 0, min_w = 0, blocks[index] })
		end
		table.insert(group, ui.row(row))
	end
	return ui.column(group)
end

-- Decisions and questions share the width of the page. Each takes the columns it can
-- fill, so a stop with one of each does not leave a hole beside them.
local function notes_row(decisions: { any }, questions: { any }, props: Props): Node?
	if #decisions == 0 and #questions == 0 then
		return nil
	end
	local function decisions_group(count: number): Node
		local blocks: { Node } = {}
		for _, decision in decisions do
			table.insert(blocks, decision_block(decision, props))
		end
		return notes_group("Decisiones del agente", nil, blocks, count)
	end
	local function questions_group(count: number): Node
		local blocks: { Node } = {}
		for _, question in questions do
			table.insert(blocks, question_block(question, props))
		end
		return notes_group("Preguntas del agente", "$warning", blocks, count)
	end
	local function share(count: number, group: Node): Node
		return ui.column { grow = count, shrink = 1, basis = 0, min_w = 0, group }
	end
	local function laid_out(available: number): Node
		if #questions == 0 then
			return decisions_group(math.min(available, #decisions))
		elseif #decisions == 0 then
			return questions_group(math.min(available, #questions))
		elseif available == 1 then
			return ui.column {
				w_full = true,
				items = "stretch",
				gap = NOTES_GROUP_GAP,
				decisions_group(1),
				questions_group(1),
			}
		end
		local for_decisions = math.min(available - 1, #decisions)
		local for_questions = math.min(available - for_decisions, #questions)
		return ui.row {
			w_full = true,
			items = "start",
			gap = NOTES_GAP_X,
			share(for_decisions, decisions_group(for_decisions)),
			share(for_questions, questions_group(for_questions)),
		}
	end
	-- Only the notes are laid out again when the width changes: the rest of the stop keeps
	-- what the reader has open.
	return ui.switch(function(): string
		return tostring(columns(props.inner()))
	end, {
		["1"] = function(): Node
			return laid_out(1)
		end,
		["2"] = function(): Node
			return laid_out(2)
		end,
		["3"] = function(): Node
			return laid_out(3)
		end,
	})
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
	local notes = notes_row(decisions, questions, props)
	if notes ~= nil then
		table.insert(groups, notes)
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
		gap = NOTES_GROUP_GAP,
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
		gap = props.block_gap,
	}
	for _, child in children do
		table.insert(props_table, child)
	end
	return ui.column(props_table)
end

-- Under the page and the rail rather than in the page: the next step is always
-- in the same place, at the right edge, with where the reader is on the left.
-- `covered` is how far the comments drawer reaches over the right edge. The
-- actions move clear of it as far as the room left beside the position goes;
-- past that the drawer slides over them as it does over the page, so they
-- never jump and never squeeze the bar. Anterior and the review keep their
-- room while they don't show, so the actions are as wide on every stop.
local POSITION_ROOM = 64

local function actions(
	read: () -> any,
	dispatch: Dispatch,
	left: number,
	pad: () -> number,
	covered: () -> number
): Node
	local bar_width = ui.use_state(0)
	local buttons_width = ui.use_state(0)
	local function right(): number
		local room = bar_width:get() - left - pad() - POSITION_ROOM - buttons_width:get()
		return pad() + math.min(covered(), math.max(0, room))
	end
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
		key = "N",
		-- As wide on the last stop as on the others.
		room = "Leída y siguiente",
		on_click = function()
			dispatch("read_and_next")
		end,
	}
	local previous = ui.div {
		shrink = 0,
		invisible = function(): boolean
			return current_index() <= 1
		end,
		Pill {
			id = "guide-previous",
			text = "Anterior",
			tone = "ghost",
			key = "K",
			on_click = function()
				dispatch("prev_stop")
			end,
		},
	}
	local review = ui.show(can_review, function(): Node
		return ui.div {
			shrink = 0,
			invisible = function(): boolean
				return not is_last()
			end,
			Pill {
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
			},
		}
	end)
	local position = ui.text {
		id = "guide-position",
		function(): string
			local total = #rail()
			return if total > 0 then `{current_index()} de {total}` else ""
		end,
		literal = true,
		text_size = "$font.size.sm",
		color = "$text.tertiary",
		tabular = true,
		wrap = false,
		shrink = 0,
	}
	return ui.row {
		id = "guide-actions",
		w_full = true,
		shrink = 0,
		pl = left,
		pr = right,
		on_resize = function(size: Size)
			bar_width:set(math.floor(size.w + 0.5))
		end,
		py = "$reviu.space.compact",
		border_sides = { 1, 0, 0, 0 },
		border_color = "$border",
		items = "center",
		justify = "between",
		gap = "$space.3",
		position,
		ui.row {
			items = "center",
			justify = "end",
			gap = "$space.3",
			shrink = 0,
			on_resize = function(size: Size)
				buttons_width:set(math.floor(size.w + 0.5))
			end,
			previous,
			review,
			primary,
		},
	}
end

return {
	view = view,
	actions = actions,
}
