--!strict
-- Command palette (⌘K): renders core's PaletteState and forwards every
-- interaction back as a palette message through app.dispatch.

require("../ds/theme")
local Hover = require("../ds/hover")

local Icon = require("../ds/icon")
local FileIcon = require("../code/file_icon")
local Sidebar = require("./sidebar")

export type Item = {
	group: string,
	title: string,
	detail: string,
	command: string?,
}

export type PaletteState = {
	query: string,
	selected: number,
	items: { Item },
}

export type Model = {
	palette: PaletteState?,
}

type Dispatch = (kind: string, value: any?) -> ()
type Reader = () -> Model

type Row = {
	kind: "header" | "item" | "pad",
	key: string,
	h: number,
	label: string?,
	pad_top: number?,
	item: Item?,
	index: number?,
}

local PANEL_MAX_H = 560
local PANEL_RADIUS = ui.raw(12, "mockup palette panel radius is 12px and has no theme token")
local HEADER_H = 48
local HEADER_INSET = ui.raw(14, "mockup palette header inset is 14px")
local HEADER_GAP = ui.raw(10, "mockup palette header gap is 10px")
local ITEM_H = 34
local ITEM_GAP = ui.raw(10, "mockup palette item gap is 10px")
local ITEM_TRAILING = ui.raw(10, "mockup palette item trailing inset is 10px")
local GROUP_H = 26
local GROUP_GAP = 12
local TOP_PAD = 4
local BOTTOM_PAD = 6
local EMPTY_PAD_Y = ui.raw(28, "mockup palette empty state vertical padding is 28px")
local MOTION_NORMAL = (ui.theme.get("motion.duration.normal") :: number?) or 180
local MOTION_EASE = (ui.theme.get("motion.ease.enter") :: string?) or "out(3)"

local GROUP_LABEL: { [string]: string } = {
	workspaces = "WORKSPACES",
	files = "ARCHIVOS",
	guide = "GUÍA",
	actions = "ACCIONES",
}

local function app_color(name: string): string
	return ui.raw(ui.theme.get(name) :: string, `theme token {name} has no standard alias`)
end

local function reader(model: any): Reader
	if type(model) == "function" then
		return model :: Reader
	end
	local is_state = false
	if type(model) == "userdata" then
		local ok, getter = pcall(function()
			return (model :: any).get
		end)
		is_state = ok and type(getter) == "function"
	elseif type(model) == "table" and getmetatable(model) ~= nil and type(model.get) == "function" then
		is_state = true
	end
	if is_state then
		local state = model :: any
		return function(): Model
			return state:get()
		end
	end
	local fixed = model :: Model
	local function same(): Model
		return fixed
	end
	return same
end

local function viewport(): { width: number, height: number }?
	local size = ui.window.size:get()
	if size.width > 1 and size.height > 1 then
		return size
	end
	return nil
end

local function max_panel_height(): number
	local size = viewport()
	if size == nil then
		return PANEL_MAX_H
	end
	return math.min(PANEL_MAX_H, size.height * 0.76)
end

local function top_inset(): number
	local size = viewport()
	if size == nil then
		return 88
	end
	return math.max(0, math.floor(size.height * 0.12))
end

local function list_max_height(): number
	return math.max(0, max_panel_height() - HEADER_H - 2)
end

local function mode_of(query: string): string?
	local first = string.sub(query, 1, 1)
	if first == ">" then
		return "actions"
	elseif first == "@" then
		return "files"
	end
	return nil
end

local function placeholder_for(query: string): string
	local mode = mode_of(query)
	if mode == "actions" then
		return "Acción…"
	elseif mode == "files" then
		return "Archivo…"
	end
	return "Buscar…"
end

local function mode_label(query: string): string
	local mode = mode_of(query)
	if mode == "actions" then
		return "Solo acciones"
	elseif mode == "files" then
		return "Solo archivos"
	end
	return ""
end

local function empty_text(query: string): string
	local rest = string.gsub(query, "^[>@]", "")
	rest = string.match(rest, "^%s*(.-)%s*$") or rest
	return `Nada coincide con «{rest}»`
end

local function query_of(palette: PaletteState?): string
	if palette ~= nil and type(palette.query) == "string" then
		return palette.query
	end
	return ""
end

local function build_rows(palette: PaletteState?): { Row }
	local rows: { Row } = { { kind = "pad", key = "pad:top", h = TOP_PAD } }
	if palette ~= nil and type(palette.items) == "table" then
		local last_group: string? = nil
		local headers = 0
		for i, item in palette.items do
			if item.group ~= last_group then
				headers += 1
				local gap = if headers == 1 then 0 else GROUP_GAP
				local label = GROUP_LABEL[item.group] or string.upper(item.group)
				table.insert(rows, {
					kind = "header",
					key = `head:{i}`,
					h = GROUP_H + gap,
					label = label,
					pad_top = gap,
				})
				last_group = item.group
			end
			table.insert(rows, {
				kind = "item",
				key = `item:{i}:{item.group}:{item.title}`,
				h = ITEM_H,
				item = item,
				index = i - 1,
			})
		end
	end
	table.insert(rows, { kind = "pad", key = "pad:bottom", h = BOTTOM_PAD })
	return rows
end

local function detail_status_key(detail: string): string
	if detail == "Revisado" then
		return "done"
	elseif detail == "Nuevos cambios" then
		return "changed"
	elseif detail == "Feedback enviado" then
		return "sent"
	end
	return "new"
end

local function item_icon(item: Item): Node
	if item.group == "files" then
		return FileIcon.view(item.title, 14)
	end
	if item.group == "workspaces" then
		return Sidebar.status_mark(function(): string
			return detail_status_key(item.detail)
		end)
	end
	if item.group == "guide" then
		return Icon.view("guide", 16)
	end
	local command = item.command or ""
	if command == "go_home" then
		return Icon.view("folder", 16)
	elseif command == "reload" then
		return Icon.view("refresh", 16)
	elseif command == "set_tab" then
		return Icon.view(if string.find(item.title, "Guía", 1, true) then "guide" else "code", 16)
	elseif command == "set_layout" then
		return Icon.view(if string.find(item.title, "Dividido", 1, true) then "split" else "unified", 16)
	elseif command == "set_theme" then
		return Icon.view(if string.find(item.title, "Claro", 1, true) then "sun" else "moon", 16)
	elseif command == "toggle_reviewed" then
		return Icon.view("checkCircle", 16)
	elseif command == "mark_selected_seen" or command == "show_hidden" then
		return Icon.view("eye", 16)
	end
	return Icon.view("arrow", 16)
end

local function is_shortcut(e: KeyEvent): boolean
	return e.cmd and not e.shift and not e.alt and string.lower(e.key) == "k"
end

local function key_pressed(e: KeyEvent, dispatch: Dispatch): boolean
	local key = e.key
	if is_shortcut(e) then
		if not e["repeat"] then
			dispatch("palette_close")
		end
		return true
	end
	if key == "Escape" then
		dispatch("palette_close")
		return true
	end
	local down = key == "ArrowDown" or (key == "Tab" and not e.shift) or (e.ctrl and key == "n")
	local up = key == "ArrowUp" or (key == "Tab" and e.shift) or (e.ctrl and key == "p")
	if down then
		dispatch("palette_move", 1)
		return true
	elseif up then
		dispatch("palette_move", -1)
		return true
	elseif key == "Enter" then
		if not e["repeat"] then
			dispatch("palette_confirm")
		end
		return true
	end
	return false
end

type BodyProps = {
	read: Reader,
	dispatch: Dispatch,
}

local Body = ui.component(function(props: BodyProps): Node
	local read = props.read
	local dispatch = props.dispatch
	local list_ref = ui.ref()
	local opening: any = nil

	local function stop_opening()
		if opening ~= nil then
			opening:revert()
			opening = nil
		end
	end

	ui.effect(function()
		if ui.prefers.reduced_motion:get() then
			stop_opening()
		end
	end)
	ui.on_cleanup(stop_opening)

	local rows = ui.computed(function(): { Row }
		return build_rows(read().palette)
	end)

	local heights = ui.computed(function(): { number }
		local out: { number } = {}
		for _, row in rows:get() do
			table.insert(out, row.h)
		end
		return out
	end)

	local total_height = ui.computed(function(): number
		local total = 0
		for _, height in heights:get() do
			total += height
		end
		return total
	end)

	local function has_items(): boolean
		local palette = read().palette
		return palette ~= nil and type(palette.items) == "table" and #palette.items > 0
	end

	ui.effect(function()
		local palette = read().palette
		if palette == nil then
			return
		end
		local target: number? = nil
		for i, row in rows:get() do
			if row.kind == "item" and row.index == palette.selected then
				target = i
				break
			end
		end
		if target == nil or list_ref:get() == nil then
			return
		end
		local query = palette.query
		local selected = palette.selected
		local row_index: number = target
		ui.after(0, function()
			local now = read().palette
			if now == nil or now.query ~= query or now.selected ~= selected then
				return
			end
			local list = list_ref:peek()
			if list ~= nil then
				list:scroll_to_row(row_index, { align = "nearest" })
			end
		end)
	end)

	local function on_key(e: KeyEvent): boolean
		return key_pressed(e, dispatch)
	end

	local function header_row(row: Row): Node
		local pad_top = row.pad_top or 0
		return ui.div {
			w_full = true,
			h = row.h,
			pt = pad_top,
			px = "$space.3",
			ui.row {
				w_full = true,
				h = GROUP_H,
				px = "$space.4",
				gap = "$space.4",
				items = "center",
				ui.text {
					row.label or "",
					literal = true,
					text_size = "$font.size.xs",
					weight = "$font.weight.semibold",
					letter_spacing = 0.6,
					color = "$text.tertiary",
				},
			},
		}
	end

	local function pad_row(row: Row): Node
		return ui.div { w_full = true, h = row.h }
	end

	local function item_row(row: Row): Node
		local item = row.item :: Item
		local index = row.index :: number
		local ref = ui.ref()
		local function selected(): boolean
			local palette = read().palette
			return palette ~= nil and palette.selected == index
		end
		local background, on_hover = Hover.row(ref, selected)
		local text_props: { [any]: any } = {
			grow = 1,
			shrink = 1,
			min_w = 0,
			items = "baseline",
			gap = "$space.4",
		}
		table.insert(text_props, ui.text {
			item.title,
			literal = true,
			text_size = "$font.size.md",
			color = "$text.primary",
			truncate = true,
			shrink = 1,
			min_w = 0,
		})
		if type(item.detail) == "string" and item.detail ~= "" then
			table.insert(text_props, ui.text {
				item.detail,
				literal = true,
				font = if item.group == "files" then "$font.mono" else "$font.sans",
				text_size = "$font.size.sm",
				color = "$text.tertiary",
				truncate = true,
				shrink = 6,
				min_w = 48,
			})
		end
		local icon_slot = ui.row {
			w = 16,
			h = 16,
			shrink = 0,
			items = "center",
			justify = "center",
			color = function(): string
				return if selected() then "$text.primary" else "$text.tertiary"
			end,
			item_icon(item),
		}
		return ui.div {
			w_full = true,
			h = row.h,
			px = "$space.3",
			ui.row {
				id = `palette-item-{index}`,
				ref = ref,
				w_full = true,
				h_full = true,
				pl = "$space.4",
				pr = ITEM_TRAILING,
				gap = ITEM_GAP,
				items = "center",
				rounded = "$radius.lg",
				bg = background,
				color = function(): string
					return if selected() then "$text.primary" else "$text.secondary"
				end,
				cursor = "pointer",
				role = "option",
				selected = selected,
				label = item.title,
				on_hover = on_hover,
				on_click = function()
					dispatch("palette_click", index)
				end,
				icon_slot,
				ui.row(text_props),
			},
		}
	end

	local function build_row(row: Row): Node
		if row.kind == "header" then
			return header_row(row)
		elseif row.kind == "item" then
			return item_row(row)
		end
		return pad_row(row)
	end

	local list = ui.list {
		id = "palette-list",
		ref = list_ref,
		w_full = true,
		h = function(): number
			return math.min(list_max_height(), total_height:get())
		end,
		data = rows,
		key = function(row: Row): string
			return row.key
		end,
		heights = heights,
		row = build_row,
		scrollbar = false,
		overscroll = "contain",
		overscan = 4,
	}

	local empty = ui.column {
		id = "palette-empty",
		w_full = true,
		px = "$space.6",
		py = EMPTY_PAD_Y,
		items = "center",
		justify = "center",
		ui.text {
			function(): string
				return empty_text(query_of(read().palette))
			end,
			literal = true,
			wrap = true,
			align = "center",
			text_size = "$font.size.md",
			color = "$text.tertiary",
		},
	}

	local mode_chip = ui.show(function(): boolean
		local query = query_of(read().palette)
		return mode_of(query) ~= nil
	end, ui.row {
		id = "palette-mode",
		h = ui.raw(20, "mockup palette mode chip height is 20px"),
		px = ui.raw(7, "mockup palette mode chip inset is 7px"),
		shrink = 0,
		items = "center",
		rounded = "$radius.sm",
		bg = app_color("reviu.accent.soft"),
		ui.text {
			function(): string
				return mode_label(query_of(read().palette))
			end,
			literal = true,
			text_size = "$font.size.sm",
			weight = "$font.weight.medium",
			color = app_color("reviu.accent.ink"),
		},
	})

	local input = ui.input {
		id = "palette-input",
		value = function(): string
			return query_of(read().palette)
		end,
		on_change = function(text: string)
			dispatch("palette_query", text)
		end,
		label = "Buscar en la paleta",
		placeholder = function(): string
			return placeholder_for(query_of(read().palette))
		end,
		placeholder_color = "$text.tertiary",
		active_descendant = function(): string?
			local palette = read().palette
			if palette ~= nil and type(palette.items) == "table" and palette.selected >= 0 and palette.selected < #palette.items then
				return `palette-item-{palette.selected}`
			end
			return nil
		end,
		grow = 1,
		shrink = 1,
		min_w = 0,
		h = HEADER_H,
		px = 0,
		py = 0,
		bg = "transparent",
		border = 0,
		rounded = "$radius.sm",
		color = "$text.primary",
		font = "$font.sans",
		text_size = "$font.size.lg",
		focus = { border = 0, outline = 0 },
		on_key = on_key,
	}

	local header = ui.row {
		id = "palette-header",
		w_full = true,
		h = HEADER_H,
		shrink = 0,
		pl = HEADER_INSET,
		pr = HEADER_INSET,
		gap = HEADER_GAP,
		items = "center",
		color = "$text.tertiary",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$border",
		Icon.view("search", 16),
		mode_chip,
		input,
	}

	return ui.column {
		id = "palette-panel",
		w_full = true,
		gap = 0,
		bg = "$surface.overlay",
		rounded = PANEL_RADIUS,
		border = 1,
		border_color = "$border.strong",
		shadow = "$shadow.lg",
		overflow = "hidden",
		color = "$text.primary",
		font = "$font.sans",
		text_size = "$font.size.md",
		on_key = on_key,
		on_mount = function(el: any)
			if ui.prefers.reduced_motion:peek() then
				return
			end
			opening = anime.animate(el, {
				opacity = { 0.7, 1 },
				scale = { 0.97, 1 },
				duration = MOTION_NORMAL,
				ease = MOTION_EASE,
			})
		end,
		header,
		ui.show(has_items, list, empty),
	}
end)

local function view(model: any, dispatch: Dispatch): Node
	local read = reader(model)
	local function on_key(e: KeyEvent): boolean
		if not is_shortcut(e) then
			return false
		end
		return key_pressed(e, dispatch)
	end
	return ui.modal {
		id = "command-palette",
		label = "Paleta de comandos",
		on_key = on_key,
		open = function(): boolean
			local snapshot = read()
			return snapshot ~= nil and snapshot.palette ~= nil
		end,
		on_close = function()
			dispatch("palette_close")
		end,
		placement = { x = "center", y = "start" },
		w = 640,
		mt = function(): number
			return top_inset()
		end,
		max_h = function(): number
			return max_panel_height()
		end,
		p = 0,
		gap = 0,
		bg = "transparent",
		border = 0,
		color = "$text.primary",
		font = "$font.sans",
		text_size = "$font.size.md",
		build = function(): Node
			return Body { read = read, dispatch = dispatch }
		end,
	}
end

return {
	view = view,
}
