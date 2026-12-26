--!strict
local Action = require("../ds/action")
local Button = require("../ds/button")
local Dialog = require("../ds/dialog")
local Icon = require("../ds/icon")
local IconAction = require("../ds/icon_action")
local Metrics = require("../ds/metrics")

type Revision = { commit: string, description: string, parents: { string } }
export type Choice = { kind: string, base: string?, head: string? }
type Dispatch = (string, any?) -> ()

-- The working copy has no commit: a comparison that ends there has no head.
local WORKING = "working"
local VISIBLE_ROWS = 7
local SHORT_ID = 8
local END_DOT = 8
local DOT = 4
local FOCUS: Styles = { outline = 2, outline_offset = -2, outline_color = "$focus.ring" }

type Endpoint = "base" | "head"
type Row = { id: string, title: string, short: string, parents: { string } }

local function short_id(id: string): string
	return string.sub(id, 1, SHORT_ID)
end

local function row_look(props: { [any]: any }): Node
	props.row = true
	props.w_full = true
	props.h = "$control.height"
	props.px = "$reviu.space.compact"
	props.py = 0
	props.gap = "$space.4"
	props.items = "center"
	props.justify = "start"
	props.shrink = 0
	props.rounded = "$radius.md"
	props.bg = "transparent"
	props.hover = { bg = "$hover" }
	props.active = { bg = "$pressed" }
	props.focus = FOCUS
	props.cursor = "pointer"
	return Button(props)
end

local function view(model: any, dispatch: Dispatch, open: State<boolean>, preset: () -> Choice?, replaced: () -> boolean): Node
	local function close()
		open:set(false)
	end
	local function comparison(): any
		local snapshot = model:get()
		return if snapshot then snapshot.comparison else nil
	end
	local function choose(value: Choice)
		if open:peek() then
			dispatch("select_comparison", value)
			close()
		end
	end
	local base = ui.state("comparison.base", nil :: string?)
	local head = ui.state("comparison.head", WORKING)
	-- The end of the range the next click on a commit sets.
	local editing = ui.state("comparison.editing", "base" :: Endpoint)
	ui.effect(function()
		if open:get() then
			local snapshot = model:peek()
			local current = preset() or (snapshot and snapshot.comparison)
			local range = if current and current.kind == "range" then current else nil
			base:set(if range then range.base else nil)
			head:set(if range and range.head then range.head else WORKING)
			editing:set("base")
		end
	end)

	local function is_end(id: string): boolean
		return id == base:get() or id == head:get()
	end

	-- Nothing starts at the working copy: picking it always sets the end.
	local function pick(id: string)
		if editing:peek() == "base" and id ~= WORKING then
			base:set(id)
		else
			head:set(id)
		end
		editing:set("head")
	end

	local function preset_row(props: {
		id: string,
		kind: string,
		title: string | (() -> string),
		hint: (() -> string)?,
		disabled: (() -> boolean)?,
		current: (() -> boolean)?,
	}): Node
		local current = props.current or function(): boolean
			local data = comparison()
			return data ~= nil and data.kind == props.kind
		end
		return row_look {
			id = props.id,
			pressed = current,
			disabled = props.disabled,
			on_click = function()
				choose({ kind = props.kind })
			end,
			ui.div {
				w = Metrics.status(),
				h = Metrics.status(),
				shrink = 0,
				items = "center",
				justify = "center",
				ui.show(current, Icon.view("check", 12, "$accent")),
			},
			ui.text { props.title, grow = 1, min_w = 0, truncate = true },
			if props.hint then ui.text {
				props.hint,
				literal = true,
				shrink = 0,
				text_size = "$font.size.sm",
				color = "$text.tertiary",
			} else nil,
		}
	end

	local function body(opacity: () -> number, scale: () -> number): Node
		local rows = ui.computed(function(): { Row }
			local data = comparison()
			local checkout: { string } = if data and data.checkout then { data.checkout } else {}
			local out: { Row } = { { id = WORKING, title = "Copia de trabajo", short = "", parents = checkout } }
			for _, rev: Revision in if data then data.revisions else {} do
				table.insert(out, { id = rev.commit, title = rev.description, short = short_id(rev.commit), parents = rev.parents })
			end
			return out
		end)
		local places = ui.computed(function(): { [string]: number }
			local out: { [string]: number } = {}
			for place, row in rows:get() do
				out[row.id] = place
			end
			return out
		end)
		-- The commits the range adds: what the newer end builds on and the older
		-- one does not, as `git log` counts them, with both ends. Two ends on
		-- different branches have no path between them, only the ends.
		local path = ui.computed(function(): { [string]: boolean }?
			local known, list = places:get(), rows:get()
			local function behind(from: string): { [string]: boolean }
				local through: { [string]: boolean } = {}
				local pending = { from }
				while #pending > 0 do
					local at = table.remove(pending) :: string
					if known[at] and not through[at] then
						through[at] = true
						for _, parent in list[known[at]].parents do
							table.insert(pending, parent)
						end
					end
				end
				return through
			end
			local from, to = base:get(), head:get()
			if not from then
				return { [to] = true }
			end
			local new, old = behind(to), behind(from)
			if old[to] then
				new, old, from = old, new, to
			elseif not new[from] then
				return nil
			end
			for id in old do
				new[id] = nil
			end
			new[from] = true
			return new
		end)
		local function included(id: string): boolean
			local through = path:get()
			return is_end(id) or (through ~= nil and through[id] == true)
		end
		-- The rows the line runs between: none where there is no path.
		local span = ui.computed(function(): { first: number, last: number }
			local known = places:get()
			local first, last = math.huge, 0
			for id in path:get() or {} do
				local at = known[id] or 0
				first, last = math.min(first, at), math.max(last, at)
			end
			return { first = first, last = last }
		end)
		-- Commits land together: a stack's own arrive first and would move.
		local function listed(): boolean
			local data = comparison()
			return data ~= nil
				and #data.revisions > 0
				and (data.revisions_state == "ready" or data.revisions_state == "failed")
		end
		local function complete(): boolean
			local from = base:get()
			local known = places:get()
			return listed() and from ~= nil and known[from] ~= nil and known[head:get()] ~= nil
		end

		-- The range as a line down the commits. Its start is hollow: that
		-- commit is what the changes are compared with, not one of them.
		local function rail(id: string): Node
			local function place(): (number, number, number)
				local line_span = span:get()
				return places:get()[id] or 0, line_span.first, line_span.last
			end
			local size = Metrics.status()
			local height = ui.theme.get("control.height") :: number
			local line = Metrics.connector()
			local function segment(top: () -> number, bottom: () -> number, shown: () -> boolean): Node
				return ui.div {
					absolute = true,
					left = (size - line) / 2,
					w = line,
					top = top,
					h = function(): number
						return bottom() - top()
					end,
					bg = "$reviu.accent.ink",
					opacity = function(): number
						return if shown() then 1 else 0
					end,
				}
			end
			-- The line passes a sibling by: a dot on it would count it in.
			local function passed(): boolean
				local at, first, last = place()
				return at > first and at < last and not included(id)
			end
			local function dot(): number
				return if is_end(id) then END_DOT elseif passed() then 0 else DOT
			end
			return ui.div {
				w = size,
				h = height,
				shrink = 0,
				relative = true,
				aria_hidden = true,
				segment(function(): number
					return 0
				end, function(): number
					return (height - dot()) / 2
				end, function(): boolean
					local at, first, last = place()
					return at > first and at <= last
				end),
				segment(function(): number
					return (height + dot()) / 2
				end, function(): number
					return height
				end, function(): boolean
					local at, first, last = place()
					return at >= first and at < last
				end),
				ui.div {
					absolute = true,
					left = function(): number
						return (size - dot()) / 2
					end,
					top = function(): number
						return (height - dot()) / 2
					end,
					w = dot,
					h = dot,
					rounded = "$radius.full",
					border = function(): number
						return if id == base:get() then 1 else 0
					end,
					border_color = "$reviu.accent.ink",
					bg = function(): string
						if id == base:get() then
							return "transparent"
						end
						return if included(id) then "$reviu.accent.ink" else "$border.strong"
					end,
				},
			}
		end

		local function commit_row(row: Row): Node
			return row_look {
				id = `comparison-commit-{row.id}`,
				pressed = function(): boolean
					return is_end(row.id)
				end,
				on_click = function()
					pick(row.id)
				end,
				rail(row.id),
				ui.text {
					if row.title ~= "" then row.title else "Sin descripción",
					literal = true,
					grow = 1,
					min_w = 0,
					truncate = true,
					color = function(): string
						if row.title == "" then
							return "$text.tertiary"
						end
						return if included(row.id) then "$text.primary" else "$text.secondary"
					end,
				},
				ui.text {
					row.short,
					literal = true,
					shrink = 0,
					font = "$font.mono",
					weight = "$font.weight.light",
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				},
			}
		end

		local function field(side: Endpoint, label: string, value: () -> string?): Node
			local function name(): string
				local id = value()
				if not id then
					return "Elige un commit"
				end
				local place = places:get()[id]
				local row = if place then rows:get()[place] else nil
				if not row then
					return short_id(id)
				end
				return if row.title ~= "" then row.title else row.short
			end
			return Button {
				id = `comparison-{side}`,
				row = true,
				label = function(): string
					return `{label}: {name()}`
				end,
				pressed = function(): boolean
					return editing:get() == side
				end,
				grow = 1,
				basis = 0,
				min_w = 0,
				h = "$control.height",
				px = "$reviu.space.compact",
				py = 0,
				gap = "$space.4",
				items = "center",
				justify = "start",
				rounded = "$radius.md",
				bg = "transparent",
				border = 1,
				border_color = function(): string
					return if editing:get() == side then "$accent" else "$border"
				end,
				hover = { bg = "$hover" },
				active = { bg = "$pressed" },
				focus = FOCUS,
				cursor = "pointer",
				on_click = function()
					editing:set(side)
				end,
				ui.text { label, shrink = 0, text_size = "$font.size.sm", color = "$text.tertiary" },
				ui.text {
					name,
					literal = true,
					grow = 1,
					min_w = 0,
					truncate = true,
					color = function(): string
						return if value() then "$text.primary" else "$text.tertiary"
					end,
				},
			}
		end

		local function pending(): Node
			return ui.column {
				w_full = true,
				h_full = true,
				items = "center",
				justify = "center",
				gap = "$space.4",
				ui.text {
					function(): string
						local data = comparison()
						local state = if data then data.revisions_state else "loading"
						return if state == "failed" then "No se pudieron cargar los commits"
							elseif state == "ready" then "Sin commits"
							else "Cargando commits…"
					end,
					color = "$text.secondary",
				},
				ui.show(function(): boolean
					local data = comparison()
					return data ~= nil and data.revisions_state == "failed"
				end, Action {
					id = "comparison-retry",
					text = "Reintentar",
					on_click = function()
						dispatch("list_revisions", preset())
					end,
				}),
			}
		end

		return ui.column {
			id = "comparison-panel",
			w = ui.raw(560, "a commit title on one line beside its short ID"),
			p = "$space.4",
			gap = "$space.4",
			items = "stretch",
			bg = "$surface.overlay",
			border = 1,
			border_color = "$border.strong",
			rounded = ui.raw(12, "same radius as Settings"),
			shadow = "$shadow.lg",
			opacity = opacity,
			scale = scale,
			origin = { 0.5, 0.5 },
			ui.row {
				items = "center",
				pl = "$reviu.space.compact",
				h = "$control.height",
				ui.text { "Comparar", text_size = "$font.size.xl", weight = "$font.weight.semibold" },
				ui.div { grow = 1 },
				IconAction { id = "comparison-close", label = "Cerrar", tooltip = "Cerrar", icon = Icon.view("x", 14), on_click = close },
			},
			ui.column {
				gap = 0,
				preset_row { id = "comparison-task", kind = "task", title = "Tarea completa" },
				preset_row {
					id = "comparison-since",
					kind = "since_review",
					current = function(): boolean
						local data = comparison()
						return data ~= nil and data.since_shown
					end,
					title = function(): string
						local data = comparison()
						return if data then data.since_label else "Desde mi última revisión"
					end,
					hint = function(): string
						local data = comparison()
						return if data then data.since_hint else "Aún sin revisar"
					end,
					disabled = function(): boolean
						local data = comparison()
						return not data or not data.since_enabled
					end,
				},
			},
			ui.column {
				gap = "$space.4",
				pt = "$space.4",
				border_sides = { 1, 0, 0, 0 },
				border_color = "$border",
				ui.row {
					items = "center",
					gap = "$space.4",
					field("base", "Desde", function(): string?
						return base:get()
					end),
					ui.text { "→", shrink = 0, color = "$text.tertiary", aria_hidden = true },
					field("head", "Hasta", function(): string?
						return head:get()
					end),
				},
				ui.div {
					h = function(): number
						return (ui.theme.get("control.height") :: number) * VISIBLE_ROWS
					end,
					w_full = true,
					ui.show(listed, function(): Node
						return ui.scroll {
							h_full = true,
							w_full = true,
							scrollbar = false,
							ui.each(rows, commit_row, {
								w_full = true,
								gap = 0,
								key = function(row: Row): string
									return `{row.id}|{row.title}`
								end,
							}),
						}
					end, pending),
				},
			},
			ui.row {
				justify = "end",
				Action {
					id = "comparison-apply",
					text = "Comparar",
					tone = "primary",
					disabled = function(): boolean
						return not complete()
					end,
					on_click = function()
						local to = head:peek()
						choose({ kind = "range", base = base:peek(), head = if to == WORKING then nil else to })
					end,
				},
			},
		}
	end
	return Dialog {
		id = "comparison-dialog",
		label = "Comparar revisiones",
		open = function(): boolean
			return open:get()
		end,
		replaced = replaced,
		close = close,
		on_key = function(e: KeyEvent): boolean
			if e.cmd and not e.shift and not e.alt and string.lower(e.key) == "k" then
				if not e["repeat"] then
					dispatch("palette_open")
				end
				return true
			end
			return false
		end,
		body = body,
	}
end

return { view = view }
