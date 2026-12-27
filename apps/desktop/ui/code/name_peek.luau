--!strict
-- What a name means, under the line where the reader asked: its definition or
-- its uses, with the code of the selected one.
local Action = require("../ds/action")
local Icon = require("../ds/icon")
local IconAction = require("../ds/icon_action")
local Segmented = require("../ds/segmented")
local progress = require("../ds/progress")
local Names = require("./names")

type Dispatch = (string, any) -> ()
type Place = { row: number, in_change: boolean, opened: number, version: number }

local answer = Names.answer
local SITE_HEIGHT = 24
local STACKED_SITES = 4
local PATH_HEIGHT = 28
local LINE_WIDTH = 32
local NOTICE_HEIGHT = 40
local WARNING_HEIGHT = 24
local LINES = 10
-- Below this the box takes the whole width, with the list over the code and the
-- actions in their own row.
local TWO_PANES = 420
local LIST_MIN = 170
local LIST_MAX = 360
-- A narrower list leaves the line itself to the code beside it.
local LIST_WITH_CODE = 270

local function text(value: any): string
	return if type(value) == "string" then value else ""
end

local function count_label(model: any): string
	local uses = model.count - model.definitions
	if model.capped then
		return "Primeros 10.000 resultados"
	elseif not model.uses then
		return if model.count > 1 then `{model.count} candidatas` else ""
	elseif uses == 0 then
		return if model.count == 0 or model.searching then "" else "Sin usos"
	end
	return if uses == 1 then "1 uso" else `{uses} usos`
end

local function status(model: any): string
	local parts: { string } = {}
	for _, part in { count_label(model), if model.searching then "Buscando…" else "" } do
		if part ~= "" then
			table.insert(parts, part)
		end
	end
	return table.concat(parts, " · ")
end

local function site_row(index: number, model: () -> any, with_code: () -> boolean, dispatch: Dispatch): Node
	local site: any = ui.call_sync("names.site", index)
	if type(site) ~= "table" then
		return ui.div { h = SITE_HEIGHT }
	end
	local name = string.match(text(site.path), "[^/]+$") or ""
	return ui.row {
		id = `name-site-{index}`,
		h = SITE_HEIGHT,
		w_full = true,
		min_w = 0,
		items = "center",
		px = "$space.4",
		gap = "$space.4",
		cursor = "pointer",
		focusable = false,
		role = "button",
		label = `{site.path}:{site.line} {site.before}{site.name}{site.after}`,
		bg = function(): string
			return if model().selected == index then "$reviu.accent.soft" else "transparent"
		end,
		hover = { bg = "$hover" },
		on_click = function()
			dispatch("names_select", index)
		end,
		ui.text {
			function(): string return if with_code() or site.group then `{name}:{site.line}` else tostring(site.line) end,
			w = function(): number | string
				return if with_code() then "42%" elseif site.group then "100%" else LINE_WIDTH
			end,
			shrink = if site.group then 1 else 0,
			min_w = 0,
			literal = true,
			truncate = true,
			font = "$font.mono",
			text_size = "$font.size.xs",
			color = if site.group then "$text.secondary" else "$text.tertiary",
		},
		ui.show(function(): boolean return with_code() or not site.group end, ui.row {
			grow = 1,
			min_w = 0,
			overflow = "hidden",
			ui.rich {
				font = "$font.mono",
				text_size = "$font.size.xs",
				truncate = true,
				wrap = false,
				grow = 1,
				min_w = 0,
				color = "$text.primary",
				ui.span { (string.gsub(text(site.before), "^%s+", "")) },
				ui.span { text(site.name), color = "$reviu.accent.ink", weight = 600 },
				ui.span { text(site.after) },
			},
		}),
		if site.defines and model().uses then ui.text {
			"Definición",
			shrink = 0,
			text_size = "$font.size.xs",
			color = "$text.secondary",
		} else nil,
	}
end

local function sites(model: () -> any, with_code: () -> boolean, dispatch: Dispatch): Node
	local list = ui.ref()
	local selected = 1
	ui.effect(function()
		local current = model().selected
		if current == selected then
			return
		end
		selected = current
		local element = list:peek()
		if element then
			element:scroll_to_row(selected, { align = "nearest" })
		end
	end)
	return ui.list {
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
		count = function(): number return model().count end,
		row = function(index: number): Node return site_row(index, model, with_code, dispatch) end,
	}
end

local function tabs(model: () -> any, dispatch: Dispatch): Node
	return ui.show(function(): boolean
		return not model().at_definition
	end, Segmented.view {
		id = "names-tabs",
		label = "Qué mostrar del nombre",
		value = function(): string return if model().uses then "uses" else "definition" end,
		options = {
			{ label = "Definición", value = "definition", id = "names-tab-definition" },
			{ label = "Usos", value = "uses", id = "names-tab-uses" },
		},
		on_change = function(value: string) dispatch("names_show", value) end,
	})
end

local function preview(model: () -> any, wrap: () -> boolean): Node
	return ui.presence(function(): string?
		local current = model()
		local file = current.file
		return if current.notice then "notice"
			elseif not file then nil
			elseif file.error then `error {file.request}`
			elseif file.lines > 0 then `file {file.request}`
			else nil
	end, function(): Node
		local current = model()
		if not current.notice and not current.file.error then
			return Names.code(current.file, "name-peek", if current.uses then "center" else "start", wrap())
		end
		return ui.text {
			current.notice or text(current.file.error),
			id = "names-notice",
			px = "$space.5",
			py = "$space.4",
			text_size = "$reviu.font.size.12",
			color = "$text.secondary",
		}
	end, { grow = 1, basis = 0, min_w = 0, h_full = true, items = "stretch" })
end

export type Env = {
	dispatch: Dispatch,
	-- Rows of the diff this view shows.
	version: () -> number,
	wrap: () -> boolean,
	-- Scrolls the diff as much as this needs to show whole.
	reveal: (any) -> (),
	leave: () -> (),
}

local function attach(env: Env)
	local dispatch = env.dispatch
	local shown = ui.use_state(0)
	local focused = 0
	local held: any = nil
	progress(shown, function(): boolean
		return answer:get() ~= nil
	end)
	-- The answer on its way out keeps its last place and content.
	local model = ui.computed(function(): any
		held = answer:get() or held
		return held
	end)
	local last: Place? = nil
	local place = ui.computed(function(): Place?
		local version = env.version()
		local current = answer:get()
		if not current then
			return if last and last.version == version and shown:get() > 0 then last else nil
		end
		local found: any = ui.call_sync("names.place")
		last = if type(found) == "table"
			then { row = found.row, in_change = found.in_change, opened = current.opened, version = version }
			else nil
		return last
	end)

	local function box(opened: number, indent: () -> number): Node
		local clip = ui.ref()
		local content = ui.ref()
		local card = ui.ref()
		local body = ui.ref()
		local held_focus = ui.use_state(false)
		local function current(): any return model:get() end
		local function title(): string
			local now = current()
			return if now.uses then `Usos de {now.name}` else `Definición de {now.name}`
		end
		local function beside(): boolean
			local width = clip.width
			return width == nil or width - indent() >= TWO_PANES
		end
		local function actions(): Node
			return ui.row {
				shrink = 0,
				items = "center",
				gap = "$space.3",
				px = "$space.3",
				ui.show(function(): boolean
					local at = place:get()
					return at ~= nil and at.in_change
				end, Action {
					id = "names-go",
					tone = "inline",
					text = "Ir al cambio",
					on_click = function() dispatch("names_go") end,
				}),
				ui.show(function(): boolean
					return current().file ~= nil
				end, Action {
					id = "names-expand",
					tone = "inline",
					text = "Abrir archivo",
					on_click = function() dispatch("names_expand") end,
				}),
			}
		end
		local function list_width(): number
			return math.clamp((card.width or 0) * 0.38, LIST_MIN, LIST_MAX)
		end
		-- Narrow, the header has no room for the count, which leads the warning.
		local function note(): string
			local parts = { if beside() then "" else status(current()), text(current().warning) }
			return if parts[1] ~= "" and parts[2] ~= "" then `{parts[1]} · {parts[2]}` else parts[1] .. parts[2]
		end
		local function empty(): boolean
			local now = current()
			return now.count == 0 and now.notice ~= nil
		end
		local function listed(): boolean
			return current().count > 1
		end
		local function stacked_height(): number
			return if listed() and not beside() then math.min(current().count, STACKED_SITES) * SITE_HEIGHT else 0
		end
		local revealed = focused == opened
		if not revealed then
			ui.effect(function()
				local element = body:get()
				if focused ~= opened and element then
					focused = opened
					element:focus({ scroll = false })
				end
			end)
		end
		-- It grows as it opens and, when narrow, as its uses arrive. Later changes
		-- of height leave the diff where the reader scrolled it.
		local tab = current().uses
		local height = 0
		ui.effect(function()
			local now = current()
			local grown = clip.height or 0
			if now.uses ~= tab then
				tab = now.uses
				revealed = false
			end
			if revealed or grown <= 0 or grown == height then
				height = grown
				return
			end
			height = grown
			revealed = shown:peek() >= 1 and not now.searching
			env.reveal(clip:peek())
		end)
		local expanded = false
		ui.effect(function()
			local now = answer:get()
			local covered = now ~= nil and now.expanded
			local element = body:peek()
			if expanded and now and not covered and element then
				element:focus({ scroll = false })
			end
			expanded = covered
		end)
		local function on_key(e: KeyEvent): boolean
			if e.editing or e.cmd or e.ctrl or e.meta or e.alt then return false end
			if e.key == "ArrowUp" or e.key == "k" then
				dispatch("names_move", -1)
			elseif e.key == "ArrowDown" or e.key == "j" then
				dispatch("names_move", 1)
			elseif e.key == "ArrowLeft" or e.key == "ArrowRight" then
				dispatch("names_show", if e.key == "ArrowLeft" then "definition" else "uses")
			elseif e.key == "Escape" then
				env.leave()
			else
				return false
			end
			return true
		end
		return ui.column {
			ref = clip,
			w_full = true,
			h = function(): number return (content.height or 0) * shown:get() end,
			overflow = function(): "visible" | "hidden" return if shown:get() >= 1 then "visible" else "hidden" end,
			ui.column {
				ref = content,
				w_full = true,
				shrink = 0,
				pl = function(): number | string return if beside() then indent() else "$space.6" end,
				pr = "$space.6",
				py = "$space.3",
				selectable = false,
				ui.column {
					id = "names-peek",
					ref = card,
					w_full = true,
					overflow = "hidden",
					bg = "$surface.raised",
					rounded = "$radius.lg",
					border = 1,
					border_color = function(): string return if held_focus:get() then "$border.strong" else "$border" end,
					on_key = on_key,
					ui.row {
						w_full = true,
						items = "center",
						gap = "$space.3",
						pl = "$space.3",
						pr = "$space.3",
						pt = "$space.3",
						tabs(current, dispatch),
						ui.text {
							function(): string return if beside() then status(current()) else "" end,
							id = "names-count",
							grow = 1,
							min_w = 0,
							px = "$space.3",
							truncate = true,
							live = "polite",
							text_size = "$font.size.sm",
							color = "$text.secondary",
						},
						ui.presence(function(): boolean? return if beside() then true else nil end, actions),
						IconAction {
							id = "names-close",
							label = "Cerrar",
							icon = Icon.view("x", 12),
							on_click = env.leave,
						},
					},
					ui.presence(function(): boolean? return if beside() then nil else true end, actions),
					ui.text {
						function(): string
							local file = current().file
							return if file then `{file.path}:{file.line}` else ""
						end,
						id = "names-path",
						w_full = true,
						px = "$space.5",
						literal = true,
						truncate = true,
						line_height = PATH_HEIGHT,
						h = function(): number return if empty() then 0 else PATH_HEIGHT end,
						font = "$font.mono",
						text_size = "$font.size.sm",
						color = "$text.tertiary",
					},
					ui.text {
						function(): string return if empty() then "" else note() end,
						id = "names-warning",
						w_full = true,
						px = "$space.5",
						truncate = true,
						live = "polite",
						text_size = "$font.size.sm",
						color = "$text.secondary",
						h = function(): number return if empty() or note() == "" then 0 else WARNING_HEIGHT end,
					},
					-- It holds the focus instead of the box, whose buttons take their own Enter.
					ui.div {
						id = "names-body",
						ref = body,
						focusable = true,
						focus = { outline = 0 },
						on_focus = function() held_focus:set(true) end,
						on_blur = function() held_focus:set(false) end,
						role = "group",
						label = title,
						on_key = function(e: KeyEvent): boolean
							if e.key ~= "Enter" or e.editing or e.cmd or e.ctrl or e.meta or e.alt then return false end
							dispatch("names_expand")
							return true
						end,
						w_full = true,
						h = function(): number
							return if empty()
								then NOTICE_HEIGHT
								else stacked_height() + LINES * ((ui.theme.get("reviu.font.line.code") :: number?) or 19)
						end,
						border = 1,
						border_sides = { 1, 0, 0, 0 },
						border_color = "$border.subtle",
						bg = "$reviu.surface",
						ui.column {
							absolute = true,
							left = 0,
							top = 0,
							w = function(): number | string
								return if not listed() then 0 elseif beside() then list_width() else "100%"
							end,
							h = function(): number | string return if beside() then "100%" else stacked_height() end,
							border = 1,
							border_sides = function(): { number } return if beside() then { 0, 1, 0, 0 } else { 0, 0, 1, 0 } end,
							border_color = "$border.subtle",
							ui.presence(function(): boolean?
								return if listed() then true else nil
							end, function(): Node
								return sites(current, function(): boolean
									return list_width() >= LIST_WITH_CODE
								end, dispatch)
							end, { grow = 1, basis = 0, min_h = 0, w_full = true }),
						},
						ui.row {
							absolute = true,
							left = function(): number return if listed() and beside() then list_width() else 0 end,
							top = function(): number return stacked_height() end,
							right = 0,
							bottom = 0,
							items = "stretch",
							preview(current, env.wrap),
						},
					},
				},
			},
		}
	end

	return function(row_now: () -> number, indent: () -> number): Node
		return ui.presence(function(): number?
			local at = place:get()
			return if at and at.row == row_now() then at.opened else nil
		end, function(opened: number): Node
			return box(opened, indent)
		end)
	end
end

return { attach = attach }
