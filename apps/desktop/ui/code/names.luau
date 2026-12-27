--!strict
local Action = require("../ds/action")
local Line = require("../files/line")
local CodeCopy = require("./copy")

local answer = ui.shared("app.names", nil :: any)

local function text(value: any): string
	return if type(value) == "string" then value else ""
end

local function file_line(file: any, index: number): any
	local payload = ui.call_sync("names.line", { request = file.request, line = index })
	return if type(payload) == "table" then payload else { text = "" }
end

-- The file of a site: `prefix` names its rows and `align` is where its line shows.
local function code(file: any, prefix: string, align: "start" | "center", wrap: boolean): Node
	local list = ui.ref()
	local line_height = (ui.theme.get("reviu.font.line.code") :: number?) or 19
	local across = if wrap then nil else { offset = ui.use_state(0), columns = file.columns }
	local mounted: { [number]: boolean } = {}
	local function fetch(index: number): any
		return file_line(file, index)
	end
	local cancel: (() -> ())? = nil
	ui.effect(function()
		if cancel or (list.height or 0) <= 0 then return end
		cancel = ui.after(0, function()
			local element = list:peek()
			if element then element:scroll_to_row(file.line, { align = align }) end
		end)
	end)
	ui.on_cleanup(function()
		if cancel then cancel() end
	end)
	return ui.column {
		w_full = true,
		grow = 1,
		basis = 0,
		min_w = 0,
		min_h = 0,
		selectable = true,
		selection_radius = 0,
		on_copy = function(request: SelectionCopy): ClipboardContent?
			local span = request.rows[1]
			if not span or #request.rows ~= 1 or span.list ~= `{prefix}-list` then
				return nil
			end
			return CodeCopy.rows(request, span.first, span.last, wrap, false, function(index: number): (string, string, string?)
				return text(fetch(index).text), `{prefix}-line-{index}`, nil
			end, function(index: number): boolean
				return mounted[index] == true
			end)
		end,
		ui.list {
			id = `{prefix}-list`,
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
			offset = ui.use_state(math.max(0, (file.line - 1) * line_height - (if align == "center" then 120 else 0))),
			row_text = function(index: number): string return text(fetch(index).text) end,
			row = function(index: number): Node
				mounted[index] = true
				ui.on_cleanup(function()
					mounted[index] = nil
				end)
				return ui.div {
					id = `{prefix}-line-{index}`,
					w_full = true,
					Line.view(index, prefix, fetch(index), function(): any return fetch(index) end, across, index == file.line, function(): number?
						return list.width
					end),
				}
			end,
		},
	}
end

local function file_view(wrap: () -> boolean, leave: () -> ()): Node
	local model = answer:peek()
	local file = model.file
	local file_ref = ui.ref()
	local back_ref = ui.ref()
	ui.effect(function()
		local element = file_ref:get()
		if element then element:focus({ scroll = false }) end
	end)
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
		focus = { outline = 0 },
		aria_modal = true,
		on_key = function(e: KeyEvent): boolean
			if e.key == "Escape" and not e.editing then
				leave()
				return true
			elseif e.key ~= "Tab" then
				return false
			end
			-- What the file covers stays out of the tab order.
			local element = if e.shift then file_ref:peek() else back_ref:peek()
			if element then element:focus({ scroll = false }) end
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
			Action { id = "name-file-back", ref = back_ref, text = "Volver", tone = "ghost", on_click = leave },
		},
		ui.presence(function(): string?
			local current = (answer:get() or {}).file
			if not current or current.request ~= file.request then return nil end
			return if current.error then "error" elseif current.lines > 0 then "ready" else "loading"
		end, function(mode: string): Node
			local current = answer:peek().file
			return if mode == "ready" then code(current, "name-file", "center", wrap()) else ui.text {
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

-- The selected site's whole file, over the diff.
local function layer(wrap: () -> boolean, leave: () -> ()): Node
	local function covers(): boolean
		return (answer:get() or {}).expanded == true
	end
	-- `z` orders siblings only: one box over the pinned header holds the file.
	return ui.div {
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
			return if model and model.expanded then model.file.request else nil
		end, function(): Node
			return file_view(wrap, leave)
		end),
	}
end

return { layer = layer, answer = answer, code = code }
