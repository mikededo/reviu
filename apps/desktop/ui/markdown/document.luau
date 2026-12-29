--!strict
-- Markdown documents and answers drawn from zgx's parsed blocks.

local Button = require("../ds/button")
local Checkbox = require("../ds/checkbox_shape")
local Icon = require("../ds/icon")
local Metrics = require("../ds/metrics")
local RowView = require("../code/row_view")
local Tooltip = require("../ds/tooltip")

export type Props = {
	id: string?,
	text: string,
	front: string?,
	variant: "document" | "answer",
	doc_path: string?,
	-- Its tables share out the whole width instead of keeping narrow cells.
	fill_tables: boolean?,
	-- The pull request it describes: what it names in short is linked from there.
	page: string?,
}

export type FileProps = {
	text: string,
	front: string?,
	path: string,
	list_ref: Ref,
	offset: State<number>,
	-- One letter and one source line for each block (`source_lines`).
	kinds: string,
	lines: { number },
	saved_line: number?,
	remember: (line: number) -> (),
}

local MEASURE_W = ui.raw(720, "reading measure of Markdown prose")
local CELL_W = 180
local TABLE_GAP = 12
local CODE_PAD_X = ui.raw(12, "padding inside a Markdown code block")
local RULE_H = ui.raw(1, "thickness of a Markdown rule")
local LIST_MARKER_W = ui.raw(18, "room for a Markdown list marker")
type DocumentProps = Props & {
	mount: number,
	has_images: boolean,
	image_links: { [string]: { string | boolean } },
	image_counts: { [string]: number },
	pictures: { [any]: { href: string?, src: string? } },
}

local PLACE_ICON: { [string]: Icon.Name } = { github = "github-mark", linear = "linear-mark" }
local PLACE_ICON_SIZE = 13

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

local function code_family(): string
	local own = ui.theme.get("font.mono")
	return if type(own) == "string" and own ~= "" then own else "mono"
end

local function split_lines(text: string): { string }
	local lines: { string } = {}
	local start = 1
	while true do
		local index = string.find(text, "\n", start, true)
		if index == nil then
			table.insert(lines, string.sub(text, start))
			break
		end
		table.insert(lines, string.sub(text, start, index - 1))
		start = index + 1
	end
	return lines
end

local function token_color(token: string?): string
	if token == nil or token == "" then
		return "$reviu.syntax.text"
	end
	return TOKEN_COLOR[token] or "$reviu.syntax.text"
end

type Fence = {
	lang: string,
	text: string,
	lines: { string },
	columns: number,
	quiet: boolean,
	offset: State<number>?,
	paint: State<boolean>?,
	highlight: number?,
	asked: boolean,
}

local function fence_data(lang: string, text: string, quiet: boolean): Fence
	local lines = split_lines(text)
	local columns = 0
	for index, line in lines do
		local expanded = RowView.expand_tabs(line)
		lines[index] = expanded
		columns = math.max(columns, utf8.len(expanded) or #expanded)
	end
	return { lang = lang, text = text, lines = lines, columns = columns, quiet = quiet, asked = false }
end

local function request_syntax(fence: Fence, props: DocumentProps)
	if fence.asked or fence.lang == "" then
		return
	end
	fence.asked = true
	local arg = { mount = props.mount, lang = fence.lang, text = fence.text }
	ui.call("markdown.highlight", arg):after(function(highlight: any)
		local paint = fence.paint
		if paint and type(highlight) == "number" then
			fence.highlight = highlight
			paint:set(true)
		end
	end)
end

local function code_text(fence: Fence, first: number, last: number, mount_id: number): Node
	local text = table.concat(fence.lines, "\n", first, last)
	local color = if fence.quiet then "$text.secondary" else "$reviu.syntax.text"
	local look: { [any]: any } = {
		text,
		literal = true,
		wrap = false,
		shrink = 0,
		font = "$font.mono",
		weight = "$font.weight.light",
		text_size = "$reviu.font.size.12",
		line_height = "$reviu.font.line.code",
		color = color,
	}
	local paint = fence.paint
	if paint == nil then
		return ui.text(look)
	end
	local base = table.clone(look)
	base.color = function(): string
		return if paint:get() then "transparent" else color
	end
	return ui.column {
		relative = true,
		shrink = 0,
		gap = 0,
		ui.text(base),
		ui.show(paint, function(): Node
			local runs = table.clone(look)
			runs[1] = nil
			runs.absolute = true
			runs.top = 0
			runs.left = 0
			runs.selectable = false
			runs.aria_hidden = true
			runs.pointer_events = "none"
			local rows: any = ui.call_sync("markdown.highlight_rows", { mount = mount_id, fence = fence.highlight, first = first, last = last })
			for row = first, last do
				local line = fence.lines[row]
				local at = 1
				for _, span in (rows and rows[row - first + 1]) or {} do
					if span.start >= at then
						table.insert(runs, ui.span { string.sub(line, at, span.start), literal = true })
					end
					table.insert(runs, ui.span { string.sub(line, span.start + 1, span.finish), literal = true, color = token_color(span.token) })
					at = span.finish + 1
				end
				table.insert(runs, ui.span { string.sub(line, at) .. (if row < last then "\n" else ""), literal = true })
			end
			return ui.rich(runs)
		end),
	}
end

local function copy_code_button(text: string): Node
	return Button {
		label = "Copiar código",
		h = "$font.line.md",
		px = "$space.3",
		rounded = "$radius.sm",
		bg = "transparent",
		hover = { bg = "$hover" },
		focus = { outline = 2, outline_color = "$focus.ring" },
		on_click = function()
			ui.clipboard.write(text)
		end,
		ui.text { "Copiar", text_size = "$font.size.xs", color = "$text.secondary" },
	}
end

local function code_chunk(fence: Fence, first: number, last: number, props: DocumentProps): Node
	local body = code_text(fence, first, last, props.mount)
	local head = first == 1
	local tail = last == #fence.lines
	local children: { Node } = {}
	if head and not fence.quiet then
		table.insert(children, ui.row {
			w_full = true,
			shrink = 0,
			items = "center",
			gap = "$space.4",
			px = CODE_PAD_X,
			pt = "$space.1",
			ui.text {
				fence.lang,
				literal = true,
				grow = 1,
				min_w = 0,
				truncate = true,
				text_size = "$font.size.sm",
				color = "$text.tertiary",
			},
			selectable = false,
			copy_code_button(fence.text),
		})
	end
	table.insert(children, ui.scroll_x {
		w_full = true,
		min_w = 0,
		shrink = 0,
		scrollbar = false,
		px = CODE_PAD_X,
		offset = fence.offset,
		pt = if head and fence.quiet then "$space.3" else 0,
		pb = if tail then "$space.2" else 0,
		ui.column {
			min_w = if fence.offset then function(): number
				return fence.columns * Metrics.code_char:get()
			end else nil,
			shrink = 0,
			items = "start",
			body,
		},
	})
	return ui.column {
		w_full = true,
		min_w = 0,
		items = "stretch",
		gap = 0,
		bg = if props.variant == "answer" then "$hover" else "$surface.sunken",
		-- With `rounded`, `border_sides` makes zgx draw icons at twice their size.
		border = if head and tail and not fence.quiet and props.variant ~= "answer" then 1 else nil,
		border_sides = if head and tail or fence.quiet or props.variant == "answer" then nil else { if head then 1 else 0, 1, if tail then 1 else 0, 1 },
		border_color = "$border.subtle",
		rounded = if head and tail then "$radius.lg" else nil,
		overflow = "hidden",
		table.unpack(children),
	}
end

local function code_block(lang: string, text: string, props: DocumentProps): Node
	local fence = fence_data(lang, text, false)
	if lang ~= "" then
		fence.paint = ui.use_state(false)
		request_syntax(fence, props)
	end
	return code_chunk(fence, 1, #fence.lines, props)
end

local function body_style(props: Props): { [string]: any }
	if props.variant == "answer" then
		return {
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			color = "$text.primary",
		}
	end
	return {
		text_size = "$font.size.xl",
		line_height = "$guide.font.line.body",
		color = "$text.primary",
	}
end

local function heading_style(level: number, props: Props): { [string]: any }
	if props.variant == "answer" then
		return {
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			color = "$text.primary",
			weight = "$font.weight.semibold",
		}
	end
	if level <= 1 then
		return {
			text_size = "$font.size.xxl",
			line_height = "$font.line.xxl",
			color = "$text.primary",
			weight = "$font.weight.semibold",
		}
	elseif level == 2 then
		return {
			text_size = "$font.size.xl",
			line_height = "$font.line.xl",
			color = "$text.primary",
			weight = "$font.weight.semibold",
		}
	elseif level == 3 then
		return {
			text_size = "$font.size.lg",
			line_height = "$font.line.lg",
			color = "$text.primary",
			weight = "$font.weight.semibold",
		}
	end
	return {
		text_size = "$font.size.md",
		line_height = "$font.line.md",
		color = "$text.primary",
		weight = "$font.weight.semibold",
	}
end

local function image_link(props: DocumentProps, src: string): string?
	local targets = props.image_links[src]
	if targets == nil then
		return nil
	end
	local index = (props.image_counts[src] or 0) + 1
	props.image_counts[src] = index
	local target = targets[index]
	return if type(target) == "string" then target else nil
end

local function with_mentions(runs: { any }, props: DocumentProps): { any }
	if props.page == nil then
		return runs
	end
	local out: { any } = {}
	for _, run in runs do
		local text = tostring(run.x or "")
		local found: any = nil
		if not run.a and not run.c and not run.img and string.find(text, "[#@]%w") then
			found = ui.call_sync("markdown.mentions", { mount = props.mount, text = text })
		end
		local at = 0
		local function piece(finish: number, href: string?)
			if finish > at then
				local part = table.clone(run)
				part.x = string.sub(text, at + 1, finish)
				part.a = href
				table.insert(out, part)
				at = finish
			end
		end
		for _, mention in found or {} do
			piece(mention.start, nil)
			piece(mention.finish, mention.url)
		end
		if at == 0 then
			table.insert(out, run)
		else
			piece(#text, nil)
		end
	end
	return out
end

local function theme_weight(name: string, fallback: number): () -> number
	return function(): number
		local weight = ui.theme.get(name)
		return if type(weight) == "number" then weight else fallback
	end
end

local function rich_runs(source: { any }, props: DocumentProps, style: { [string]: any }, extra: { [string]: any }?): Node
	local runs = with_mentions(source, props)
	local input: { [any]: any } = {
		literal = true,
		wrap = true,
		w_full = true,
	}
	for key, value in style do
		input[key] = value
	end
	if extra ~= nil then
		for key, value in extra do
			input[key] = value
		end
	end
	local special = false
	for _, run in runs do
		if run.a ~= nil or run.img ~= nil then
			special = true
			break
		end
	end
	if not special and #runs == 1 then
		local only = runs[1]
		if not only.b and not only.i and not only.c and not only.s then
			input[1] = tostring(only.x or "")
			return ui.text(input)
		end
	end
	local spans: { any } = {}
	local targets: { string } = {}
	local seen: { [string]: boolean } = {}
	local previous: string? = nil
	for _, run in runs do
		local text = tostring(run.x or "")
		local span: { [any]: any } = { text, literal = true }
		if run.b then
			span.weight = theme_weight("font.weight.semibold", 600)
		end
		if run.i then
			span.italic = true
		end
		if run.s then
			span.strike = true
		end
		if run.c then
			span.font = code_family
			span.bg = if props.variant == "answer" then "$surface.base" else "$surface.sunken"
			span.padding = { 3, 0.5 }
			span.radius = 3
		end
		local href = run.a
		if type(run.img) == "string" then
			local picture = props.pictures[run]
			href = href or (if picture then picture.href else nil) or (if props.page then run.img else nil)
			span.italic = true
			span.color = "$text.tertiary"
		end
		if href ~= nil then
			local arg = { mount = props.mount, href = tostring(href) }
			local link: any = ui.call_sync("markdown.link", arg)
			if type(link) == "table" then
				span.color = "$reviu.accent.ink"
				span.underline = true
				if link.place then
					if link.short and text == href then
						text = link.short
						span[1] = text
					end
					span.color = "$text.primary"
					span.underline = false
					span.hover = { underline = true }
					span.weight = span.weight or theme_weight("font.weight.medium", 500)
					local icon = PLACE_ICON[link.place]
					if icon and previous ~= href then
						span.icon = { code = Icon.code(icon, PLACE_ICON_SIZE), size = PLACE_ICON_SIZE, gap = 4, tint = "$text.secondary" }
					end
				end
				span.label = `{text} · {link.target}`
				if not seen[link.target] then
					seen[link.target] = true
					table.insert(targets, link.target)
				end
				if link.web then
					span.href = link.target
					input.on_link_open = function(href: string): boolean
						return ui.call_sync("markdown.activate", { mount = props.mount, href = href }) == true
					end
				else
					span.on_click = function(): boolean
						ui.call_sync("markdown.activate", arg)
						return true
					end
				end
			end
		end
		previous = href
		table.insert(spans, ui.span(span))
	end
	if #targets > 0 then
		input.tooltip = Tooltip.view(table.concat(targets, "\n"))
		input.tooltip_delay = Tooltip.delay
	end
	if #spans == 0 then
		input[1] = ""
		return ui.text(input)
	end
	for _, span in spans do
		table.insert(input, span)
	end
	return ui.rich(input)
end

local function measured(node: Node, props: Props): Node
	if props.variant ~= "document" then
		return node
	end
	return ui.column {
		w_full = true,
		max_w = MEASURE_W,
		items = "stretch",
		node,
	}
end

local function image_alt(text: string, props: Props): Node
	local style = body_style(props)
	style.color = "$text.tertiary"
	style.italic = true
	return ui.text {
		text,
		literal = true,
		wrap = true,
		w_full = true,
		text_size = style.text_size,
		line_height = style.line_height,
		italic = true,
		color = "$text.tertiary",
	}
end

local function table_row(cells: { any }, alignments: { string }?, bold: boolean, props: DocumentProps): Node
	local function cell(runs: { any }, align: "start" | "center" | "end"): Node
		local style: { [string]: any } = {
			text_size = if props.variant == "answer" then "$font.size.md" else "$font.size.lg",
			line_height = if props.variant == "answer" then "$font.line.md" else "$font.line.lg",
			color = "$text.primary",
			align = align,
		}
		if bold then
			style.weight = "$font.weight.semibold"
		end
		-- `ui.rich` ignores `align`, so the box places what the text cannot.
		return ui.column {
			w = CELL_W,
			grow = if props.fill_tables then 1 else 0,
			shrink = 0,
			items = align,
			rich_runs(runs, props, style, { w_full = false, max_w = if props.fill_tables then "100%" else CELL_W }),
		}
	end
	local row_props: { [any]: any } = {
		shrink = 0,
		items = "start",
		gap = ui.raw(TABLE_GAP, "space between Markdown table cells"),
		py = "$space.3",
		border_sides = { 0, 0, 1, 0 },
		border_color = if bold then "$border" else "$border.subtle",
	}
	for index, runs in cells do
		local align = if alignments then alignments[index] else nil
		table.insert(row_props, cell(runs, if align == "center" or align == "end" then align else "start"))
	end
	return ui.row(row_props)
end

local function table_block(block: any, props: DocumentProps): Node
	local children: { Node } = {}
	if type(block.head) == "table" then
		table.insert(children, table_row(block.head, block.align, true, props))
	end
	for _, row in block.rows or {} do
		table.insert(children, table_row(row, block.align, false, props))
	end
	if not props.fill_tables then
		return ui.scroll_x {
			w_full = true,
			min_w = 0,
			scrollbar = false,
			ui.column {
				shrink = 0,
				items = "start",
				gap = 0,
				table.unpack(children),
			},
		}
	end
	local room = ui.use_state(0)
	local narrowest = #block.head * (CELL_W + TABLE_GAP) - TABLE_GAP
	return ui.scroll_x {
		w_full = true,
		min_w = 0,
		scrollbar = false,
		on_resize = function(size: Size)
			room:set(size.w)
		end,
		ui.column {
			shrink = 0,
			-- In points: a percentage leaves rows as tall as with narrow cells.
			w = function(): number
				return math.max(narrowest, room:get())
			end,
			items = "stretch",
			gap = 0,
			table.unpack(children),
		},
	}
end

local render_block: (any, DocumentProps, boolean?) -> Node

local function list_item(text: string?, task: boolean?, content: Node, props: DocumentProps): Node
	local marker_size = if props.variant == "answer" then "$font.size.md" else "$font.size.xl"
	local marker_line = if props.variant == "answer" then "$font.line.md" else "$guide.font.line.body"
	local marker
	if task ~= nil then
		marker = ui.row {
			w = LIST_MARKER_W,
			h = marker_line,
			shrink = 0,
			items = "center",
			Checkbox.static(task, if props.variant == "answer" then 13 else 16),
		}
	elseif text then
		marker = ui.text {
			text,
			literal = true,
			min_w = LIST_MARKER_W,
			shrink = 0,
			aria_hidden = true,
			selectable = false,
			text_size = marker_size,
			line_height = marker_line,
			color = "$text.tertiary",
		}
	else
		marker = ui.div { w = LIST_MARKER_W, shrink = 0 }
	end
	return ui.row {
		w_full = true,
		items = "start",
		gap = "$space.4",
		marker,
		ui.column { grow = 1, min_w = 0, items = "stretch", content },
	}
end

local function list_content(item: { any }, ordered: boolean): ({ any }, boolean?)
	local first = item[1]
	if not ordered and first and first.t == "p" and first.s and first.s[1] then
		local prefix = string.sub(first.s[1].x, 1, 4)
		if prefix == "☐ " or prefix == "☑ " then
			local children = table.clone(item)
			local block = table.clone(first)
			local runs = table.clone(first.s)
			local run = table.clone(runs[1])
			run.x = string.sub(run.x, 5)
			runs[1] = run
			block.s = runs
			children[1] = block
			return children, prefix == "☑ "
		end
	end
	return item, nil
end

local function list_block(block: any, props: DocumentProps): Node
	local ordered = block.t == "ol"
	local start = math.floor(tonumber(block.start) or 1)
	local items: { Node } = {}
	for index, raw in block.items or {} do
		local item, task = list_content(raw, ordered)
		local marker = if ordered then `{start + index - 1}.` else "•"
		local content: { Node } = {}
		for _, child in item do
			table.insert(content, render_block(child, props, true))
		end
		table.insert(items, list_item(marker, task, ui.column { w_full = true, gap = "$space.2", table.unpack(content) }, props))
	end
	return ui.column {
		w_full = true,
		items = "stretch",
		gap = "$space.2",
		role = "list",
		table.unpack(items),
	}
end

render_block = function(block: any, props: DocumentProps, nested: boolean?): Node
	local kind = tostring(block.t or "p")
	if kind == "p" then
		local style = body_style(props)
		local node = rich_runs(block.s or {}, props, style)
		if nested then
			return node
		end
		return measured(node, props)
	elseif kind == "h" then
		local level = math.floor(tonumber(block.l) or 1)
		local style = heading_style(level, props)
		local extra: { [string]: any } = {}
		if props.variant == "document" then
			extra.heading = level
		end
		local node = rich_runs(block.s or {}, props, style, extra)
		return measured(node, props)
	elseif kind == "code" then
		local lang = tostring(block.lang or "")
		local text = tostring(block.text or "")
		return code_block(lang, text, props)
	elseif kind == "ul" or kind == "ol" then
		return measured(list_block(block, props), props)
	elseif kind == "quote" then
		local children: { Node } = {}
		for _, child in block.b or {} do
			table.insert(children, render_block(child, props, true))
		end
		local node = ui.column {
			w_full = true,
			items = "stretch",
			gap = "$space.3",
			pl = "$space.5",
			border_sides = { 0, 0, 0, 3 },
			border_color = "$border",
			table.unpack(children),
		}
		return measured(node, props)
	elseif kind == "hr" then
		local node = ui.div {
			w_full = true,
			h = RULE_H,
			my = "$space.5",
			bg = "$border.subtle",
		}
		return measured(node, props)
	elseif kind == "table" then
		return table_block(block, props)
	elseif kind == "img" then
		local alt = tostring(block.alt or "")
		local picture = props.pictures[block]
		local href = if picture then picture.href else nil
		local src = if picture then picture.src else nil
		if props.page and href == nil then
			return measured(rich_runs({ { x = alt, a = block.src, i = true } }, props, body_style(props)), props)
		end
		local fallback = image_alt(alt, props)
		local image = fallback
		if type(src) == "string" then
			image = ui.image {
				src = src,
				label = alt,
				max_w = "100%",
				fallback = fallback,
			}
		end
		if href ~= nil then
			local arg = { mount = props.mount, href = href }
			local link: any = ui.call_sync("markdown.link", arg)
			if type(link) == "table" then
				image = Button {
					label = alt,
					role = "link",
					items = "center",
					bg = "transparent",
					tooltip = link.target,
					on_click = function()
						ui.call("markdown.open_image_link", arg)
					end,
					image,
				}
			end
		end
		if type(src) ~= "string" and href == nil then
			return measured(image, props)
		end
		return ui.column { w_full = true, items = "center", image }
	end
	local style = body_style(props)
	return measured(rich_runs(block.s or {}, props, style), props)
end

local function mount(text: string, variant: "document" | "answer", path: string?, page: string?): DocumentProps
	local props: DocumentProps = {
		text = text,
		variant = variant,
		doc_path = path,
		page = page,
		mount = ui.call_sync("markdown.mount", { document = path, page = page }) :: number,
		has_images = false,
		image_links = if string.find(text, "![", 1, true) then ui.call_sync("markdown.image_links", text) :: any else {},
		image_counts = {},
		pictures = {},
	}
	ui.on_cleanup(function()
		ui.call_sync("markdown.unmount", props.mount)
	end)
	return props
end

local function prepare_pictures(blocks: { any }, props: DocumentProps)
	local function runs_of(runs: { any })
		for _, run in runs do
			if type(run.img) == "string" then
				props.pictures[run] = { href = image_link(props, run.img) }
			end
		end
	end
	for _, block in blocks do
		local kind = block.t
		if kind == "img" then
			local href = image_link(props, block.src)
			local src = if props.doc_path then ui.call_sync("markdown.image", { mount = props.mount, src = block.src }) else nil
			props.pictures[block] = { href = href, src = src }
			props.has_images = props.has_images or type(src) == "string"
		elseif kind == "quote" then
			prepare_pictures(block.b, props)
		elseif kind == "ol" or kind == "ul" then
			for _, item in block.items do
				prepare_pictures(item, props)
			end
		elseif kind == "table" then
			for _, cell in block.head do
				runs_of(cell)
			end
			for _, row in block.rows do
				for _, cell in row do
					runs_of(cell)
				end
			end
		elseif block.s then
			runs_of(block.s)
		end
	end
end

local function parse(props: DocumentProps): { any }
	local blocks = ui.markdown(props.text, { breaks = props.variant == "answer", autolinks = props.page ~= nil })
	if string.find(props.text, "![", 1, true) then
		prepare_pictures(blocks, props)
	end
	if props.has_images then
		local images = ui.call("markdown.images", props.mount)
		ui.on_cleanup(function()
			images:cancel()
		end)
	end
	return blocks
end

local Document = ui.component(function(input: Props): Node
	local props = mount(input.text, input.variant, if input.variant == "document" then input.doc_path else nil, input.page)
	props.fill_tables = input.fill_tables
	local children: { Node } = {}
	for _, block in parse(props) do
		table.insert(children, render_block(block, props, false))
	end
	return ui.column {
		id = props.id,
		w_full = true,
		items = "stretch",
		gap = if props.variant == "answer" then "$space.4" else "$space.5",
		selectable = true,
		selection_radius = 0,
		table.unpack(children),
	}
end)

type Layer = {
	parent: Layer?,
	kind: "quote" | "item",
	first: number,
	marker: string?,
	task: boolean?,
}

type Fragment =
	{ kind: "block", block: any }
	| { kind: "fence", fence: Fence, first: number, last: number }
	| { kind: "table", cells: { any }, align: { string }?, header: boolean, offset: State<number> }

type Row = { fragment: Fragment, layer: Layer?, gap: string?, line: number }

local FENCE_LINES = 4
local ROW_ESTIMATE = 30
-- No pane is narrower than a line this short.
local FENCE_FITS = 30

-- Reads the source lines in step with the blocks. A block the parser split
-- in two, or the one paragraph of a tight list item, keeps the line before.
local function line_reader(kinds: string, lines: { number }): (kind: string) -> number
	local at, line = 0, 1
	return function(kind: string): number
		local found: number? = if kind ~= "p" then string.find(kinds, kind, at + 1, true)
			elseif string.sub(kinds, at + 1, at + 1) == "p" then at + 1
			else nil
		if found then
			at = found
			line = lines[found] or line
		end
		return line
	end
end

local function project(blocks: { any }, front: string?, line_of: (kind: string) -> number): { Row }
	local rows: { Row } = {}
	local function append(fragment: Fragment, line: number, layer: Layer?, gap: string?)
		table.insert(rows, { fragment = fragment, layer = layer, gap = gap, line = line })
	end

	local function fence(lang: string, text: string, quiet: boolean, line: number, layer: Layer?, gap: string?)
		local data = fence_data(lang, text, quiet)
		if lang ~= "" then
			data.paint = ui.use_state(false)
		end
		if #data.lines > FENCE_LINES or data.columns > FENCE_FITS then
			data.offset = ui.use_state(0)
		end
		for first = 1, #data.lines, FENCE_LINES do
			append({ kind = "fence", fence = data, first = first, last = math.min(first + FENCE_LINES - 1, #data.lines) }, if first == 1 then line else line + first, layer, if first == 1 then gap else nil)
		end
	end

	local function add(block: any, layer: Layer?, gap: string?)
		local kind = block.t
		if kind == "ul" or kind == "ol" then
			local ordered = kind == "ol"
			local start = math.floor(tonumber(block.start) or 1)
			for index, raw in block.items do
				local item, task = list_content(raw, ordered)
				local mark = if ordered then `{start + index - 1}.` else "•"
				local nested: Layer = { kind = "item", parent = layer, first = #rows + 1, marker = mark, task = task }
				local first_gap = if index == 1 then gap else "$space.2"
				local line = line_of("l")
				if #item == 0 then
					append({ kind = "block", block = { t = "p", s = {} } }, line, nested, first_gap)
				end
				for n, child in item do
					add(child, nested, if n == 1 then first_gap else "$space.2")
				end
			end
		elseif kind == "quote" then
			local nested: Layer = { kind = "quote", parent = layer, first = #rows + 1 }
			for i, child in block.b do
				add(child, nested, if i == 1 then gap else "$space.3")
			end
		elseif kind == "table" then
			local offset = ui.use_state(0)
			local line = line_of("t")
			append({ kind = "table", cells = block.head, align = block.align, header = true, offset = offset }, line, layer, gap)
			for index, cells in block.rows do
				append({ kind = "table", cells = cells, align = block.align, header = false, offset = offset }, line + 1 + index, layer, nil)
			end
		elseif kind == "code" then
			fence(block.lang or "", block.text or "", false, line_of("c"), layer, gap)
		else
			local letter = if kind == "h" then "h" elseif kind == "hr" then "r" else "p"
			append({ kind = "block", block = block }, line_of(letter), layer, gap)
		end
	end

	if front and front ~= "" then
		fence("", front, true, 1, nil, nil)
	end
	for _, block in blocks do
		add(block, nil, if #rows > 0 then "$space.5" else nil)
	end
	return rows
end

local function runs_text(runs: { any }): string
	local text: { string } = {}
	for _, run in runs do
		table.insert(text, run.x)
	end
	return table.concat(text)
end

local function fragment_text(fragment: Fragment): string
	if fragment.kind == "fence" then
		return table.concat(fragment.fence.lines, "\n", fragment.first, fragment.last)
	elseif fragment.kind == "table" then
		local cells: { string } = {}
		for _, runs in fragment.cells do
			table.insert(cells, runs_text(runs))
		end
		return table.concat(cells, "\t")
	end
	local block = fragment.block
	return if block.t == "img" then block.alt elseif block.s then runs_text(block.s) else ""
end

local function fragment_view(fragment: Fragment, props: DocumentProps): Node
	if fragment.kind == "fence" then
		request_syntax(fragment.fence, props)
		return code_chunk(fragment.fence, fragment.first, fragment.last, props)
	elseif fragment.kind == "table" then
		return ui.scroll_x {
			w_full = true,
			min_w = 0,
			offset = fragment.offset,
			table_row(fragment.cells, fragment.align, fragment.header, props),
		}
	end
	return render_block(fragment.block, props, true)
end

local function row_view(row: Row, index: number, props: DocumentProps): Node
	local node = fragment_view(row.fragment, props)
	local layer = row.layer
	local gap = row.gap
	while layer do
		local first = layer.first == index
		if layer.kind == "quote" then
			node = ui.column {
				w_full = true,
				items = "stretch",
				pl = "$space.5",
				pt = if first then nil else gap,
				border_sides = { 0, 0, 0, 3 },
				border_color = "$border",
				node,
			}
			if not first then
				gap = nil
			end
		else
			node = list_item(if first then layer.marker else nil, if first then layer.task else nil, node, props)
		end
		layer = layer.parent
	end
	local fragment = row.fragment
	if row.layer or fragment.kind == "block" or (fragment.kind == "fence" and fragment.fence.quiet) then
		node = measured(node, props)
	end
	return ui.column { w_full = true, items = "start", pt = gap, node }
end

local File = ui.component(function(input: FileProps): Node
	local props = mount(input.text, "document", input.path)
	local rows = project(parse(props), input.front, line_reader(input.kinds, input.lines))
	local visible: { [number]: boolean } = {}
	local target = 1
	for index, row in rows do
		if row.line > (input.saved_line or 1) then
			break
		end
		target = index
	end
	local remembered = target
	local restoring = target > 1
	local closing = false
	local function remember()
		if restoring or closing then
			return
		end
		local first: number? = nil
		for index in visible do
			if first == nil or index < first then
				first = index
			end
		end
		-- Until the reader moves, the exact line the text left stays.
		if first and first ~= remembered then
			remembered = first
			input.remember(rows[first].line)
		end
	end

	ui.effect(function()
		if not restoring then
			return
		end
		local list = input.list_ref:get()
		if list then
			local cancel = ui.after(0, function()
				list:scroll_to_row(target, { align = "start" })
			end)
			ui.on_cleanup(cancel)
		end
	end)
	ui.on_cleanup(function()
		remember()
		closing = true
	end)

	return ui.list {
		id = "files-markdown-body",
		ref = input.list_ref,
		offset = input.offset,
		w_full = true,
		h_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		min_w = 0,
		measured = true,
		height = ROW_ESTIMATE,
		count = #rows,
		ahead = 0,
		overscan = 4,
		row = function(index: number): Node
			ui.on_cleanup(function()
				visible[index] = nil
			end)
			return ui.column {
				id = `files-markdown-row-{index}`,
				w_full = true,
				px = "$reviu.size.contentInset",
				pt = if index == 1 then "$space.7" else 0,
				pb = if index == #rows then "$space.8" else 0,
				on_visible = function(shown: boolean)
					visible[index] = if shown then true else nil
					if restoring and shown and index == target then
						restoring = false
					end
					remember()
				end,
				row_view(rows[index], index, props),
			}
		end,
		row_text = function(index: number): string
			return fragment_text(rows[index].fragment)
		end,
	}
end)

local M = {}

function M.file(props: FileProps): Node
	return File(props)
end

function M.view(props: Props): Node
	return Document(props)
end

return M
