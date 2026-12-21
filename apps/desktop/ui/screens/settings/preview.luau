--!strict
-- A fixed sample of the app above the tokens. It styles itself with the same
-- tokens as the real screens, so it wears the draft as it changes.

require("../../ds/theme")
local Icon = require("../../ds/icon")
local StatusCircle = require("../../ds/status_circle")

local M = {}

M.HEIGHT = 162

type CodeSpan = { text: string, token: string }
type Line = { number: string, sign: string, kind: "context" | "add" | "del", spans: { CodeSpan } }

local LINES: { Line } = {
	{ number = "12", sign = "", kind = "context", spans = {
		{ text = "export function ", token = "keyword" },
		{ text = "total", token = "function" },
		{ text = "(items: ", token = "text" },
		{ text = "Item", token = "type" },
		{ text = "[]) {", token = "text" },
	} },
	{ number = "13", sign = "−", kind = "del", spans = {
		{ text = "  return ", token = "keyword" },
		{ text = "sum(items)", token = "text" },
	} },
	{ number = "13", sign = "+", kind = "add", spans = {
		{ text = "  const ", token = "keyword" },
		{ text = "tax = ", token = "text" },
		{ text = "0.21", token = "number" },
		{ text = "  // IVA", token = "comment" },
	} },
	{ number = "14", sign = "+", kind = "add", spans = {
		{ text = "  return ", token = "keyword" },
		{ text = "format", token = "function" },
		{ text = "(items, tax, ", token = "text" },
		{ text = '"EUR"', token = "string" },
		{ text = ")", token = "text" },
	} },
}

local function code_line(line: Line): Node
	local tint = if line.kind == "context" then nil else line.kind
	local ink = if line.kind == "add" then "$success" elseif line.kind == "del" then "$danger" else "$text.tertiary"
	local spans: { Span } = {}
	for _, span in line.spans do
		table.insert(spans, ui.span { span.text, color = `$reviu.syntax.{span.token}` })
	end
	return ui.row {
		w_full = true,
		h = "$reviu.font.line.code",
		shrink = 0,
		gap = 0,
		items = "center",
		bg = if tint then `$reviu.{tint}.bg` else "transparent",
		ui.row {
			w = "$reviu.size.gutter",
			h_full = true,
			shrink = 0,
			pr = "$space.3",
			items = "center",
			justify = "end",
			bg = if tint then `$reviu.{tint}.gut` else "transparent",
			ui.text {
				line.number,
				literal = true,
				font = "$font.mono",
				weight = "$font.weight.light",
				text_size = "$font.size.sm",
				color = ink,
			},
		},
		ui.row {
			w = "$reviu.size.sign",
			shrink = 0,
			justify = "center",
			ui.text {
				line.sign,
				literal = true,
				font = "$font.mono",
				weight = "$font.weight.light",
				text_size = "$reviu.font.size.12",
				color = ink,
			},
		},
		ui.rich {
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$reviu.font.size.12",
			shrink = 0,
			pl = "$space.3",
			table.unpack(spans),
		},
	}
end

local function workspace(name: string, status: StatusCircle.Status, selected: boolean): Node
	return ui.row {
		w_full = true,
		h = "$reviu.size.sidebarRow",
		shrink = 0,
		px = "$space.4",
		gap = "$space.4",
		items = "center",
		rounded = "$radius.md",
		bg = if selected then "$selection.item" else "transparent",
		StatusCircle.view(function(): StatusCircle.Status
			return status
		end),
		ui.text {
			name,
			literal = true,
			shrink = 1,
			min_w = 0,
			truncate = true,
			text_size = "$font.size.md",
			color = if selected then "$text.primary" else "$text.secondary",
		},
	}
end

local function chip(text: string, role: string): Node
	return ui.row {
		h = 22,
		shrink = 0,
		px = "$space.4",
		items = "center",
		rounded = "$radius.md",
		border = 1,
		border_color = `$reviu.{role}.line`,
		bg = `$reviu.{role}.bg`,
		ui.text {
			text,
			literal = true,
			text_size = "$font.size.sm",
			color = `$reviu.{role}.text`,
		},
	}
end

function M.view(): Node
	local lines: { Node } = {}
	for _, line in LINES do
		table.insert(lines, code_line(line))
	end
	return ui.row {
		id = "settings-theme-preview",
		w_full = true,
		h = M.HEIGHT,
		shrink = 0,
		gap = 0,
		items = "stretch",
		rounded = "$radius.xl",
		border = 1,
		border_color = "$border",
		bg = "$background",
		overflow = "hidden",
		pointer_events = "none",
		aria_hidden = true,
		ui.column {
			w = 132,
			shrink = 0,
			p = "$space.4",
			bg = "$reviu.sidebar",
			gap = 0,
			items = "stretch",
			workspace("pagos", "changed", true),
			workspace("buscador", "new", false),
			workspace("informes", "done", false),
		},
		ui.column {
			grow = 1,
			shrink = 1,
			basis = 0,
			min_w = 0,
			mt = "$space.4",
			gap = 0,
			items = "stretch",
			bg = "$surface.base",
			border_sides = { 1, 0, 0, 1 },
			border_color = "$border",
			ui.row {
				w_full = true,
				h = "$reviu.size.bar",
				shrink = 0,
				px = "$reviu.size.contentInset",
				gap = "$space.3",
				items = "center",
				border_sides = { 0, 0, 1, 0 },
				border_color = "$border",
				Icon.view("file-ts", 14, "$reviu.hue.blue"),
				ui.text {
					"total.ts",
					literal = true,
					grow = 1,
					shrink = 1,
					min_w = 0,
					truncate = true,
					text_size = "$reviu.font.size.12",
					color = "$text.primary",
				},
				ui.rich {
					shrink = 0,
					font = "$font.mono",
					weight = "$font.weight.light",
					text_size = "$font.size.sm",
					ui.span { "+2", color = "$success" },
					ui.span { " " },
					ui.span { "−1", color = "$danger" },
				},
			},
			ui.column {
				w_full = true,
				gap = 0,
				items = "stretch",
				table.unpack(lines),
			},
			ui.row {
				w_full = true,
				px = "$reviu.size.contentInset",
				pt = "$space.4",
				gap = "$space.3",
				items = "center",
				chip("Guía", "guide"),
				chip("Comentario", "mine"),
				ui.row {
					h = 22,
					shrink = 0,
					px = "$space.4",
					items = "center",
					rounded = "$radius.md",
					bg = "$accent",
					ui.text { "Acento", literal = true, text_size = "$font.size.sm", color = "$accent.text" },
				},
			},
		},
	}
end

return M
