--!strict
local Action = require("../ds/action")
local Button = require("../ds/button")
local Dialog = require("../ds/dialog")
local Icon = require("../ds/icon")
local IconAction = require("../ds/icon_action")

type Revision = { commit: string, short: string, description: string }
export type Choice = { kind: string, base: string?, head: string? }
type Dispatch = (string, any?) -> ()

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
	local head = ui.state("comparison.head", nil :: string?)
	ui.effect(function()
		if open:get() then
			local snapshot = model:peek()
			local current = preset() or (snapshot and snapshot.comparison)
			base:set(if current and current.kind == "range" then current.base else nil)
			head:set(if current and current.kind == "range" then current.head else nil)
		end
	end)
	local function body(opacity: () -> number, scale: () -> number): Node
		local revisions = ui.computed(function(): { Revision }
			local data = comparison()
			return if data then data.revisions else {}
		end)
		local function endpoint(title: string, side: string, choice: State<string?>): Node
			local function option(id: string?, short: string, description: string): Node
				local function selected(): boolean
					return choice:get() == id
				end
				return Button {
					id = `comparison-{side}-{id or "working"}`,
					row = true,
					w_full = true,
					h = "$control.height",
					px = "$space.3",
					py = 0,
					gap = "$space.3",
					items = "center",
					justify = "start",
					shrink = 0,
					bg = function(): string
						return if selected() then "$selection.item" else "transparent"
					end,
					pressed = selected,
					hover = { bg = "$hover" },
					active = { bg = "$pressed" },
					focus = { outline = 2, outline_offset = -2, outline_color = "$focus.ring" },
					cursor = "pointer",
					on_click = function()
						choice:set(id)
					end,
					ui.text {
						short,
						literal = true,
						font = "$font.mono",
						weight = "$font.weight.light",
						text_size = "$font.size.sm",
						color = "$text.secondary",
						shrink = 0,
					},
					ui.text {
						description,
						literal = true,
						text_size = "$font.size.md",
						truncate = true,
						min_w = 0,
						grow = 1,
					},
					ui.show(selected, Icon.view("check", 12, "$accent")),
				}
			end
			return ui.column {
				grow = 1,
				basis = 0,
				min_w = 0,
				gap = "$space.3",
				ui.text { title, weight = "$font.weight.medium", color = "$text.secondary" },
				ui.scroll {
					h = ui.raw(196, "seven revision rows fit at minimum window height"),
					w_full = true,
					scrollbar = false,
					ui.column {
						w_full = true,
						gap = 0,
						if side == "head" then option(nil, "", "Copia de trabajo") else nil,
						ui.each(revisions, function(rev: Revision): Node
							return option(rev.commit, rev.short, rev.description)
						end, {
							w_full = true,
							gap = 0,
							key = function(rev: Revision): string
								return rev.commit
							end,
						}),
					},
				},
			}
		end
		local function has(id: string?): boolean
			for _, rev in revisions:get() do
				if rev.commit == id then
					return true
				end
			end
			return false
		end
		return ui.column {
			id = "comparison-panel",
			w = ui.raw(620, "two columns of revision IDs and titles"),
			p = "$space.6",
			gap = "$space.5",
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
				ui.text { "Comparar revisiones", text_size = "$font.size.xl", weight = "$font.weight.semibold" },
				ui.div { grow = 1 },
				IconAction { id = "comparison-close", label = "Cerrar", tooltip = "Cerrar", icon = Icon.view("x", 14), on_click = close },
			},
			ui.row {
				gap = "$space.4",
				Action {
					id = "comparison-task",
					text = "Tarea completa",
					on_click = function()
						choose({ kind = "task" })
					end,
				},
				Action {
					id = "comparison-since",
					text = "Desde la última revisión",
					disabled = function(): boolean
						local data = comparison()
						return not data or data.reviewed_at == nil
					end,
					on_click = function()
						choose({ kind = "since_review" })
					end,
				},
			},
			ui.show(function(): boolean
				return #revisions:get() > 0
			end, function(): Node
				return ui.row {
					gap = "$space.5",
					endpoint("Desde", "base", base),
					endpoint("Hasta", "head", head),
				}
			end, ui.row {
				items = "center",
				gap = "$space.4",
				ui.text {
					function(): string
						local data = comparison()
						if data and data.revisions_state == "failed" then
							return "No se pudieron cargar las revisiones"
						end
						if data and data.revisions_state == "ready" then
							return "Sin revisiones"
						end
						return "Cargando revisiones…"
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
			}),
			ui.row {
				justify = "end",
				Action {
					id = "comparison-apply",
					text = "Comparar",
					tone = "primary",
					disabled = function(): boolean
						return not has(base:get()) or (head:get() ~= nil and not has(head:get()))
					end,
					on_click = function()
						choose({ kind = "range", base = base:peek(), head = head:peek() })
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
