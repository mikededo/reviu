--!strict
-- Diff row renderers: hunk headers, unified lines, split pairs and file notes.

local Metrics = require("../ds/metrics")
local Button = require("../ds/button")
local Hatch = require("../ds/hatch")
local Icon = require("../ds/icon")
local rv = require("./row_view")
local Comments = require("./comments")

type HunkHeader = rv.HunkHeader
type Line = rv.Line
type SplitLine = rv.SplitLine
type SideLine = rv.SideLine
type Note = rv.Note
type Layout = "split" | "unified"
type Inset = string | number | (() -> number)

export type SyntaxPaint = { [string]: { rv.SyntaxSpan } }

export type Env = {
	generation: () -> number,
	row_index: () -> number,
	layout: Layout,
	-- The workspace the rows belong to.
	scope: string,
	attach_top: boolean,
	preview: boolean?,
	syntax: SyntaxPaint?,
	dispatch: ((string, any?) -> ())?,
	on_expand: (() -> ())?,
	on_visible: ((boolean, Element) -> ())?,
	line_ref: any?,
	on_gutter: ((row: number?, side: string, shift: boolean) -> ())?,
	old_selected: (() -> boolean)?,
	new_selected: (() -> boolean)?,
}

local syntax_version = ui.shared("app.syntax.version", 0)
local line_code = ui.computed(function(): number
	return (ui.theme.get("reviu.font.line.code") :: number?) or 19
end)

local function syntax_margin(): number
	return 4 * line_code:get()
end

local LINE_H = "$reviu.font.line.code"
-- JetBrains Mono sits one point high in the 19 pt line box. Keep fills on stationary cells.
local INK_Y = 1
local CODE_SIZE = "$reviu.font.size.12"
local GUTTER_W = "$reviu.size.gutter"
local CODE_PAD_R = "$space.6"
local TEXT_COLOR = "$reviu.syntax.text"
local WHITESPACE_FADE = 0.75
local MOVED_OPACITY = 0.84

local function treatment_opacity(treatment: rv.Treatment): number?
	if treatment == "whitespace" then
		return WHITESPACE_FADE
	elseif treatment == "moved" then
		return MOVED_OPACITY
	end
	return nil
end

local TOKEN_COLOR: { [string]: string } = {
	["keyword"] = "$reviu.syntax.keyword",
	["string"] = "$reviu.syntax.string",
	["type"] = "$reviu.syntax.type",
	["function"] = "$reviu.syntax.function",
	["number"] = "$reviu.syntax.number",
	["comment"] = "$reviu.syntax.comment",
	["tag"] = "$reviu.syntax.tag",
	["attribute"] = "$reviu.syntax.attribute",
	["property"] = "$reviu.syntax.property",
}

local function kind_colors(kind: rv.LineKind): (string?, string?, string)
	local bg: string? = nil
	local gut: string? = nil
	local ink = "$text.disabled"
	if kind == "added" then
		bg = "$reviu.add.bg"
		gut = "$reviu.add.gut"
		ink = "$reviu.add"
	elseif kind == "removed" then
		bg = "$reviu.del.bg"
		gut = "$reviu.del.gut"
		ink = "$reviu.del"
	end
	return bg, gut, ink
end

local function token_color(token: string?): string
	if token then
		return TOKEN_COLOR[token] or TEXT_COLOR
	end
	return TEXT_COLOR
end

-- Lines that do not wrap: the position they share and the room the longest one needs.
export type Across = { offset: State<number>, columns: number }

-- Past the insets of the code on both sides.
local ACROSS_SLACK = 32

local char_w = Metrics.code_char

-- Every line gets the same width, or the short ones would hold back the long ones.
local function scrolled(code: Node, across: Across): Node
	return ui.scroll_x {
		grow = 1,
		shrink = 1,
		basis = 0,
		min_w = 0,
		scrollbar = false,
		offset = across.offset,
		ui.row {
			min_w = function(): number
				return math.ceil(across.columns * char_w:get()) + ACROSS_SLACK
			end,
			shrink = 0,
			items = "start",
			code,
		},
	}
end

-- One position per file and workspace: it stays while its rows come and go.
local function file_offset(scope: string, path: string): State<number>
	return ui.state(`diff.across|{scope}|{path}`, 0)
end

-- As `view::longest_line` counts them.
local function columns_of(text: string): number
	local columns = 0
	for char in string.gmatch(rv.expand_tabs(text), utf8.charpattern) do
		columns += if #char > 1 then 2 else 1
	end
	return columns
end

local function code_props(pl: Inset?, wrap: boolean): { [any]: any }
	if not wrap then
		return {
			literal = true,
			grow = 1,
			shrink = 0,
			pl = pl,
			pr = CODE_PAD_R,
			y = INK_Y,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = CODE_SIZE,
			line_height = LINE_H,
			color = TEXT_COLOR,
			wrap = false,
		}
	end
	return {
		literal = true,
		grow = 1,
		shrink = 1,
		basis = 0,
		min_w = 0,
		pl = pl,
		pr = CODE_PAD_R,
		y = INK_Y,
		font = "$font.mono",
		weight = "$font.weight.light",
		text_size = CODE_SIZE,
		line_height = LINE_H,
		color = TEXT_COLOR,
		wrap = true,
	}
end

local function mark_background(kind: rv.LineKind): string?
	if kind == "added" then
		return "$reviu.add.gut"
	elseif kind == "removed" then
		return "$reviu.del.gut"
	end
	return nil
end

local function paint_code(
	text: string,
	spans: { rv.SyntaxSpan }?,
	marks: { rv.TextMark }?,
	pl: Inset?,
	wrap: boolean,
	mark_bg: string?,
	base: { [any]: any }?,
	opacity: number?
): Node
	local display = rv.expand_tabs(text)
	local props = base or code_props(pl, wrap)
	if opacity ~= nil then
		props.opacity = opacity
	end
	local length = #display
	if length == 0 then
		props[1] = ""
		return ui.text(props)
	end
	local span_list: { rv.SyntaxSpan } = if spans ~= nil then spans else {}
	local mark_list: { rv.TextMark } = if marks ~= nil then marks else {}
	local has_spans = #span_list > 0
	local has_marks = #mark_list > 0 and mark_bg ~= nil
	if not has_marks then
		if not has_spans then
			props[1] = display
			return ui.text(props)
		end
		local at = 1
		for _, span in span_list do
			local token = span.token or ""
			local start = math.floor(span.start) + 1
			local finish = math.floor(span.finish)
			if start < 1 then
				start = 1
			end
			if start > length + 1 then
				start = length + 1
			end
			if finish > length then
				finish = length
			end
			local from = math.max(start, at)
			if from > at then
				table.insert(props, ui.span { string.sub(display, at, from - 1), literal = true })
				at = from
			end
			if finish >= from and from <= length then
				table.insert(props, ui.span {
					string.sub(display, from, finish),
					literal = true,
					color = token_color(token),
					italic = token == "comment",
				})
				at = finish + 1
			end
		end
		if at <= length then
			table.insert(props, ui.span { string.sub(display, at), literal = true })
		end
		return ui.rich(props)
	end
	local function cut(value: number): number
		local at = math.floor(value)
		if at < 0 then
			return 0
		elseif at > length then
			return length
		end
		return at
	end
	local cuts = { 0, length }
	if has_spans then
		for _, span in span_list do
			local from, to = cut(span.start), cut(span.finish)
			if from < to then
				table.insert(cuts, from)
				table.insert(cuts, to)
			end
		end
	end
	for _, mark in mark_list do
		local from, to = cut(mark.start), cut(mark.finish)
		if from < to then
			table.insert(cuts, from)
			table.insert(cuts, to)
		end
	end
	table.sort(cuts)
	local points = { cuts[1] }
	for index = 2, #cuts do
		if cuts[index] ~= points[#points] then
			table.insert(points, cuts[index])
		end
	end
	local span_index = if has_spans then 1 else 0
	local mark_index = 1
	local function token_at(at: number): string?
		if span_index == 0 then
			return nil
		end
		while span_index <= #span_list do
			local span = span_list[span_index]
			local from, to = cut(span.start), cut(span.finish)
			if to <= at then
				span_index += 1
			elseif from <= at then
				return span.token or ""
			else
				return nil
			end
		end
		return nil
	end
	local function marked(at: number): boolean
		while mark_index <= #mark_list do
			local mark = mark_list[mark_index]
			local from, to = cut(mark.start), cut(mark.finish)
			if to <= at then
				mark_index += 1
			elseif from <= at then
				return true
			else
				return false
			end
		end
		return false
	end
	for index = 1, #points - 1 do
		local from, to = points[index], points[index + 1]
		if from < to then
			local token = token_at(from)
			table.insert(props, ui.span {
				string.sub(display, from + 1, to),
				literal = true,
				color = token_color(token),
				italic = token == "comment",
				bg = if marked(from) then mark_bg else nil,
			})
		end
	end
	return ui.rich(props)
end

local function render_code(
	text: string,
	spans: { rv.SyntaxSpan }?,
	pl: Inset?,
	across: Across?,
	marks: { rv.TextMark }?,
	kind: rv.LineKind?,
	treatment: rv.Treatment?
): Node
	local code = paint_code(
		text,
		spans,
		marks,
		pl,
		across == nil,
		if kind then mark_background(kind) else nil,
		nil,
		if treatment then treatment_opacity(treatment) else nil
	)
	return if across then scrolled(code, across) else code
end

local function code_text(
	text: string,
	spans: { rv.SyntaxSpan }?,
	marks: { rv.TextMark }?,
	pl: Inset?,
	row: rv.RowView?,
	side: string?,
	env: Env,
	wrap: boolean,
	mark_bg: string?,
	opacity: number?
): Node
	local slot = side or "unified"
	local paint = env.syntax
	if env.preview then
		return paint_code(text, spans or (paint and paint[slot]), marks, pl, wrap, mark_bg, nil, opacity)
	end
	local row_number = if row then row.row else nil
	if row_number == nil or spans ~= nil or text == "" then
		return paint_code(text, spans, marks, pl, wrap, mark_bg, nil, opacity)
	end
	local function current_row_number(): number
		return env.row_index()
	end
	local built_version = syntax_version:peek()
	local near = ui.use_state(false)
	local function spans_of(payload: any): { rv.SyntaxSpan }?
		if type(payload) ~= "table" then
			return nil
		end
		if side == nil then
			return payload.spans
		end
		local part = payload[side]
		if type(part) == "table" then
			return part.spans
		end
		return nil
	end
	-- A missing list is pending. An empty list is a finished plain line.
	local resolved: { rv.SyntaxSpan }? = nil
	return ui.presence(function(): string
		if resolved == nil and near:get() and syntax_version:get() ~= built_version then
			resolved = spans_of(ui.call_sync("diff.row", current_row_number()))
			if resolved and paint then
				paint[slot] = resolved
			end
		end
		return if resolved ~= nil and #resolved > 0 then "colored" else `plain:{line_code:get()}`
	end, function(mode: string): Node
		if mode == "colored" then
			return paint_code(text, resolved, marks, pl, wrap, mark_bg, nil, opacity)
		end
		local props = code_props(pl, wrap)
		props.visible_margin = syntax_margin()
		props.on_visible = function(visible: boolean)
			near:set(visible)
		end
		if marks and #marks > 0 and mark_bg ~= nil then
			return paint_code(text, nil, marks, pl, wrap, mark_bg, props, opacity)
		end
		if opacity ~= nil then
			props.opacity = opacity
		end
		props[1] = rv.expand_tabs(text)
		return ui.text(props)
	end)
end

local function row_code(
	text: string,
	spans: { rv.SyntaxSpan }?,
	marks: { rv.TextMark }?,
	pl: Inset?,
	row: Line | SplitLine,
	side: string?,
	env: Env,
	kind: rv.LineKind,
	treatment: rv.Treatment
): Node
	local across = row.across
	local code = code_text(
		text,
		spans,
		marks,
		pl,
		row,
		side,
		env,
		across == nil,
		mark_background(kind),
		treatment_opacity(treatment)
	)
	if across == nil then
		return code
	end
	return scrolled(code, { offset = file_offset(env.scope, across.path), columns = across.columns })
end

-- Leave enough room after the context action for a meaningful range.
local RANGE_MIN_WIDTH = 340

local function hunk(row: HunkHeader | rv.Tail | rv.SeenGap, env: Env): Node
	local tail = row.type == "tail"
	local seen = row.type == "seen_gap"
	local expandable = tail or row.omitted ~= nil
	local props: { [any]: any } = {
		w_full = true,
		h = ui.raw(28, "mockup .hk height 28px"),
		items = "center",
		gap = "$space.5",
		pl = if expandable then 0 else "$reviu.size.contentInset",
		pr = if tail then 0 else "$space.5",
		bg = "$reviu.hunk",
		border_sides = { if env.attach_top then 0 else 1, 0, 1, 0 },
		border_color = "$reviu.line",
		on_visible = env.on_visible,
		overflow = "hidden",
	}
	local compact = if expandable and not tail then ui.use_state(false) else nil
	if compact then
		props.on_resize = function(size: Size)
			compact:set(size.w < RANGE_MIN_WIDTH)
		end
	end
	if expandable then
		local label = if tail
			then "Expandir contexto hasta el final"
			elseif seen then "Mostrar líneas ya vistas"
			else "Expandir contexto"
		local count = row.omitted
		local detail = if count == nil
			then ""
			elseif seen then `{count} líneas`
			elseif count == 1 then "1 línea sin cambios"
			else `{count} líneas sin cambios`
		local control: Button.Props = {
			id = if env.preview
				then nil
				elseif seen then `expand-seen-{row.row}`
				else `expand-context-{row.row}`,
			label = if env.preview then nil else label,
			description = if not env.preview and count then detail else nil,
			h_full = true,
			rounded = 0,
			gap = "$space.3",
			pl = "$reviu.size.contentInset",
			max_w = "100%",
			shrink = 0,
			pr = "$space.5",
			items = "center",
			border_sides = { 0, 1, 0, 0 },
			border_color = "$reviu.line",
			bg = "transparent",
			color = "$reviu.accent.ink",
			hover = if env.preview then nil else { bg = "$reviu.accent.soft" },
			active = if env.preview then nil else { bg = "$pressed" },
			focus = if env.preview then nil else { outline = 2, outline_offset = -2, outline_color = "$focus.ring" },
			cursor = if env.preview then nil else "pointer",
			on_click = env.on_expand,
			Icon.view("unfold", 14),
			ui.rich {
				min_w = 0,
				shrink = 1,
				truncate = true,
				text_size = "$font.size.sm",
				ui.span { label },
				ui.span {
					function(): string
						if not count then
							return ""
						end
						if compact and compact:get() then
							return if count == 1 then " · 1 línea" else ` · {count} líneas`
						end
						return ` · {detail}`
					end,
					color = "$text.tertiary",
				},
			},
		}
		table.insert(props, if env.preview then ui.row(control) else Button(control))
	end
	if row.type == "tail" or row.type == "seen_gap" or row.text == "" then
		return ui.row(props)
	end
	local ranges, heading = rv.hunk_parts(row.text)
	table.insert(props, ui.text {
		ranges,
		hidden = compact,
		literal = true,
		min_w = 0,
		shrink = 1,
		truncate = true,
		font = "$font.mono",
		weight = "$font.weight.light",
		text_size = "$font.size.sm",
		color = "$text.tertiary",
	})
	if heading ~= "" then
		table.insert(props, ui.text {
			heading,
			hidden = compact,
			literal = true,
			shrink = 1,
			min_w = 0,
			truncate = true,
		font = "$font.mono",
		weight = "$font.weight.light",
		text_size = "$font.size.sm",
		color = "$text.secondary",
		})
	end
	return ui.row(props)
end

local function selection_overlay(id: string, selected: () -> boolean): Node
	return ui.div {
		id = id,
		absolute = true,
		top = 0,
		bottom = 0,
		left = 0,
		right = 0,
		pointer_events = "none",
		bg = "$reviu.mine.bg",
		border_sides = { 0, 0, 0, 2 },
		border_color = "$reviu.mine",
		opacity = function(): number
			return if selected() then 1 else 0
		end,
	}
end

local function number_cell(no: number?, digits: number): Node
	return ui.text {
		if no then tostring(no) else "",
		w = function(): number return Metrics.gutter(digits) end,
		shrink = 0,
		align = "right",
		y = INK_Y,
		pr = if digits >= 5 then "$space.1" else "$space.3",
		font = "$font.mono",
		weight = "$font.weight.light",
		text_size = "$font.size.sm",
		line_height = LINE_H,
		tabular = true,
		selectable = false,
	}
end

local function gutter(
	row: number?,
	side: string,
	no: number,
	kind: rv.LineKind,
	env: Env,
	cells: { Node }
): Node
	local _, bg, ink = kind_colors(kind)
	local selected = if side == "old" then env.old_selected else env.new_selected
	local divider = env.layout == "split" and side == "new"
	local props: { [any]: any } = {
		min_h = LINE_H,
		shrink = 0,
		p = 0,
		gap = 0,
		items = "start",
		justify = "start",
		rounded = 0,
		border_sides = if divider then { 0, 0, 0, 1 } else { 0, 0, 0, 0 },
		border_color = "$reviu.line",
		bg = function(): string
			return if selected and selected() then "$reviu.mine.bg" else bg or "$reviu.surface"
		end,
		color = function(): string
			return if selected and selected() then "$reviu.mine.text" else ink
		end,
		cells,
	}
	if env.preview then
		return ui.row(props)
	end
	props.id = if row ~= nil then `line-gutter-{side}-{row}` else nil
	props.label = `Comentar línea {no} ({if side == "old" then "anterior" else "nueva"})`
	props.cursor = "pointer"
	props.hover = { bg = "$hover" }
	props.active = { bg = "$pressed" }
	props.focus = { outline = 2, outline_color = "$focus.ring", outline_offset = -2 }
	props.on_drag = function() return Comments.drag_start(env.row_index(), side, env.generation()) end
	props.on_drag_end = Comments.clear_preview
	props.on_click = function(e: ClickEvent)
		if env.on_gutter and row then
			env.on_gutter(env.row_index(), side, e.shift == true)
		end
	end
	return ui.button(props)
end

local function newline_marker(indent: () -> number): Node
	return ui.text {
		"Sin salto de línea al final",
		pl = indent,
		pr = CODE_PAD_R,
		h = LINE_H,
		line_height = LINE_H,
		shrink = 0,
		min_w = 0,
		truncate = true,
		text_size = "$font.size.sm",
		color = "$text.tertiary",
		selectable = false,
	}
end

local function move_label(link: rv.MoveLink, row: Line | SplitLine, side: string, env: Env): Node
	local props: { [any]: any } = {
		absolute = true,
		right = 8,
		top = 0,
		h = LINE_H,
		max_w = "50%",
		min_w = 0,
		items = "center",
		px = "$space.3",
		bg = "$surface.raised",
		border = 1,
		border_color = "$reviu.line",
		rounded = "$radius.sm",
		color = "$text.secondary",
		font = "$font.sans",
		text_size = "$font.size.xs",
		selectable = false,
		z = 1,
	}
	props[1] = ui.text {
		link.label,
		literal = true,
		selectable = false,
		truncate = true,
		min_w = 0,
		shrink = 1,
		font = "$font.sans",
		text_size = "$font.size.xs",
		color = "$text.secondary",
	}
	if env.preview or not link.clickable then
		if env.preview then
			props.pointer_events = "none"
		end
		return ui.row(props)
	end
	local at = row.row
	props.id = if at ~= nil then `move-label-{at}-{side}` else nil
	props.label = link.label
	props.cursor = "pointer"
	props.hover = { bg = "$hover" }
	props.active = { bg = "$pressed" }
	props.focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" }
	props.on_click = function()
		if env.dispatch then
			env.dispatch("reveal_move", {
				path = link.path, side = link.side, line = link.line, label = link.label,
			})
		end
	end
	return ui.button(props)
end

local function underlay(bg: string?, opacity: number?): Node?
	if bg == nil or opacity == nil then
		return nil
	end
	return ui.div {
		absolute = true,
		top = 0,
		bottom = 0,
		left = 0,
		right = 0,
		bg = bg,
		opacity = opacity,
		pointer_events = "none",
	}
end

local function line(row: Line, env: Env): Node
	local bg = kind_colors(row.kind)
	local sign = ui.text {
		if row.kind == "added" then "+" elseif row.kind == "removed" then "−" else "",
		w = "$reviu.size.sign",
		shrink = 0,
		align = "center",
		font = "$font.mono",
		weight = "$font.weight.light",
		text_size = CODE_SIZE,
		line_height = LINE_H,
		bg = bg,
		selectable = false,
	}
	local old, new = env.old_selected, env.new_selected
	local margin: { Node } = {}
	local no = row.old_no or row.new_no
	if row.one_sided and no then
		local side = if row.old_no then "old" else "new"
		table.insert(margin, gutter(row.row, side, no, row.kind, env, { number_cell(no, row.digits), sign }))
	elseif row.old_no and row.new_no then
		table.insert(margin, gutter(row.row, "old", row.old_no, row.kind, env, { number_cell(row.old_no, row.digits) }))
		table.insert(margin, gutter(row.row, "new", row.new_no, row.kind, env, { number_cell(row.new_no, row.digits), sign }))
	elseif no then
		local side = if row.old_no then "old" else "new"
		table.insert(margin, gutter(row.row, side, no, row.kind, env, {
			number_cell(row.old_no, row.digits), number_cell(row.new_no, row.digits), sign,
		}))
	end
	local fade = treatment_opacity(row.treatment)
	local styled = fade ~= nil
	local code = row_code(
		row.text,
		row.spans,
		row.marks,
		"$reviu.space.3",
		row,
		nil,
		env,
		row.kind,
		row.treatment
	)
	local body: Node = code
	if styled or row.move_link ~= nil then
		body = ui.row {
			relative = true,
			grow = 1,
			shrink = 1,
			basis = 0,
			min_w = 0,
			items = "stretch",
			underlay(bg, fade),
			code,
			if row.move_link then move_label(row.move_link, row, "unified", env) else nil,
		}
	end
	local content = ui.row {
		ref = env.line_ref,
		relative = true,
		w_full = true,
		min_h = LINE_H,
		items = "stretch",
		bg = if styled or row.move_link ~= nil then nil else bg,
		on_drag_over = if env.preview then nil else function(payload) Comments.range_end(payload, env.row_index(), env.generation(), false) end,
		on_drag_leave = if env.preview then nil else function() Comments.leave_row(env.row_index(), env.generation()) end,
		on_drop = if env.preview then nil else function(payload) Comments.range_end(payload, env.row_index(), env.generation(), true) end,
		on_visible = env.on_visible,
		description = if row.treatment == "whitespace" then "Solo cambian los espacios" else nil,
		margin,
		body,
		if env.preview then nil else selection_overlay(`range-unified-{row.row}`, function(): boolean
			return (old ~= nil and old()) or (new ~= nil and new())
		end),
	}
	if not row.no_newline then
		return content
	end
	return ui.column {
		w_full = true,
		gap = 0,
		content,
		newline_marker(function(): number
			return Metrics.code_start(env.layout, row.one_sided, row.digits)
		end),
	}
end

local function side_gutter(side: SideLine?, row: SplitLine, name: string, env: Env): Node
	if side then
		return gutter(
			row.row,
			name,
			side.no,
			side.kind,
			env,
			{ number_cell(side.no, row.digits) }
		)
	end
	return ui.div(Hatch.fill {
		w = function(): number return Metrics.gutter(row.digits) end,
		shrink = 0,
		border_sides = if name == "new" then { 0, 0, 0, 1 } else { 0, 0, 0, 0 },
		border_color = "$reviu.line",
	})
end

local function side_code(side: SideLine?, row: SplitLine, side_name: string, env: Env): Node
	if not side then
		return ui.div(Hatch.fill({
			grow = 1,
			shrink = 1,
			basis = 0,
			min_w = 0,
		}, Metrics.gutter(row.digits)))
	end
	local bg = kind_colors(side.kind)
	local fade = treatment_opacity(side.treatment)
	local styled = fade ~= nil
	local code = row_code(
		side.text,
		side.spans,
		side.marks,
		"$reviu.space.compact",
		row,
		side_name,
		env,
		side.kind,
		side.treatment
	)
	local selected = if side_name == "left" then env.old_selected else env.new_selected
	return ui.row {
		bg = if styled then nil else bg,
		relative = true,
		id = if env.preview then nil else `split-{side_name}-{row.row}`,
		grow = 1,
		shrink = 1,
		basis = 0,
		min_w = 0,
		items = "stretch",
		description = if side.treatment == "whitespace" then "Solo cambian los espacios" else nil,
		underlay(bg, fade),
		code,
		if side.move_link then move_label(side.move_link, row, side_name, env) else nil,
		if selected then selection_overlay(`range-{side_name}-{row.row}`, selected) else nil,
	}
end

local function split(row: SplitLine, env: Env): Node
	local content = ui.row {
		ref = env.line_ref,
		w_full = true,
		min_h = LINE_H,
		items = "stretch",
		on_drag_over = if env.preview then nil else function(payload) Comments.range_end(payload, env.row_index(), env.generation(), false) end,
		on_drag_leave = if env.preview then nil else function() Comments.leave_row(env.row_index(), env.generation()) end,
		on_drop = if env.preview then nil else function(payload) Comments.range_end(payload, env.row_index(), env.generation(), true) end,
		on_visible = env.on_visible,
		side_gutter(row.left, row, "old", env),
		side_code(row.left, row, "left", env),
		side_gutter(row.right, row, "new", env),
		side_code(row.right, row, "right", env),
	}
	local left = row.left and row.left.no_newline
	local right = row.right and row.right.no_newline
	if not left and not right then
		return content
	end
	local function indent(): number
		return Metrics.code_start("split", row.one_sided, row.digits)
	end
	return ui.column {
		w_full = true,
		gap = 0,
		content,
		ui.row {
			w_full = true,
			gap = 0,
			ui.column { w = "50%", min_w = 0, if left then newline_marker(indent) else nil },
			ui.column { w = "50%", min_w = 0, if right then newline_marker(indent) else nil },
		},
	}
end

-- A held file's body is a short band of the hatch an empty side wears: the
-- header says why and offers to show it.
local HELD_LINES = 3

-- Against the right edge, ending where the header's controls end.
local function note(row: Note, env: Env): Node
	if row.note == "large" then
		return ui.div(Hatch.fill {
			id = if env.preview then nil else `held-body-{row.file}`,
			w_full = true,
			h = function(): number
				return line_code:get() * HELD_LINES
			end,
			on_visible = env.on_visible,
		})
	end
	local props: ContainerProps = {
		w_full = true,
		items = "center",
		justify = "end",
		gap = "$space.4",
		pl = "$reviu.size.contentInset",
		pr = "$space.5",
		py = "$space.3",
		on_visible = env.on_visible,
		ui.text {
			rv.note_label(row.note, row.lines),
			literal = true,
			min_w = 0,
			shrink = 1,
			truncate = true,
			font = "$font.sans",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
		},
	}
	return ui.row(props)
end

local function code_start(row: rv.RowView, layout: Layout): () -> number
	local one_sided, digits = false, nil
	if row.type == "line" or row.type == "split_line" then
		one_sided, digits = row.one_sided, row.digits
	end
	return function(): number
		return Metrics.code_start(layout, one_sided, digits)
	end
end

local function render(row: rv.RowView, env: Env): Node?
	if row.type == "hunk_header" or row.type == "tail" or row.type == "seen_gap" then
		return hunk(row, env)
	elseif row.type == "line" then
		return line(row, env)
	elseif row.type == "split_line" then
		return split(row, env)
	elseif row.type == "note" then
		return note(row, env)
	end
	return nil
end

return {
	render = render,
	code_start = code_start,
	render_code = render_code,
	columns_of = columns_of,
	char_w = function(): number
		return char_w:get()
	end,
	LINE_H = LINE_H,
	GUTTER_W = GUTTER_W,
	CODE_SIZE = CODE_SIZE,
}
