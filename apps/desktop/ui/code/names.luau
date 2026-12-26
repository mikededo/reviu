--!strict
local Action = require("../ds/action")
local Line = require("../files/line")
local CodeCopy = require("./copy")

type Dispatch = (string, any) -> ()
local answer = ui.shared("app.names", nil :: any)
local SITE_HEIGHT = 28

local function text(value: any): string
	return if type(value) == "string" then value else ""
end

local function focus(ref: any)
	local element = ref:peek()
	if element then
		element:focus({ scroll = false })
	end
end

local function status(model: any): string
	if model.notice then
		return text(model.notice)
	end
	local count = model.count or 0
	local count_label = if model.uses then (if count == 1 then "1 resultado" else `{count} resultados`)
		else (if count == 1 then "1 candidata" else `{count} candidatas`)
	if model.searching then
		return if count > 0 then `{count_label} · Buscando…` else "Buscando…"
	end
	return if model.capped then `{count_label} · Se muestran los primeros 10.000` else count_label
end

local function close_button(dispatch: Dispatch): Node
	return Action {
		text = "Volver",
		tone = "ghost",
		on_click = function()
			dispatch("names_escape")
		end,
	}
end

local function site_row(index: number, dispatch: Dispatch): Node
	local site: any = ui.call_sync("names.site", index)
	if type(site) ~= "table" then
		return ui.div { h = SITE_HEIGHT }
	end
	return ui.row {
		id = `name-site-{index}`,
		h = SITE_HEIGHT,
		w_full = true,
		min_w = 0,
		items = "center",
		px = "$space.5",
		gap = "$space.4",
		cursor = "pointer",
		focusable = false,
		role = "button",
		label = `{site.path}:{site.line} {site.before}{site.name}{site.after}`,
		bg = function(): string
			local current = answer:get()
			return if current and current.selected == index then "$reviu.accent.soft" else "$reviu.surface"
		end,
		hover = { bg = "$hover" },
		on_click = function()
			dispatch("names_open", index)
		end,
		ui.text {
			if site.group then text(site.path) else "",
			w = "25%",
			shrink = 0,
			literal = true,
			truncate = true,
			font = "$font.mono",
			text_size = "$font.size.xs",
			color = "$text.secondary",
		},
		ui.text {
			tostring(site.line or ""),
			w = 46,
			shrink = 0,
			align = "right",
			font = "$font.mono",
			text_size = "$font.size.xs",
			color = "$text.tertiary",
		},
		ui.row {
			grow = 1,
			min_w = 0,
			overflow = "hidden",
			ui.rich {
				font = "$font.mono",
				text_size = "$font.size.xs",
				wrap = false,
				color = "$text.primary",
				ui.span { text(site.before) },
				ui.span { text(site.name), color = "$reviu.accent.ink", weight = 600 },
				ui.span { text(site.after) },
			},
		},
		if site.defines then ui.text {
			"Definición",
			shrink = 0,
			text_size = "$font.size.xs",
			color = "$text.secondary",
		} else nil,
	}
end

local function panel(request: number, dispatch: Dispatch, panel_ref: any): Node
	local list = ui.ref()
	local selected = 1
	ui.effect(function()
		local model = answer:get()
		if not model or model.request ~= request or model.selected == selected then
			return
		end
		selected = model.selected
		local element = list:peek()
		if element then
			element:scroll_to_row(selected, { align = "nearest" })
		end
	end)
	return ui.column {
		id = "names-panel",
		ref = panel_ref,
		absolute = true,
		left = 0,
		right = 0,
		bottom = 0,
		h = 248,
		max_h = "60%",
		bg = "$reviu.surface",
		border = 1,
		border_sides = { 1, 0, 0, 0 },
		border_color = "$reviu.line",
		focusable = true,
		focus = { outline = 0 },
		on_key = function(e: KeyEvent): boolean
			if e.editing or e.cmd or e.ctrl or e.meta or e.alt then return false end
			if e.key == "ArrowUp" or e.key == "k" then
				dispatch("names_move", -1)
			elseif e.key == "ArrowDown" or e.key == "j" then
				dispatch("names_move", 1)
			elseif e.key == "Enter" then
				local model = answer:peek()
				if model and model.count > 0 then dispatch("names_open", model.selected) end
			elseif e.key == "Escape" then
				dispatch("names_escape")
			else
				return false
			end
			return true
		end,
		ui.row {
			w_full = true,
			px = "$space.5",
			py = "$space.3",
			items = "center",
			gap = "$space.5",
			ui.text {
				function(): string
					local model = answer:get()
					if not model then return "" end
					return if model.uses then `Usos de {model.name}` else `Definiciones candidatas de {model.name}`
				end,
				grow = 1,
				min_w = 0,
				truncate = true,
				literal = true,
				heading = 2,
				weight = "$font.weight.semibold",
				text_size = "$font.size.sm",
				color = "$text.primary",
			},
			ui.text {
				function(): string return status(answer:get() or {}) end,
				id = "names-count",
				text_size = "$font.size.xs",
				color = "$text.secondary",
			},
			close_button(dispatch),
		},
		ui.presence(function(): string? return (answer:get() or {}).warning end, function(warning: string): Node
			return ui.text { warning, px = "$space.5", pb = "$space.3", text_size = "$font.size.xs", color = "$text.secondary" }
		end),
		ui.list {
			id = "names-sites",
			ref = list,
			w_full = true,
			grow = 1,
			basis = 0,
			min_h = 0,
			overscan = 0,
			ahead = 0,
			overscroll = "contain",
			height = SITE_HEIGHT,
			count = function(): number return (answer:get() or {}).count or 0 end,
			row = function(index: number): Node return site_row(index, dispatch) end,
		},
	}
end

local function file_line(file: any, index: number): any
	local payload = ui.call_sync("names.line", { request = file.request, line = index })
	return if type(payload) == "table" then payload else { text = "" }
end

local function file_lines(file: any, wrap: boolean, mounted: { [number]: boolean }): Node
	local list = ui.ref()
	local line_height = (ui.theme.get("reviu.font.line.code") :: number?) or 19
	local across = if wrap then nil else { offset = ui.use_state(0), columns = file.columns }
	local function fetch(index: number): any
		return file_line(file, index)
	end
	local centered = false
	ui.effect(function()
		local element = list:get()
		if centered or not element or (element.height or 0) <= 0 then return end
		centered = true
		local cancel = ui.after(0, function()
			local current = list:peek()
			if current then current:scroll_to_row(file.line, { align = "center" }) end
		end)
		ui.on_cleanup(cancel)
	end)
	return ui.list {
		id = "name-file-list",
		ref = list,
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		measured = true,
		overscan = 4,
		overscroll = "contain",
		height = line_height,
		count = file.lines,
		offset = ui.use_state(math.max(0, (file.line - 1) * line_height - 120)),
		row_text = function(index: number): string return text(fetch(index).text) end,
		row = function(index: number): Node
			mounted[index] = true
			ui.on_cleanup(function()
				mounted[index] = nil
			end)
			return ui.div {
				id = `name-file-line-{index}`,
				w_full = true,
				Line.view(index, "name-file", fetch(index), function(): any return fetch(index) end, across, index == file.line, function(): number?
					return list.width
				end),
			}
		end,
	}
end

local function file_view(dispatch: Dispatch, file_ref: any, wrap: () -> boolean): Node
	local model = answer:peek()
	local file = model.file
	local mounted: { [number]: boolean } = {}
	return ui.column {
		id = "names-file",
		ref = file_ref,
		absolute = true,
		top = 0,
		bottom = 0,
		left = 0,
		right = 0,
		bg = "$reviu.surface",
		focusable = true,
		selectable = true,
		selection_radius = 0,
		on_copy = function(request: SelectionCopy): ClipboardContent?
			local span = request.rows[1]
			if not span or #request.rows ~= 1 or span.list ~= "name-file-list" or request.leaves[1] == "name-file-path" then
				return nil
			end
			return CodeCopy.rows(request, span.first, span.last, wrap(), false, function(index: number): (string, string, string?)
				return text(file_line(file, index).text), `name-file-line-{index}`, nil
			end, function(index: number): boolean
				return mounted[index] == true
			end)
		end,
		focus = { outline = 0 },
		on_key = function(e: KeyEvent): boolean
			if e.key ~= "Escape" or e.editing then return false end
			dispatch("names_escape")
			return true
		end,
		ui.row {
			w_full = true,
			px = "$space.5",
			py = "$space.3",
			items = "center",
			gap = "$space.5",
			border = 1,
			border_sides = { 0, 0, 1, 0 },
			border_color = "$reviu.line",
			ui.text {
				text(file.path),
				id = "name-file-path",
				font = "$font.mono",
				heading = 2,
				grow = 1,
				min_w = 0,
				literal = true,
				truncate = true,
				color = "$text.primary",
			},
			ui.text {
				if file.old then `Versión anterior · {file.revision}` else `Versión {file.revision}`,
				text_size = "$font.size.xs",
				color = "$text.secondary",
			},
			close_button(dispatch),
		},
		if model.warning then ui.text {
			model.warning,
			px = "$space.5",
			py = "$space.3",
			text_size = "$font.size.xs",
			color = "$text.secondary",
		} else nil,
		ui.presence(function(): string?
			local current = (answer:get() or {}).file
			if not current or current.request ~= file.request then return nil end
			return if current.error then "error" elseif current.lines > 0 then "ready" else "loading"
		end, function(mode: string): Node
			local current = answer:peek().file
			return if mode == "ready" then file_lines(current, wrap(), mounted) else ui.text {
				if mode == "error" then text(current.error) else "Leyendo el archivo…",
				id = "name-file-status",
				px = "$space.5",
				py = "$space.4",
				text_size = "$font.size.sm",
				color = "$text.secondary",
			}
		end),
	}
end

local function layers(dispatch: Dispatch, diff: any, wrap: () -> boolean): { Node }
	local panel_ref = ui.ref()
	local file_ref = ui.ref()
	local active = "diff"
	ui.effect(function()
		local model = answer:get()
		local panel_el = panel_ref:get()
		local file_el = file_ref:get()
		if model and model.file then
			if file_el and active ~= "file" then
				active = "file"
				focus(file_ref)
			end
		elseif model and model.panel then
			if panel_el and active ~= "panel" then
				active = "panel"
				focus(panel_ref)
			end
		elseif active ~= "diff" then
			active = "diff"
			focus(diff)
		end
	end)
	local function covers(): boolean
		local model = answer:get()
		return model ~= nil and (model.panel or model.file ~= nil)
	end
	return {
		-- `z` orders siblings only: one box over the pinned header holds both layers.
		ui.div {
			id = "names-layers",
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			z = 9,
			pointer_events = function(): "auto" | "none" return if covers() then "auto" else "none" end,
			on_wheel = covers,
			ui.presence(function(): number?
				local model = answer:get()
				return if model and model.panel then model.request else nil
			end, function(request: number): Node return panel(request, dispatch, panel_ref) end),
			ui.presence(function(): number? return ((answer:get() or {}).file or {}).request end, function(): Node
				return file_view(dispatch, file_ref, wrap)
			end),
		},
		ui.presence(function(): boolean?
			local model = answer:get()
			return if model and not model.panel and not model.file then true else nil
		end, function(): Node
			return ui.text {
				function(): string return status(answer:get() or {}) end,
				id = "names-notice",
				absolute = true,
				right = 8,
				bottom = 8,
				z = 11,
				pointer_events = "none",
				bg = "$surface.raised",
				border = 1,
				border_color = "$reviu.line",
				px = "$space.4",
				py = "$space.3",
				text_size = "$font.size.sm",
				color = "$text.secondary",
			}
		end),
	}
end

return { layers = layers, answer = answer }
