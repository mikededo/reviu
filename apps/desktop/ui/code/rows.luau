--!strict
-- Diff row renderers: hunk headers, unified lines, split pairs and file notes.

local _theme = require("../ds/theme")
local Button = require("../ds/button")
local Icon = require("../ds/icon")
local rv = require("./row_view")
local Comments = require("./comments")

type HunkHeader = rv.HunkHeader
type Line = rv.Line
type SplitLine = rv.SplitLine
type SideLine = rv.SideLine
type Note = rv.Note
type Layout = "split" | "unified"

export type Env = {
	layout: Layout,
	attach_top: boolean,
	on_expand: (() -> ())?,
	on_visible: ((boolean, Element) -> ())?,
	on_gutter: ((row: number?, side: string, shift: boolean) -> ())?,
	gutter_selected: ((side: string, line: number) -> (() -> boolean))?,
}

local syntax_version = ui.shared("app.syntax.version", 0)

local LINE_H = "$reviu.font.line.code"
local SYNTAX_MARGIN = 4 * (ui.theme.get("reviu.font.line.code") :: number)
local CODE_SIZE = "$reviu.font.size.12"
local GUTTER_W = "$reviu.size.gutter"
local CODE_PAD_R = "$space.6"
local TEXT_COLOR = "$reviu.syntax.text"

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

local function code_props(bg: string?, pl: number?): { [any]: any }
	return {
		literal = true,
		grow = 1,
		shrink = 1,
		basis = 0,
		min_w = 0,
		pl = pl,
		pr = CODE_PAD_R,
		bg = bg,
		font = "$font.mono",
		text_size = CODE_SIZE,
		line_height = LINE_H,
		color = TEXT_COLOR,
		wrap = true,
	}
end

local function render_code(
	text: string,
	spans: { rv.SyntaxSpan }?,
	bg: string?,
	pl: number?
): Node
	local display = rv.expand_tabs(text)
	if not spans or #spans == 0 or #display == 0 then
		local props = code_props(bg, pl)
		props[1] = display
		return ui.text(props)
	end
	local props = code_props(bg, pl)
	local at = 1
	for _, span in spans do
		local token = span.token or ""
		local start = math.floor(span.start) + 1
		local finish = math.floor(span.finish)
		if start < 1 then
			start = 1
		end
		if start > #display + 1 then
			start = #display + 1
		end
		if finish > #display then
			finish = #display
		end
		local from = math.max(start, at)
		if from > at then
			table.insert(props, ui.span { string.sub(display, at, from - 1), literal = true })
			at = from
		end
		if finish >= from and from <= #display then
			table.insert(props, ui.span {
				string.sub(display, from, finish),
				literal = true,
				color = token_color(token),
				italic = token == "comment",
			})
			at = finish + 1
		end
	end
	if at <= #display then
		table.insert(props, ui.span { string.sub(display, at), literal = true })
	end
	return ui.rich(props)
end

local function code_text(
	text: string,
	spans: { rv.SyntaxSpan }?,
	bg: string?,
	pl: number?,
	row: rv.RowView?,
	side: string?
): Node
	local row_number = if row then row.row else nil
	if row_number == nil or spans ~= nil or text == "" then
		return render_code(text, spans, bg, pl)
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
			resolved = spans_of(ui.call_sync("diff.row", row_number))
		end
		return if resolved ~= nil and #resolved > 0 then "colored" else "plain"
	end, function(mode: string): Node
		if mode == "colored" then
			return render_code(text, resolved, bg, pl)
		end
		local props = code_props(bg, pl)
		props[1] = rv.expand_tabs(text)
		props.visible_margin = SYNTAX_MARGIN
		props.on_visible = function(visible: boolean)
			near:set(visible)
		end
		return ui.text(props)
	end)
end

local function hunk(row: HunkHeader | rv.Tail, env: Env): Node
	local tail = row.type == "tail"
	local expandable = tail or row.omitted ~= nil
	local props: { [any]: any } = {
		w_full = true,
		h = ui.raw(28, "mockup .hk height 28px"),
		items = "center",
		gap = ui.raw(10, "mockup .hk gap 10px"),
		pl = if expandable then 0 else ui.raw(14, "mockup .hk-r padding-left 14px"),
		pr = "$space.5",
		bg = "$reviu.hunk",
		border_sides = { if env.attach_top then 0 else 1, 0, 1, 0 },
		border_color = "$reviu.line",
		on_visible = env.on_visible,
		overflow = "hidden",
	}
	if expandable then
		local label = if tail then "Expandir contexto hasta el final" else "Expandir contexto"
		local count = row.omitted
		local detail = if count == nil then "" elseif count == 1 then "· 1 línea sin cambios" else `· {count} líneas sin cambios`
		table.insert(props, Button {
			id = `expand-context-{row.row}`,
			label = label,
			h_full = true,
			rounded = 0,
			gap = "$space.3",
			pl = ui.raw(14, "mockup context action inset"),
			pr = ui.raw(10, "mockup context action spacing"),
			items = "center",
			border_sides = { 0, 1, 0, 0 },
			border_color = "$reviu.line",
			bg = "transparent",
			color = "$reviu.accent.ink",
			hover = { bg = "$reviu.accent.soft" },
			active = { bg = "$pressed" },
			focus = { outline = 2, outline_offset = -2, outline_color = "$focus.ring" },
			cursor = "pointer",
			on_click = env.on_expand,
			Icon.view("unfold", 12),
			ui.text { label, text_size = "$font.size.sm" },
			ui.show(count ~= nil, ui.text { detail, text_size = "$font.size.sm", color = "$text.tertiary" }),
		})
	end
	if row.type == "tail" then
		return ui.row(props)
	end
	local ranges, heading = rv.hunk_parts(row.text)
	table.insert(props, ui.text {
		ranges,
		literal = true,
		shrink = 0,
		font = "$font.mono",
		text_size = "$font.size.sm",
		color = "$text.tertiary",
	})
	if heading ~= "" then
		table.insert(props, ui.text {
			heading,
			literal = true,
			shrink = 1,
			min_w = 0,
			truncate = true,
			font = "$font.mono",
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

local function line(row: Line, env: Env): Node
	local bg, gut_bg, gutter_ink = kind_colors(row.kind)
	local sign = if row.kind == "added" then "+" elseif row.kind == "removed" then "−" else ""
	local sign_ink = if row.kind == "added"
		then "$reviu.add"
		elseif row.kind == "removed" then "$reviu.del" else "$text.tertiary"
	local function gutter(no: number?, side: string): Node
		if not no then
			return ui.text {
				"",
				w = GUTTER_W,
				shrink = 0,
				align = "right",
				pr = ui.raw(9, "mockup .g padding-right 9px"),
				bg = gut_bg,
				font = "$font.mono",
				text_size = "$font.size.sm",
				line_height = LINE_H,
				color = gutter_ink,
				tabular = true,
				selectable = false,
			}
		end
		local selected = if env.gutter_selected ~= nil then env.gutter_selected(side, no) else nil
		local function is_selected(): boolean
			return selected ~= nil and selected()
		end
		local row_number = row.row
		return ui.button {
			id = if row_number ~= nil then `line-gutter-{side}-{row_number}` else nil,
			label = `Comentar línea {no} ({if side == "old" then "anterior" else "nueva"})`,
			w = GUTTER_W,
			h = LINE_H,
			shrink = 0,
			pl = 0,
			pt = 0,
			pb = 0,
			pr = ui.raw(9, "mockup .g padding-right 9px"),
			gap = 0,
			items = "center",
			justify = "end",
			rounded = 0,
			bg = function(): string
				if is_selected() then
					return "$reviu.mine.bg"
				end
				return if gut_bg ~= nil then gut_bg else "$reviu.surface"
			end,
			color = function(): string
				if is_selected() then
					return "$reviu.mine.text"
				end
				return gutter_ink
			end,
			cursor = "pointer",
			hover = { bg = "$reviu.mine.bg", color = "$reviu.mine.text" },
			active = { bg = "$reviu.mine.line", color = "$reviu.mine.text" },
			focus = { outline = 2, outline_color = "$focus.ring", outline_offset = -2, border = 0 },
			on_drag = function() return Comments.drag_start(row_number, side) end,
			on_drag_end = Comments.clear_preview,
			on_click = function(e: ClickEvent)
				if env.on_gutter ~= nil and row_number ~= nil then
					env.on_gutter(row_number, side, e.shift == true)
				end
			end,
			ui.text {
				tostring(no),
				font = "$font.mono",
				text_size = "$font.size.sm",
				line_height = LINE_H,
				tabular = true,
				selectable = false,
			},
		}
	end
	local code = code_text(row.text, row.spans, nil, nil, row, nil)
	local old = if row.old_no and env.gutter_selected then env.gutter_selected("old", row.old_no) else nil
	local new = if row.new_no and env.gutter_selected then env.gutter_selected("new", row.new_no) else nil
	return ui.row {
		relative = true,
		w_full = true,
		min_h = LINE_H,
		items = "stretch",
		bg = bg,
		on_drag_over = function(payload) Comments.range_end(payload, row.row, false) end,
		on_drag_leave = Comments.clear_preview,
		on_drop = function(payload) Comments.range_end(payload, row.row, true) end,
		on_visible = env.on_visible,
		gutter(row.old_no, "old"),
		gutter(row.new_no, "new"),
		ui.text {
			sign,
			w = ui.raw(20, "mockup .dl sign column 20px"),
			shrink = 0,
			align = "center",
			font = "$font.mono",
			text_size = CODE_SIZE,
			line_height = LINE_H,
			color = sign_ink,
			selectable = false,
		},
		code,
		selection_overlay(`range-unified-{row.row}`, function(): boolean
			return (old ~= nil and old()) or (new ~= nil and new())
		end),
	}
end

local function side_gutter(
	side: SideLine?,
	right_side: boolean,
	bg: string?,
	row_index: number?,
	side_name: string,
	env: Env
): Node
	local border_sides = if right_side then { 0, 0, 0, 1 } else { 0, 0, 0, 0 }
	if not side then
		return ui.div {
			w = GUTTER_W,
			shrink = 0,
			bg = "$reviu.hover",
			border_sides = border_sides,
			border_color = "$reviu.line",
		}
	end
	local _, _, gutter_ink = kind_colors(side.kind)
	local selected: (() -> boolean)? = if env.gutter_selected ~= nil then env.gutter_selected(side_name, side.no) else nil
	local function is_selected(): boolean
		return selected ~= nil and selected()
	end
	return ui.button {
		id = if row_index ~= nil then `line-gutter-{side_name}-{row_index}` else nil,
		label = `Comentar línea {side.no} ({if side_name == "old" then "anterior" else "nueva"})`,
		w = GUTTER_W,
		h = LINE_H,
		shrink = 0,
		pl = 0,
		pt = 0,
		pb = 0,
		pr = ui.raw(9, "mockup .g padding-right 9px"),
		gap = 0,
		items = "center",
		justify = "end",
		rounded = 0,
		border_sides = border_sides,
		border_color = "$reviu.line",
		bg = function(): string
			if is_selected() then
				return "$reviu.mine.bg"
			end
			return if bg ~= nil then bg else "$reviu.surface"
		end,
		color = function(): string
			if is_selected() then
				return "$reviu.mine.text"
			end
			return gutter_ink
		end,
		cursor = "pointer",
		hover = { bg = "$reviu.mine.bg", color = "$reviu.mine.text" },
		active = { bg = "$reviu.mine.line", color = "$reviu.mine.text" },
		focus = { outline = 2, outline_color = "$focus.ring", outline_offset = -2, border = 0 },
		on_drag = function() return Comments.drag_start(row_index, side_name) end,
		on_drag_end = Comments.clear_preview,
		on_click = function(e: ClickEvent)
			if env.on_gutter ~= nil and row_index ~= nil then
				env.on_gutter(row_index, side_name, e.shift == true)
			end
		end,
		ui.text {
			tostring(side.no),
			font = "$font.mono",
			text_size = "$font.size.sm",
			line_height = LINE_H,
			tabular = true,
			selectable = false,
		},
	}
end

local function side_code(side: SideLine?, row: SplitLine, side_name: string, env: Env): Node
	if not side then
		return ui.div {
			grow = 1,
			shrink = 1,
			basis = 0,
			min_w = 0,
			bg = "$reviu.hover",
		}
	end
	local bg = kind_colors(side.kind)
	local code = code_text(side.text, side.spans, bg, ui.raw(10, "mockup .sl .c padding-left 10px"), row, side_name)
	if not env.gutter_selected then
		return code
	end
	local selected = env.gutter_selected(if side_name == "left" then "old" else "new", side.no)
	return ui.row {
		relative = true,
		grow = 1,
		shrink = 1,
		basis = 0,
		min_w = 0,
		items = "stretch",
		code,
		selection_overlay(`range-{side_name}-{row.row}`, selected),
	}
end

local function split(row: SplitLine, env: Env): Node
	local left_gut = if row.left then select(2, kind_colors(row.left.kind)) else nil
	local right_gut = if row.right then select(2, kind_colors(row.right.kind)) else nil
	return ui.row {
		w_full = true,
		min_h = LINE_H,
		items = "stretch",
		on_drag_over = function(payload) Comments.range_end(payload, row.row, false) end,
		on_drag_leave = Comments.clear_preview,
		on_drop = function(payload) Comments.range_end(payload, row.row, true) end,
		on_visible = env.on_visible,
		side_gutter(row.left, false, left_gut, row.row, "old", env),
		side_code(row.left, row, "left", env),
		side_gutter(row.right, true, right_gut, row.row, "new", env),
		side_code(row.right, row, "right", env),
	}
end

local function note(row: Note, env: Env): Node
	local left_pad = if env.layout == "split"
		then "$reviu.size.gutter"
		else ui.raw(112, "mockup .nt padding-left 112px in unified")
	return ui.row {
		w_full = true,
		items = "center",
		pl = left_pad,
		pr = ui.raw(14, "mockup .nt padding-right 14px"),
		py = ui.raw(5, "mockup .nt padding 5px"),
		on_visible = env.on_visible,
		ui.text {
			rv.note_label(row.note),
			literal = true,
			font = "$font.sans",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
		},
	}
end

local function render(row: rv.RowView, env: Env): Node?
	if row.type == "hunk_header" or row.type == "tail" then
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
}
