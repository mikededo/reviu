--!strict
-- Archivos viewer: one number column and the code of the active file.

local Action = require("../ds/action")
local Empty = require("../ds/empty")
local Segmented = require("../ds/segmented")
local Rows = require("../code/rows")
local Line = require("./line")
local CodeCopy = require("../code/copy")
local RowView = require("../code/row_view")
local CodePane = require("../code/pane")
local Markdown = require("../markdown/document")
local Shortcuts = require("../shortcuts")

export type Dispatch = (kind: string, value: unknown) -> ()

local EMPTY: any = { key = "", state = "loading", error = nil, filter = "", count = 0, rows = {}, tabs = {}, file = nil }
local LOADING_DELAY = 250
local BLAME_DELAY = 300
local INK_Y = 1
local POSITIONS: { [string]: number } = {}
local pending_blame: string? = nil
local blame_version = ui.shared("app.files.blame.version", 0)

local function snapshot_of(read: () -> any): any
	local snapshot = read()
	return if type(snapshot) == "table" then snapshot else EMPTY
end

local function line_height(): number
	return (ui.theme.get("reviu.font.line.code") :: number?) or 19
end

local function bytes_text(bytes: any): string
	local value = tonumber(bytes) or 0
	if value >= 1024 * 1024 then
		return string.format("%.1f MiB", value / (1024 * 1024))
	elseif value >= 1024 then
		return string.format("%.1f KiB", value / 1024)
	end
	return `{math.floor(value)} B`
end

local function fetch_line(path: string, line: number): any
	local payload: any = ui.call_sync("files.line", { path = path, line = line })
	if type(payload) ~= "table" then
		return { text = "", spans = nil }
	end
	return payload
end

local function theme_number(name: string, fallback: number): number
	local value = ui.theme.get(name)
	return if type(value) == "number" then value else fallback
end

local function note_from(payload: any): string?
	if type(payload) ~= "table" then
		return nil
	end
	if payload.uncommitted == true then
		return "Sin confirmar"
	end
	local author = string.gsub(tostring(payload.author or ""), "[\r\n]+", " ")
	local when = tostring(payload.when or "")
	local summary = tostring(payload.summary or "")
	summary = string.gsub(summary, "[\r\n]+", " ")
	return `{author}, {when} · {summary}`
end

type BlameNote = { text: string, left: number, offset: number }

local function blame_note(text: string, line: string, offset: number, list_width: number, wrap: boolean): BlameNote?
	local font: MeasureTextStyle = {
		size = theme_number("reviu.font.size.12", 12),
		font = (ui.theme.get("font.mono") :: string?) or "monospace",
		weight = theme_number("font.weight.light", 300),
	}
	local gutter = theme_number("reviu.size.gutter", 36)
	local pl = theme_number("space.5", 12)
	local pr = theme_number("space.6", 16)
	local gap = theme_number("space.8", 24)
	-- As the line is drawn: wrapped code caps its indentation (code/rows.luau).
	local _, code, columns = RowView.code_parts(line, wrap)
	local char = ui.measure_text("0", font).w
	local cap = math.max(0, math.floor((list_width - gutter - pl - pr) / (2 * char)))
	local width = ui.measure_text(code, font).w + math.min(columns, cap) * char
	local left = gutter + pl + width + gap - offset
	if (offset == 0 and width > list_width - gutter - pl - pr) or left < gutter or left >= list_width then
		return nil
	end
	return { text = text, left = left, offset = offset }
end

local FileText = ui.component(function(props: {
	path: string,
	scope: string,
	lines: number,
	columns: number,
	wrap: boolean,
	dispatch: Dispatch,
}): Node
	local path = props.path
	local lines = props.lines
	local columns = props.columns
	local wrap = props.wrap
	local dispatch = props.dispatch
	local position_key = `{props.scope}|{path}`
	local saved = POSITIONS[position_key]
	local saved_row: number? = if saved ~= nil and lines > 0 then math.clamp(math.floor(saved), 1, lines) else nil
	local list_ref = ui.ref()
	local offset = ui.use_state(if saved_row then (saved_row - 1) * line_height() else 0)
	local across_offset = ui.state(`files.across|{position_key}`, 0)
	local visible: { [number]: boolean } = {}
	local restoring = saved_row ~= nil and saved_row > 1
	local tearing_down = false
	local row_notes: { [number]: State<BlameNote?> } = {}
	local hovered: number? = nil
	local armed: number? = nil
	local keyboard_line: number? = if pending_blame == position_key then (saved_row or 1) else nil
	if pending_blame == position_key then
		pending_blame = nil
	end
	local pressed_line: number? = nil
	local hover_timer: (() -> ())? = nil

	local function clear_hover()
		if hover_timer ~= nil then
			local cancel = hover_timer
			hover_timer = nil
			cancel()
		end
		local index = hovered
		hovered = nil
		armed = nil
		if index ~= nil then
			local state = row_notes[index]
			if state ~= nil and state:peek() ~= nil then
				state:set(nil)
			end
		end
	end

	local function show_note(index: number): boolean
		local state = row_notes[index]
		if state == nil then
			return false
		end
		local payload = ui.call_sync("files.blame", { path = path, line = index })
		local text = note_from(payload)
		local entry = nil
		if text ~= nil then
			local raw = fetch_line(path, index)
			entry = blame_note(text, tostring(raw.text or ""), if wrap then 0 else across_offset:peek(), list_ref.width or 0, wrap)
		end
		local old = state:peek()
		if entry == nil then
			if old ~= nil then
				state:set(nil)
			end
		elseif old == nil or old.text ~= entry.text or old.left ~= entry.left or old.offset ~= entry.offset then
			state:set(entry)
		end
		return text ~= nil
	end

	local function clear_keyboard_note()
		local index = keyboard_line
		keyboard_line = nil
		local state = if index then row_notes[index] else nil
		if state then
			state:set(nil)
		end
	end

	local function arm(index: number)
		if hovered ~= index then
			return
		end
		clear_keyboard_note()
		armed = index
		if not show_note(index) then
			dispatch("files_blame", path)
		end
	end

	local function enter_row(index: number)
		if hovered == index then
			return
		end
		clear_hover()
		hovered = index
		hover_timer = ui.after(BLAME_DELAY, function()
			hover_timer = nil
			arm(index)
		end)
	end

	local function leave_row(index: number)
		if hovered == index then
			clear_hover()
		end
	end

	local function top_line(): number?
		local top: number? = nil
		for line, on in visible do
			if on and (top == nil or line < top) then
				top = line
			end
		end
		return top
	end

	local function record_top()
		if restoring or tearing_down then
			return
		end
		local top = top_line()
		if top then
			POSITIONS[position_key] = top
		end
	end

	ui.effect(function()
		ui.on_cleanup(function()
			if not restoring then
				local top = top_line()
				if top then
					POSITIONS[position_key] = top
				end
			end
			tearing_down = true
		end)
	end)

	ui.effect(function()
		local list = list_ref:get()
		if not list then
			return
		end
		local row = saved_row
		if row == nil and keyboard_line == nil then
			restoring = false
			return
		end
		ui.after(0, function()
			local el = list_ref:peek()
			if el and row then
				el:scroll_to_row(row, { align = "start" })
			end
			ui.after(0, function()
				restoring = false
				if keyboard_line then
					show_note(keyboard_line)
				end
			end)
		end)
	end)

	local tracked_offset = false
	ui.effect(function()
		local _ = offset:get()
		if not wrap then
			local _ = across_offset:get()
		end
		if tracked_offset and not restoring then
			clear_hover()
			clear_keyboard_note()
		end
		tracked_offset = true
	end)

	ui.effect(function()
		local _ = blame_version:get()
		if keyboard_line ~= nil then
			show_note(keyboard_line)
		elseif armed ~= nil and hovered == armed then
			show_note(armed)
		end
	end)

	ui.on_cleanup(function()
		if hover_timer ~= nil then
			local cancel = hover_timer
			hover_timer = nil
			cancel()
		end
		hovered = nil
		armed = nil
		row_notes = {}
	end)

	local function perform(action: string): boolean
		if action == "blame_line" then
			local index = if pressed_line and visible[pressed_line] then pressed_line else top_line()
			if index then
				clear_hover()
				clear_keyboard_note()
				keyboard_line = index
				if not show_note(index) then
					dispatch("files_blame", path)
				end
			end
			return true
		end
		local list = list_ref:peek()
		local viewport = if list and list.height and list.height > 0 then list.height else 360
		local page = math.max(line_height(), viewport * 0.875)
		local delta = if action == "next_line" then line_height()
			elseif action == "prev_line" then -line_height()
			elseif action == "page_down" then page
			else -page
		pressed_line = nil
		offset:set(math.max(0, offset:peek() + delta))
		return true
	end

	Shortcuts.listen("file_viewer", perform)
	Shortcuts.listen("files", perform)

	local function on_scroll_key(e: KeyEvent): boolean
		if e.editing or e.cmd or e.ctrl or e.meta or e.alt then
			return false
		end
		local action = Shortcuts.resolve("file_viewer", e)
		if action then
			return perform(action)
		elseif e.key == "ArrowDown" then
			return perform("next_line")
		elseif e.key == "ArrowUp" then
			return perform("prev_line")
		elseif e.key == "PageDown" then
			return perform("page_down")
		elseif e.key == "PageUp" then
			return perform("page_up")
		elseif e.key == "Home" then
			pressed_line = nil
			offset:set(0)
			return true
		elseif e.key == "End" then
			pressed_line = nil
			offset:set(1e12)
			return true
		end
		return false
	end

	local function build_line(index: number): Node
		local payload = fetch_line(path, index)
		local across = if wrap then nil else { offset = across_offset, columns = columns }
		local note = ui.use_state<<BlameNote?>>(nil)
		row_notes[index] = note

		local function on_visible(visible_now: boolean)
			if tearing_down then
				return
			end
			if visible_now then
				visible[index] = true
			else
				visible[index] = nil
			end
			record_top()
		end

		ui.on_cleanup(function()
			if visible[index] then
				visible[index] = nil
				record_top()
			end
			if row_notes[index] == note then
				row_notes[index] = nil
			end
			if hovered == index then
				if hover_timer ~= nil then
					local cancel = hover_timer
					hover_timer = nil
					cancel()
				end
				hovered = nil
				armed = nil
			end
		end)

		return ui.div {
			id = `files-line-{index}`,
			relative = true,
			w_full = true,
			on_visible = on_visible,
			on_press = function()
				pressed_line = index
			end,
			on_hover = function(inside: boolean)
				if inside then
					enter_row(index)
				else
					leave_row(index)
				end
			end,
			Line.view(index, "files", payload, function(): any
				return fetch_line(path, index)
			end, across, nil, function(): number?
				return list_ref.width
			end),
			ui.presence(function(): any
				local entry = note:get()
				local x_offset = if wrap then 0 else across_offset:get()
				if entry == nil or entry.offset ~= x_offset or entry.left >= (list_ref.width or 0) then
					return nil
				end
				return entry
			end, function(entry: any): Node
				return ui.row {
					id = `files-blame-{index}`,
					absolute = true,
					top = 0,
					left = entry.left,
					right = 0,
					h = Rows.LINE_H,
					items = "center",
					overflow = "hidden",
					pointer_events = "none",
					selectable = false,
					ui.text {
						entry.text,
						literal = true,
						truncate = true,
						min_w = 0,
						shrink = 1,
						grow = 1,
						font = "$font.mono",
						weight = "$font.weight.light",
						text_size = Rows.CODE_SIZE,
						line_height = Rows.LINE_H,
						color = "$text.tertiary",
						y = INK_Y,
						selectable = false,
					},
				}
			end),
		}
	end

	local function row_text(index: number): string
		local payload = fetch_line(path, index)
		return RowView.display_code(tostring(payload.text or ""), wrap)
	end

	local list = ui.list {
		ref = list_ref,
		id = "files-viewer-list",
		overscroll = "contain",
		w_full = true,
		h_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		min_w = 0,
		count = lines,
		measured = true,
		height = line_height(),
		offset = offset,
		ahead = 0,
		overscan = 4,
		scrollbar = false,
		row = build_line,
		row_text = row_text,
	}

	return ui.row {
		id = "files-lines",
		w_full = true,
		h_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		bg = "$reviu.surface",
		selectable = true,
		on_copy = function(request: SelectionCopy): ClipboardContent?
			local span = request.rows[1]
			if not span or #request.rows ~= 1 or span.list ~= "files-viewer-list" then
				return nil
			end
			return CodeCopy.rows(request, span.first, span.last, wrap, false, function(index: number): (string, string, string?)
				return tostring(fetch_line(path, index).text or ""), `files-line-{index}`, nil
			end, function(index: number): boolean
				return row_notes[index] ~= nil
			end)
		end,
		-- Square, as the diff's: each line is its own text node (code/diff.luau).
		selection_radius = 0,
		focusable = true,
		focus = { outline = 0 },
		on_key = on_scroll_key,
		list,
	}
end)

local MarkdownFile = ui.component(function(props: {
	path: string,
	scope: string,
	lines: number,
	dispatch: Dispatch,
}): Node
	local path = props.path
	local lines = props.lines
	local dispatch = props.dispatch
	local position_key = `{props.scope}|{path}`
	local saved = POSITIONS[position_key]
	local saved_row: number? = if saved ~= nil and lines > 0 then math.clamp(math.floor(saved), 1, lines) else nil
	local scroll_ref = ui.ref()
	local offset = ui.use_state(0)
	local source: any = ui.call_sync("files.markdown", path)
	if type(source) ~= "table" then
		return ui.div { id = "files-markdown-empty", w_full = true, grow = 1, basis = 0, min_h = 0 }
	end
	local text = tostring(source.text or "")
	local front = if type(source.front) == "string" then source.front else nil

	local function remember(line: number)
		POSITIONS[position_key] = line
	end

	local function page(delta: number)
		local el = scroll_ref:peek()
		local height = if el and el.height and el.height > 0 then el.height else 360
		offset:set(math.max(0, offset:peek() + delta * height * 0.875))
	end

	local function perform(action: string): boolean
		if action == "next_line" then
			offset:set(math.max(0, offset:peek() + line_height()))
			return true
		elseif action == "prev_line" then
			offset:set(math.max(0, offset:peek() - line_height()))
			return true
		elseif action == "page_down" then
			page(1)
			return true
		elseif action == "page_up" then
			page(-1)
			return true
		elseif action == "blame_line" then
			pending_blame = position_key
			dispatch("files_blame", path)
			return true
		end
		return false
	end

	Shortcuts.listen("file_viewer", perform)
	Shortcuts.listen("files", perform)

	local function on_scroll_key(e: KeyEvent): boolean
		if e.editing or e.cmd or e.ctrl or e.meta or e.alt then
			return false
		end
		local action = Shortcuts.resolve("file_viewer", e)
		if action then
			return perform(action)
		elseif e.key == "ArrowDown" then
			return perform("next_line")
		elseif e.key == "ArrowUp" then
			return perform("prev_line")
		elseif e.key == "PageDown" then
			return perform("page_down")
		elseif e.key == "PageUp" then
			return perform("page_up")
		elseif e.key == "Home" then
			offset:set(0)
			return true
		elseif e.key == "End" then
			offset:set(1e12)
			return true
		end
		return false
	end

	return ui.column {
		id = "files-markdown",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		selectable = true,
		selection_radius = 0,
		focusable = true,
		focus = { outline = 0 },
		on_key = on_scroll_key,
		Markdown.file {
			text = text,
			front = front,
			path = path,
			list_ref = scroll_ref,
			offset = offset,
			kinds = tostring(source.kinds or ""),
			lines = if type(source.lines) == "table" then source.lines else {},
			saved_line = saved_row,
			remember = remember,
		},
	}
end)

local TextFile = ui.component(function(props: { read: () -> any, wrap: () -> boolean, dispatch: Dispatch }): Node
	local read = props.read
	local wrap = props.wrap
	local dispatch = props.dispatch
	local function file(): any
		local snapshot = snapshot_of(read)
		local value = snapshot.file
		return if type(value) == "table" then value else {}
	end
	return ui.presence(function(): string
		local snapshot = snapshot_of(read)
		local current = file()
		local path = tostring(current.path or "")
		local version = tostring(current.version or "")
		local formatted = if current.formatted == true then "formatted" else "text"
		return `{snapshot.key}|{path}|{version}|{if wrap() then "wrap" else "across"}|{formatted}`
	end, function(_key: string): Node
		local snapshot = snapshot_of(read)
		local current = if type(snapshot.file) == "table" then snapshot.file else {}
		local path = tostring(current.path or "")
		if current.formatted == true then
			return MarkdownFile {
				path = path,
				scope = tostring(snapshot.key or ""),
				lines = tonumber(current.lines) or 0,
				dispatch = dispatch,
			}
		end
		return FileText {
			path = path,
			scope = tostring(snapshot.key or ""),
			lines = tonumber(current.lines) or 0,
			columns = tonumber(current.columns) or 0,
			wrap = wrap(),
			dispatch = dispatch,
		}
	end)
end)

local function one_line(id: string, text: string): Node
	return ui.column {
		id = id,
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "start",
		px = "$reviu.size.contentInset",
		pt = "$reviu.space.9",
		ui.text {
			id = `{id}-label`,
			text,
			literal = true,
			text_size = "$font.size.md",
			color = "$text.secondary",
		},
	}
end

local function empty_view(): Node
	return ui.column {
		id = "files-empty",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "start",
		gap = "$space.5",
		px = "$reviu.size.contentInset",
		pt = "$reviu.space.10",
		bg = "$reviu.surface",
		Empty { icon = "file-code" },
		ui.text {
			id = "files-empty-title",
			"Ningún archivo abierto",
			heading = 2,
			text_size = "$font.size.xl",
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
		ui.row {
			id = "files-empty-hint",
			items = "center",
			gap = "$space.3",
			ui.row {
				items = "center",
				justify = "center",
				h = 16,
				min_w = 16,
				px = "$space.2",
				border = 1,
				border_color = "$border.strong",
				rounded = "$radius.sm",
				bg = "$surface.raised",
				ui.text {
					"⌘P",
					font = "$font.mono",
					weight = "$font.weight.light",
					text_size = "$font.size.xs",
					color = "$text.tertiary",
				},
			},
			ui.text {
				"Buscar archivo",
				text_size = "$font.size.sm",
				color = "$text.tertiary",
			},
		},
	}
end

local function failed_view(read: () -> any, dispatch: Dispatch): Node
	local message = ""
	local snapshot = snapshot_of(read)
	if type(snapshot.file) == "table" and type(snapshot.file.error) == "string" then
		message = snapshot.file.error
	end
	return ui.column {
		id = "files-read-error",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "start",
		gap = "$space.4",
		px = "$reviu.size.contentInset",
		pt = "$reviu.space.9",
		bg = "$reviu.surface",
		Empty { icon = "warning" },
		ui.text {
			"No se pudo leer el archivo",
			heading = 2,
			text_size = "$font.size.xl",
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
		ui.show(message ~= "", ui.text {
			message,
			literal = true,
			wrap = true,
			max_w = 520,
			text_size = "$font.size.md",
			color = "$text.secondary",
		}),
		Action {
			tone = "raised",
			id = "files-read-retry",
			text = "Reintentar",
			on_click = function()
				dispatch("reload")
			end,
		},
	}
end

local function loading_view(): Node
	local rows = CodePane.diff_skeleton_rows(18)
	return ui.column {
		id = "files-loading-viewer",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		bg = "$reviu.surface",
		overflow = "hidden",
		gap = 0,
		rows,
	}
end

local Viewer = ui.component(function(props: { read: () -> any, wrap: () -> boolean, dispatch: Dispatch }): Node
	local read = props.read
	local wrap = props.wrap
	local dispatch = props.dispatch
	local loading_shown = ui.use_state(false)

	local loading = ui.computed(function(): boolean
		local snapshot = snapshot_of(read)
		local current = snapshot.file
		return type(current) == "table" and current.state == "loading"
	end)

	ui.effect(function()
		if not loading:get() then
			loading_shown:set(false)
			return
		end
		local cancel = ui.after(LOADING_DELAY, function()
			if loading:peek() then
				loading_shown:set(true)
			end
		end)
		ui.on_cleanup(cancel)
	end)

	local function kind(): string
		local snapshot = snapshot_of(read)
		local current = snapshot.file
		if type(current) ~= "table" then
			return "empty"
		end
		local state = tostring(current.state or "loading")
		if state == "text" or state == "empty_file" or state == "binary" or state == "too_large" or state == "missing" or state == "failed" then
			return state
		end
		return if loading_shown:get() then "loading" else "loading_idle"
	end

	local function current_file(): any
		local snapshot = snapshot_of(read)
		local current = snapshot.file
		return if type(current) == "table" then current else {}
	end

	local header = ui.show(function(): boolean
		return current_file().markdown == true
	end, function(): Node
		return ui.row {
			id = "files-markdown-header",
			w_full = true,
			h = "$reviu.size.bar",
			shrink = 0,
			items = "center",
			justify = "end",
			px = "$reviu.size.contentInset",
			bg = "$reviu.surface",
			border_sides = { 0, 0, 1, 0 },
			border_color = "$reviu.line",
			Segmented.view {
				id = "files-markdown-switch",
				label = "Formato del archivo",
				value = function(): string
					return if current_file().formatted == true then "formatted" else "text"
				end,
				options = {
					{ id = "markdown-formatted", label = "Formato", value = "formatted" },
					{ id = "markdown-text", label = "Texto", value = "text" },
				},
				on_change = function(value: string)
					dispatch("set_markdown_view", value)
				end,
			},
		}
	end)

	return ui.column {
		id = "files-viewer",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		bg = "$reviu.surface",
		header,
		ui.switch(kind, {
			empty = function(): Node
				return empty_view()
			end,
			loading_idle = function(): Node
				return ui.div { id = "files-loading-idle", w_full = true, grow = 1, basis = 0, min_h = 0, bg = "$reviu.surface" }
			end,
			loading = function(): Node
				return loading_view()
			end,
			empty_file = function(): Node
				return one_line("files-empty-file", "Archivo vacío")
			end,
			binary = function(): Node
				return one_line("files-binary", "Archivo binario")
			end,
			missing = function(): Node
				return one_line("files-missing", "Este archivo ya no existe")
			end,
			too_large = function(): Node
				local snapshot = snapshot_of(read)
				local bytes = if type(snapshot.file) == "table" then snapshot.file.bytes else 0
				return one_line("files-too-large", `Archivo demasiado grande ({bytes_text(bytes)})`)
			end,
			failed = function(): Node
				return failed_view(read, dispatch)
			end,
			text = function(): Node
				return TextFile { read = read, wrap = wrap, dispatch = dispatch }
			end,
		}),
	}
end)

local M = {}

function M.view(read: () -> any, wrap: () -> boolean, dispatch: Dispatch): Node
	return Viewer { read = read, wrap = wrap, dispatch = dispatch }
end

return M
