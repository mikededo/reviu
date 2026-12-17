--!strict
-- Open-file strip over the Archivos viewer.

local Button = require("../ds/button")
local Icon = require("../ds/icon")
local Tooltip = require("../ds/tooltip")
local FileIcon = require("../code/file_icon")

export type Dispatch = (kind: string, value: unknown) -> ()

local EMPTY: any = { tabs = {}, filter = "", state = "loading", rows = {}, file = nil }

local function snapshot_of(read: () -> any): any
	local snapshot = read()
	return if type(snapshot) == "table" then snapshot else EMPTY
end

local FileTab = ui.component(function(props: { item: State<any>, path: string, dispatch: Dispatch, tab_ref: any, on_resize: () -> () }): Node
	local path = props.path
	local dispatch = props.dispatch
	local hovered = ui.use_state(false)
	local focused = ui.use_state(false)

	local function item(): any
		local value = props.item:get()
		return if type(value) == "table" then value else {}
	end

	local function active(): boolean
		return item().active == true
	end

	local function reveal(): boolean
		return active() or hovered:get() or focused:get()
	end

	local function name(): string
		return tostring(item().name or path)
	end

	local function folder(): string
		local value = item().folder
		return if type(value) == "string" then value else ""
	end

	local function open()
		if not active() then
			dispatch("files_open", path)
		end
	end

	return ui.row {
		id = `files-tab-{path}`,
		ref = props.tab_ref,
		role = "tab",
		selected = active,
		label = path,
		h = ui.raw(24, "file tab is 24 pt inside the 36 pt strip"),
		px = "$space.3",
		gap = "$space.2",
		shrink = 0,
		max_w = ui.raw(220, "keeps one long file name from filling the strip"),
		items = "center",
		rounded = "$radius.md",
		focusable = true,
		cursor = "pointer",
		bg = function(): string
			if active() then
				return "$selection.item"
			end
			return if hovered:get() then "$hover" else "transparent"
		end,
		color = function(): string
			if active() or hovered:get() then
				return "$text.primary"
			end
			return "$text.secondary"
		end,
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = { outline = 2, outline_offset = -1, outline_color = "$focus.ring" },
		tooltip = Tooltip.view(path),
		tooltip_delay = Tooltip.delay,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		on_focus = function()
			focused:set(true)
		end,
		on_blur = function()
			focused:set(false)
		end,
		on_click = open,
		on_resize = props.on_resize,
		on_aux_click = function(e: any)
			if e.button == "middle" then
				dispatch("files_close", path)
			end
		end,
		on_key = function(e: any): boolean
			if e.key == "Enter" or e.key == " " then
				open()
				return true
			end
			return false
		end,
		FileIcon.view(name(), 12),
		ui.text {
			function(): string
				return name()
			end,
			literal = true,
			shrink = 1,
			min_w = 0,
			truncate = true,
			font = "$font.sans",
			text_size = "$reviu.font.size.12",
			weight = "$font.weight.medium",
			color = function(): string
				if active() or hovered:get() then
					return "$text.primary"
				end
				return "$text.secondary"
			end,
		},
		ui.show(function(): boolean
			return folder() ~= ""
		end, ui.text {
			function(): string
				return folder()
			end,
			literal = true,
			shrink = 1,
			min_w = 0,
			truncate = true,
			font = "$font.sans",
			text_size = "$reviu.font.size.12",
			color = "$text.tertiary",
		}),
		Button {
			id = `files-close-{path}`,
			label = function(): string
				return `Cerrar {name()}`
			end,
			tooltip = "Cerrar",
			w = 16,
			h = 16,
			p = 0,
			gap = 0,
			shrink = 0,
			items = "center",
			justify = "center",
			rounded = "$radius.full",
			bg = "transparent",
			color = "$text.tertiary",
			cursor = "pointer",
			opacity = function(): number
				return if reveal() then 1 else 0
			end,
			pointer_events = function(): "auto" | "none"
				return if reveal() then "auto" else "none"
			end,
			hover = { bg = "$hover", color = "$text.primary" },
			active = { bg = "$pressed", color = "$text.primary" },
			focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
			on_focus = function()
				focused:set(true)
			end,
			on_blur = function()
				focused:set(false)
			end,
			on_click = function()
				dispatch("files_close", path)
			end,
			Icon.view("x", 10),
		},
	}
end)

local Strip = ui.component(function(props: { read: () -> any, dispatch: Dispatch }): Node
	local read = props.read
	local dispatch = props.dispatch
	local strip_ref = ui.ref()
	local offset = ui.use_state(0)
	local tab_refs: { [string]: any } = {}

	local tabs = ui.computed(function(): { any }
		local snapshot = snapshot_of(read)
		local list = snapshot.tabs
		return if type(list) == "table" then list else {}
	end)

	local active_path = ui.computed(function(): string?
		for _, tab in tabs:get() do
			if type(tab) == "table" and tab.active == true then
				return tostring(tab.path or "")
			end
		end
		return nil
	end)

	local function reveal_active()
		local path = active_path:peek()
		if path == nil or path == "" then
			return
		end
		local tab_ref = tab_refs[path]
		local strip = strip_ref:peek()
		local element = if tab_ref then tab_ref:peek() else nil
		if not tab_ref or not strip or not element then
			return
		end
		local left = element.x - strip.x
		local right = left + element.width
		local width = strip.width
		local current = offset:peek()
		local next = current
		if left < 0 then
			next = current + left
		elseif right > width then
			next = current + (right - width)
		end
		next = math.max(0, next)
		if math.abs(next - current) >= 0.5 then
			offset:set(next)
		end
	end

	ui.effect(function()
		local _ = active_path:get()
		local _count = #tabs:get()
		local _window = ui.window.size:get()
		ui.after(0, reveal_active)
	end)

	local function tab_item(tab: any, _index: number, row_state: State<any>): Node
		local path = tostring(tab.path or "")
		local ref = tab_refs[path]
		if ref == nil then
			ref = ui.ref()
			tab_refs[path] = ref
		end
		return FileTab {
			item = row_state,
			path = path,
			dispatch = dispatch,
			tab_ref = ref,
			on_resize = function()
				ui.after(0, reveal_active)
			end,
		}
	end

	local list = ui.each(tabs, tab_item, {
		key = function(tab: any): string
			return tostring(tab.path or "")
		end,
		direction = "row",
		items = "center",
		gap = "$space.2",
		shrink = 0,
	})

	return ui.row {
		id = "files-strip",
		w_full = true,
		h = "$reviu.size.bar",
		shrink = 0,
		items = "stretch",
		bg = "$reviu.window",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$reviu.line",
		overflow = "hidden",
		ui.scroll_x {
			ref = strip_ref,
			id = "files-tabs",
			grow = 1,
			shrink = 1,
			basis = 0,
			min_w = 0,
			h_full = true,
			offset = offset,
			scrollbar = false,
			items = "center",
			px = "$space.3",
			list,
		},
	}
end)

local M = {}

function M.view(read: () -> any, dispatch: Dispatch): Node
	return Strip { read = read, dispatch = dispatch }
end

return M
