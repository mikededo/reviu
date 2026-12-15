--!strict
-- Diff row renderers: hunk headers, unified lines, split pairs and file notes.

local _theme = require("../ds/theme")
local rv = require("./row_view")

type HunkHeader = rv.HunkHeader
type Line = rv.Line
type SplitLine = rv.SplitLine
type SideLine = rv.SideLine
type Note = rv.Note
type Layout = "split" | "unified"

export type Env = {
	layout: Layout,
	attach_top: boolean,
	on_visible: ((boolean) -> ())?,
}

local LINE_H = "$reviu.font.line.code"
local CODE_SIZE = "$reviu.font.size.12"
local GUTTER_W = "$reviu.size.gutter"
local CODE_PAD_R = "$space.6"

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

local function code_text(text: string, bg: string?, pl: number?): Node
	return ui.text {
		rv.expand_tabs(text),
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
		color = "$reviu.syntax.text",
		wrap = true,
	}
end

local function hunk(row: HunkHeader, env: Env): Node
	local ranges, heading = rv.hunk_parts(row.text)
	local props: { [any]: any } = {
		w_full = true,
		h = ui.raw(28, "mockup .hk height 28px"),
		items = "center",
		gap = ui.raw(10, "mockup .hk gap 10px"),
		pl = ui.raw(14, "mockup .hk-r padding-left 14px"),
		pr = "$space.5",
		bg = "$reviu.hunk",
		border_sides = { if env.attach_top then 0 else 1, 0, 1, 0 },
		border_color = "$reviu.line",
		on_visible = env.on_visible,
		ui.text {
			ranges,
			literal = true,
			shrink = 0,
			font = "$font.mono",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
		},
	}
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

local function line(row: Line, env: Env): Node
	local bg, gut_bg, gutter_ink = kind_colors(row.kind)
	local sign = if row.kind == "added" then "+" elseif row.kind == "removed" then "−" else ""
	local sign_ink = if row.kind == "added"
		then "$reviu.add"
		elseif row.kind == "removed" then "$reviu.del" else "$text.tertiary"
	local function gutter(no: number?): Node
		return ui.text {
			if no then tostring(no) else "",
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
	local code = code_text(row.text, nil, nil)
	return ui.row {
		w_full = true,
		min_h = LINE_H,
		items = "stretch",
		bg = bg,
		on_visible = env.on_visible,
		gutter(row.old_no),
		gutter(row.new_no),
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
	}
end

local function side_gutter(side: SideLine?, right_side: boolean, bg: string?): Node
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
	return ui.text {
		tostring(side.no),
		w = GUTTER_W,
		shrink = 0,
		bg = bg,
		border_sides = border_sides,
		border_color = "$reviu.line",
		align = "right",
		pr = ui.raw(9, "mockup .g padding-right 9px"),
		font = "$font.mono",
		text_size = "$font.size.sm",
		line_height = LINE_H,
		color = gutter_ink,
		tabular = true,
		selectable = false,
	}
end

local function side_code(side: SideLine?): Node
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
	return code_text(side.text, bg, ui.raw(10, "mockup .sl .c padding-left 10px"))
end

local function split(row: SplitLine, env: Env): Node
	local left_gut = if row.left then select(2, kind_colors(row.left.kind)) else nil
	local right_gut = if row.right then select(2, kind_colors(row.right.kind)) else nil
	return ui.row {
		w_full = true,
		min_h = LINE_H,
		items = "stretch",
		on_visible = env.on_visible,
		side_gutter(row.left, false, left_gut),
		side_code(row.left),
		side_gutter(row.right, true, right_gut),
		side_code(row.right),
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
	if row.type == "hunk_header" then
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
