--!strict
-- Guide prose: paragraphs separated by blank lines, with `code` and **strong**
-- as the only inline markup.

local Button = require("../ds/button")
local Icon = require("../ds/icon")
require("../ds/theme")
local Comments = require("./comments")

export type Style = {
	text_size: any,
	line_height: any,
	color: any,
	weight: any?,
	font: any?,
	align: any?,
}

type Dispatch = (string, any?) -> ()

local M = {}

local function trim(text: string): string
	return (string.gsub(string.gsub(text, "^%s+", ""), "%s+$", ""))
end

function M.paragraphs(text: string): { string }
	local normalized = string.gsub(text or "", "\r\n", "\n")
	local out: { string } = {}
	local start = 1
	while true do
		local first, last = string.find(normalized, "\n[ \t]*\n", start)
		if first == nil then
			local tail = trim(string.sub(normalized, start))
			if tail ~= "" then
				table.insert(out, tail)
			end
			break
		end
		local part = trim(string.sub(normalized, start, first - 1))
		if part ~= "" then
			table.insert(out, part)
		end
		start = (last :: number) + 1
	end
	return out
end

local function base_props(style: Style): { [any]: any }
	local props: { [any]: any } = {
		literal = true,
		wrap = true,
		w_full = true,
		text_size = style.text_size,
		line_height = style.line_height,
		color = style.color,
	}
	if style.weight ~= nil then
		props.weight = style.weight
	end
	if style.font ~= nil then
		props.font = style.font
	end
	if style.align ~= nil then
		props.align = style.align
	end
	return props
end

local function code_family(): string
	local own = ui.theme.get("font.mono")
	return if type(own) == "string" and own ~= "" then own else "mono"
end

local function parse_into(spans: { Node }, text: string, bold: boolean)
	local index = 1
	local length = #text
	local buffer: { string } = {}
	local function flush()
		if #buffer == 0 then
			return
		end
		local props: { [any]: any } = { table.concat(buffer), literal = true }
		if bold then
			props.weight = "$font.weight.semibold"
		end
		table.insert(spans, ui.span(props))
		buffer = {}
	end
	while index <= length do
		local char = string.sub(text, index, index)
		if char == "`" then
			local close = string.find(text, "`", index + 1, true)
			if close ~= nil then
				flush()
				local code = string.sub(text, index + 1, close - 1)
				if code ~= "" then
					table.insert(spans, ui.span {
						code,
						literal = true,
						-- A span takes a family's name, not a token.
						font = code_family,
						weight = "$font.weight.light",
					})
				end
				index = close + 1
			else
				table.insert(buffer, char)
				index += 1
			end
		elseif char == "*" and string.sub(text, index, index + 1) == "**" then
			local close = string.find(text, "**", index + 2, true)
			if close ~= nil then
				flush()
				parse_into(spans, string.sub(text, index + 2, close - 1), true)
				index = close + 2
			else
				table.insert(buffer, "**")
				index += 2
			end
		else
			table.insert(buffer, char)
			index += 1
		end
	end
	flush()
end

-- `text` with its inline markup, laid out with `props`.
function M.spans(text: string, props: { [any]: any }): Node
	if string.find(text, "`", 1, true) == nil and string.find(text, "**", 1, true) == nil then
		props[1] = text
		return ui.text(props)
	end
	local spans: { Node } = {}
	parse_into(spans, text, false)
	if #spans == 0 then
		props[1] = text
		return ui.text(props)
	end
	for _, span in spans do
		table.insert(props, span)
	end
	return ui.rich(props)
end

function M.rich(text: string, style: Style): Node
	return M.spans(text, base_props(style))
end

function M.prose(text: string, style: Style, gap: number?): Node
	local parts = M.paragraphs(text)
	local children: { Node } = {}
	for index, part in parts do
		local paragraph = M.rich(part, style)
		if index > 1 then
			paragraph = ui.column {
				w_full = true,
				mt = gap or 10,
				paragraph,
			}
		end
		table.insert(children, paragraph)
	end
	local props: { [any]: any } = {
		w_full = true,
		items = "start",
		gap = 0,
	}
	for _, child in children do
		table.insert(props, child)
	end
	return ui.column(props)
end

-- Past this a line is too long to find the next one: prose keeps it however wide the
-- page is, and code and figures take the room.
local MEASURE = ui.raw(720, "reading measure of guide prose")

function M.measured(content: Node): Node
	return ui.column {
		w_full = true,
		max_w = MEASURE,
		items = "stretch",
		content,
	}
end

type CommentableProps = {
	read: () -> any,
	dispatch: Dispatch,
	point: string,
	title: string,
	-- Centres the button on the first line when that line is taller than it.
	button_top: number?,
	content: Node,
}

local COMMENTS_MAX_W = ui.raw(720, "widest comment card, as in Code")

local CommentButton = ui.component(function(props: {
	read: () -> any,
	point: string,
	title: string,
	top: number,
	visible: () -> boolean,
	on_focus: () -> (),
	on_blur: () -> (),
	id: string,
}): Node
	return Button {
		id = props.id,
		absolute = true,
		top = props.top,
		-- In the page's margin: one column for every section, and never over a figure.
		right = ui.raw(-28, "comment button sits in the margin of the page"),
		label = "Comentar",
		tooltip = "Comentar",
		w = 24,
		h = 24,
		p = 0,
		gap = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.full",
		bg = "transparent",
		color = "$reviu.mine.text",
		cursor = "pointer",
		opacity = function(): number
			return if props.visible() then 1 else 0.01
		end,
		hover = { bg = "$reviu.mine.bg" },
		active = { bg = "$reviu.mine.line" },
		focus = { outline = 2, outline_offset = 1, outline_color = "$focus.ring", border = 0 },
		on_focus = props.on_focus,
		on_blur = props.on_blur,
		on_click = function()
			Comments.open_text(props.read, props.point, props.title)
		end,
		Icon.view("chat-circle", 14),
	}
end)

local Commentable = ui.component(function(props: CommentableProps): Node
	local read = props.read
	local dispatch = props.dispatch
	local slot = Comments.text_slot(props.point)
	local hovered = ui.use_state(false)
	local focused = ui.use_state(false)
	local drafts = ui.computed(function(): { any }
		return Comments.point_drafts(read, props.point)
	end)
	local function visible(): boolean
		return hovered:get() or focused:get() or Comments.is_active(read, slot)
	end
	local function has_below(): boolean
		return #drafts:get() > 0 or Comments.is_active(read, slot)
	end
	local below = ui.show(has_below, function(): Node
		return ui.column {
			w_full = true,
			max_w = COMMENTS_MAX_W,
			gap = "$space.2",
			mt = "$space.3",
			ui.show(function(): boolean
				return #drafts:get() > 0
			end, function(): Node
				return Comments.list(read, dispatch, drafts, slot, 0)
			end),
			ui.show(function(): boolean
				return Comments.is_active(read, slot)
			end, function(): Node
				return Comments.composer(read, dispatch, slot)
			end),
		}
	end)
	return ui.column {
		id = `guide-block-{props.point}`,
		relative = true,
		w_full = true,
		gap = 0,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		ui.column {
			w_full = true,
			items = "stretch",
			props.content,
		},
		CommentButton {
			id = `guide-comment-{props.point}`,
			read = read,
			point = props.point,
			title = props.title,
			top = props.button_top or 0,
			visible = visible,
			on_focus = function()
				focused:set(true)
			end,
			on_blur = function()
				focused:set(false)
			end,
		},
		below,
	}
end)

function M.commentable(props: CommentableProps): Node
	return Commentable(props)
end

return M
