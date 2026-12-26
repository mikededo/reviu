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

export type FindMarks = {
	unified: { rv.FindMark }?,
	left: { rv.FindMark }?,
	right: { rv.FindMark }?,
}

export type Env = {
	generation: () -> number,
	row_index: () -> number,
	layout: Layout,
	find: (() -> FindMarks?)?,
	-- The workspace the rows belong to.
	scope: string,
	attach_top: boolean,
	viewport_width: (() -> number?)?,
	preview: boolean?,
	syntax: SyntaxPaint?,
	dispatch: ((string, any?) -> ())?,
	on_expand: ((kind: string, identity: rv.FoldId) -> ())?,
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
local function scrolled(code: Node, across: Across, id: string?): Node
	return ui.scroll_x {
		id = id,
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

local function code_props(pl: Inset?, wrap: boolean, id: string?): { [any]: any }
	if not wrap then
		return {
			id = id,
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
		id = id,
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

local function faded_color(token: string, opacity: number): () -> string
	return function(): string
		local hex = ui.theme.get(string.sub(token, 2)) :: string
		local alpha = tonumber(string.sub(hex, 8, 9), 16) or 255
		return string.format("%s%02x", string.sub(hex, 1, 7), math.round(alpha * opacity))
	end
end

local function paint_display(
	display: string,
	spans: { rv.SyntaxSpan }?,
	marks: { rv.TextMark }?,
	find_marks: { rv.FindMark }?,
	props: { [any]: any },
	mark_bg: string?,
	opacity: number?
): Node
	local has_find_marks = find_marks ~= nil and #find_marks > 0
	-- The current match keeps its strength, so its line fades by runs.
	local fade_runs = opacity ~= nil and has_find_marks
	if not fade_runs then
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
	local has_word_marks = #mark_list > 0 and mark_bg ~= nil
	local has_marks = has_word_marks or has_find_marks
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
	if has_word_marks then
		for _, mark in mark_list do
			local from, to = cut(mark.start), cut(mark.finish)
			if from < to then
				table.insert(cuts, from)
				table.insert(cuts, to)
			end
		end
	end
	if find_marks then
		for _, mark in find_marks do
			local from, to = cut(mark.start), cut(mark.finish)
			if from < to then
				table.insert(cuts, from)
				table.insert(cuts, to)
			end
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
	local find_index = 1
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
		if not has_word_marks then
			return false
		end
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
	local function find_color(at: number): string?
		if not find_marks then
			return nil
		end
		while find_index <= #find_marks do
			local mark = find_marks[find_index]
			local from, to = cut(mark.start), cut(mark.finish)
			if to <= at then
				find_index += 1
			elseif from <= at then
				return if mark.current then "$accent" else "$reviu.match"
			else
				return nil
			end
		end
		return nil
	end
	for index = 1, #points - 1 do
		local from, to = points[index], points[index + 1]
		if from < to then
			local token = token_at(from)
			local match_bg = find_color(from)
			local current = match_bg == "$accent"
			local ink = if current then "$accent.text" else token_color(token)
			local bg = match_bg or (if marked(from) then mark_bg else nil)
			local fade = if fade_runs and not current then opacity else nil
			table.insert(props, ui.span {
				string.sub(display, from + 1, to),
				literal = true,
				color = if fade then faded_color(ink, fade) else ink,
				italic = not current and token == "comment",
				bg = if fade and bg and not match_bg then faded_color(bg, fade) else bg,
				underline_color = if match_bg == "$reviu.match" then "$accent" else nil,
				underline_thickness = if match_bg == "$reviu.match" then 1 else nil,
			})
		end
	end
	return ui.rich(props)
end

local function clip_spans(spans: { rv.SyntaxSpan }?, from: number, to: number): { rv.SyntaxSpan }?
	if spans == nil then
		return nil
	end
	local out: { rv.SyntaxSpan } = {}
	for _, span in spans do
		local start = math.max(span.start, from)
		local finish = math.min(span.finish, to)
		if start < finish then
			table.insert(out, { start = start - from, finish = finish - from, token = span.token })
		end
	end
	return out
end

local function clip_marks(marks: { rv.TextMark }?, from: number, to: number): { rv.TextMark }?
	if marks == nil then
		return nil
	end
	local out: { rv.TextMark } = {}
	for _, mark in marks do
		local start = math.max(mark.start, from)
		local finish = math.min(mark.finish, to)
		if start < finish then
			table.insert(out, { start = start - from, finish = finish - from })
		end
	end
	return out
end

local function length_px(value: any, fallback: number): number
	if type(value) == "number" then
		return value
	end
	if type(value) == "string" and string.sub(value, 1, 1) == "$" then
		local resolved = ui.theme.get(string.sub(value, 2))
		if type(resolved) == "number" then
			return resolved
		end
	end
	return fallback
end

local function clip_find_marks(marks: { rv.FindMark }?, from: number): { rv.FindMark }?
	if marks == nil then
		return nil
	end
	local out: { rv.FindMark } = {}
	for _, mark in marks do
		if mark.finish > from then
			table.insert(out, { start = math.max(mark.start, from) - from, finish = mark.finish - from, current = mark.current })
		end
	end
	return out
end

local function paint_code(
	text: string,
	spans: { rv.SyntaxSpan }?,
	marks: { rv.TextMark }?,
	find_marks: { rv.FindMark }?,
	pl: Inset?,
	wrap: boolean,
	mark_bg: string?,
	base: { [any]: any }?,
	opacity: number?,
	width: (() -> number?)?
): Node
	local _, display, columns = rv.code_parts(text, wrap)
	local washes: { Node } = {}
	local props = if base ~= nil then table.clone(base) else code_props(pl, wrap)
	if columns > 0 then
		-- A reactive inset changes layout in place. The code keeps one leaf
		-- and the same byte offsets at every width, including while selected.
		local left = length_px(props.pl, 0)
		local right = length_px(props.pr, 0)
		local function indent_width(): number
			local char = char_w:get()
			local available = if width then width() else nil
			local cap = if available and char > 0
				then math.max(0, math.floor((available - left - right) / (2 * char)))
				else columns
			return math.min(columns, cap) * char
		end
		props.pl = function(): number return left + indent_width() end
		-- Matches of the indentation itself: it is not text, so nothing
		-- else would show them.
		for _, mark in find_marks or {} do
			if mark.start < columns then
				local from, to = mark.start / columns, math.min(mark.finish, columns) / columns
				table.insert(washes, ui.div {
					absolute = true,
					top = 0,
					left = function(): number return left + from * indent_width() end,
					w = function(): number return (to - from) * indent_width() end,
					h = LINE_H,
					bg = if mark.current then "$accent" else "$reviu.match",
					pointer_events = "none",
				})
			end
		end
		local display_len = #display
		spans = clip_spans(spans, columns, columns + display_len)
		marks = clip_marks(marks, columns, columns + display_len)
		find_marks = clip_find_marks(find_marks, columns)
	end
	local code = paint_display(display, spans, marks, find_marks, props, mark_bg, opacity)
	if #washes == 0 then
		return code
	end
	return ui.row { relative = true, grow = 1, shrink = 1, basis = 0, min_w = 0, items = "start", code, washes }
end

local function render_code(
	text: string,
	spans: { rv.SyntaxSpan }?,
	pl: Inset?,
	across: Across?,
	marks: { rv.TextMark }?,
	kind: rv.LineKind?,
	treatment: rv.Treatment?,
	width: (() -> number?)?
): Node
	local code = paint_code(
		text,
		spans,
		marks,
		nil,
		pl,
		across == nil,
		if kind then mark_background(kind) else nil,
		nil,
		if treatment then treatment_opacity(treatment) else nil,
		width
	)
	return if across then scrolled(code, across, nil) else code
end

local function code_text(
	text: string,
	spans: { rv.SyntaxSpan }?,
	marks: { rv.TextMark }?,
	find_marks: { rv.FindMark }?,
	id: string?,
	pl: Inset?,
	row: rv.RowView?,
	side: string?,
	env: Env,
	wrap: boolean,
	mark_bg: string?,
	opacity: number?,
	width: (() -> number?)?
): Node
	local slot = side or "unified"
	local paint = env.syntax
	spans = spans or (paint and paint[slot])
	if env.preview or not row or row.row == nil or spans ~= nil or text == "" then
		return paint_code(text, spans, marks, find_marks, pl, wrap, mark_bg, if id then code_props(pl, wrap, id) else nil, opacity, width)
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
			return paint_code(text, resolved, marks, find_marks, pl, wrap, mark_bg, if id then code_props(pl, wrap, id) else nil, opacity, width)
		end
		local props = code_props(pl, wrap, id)
		props.visible_margin = syntax_margin()
		props.on_visible = function(visible: boolean)
			near:set(visible)
		end
		return paint_code(text, nil, marks, find_marks, pl, wrap, mark_bg, props, opacity, width)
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
	local slot = side or "unified"
	local function body_width(): number?
		local viewport = if env.viewport_width then env.viewport_width() else nil
		if not viewport or viewport <= 0 then
			return nil
		end
		if row.type == "split_line" then
			return viewport / 2 - Metrics.gutter(row.digits)
		end
		local gutters = if row.one_sided then 1 else 2
		return viewport - gutters * Metrics.gutter(row.digits) - length_px("$reviu.size.sign", 0)
	end
	local function build(found: { rv.FindMark }?): Node
		local target: string? = nil
		if found then
			for _, mark in found do
				if mark.current then
					target = `{slot}-{env.row_index()}`
					break
				end
			end
		end
		local code = code_text(
			text, spans, marks, found, if target then `find-code-{target}` else nil,
			pl, row, side, env, across == nil, mark_background(kind), treatment_opacity(treatment), body_width
		)
		if across == nil then
			return code
		end
		return scrolled(code, { offset = file_offset(env.scope, across.path), columns = across.columns }, if target then `find-across-{target}` else nil)
	end
	local find = env.find
	if not find then
		return build(nil)
	end
	local function cell_marks(): { rv.FindMark }?
		local found = find()
		local cell = if not found then nil elseif side == nil then found.unified
			elseif side == "left" then found.left else found.right
		return if cell and #cell > 0 then cell else nil
	end
	return ui.show(function(): boolean
		return cell_marks() ~= nil
	end, function(): Node
		local found: { rv.FindMark }? = nil
		return ui.presence(function(): string
			found = cell_marks()
			if not found then
				return ""
			end
			local key = {}
			for _, mark in found do
				table.insert(key, `{mark.start}:{mark.finish}:{mark.current}`)
			end
			return table.concat(key, "|")
		end, function(_key: string): Node
			return build(found)
		end)
	end, function(): Node
		return build(nil)
	end)
end

-- Where the current match is drawn. Wrapped code leaves its indentation out
-- of the text, so a match inside it lands on the first character.
local function match_box(row: number, marks: any, visible_right: number, payload: rv.RowView?): any
	if type(marks) ~= "table" or not payload or (payload.type ~= "line" and payload.type ~= "split_line") then
		return nil
	end
	local function indent(slot: string): number
		local source: any = if payload.type == "split_line" then (payload :: any)[slot] else payload
		local _, _, columns = rv.code_parts(if source then source.text else "", payload.across == nil)
		return columns
	end
	local reachable: any = nil
	local partial: any = nil
	local fallback: any = nil
	for _, slot in { "unified", "right", "left" } do
		for _, mark in marks[slot] or {} do
			if mark.current then
				local columns = indent(slot)
				local start = math.max(0, mark.start - columns)
				local box = ui.call_sync("diff.find.box", {
					id = `find-code-{slot}-{row}`,
					viewport = `find-across-{slot}-{row}`,
					start = start,
					finish = math.max(start + 1, mark.finish - columns),
				})
				if type(box) == "table" then
					local left = box.left or -math.huge
					local right = math.min(box.right or visible_right, visible_right)
					local available = right - left
					if box.x >= left and (box.x + box.width <= right or (box.width > available and box.x < right)) then
						return box
					end
					if box.left and available > 0 then
						if box.width <= available then
							reachable = reachable or box
						else
							partial = partial or box
						end
					end
					fallback = fallback or box
				end
			end
		end
	end
	return reachable or partial or fallback
end

local function reveal_match_across(scope: string, path: string, box: any, visible_right: number): boolean
	local left = box.left
	if type(left) ~= "number" or type(box.right) ~= "number" then
		return false
	end
	local right = math.min(box.right, visible_right)
	if right <= left then
		return false
	end
	local delta = if box.x < left then box.x - left
		elseif box.width > right - left then (if box.x >= right then box.x - left else 0)
		elseif box.x + box.width > right then box.x + box.width - right else 0
	if math.abs(delta) <= 0.5 then
		return false
	end
	local offset = file_offset(scope, path)
	local before = offset:peek()
	offset:set(math.max(0, before + delta))
	return before ~= offset:peek()
end

-- Leave enough room after the context action for a meaningful range.
local RANGE_MIN_WIDTH = 340

local function hunk(row: HunkHeader | rv.Tail | rv.SeenGap | rv.Fold, env: Env): Node
	local fold_row = if row.type == "fold" then row else nil
	local fold = fold_row ~= nil
	local tail = row.type == "tail"
	local seen = row.type == "seen_gap"
	local expandable = if fold_row ~= nil
		then fold_row.context or fold_row.seen ~= nil
		elseif tail or seen then true
		elseif row.type == "hunk_header" then row.omitted ~= nil
		else false
	local props: { [any]: any } = {
		w_full = true,
		h = ui.raw(22, "fold row height"),
		items = "center",
		gap = "$space.5",
		pl = if expandable then 0 else "$reviu.size.contentInset",
		pr = if tail or fold then 0 else "$space.5",
		bg = "$surface.sunken",
		border_sides = { if env.attach_top then 0 else 1, 0, 1, 0 },
		border_color = "$reviu.line",
		on_visible = env.on_visible,
		overflow = "hidden",
	}
	local width = ui.use_state(math.huge)
	local compact = if expandable and not tail then ui.computed(function(): boolean
		return width:get() < RANGE_MIN_WIDTH
	end) else nil
	if expandable then
		props.on_resize = function(size: Size)
			width:set(size.w)
		end
	end
	local function control(
		kind: string,
		label: string,
		count: number?,
		detail: string,
		id: string?
	): Node
		local control_props: Button.Props = {
			id = if env.preview then nil else id,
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
			color = "$text.secondary",
			hover = if env.preview then nil else { bg = "$reviu.accent.soft" },
			active = if env.preview then nil else { bg = "$pressed" },
			focus = if env.preview then nil else { outline = 2, outline_offset = -2, outline_color = "$focus.ring" },
			cursor = if env.preview then nil else "pointer",
			on_click = if env.preview then nil else function()
				if env.on_expand and row.identity then
					env.on_expand(kind, row.identity)
				end
			end,
			Icon.view("unfold", 14),
			ui.rich {
				min_w = 0,
				shrink = 1,
				truncate = true,
				text_size = "$font.size.sm",
				ui.span {
					function(): string
						if fold and width:get() < 300 then
							return if kind == "seen" then "Ya vistas" else "Contexto"
						end
						return label
					end,
				},
				ui.span {
					function(): string
						if not count then
							return ""
						end
						if fold then
							return if width:get() < RANGE_MIN_WIDTH then "" else ` · {detail}`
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
		return if env.preview then ui.row(control_props) else Button(control_props)
	end
	if fold_row ~= nil then
		if fold_row.context then
			local count = fold_row.context_omitted
			local detail = if count == nil then "" elseif count == 1 then "1 línea" else `{count} líneas`
			table.insert(props, control(
				"context",
				"Expandir contexto",
				count,
				detail,
				if fold_row.row then `expand-context-{fold_row.row}` else nil
			))
		end
		if fold_row.seen ~= nil then
			local count = fold_row.seen
			table.insert(props, control(
				"seen",
				"Mostrar líneas ya vistas",
				count,
				tostring(count),
				if fold_row.row then `expand-seen-{fold_row.row}` else nil
			))
		end
	elseif expandable then
		local simple = row :: HunkHeader | rv.Tail | rv.SeenGap
		local label = if tail
			then "Expandir contexto hasta el final"
			elseif seen then "Mostrar líneas ya vistas"
			else "Expandir contexto"
		local count = simple.omitted
		local detail = if count == nil
			then ""
			elseif seen then `{count} líneas`
			elseif count == 1 then "1 línea sin cambios"
			else `{count} líneas sin cambios`
		local kind = if seen then "seen" else "context"
		local id = if seen then `expand-seen-{simple.row}` else `expand-context-{simple.row}`
		table.insert(props, control(kind, label, count, detail, id))
	end
	local text = if fold_row ~= nil then fold_row.text elseif row.type == "hunk_header" then row.text else ""
	if text == "" then
		return ui.row(props)
	end
	local ranges, heading = rv.hunk_parts(text)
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
		id = if env.preview then nil else `code-line-{row.row}`,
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
	if row.type == "hunk_header" or row.type == "tail" or row.type == "seen_gap" or row.type == "fold" then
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
	match_box = match_box,
	reveal_match_across = reveal_match_across,
	render_code = render_code,
	columns_of = columns_of,
	char_w = function(): number
		return char_w:get()
	end,
	LINE_H = LINE_H,
	GUTTER_W = GUTTER_W,
	CODE_SIZE = CODE_SIZE,
	syntax_color = token_color,
}
