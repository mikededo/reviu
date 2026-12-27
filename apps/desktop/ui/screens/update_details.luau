--!strict
local Action = require("../ds/action")
local Icon = require("../ds/icon")
local IconAction = require("../ds/icon_action")
local Menu = require("../ds/menu")
local Metrics = require("../ds/metrics")
local Tooltip = require("../ds/tooltip")
local Width = require("../ds/width")

type Section = { heading: string, items: { string } }
export type Details = {
	stage: "available" | "updating" | "ready" | "failed",
	target: string?,
	label: string,
	title: string,
	version: string?,
	message: string?,
	action: string?,
	action_intent: ("install_update" | "restart_for_update")?,
	refusal: string?,
	sections: { Section },
	highlights: number,
	expand: string?,
	internal: string?,
}

local SMALL = "$font.size.sm"
local STAGE_ICON = 16
local TURN_MS = 1100
local AROUND_LIST = 270
local PANEL_MIN = 216

-- Turns only while its panel is open: a build takes minutes, and a spinner
-- left in the sidebar would keep the window painting all along.
local function spinner(): Node
	local turn = ui.use_state(0)
	ui.effect(function()
		if ui.prefers.reduced_motion:get() then
			turn:set(0)
			return
		end
		local clip = anime.animate(turn, { value = 360, duration = TURN_MS, ease = "linear", loop = true })
		ui.on_cleanup(function()
			clip:cancel()
		end)
	end)
	return ui.div {
		rotate = function(): number return turn:get() end,
		Icon.view("refresh", STAGE_ICON, "$text.secondary"),
	}
end

local function sidebar_column(): number
	return Width.sidebar() - 2 * Metrics.sidebar_inset()
end

-- The panel fills the sidebar's column, unless that is too narrow to read.
local function panel_width(): number
	return math.max(sidebar_column(), PANEL_MIN)
end

return function(opts: {
	rail: boolean,
	read: () -> Details?,
	dispatch: (string, any?) -> (),
}): Node
	local open = ui.use_state(false)
	local read = opts.read
	local function field(select: (Details) -> string?): () -> string
		return function(): string
			local value = read()
			return if value then select(value) or "" else ""
		end
	end
	local label = field(function(value) return value.label end)
	local stage = field(function(value) return value.stage end)
	local target = ui.computed(field(function(value) return value.target end))
	ui.effect(function()
		if open:get() and target:get() ~= "" then
			opts.dispatch("update_details")
		end
	end)

	-- Room for the highlights, less what the panel shows around them.
	local list_height = ui.computed(function(): number
		return math.clamp(ui.window.size:get().height - AROUND_LIST, 120, 360)
	end)

	local function caption(select: (Details) -> string?): Node
		local text = field(select)
		return ui.show(function(): boolean return text() ~= "" end, function(): Node
			return ui.text { text, literal = true, wrap = true, color = "$text.secondary", text_size = SMALL }
		end)
	end
	local function is_stage(name: string): () -> boolean
		return function(): boolean return stage() == name end
	end
	local function badge(child: Node): Node
		return ui.div { absolute = true, right = 0, bottom = 0, aria_hidden = true, child }
	end

	local trigger = IconAction {
		id = if opts.rail then "rail-update-button" else "update-button",
		label = label,
		tooltip = ui.show(function(): boolean return not open:get() end, function(): Node
			return Tooltip.view(label)
		end),
		expanded = open,
		size = "$reviu.size.sidebarRow",
		on_click = ui.toggle(open),
		icon = ui.row {
			size = 22,
			relative = true,
			items = "center",
			justify = "center",
			ui.div {
				opacity = function(): number return if stage() == "updating" then 0.55 else 1 end,
				Icon.view("refresh", 14),
			},
			ui.switch(stage, {
				available = function(): Node return badge(ui.div { size = 6, rounded = "$radius.full", bg = "$accent" }) end,
				ready = function(): Node return badge(Icon.view("check", 10, "$success")) end,
				failed = function(): Node return badge(Icon.view("warning", 10, "$danger")) end,
			}),
		},
	}

	-- zgx backs a popover whose own panel is not opaque with AppKit's light
	-- material, so no clear wrapper can move it. The anchor reaches instead to
	-- where the panel ends; it paints nothing, so presses go to what it covers.
	local function reach(): number
		if opts.rail then
			return Metrics.sidebar_row()
		end
		local beside = 2 * Metrics.sidebar_row() + Metrics.icon_gap()
		return beside + panel_width() - sidebar_column()
	end

	local popover = ui.popover {
		id = "update-details-panel",
		label = label,
		open = open,
		anchor = ui.row { w = reach, shrink = 0, trigger },
		placement = { side = if opts.rail then "right" else "top", align = "end", offset = 6 },
		w = panel_width,
		max_h = "100%",
		p = "$space.5",
		bg = Menu.STYLE.bg,
		border = Menu.STYLE.border,
		border_color = Menu.STYLE.border_color,
		rounded = Menu.STYLE.rounded,
		shadow = Menu.STYLE.shadow,
		build = function(): Node
			local refusal = field(function(value) return value.refusal end)
			local action = field(function(value) return value.action end)
			local intent = field(function(value) return value.action_intent end)
			local sections = ui.computed(function()
				local value = read()
				return if value then value.sections else {}
			end)
			local expand = field(function(value) return value.expand end)
			local expanded = ui.use_state(false)
			local whole = ui.computed(function(): boolean return expanded:get() or expand() == "" end)
			local function changes(items: { string }, wrap: boolean): Node
				return ui.each(items, function(text: string): Node
					return ui.text {
						text,
						literal = true,
						w_full = true,
						wrap = wrap,
						truncate = not wrap,
						text_size = "$reviu.font.size.12",
					}
				end, {
					w_full = true,
					gap = "$space.3",
					key = function(_: string, index: number): number return index end,
				})
			end
			local function section_view(section: Section): Node
				return ui.column {
					w_full = true,
					gap = "$space.3",
					ui.row {
						gap = "$space.3",
						ui.text { section.heading, literal = true, color = "$text.tertiary", text_size = SMALL, weight = "$font.weight.medium" },
						ui.text { tostring(#section.items), literal = true, color = "$text.tertiary", text_size = SMALL, tabular = true },
					},
					-- A highlight keeps to one line while the reader can ask for the rest.
					ui.show(whole, function(): Node
						return changes(section.items, true)
					end, function(): Node
						local value = read()
						local shown = math.min(#section.items, if value then value.highlights else 0)
						return changes(table.move(section.items, 1, shown, 1, {}), false)
					end),
				}
			end
			-- The quiet actions line up by their labels; their fills reach past them.
			local label_inset = Metrics.compact() + Metrics.hairline()
			return ui.column {
				w_full = true,
				gap = "$space.5",
				ui.row {
					w_full = true,
					min_h = "$control.height",
					items = "center",
					gap = "$space.4",
					ui.text {
						field(function(value) return value.title end),
						id = "update-details-title",
						literal = true,
						wrap = true,
						grow = 1,
						basis = 0,
						min_w = 0,
						weight = "$font.weight.semibold",
					},
					ui.show(is_stage("updating"), spinner),
					ui.show(function(): boolean return intent() ~= "" end, function(): Node
						return Action {
							id = "update-action", text = action, tone = "link", rounded = "$radius.md",
							on_click = function() opts.dispatch(intent()) end,
						}
					end),
				},
				ui.scroll {
					id = "update-details-list",
					w_full = true,
					max_h = list_height,
					min_h = 0,
					ui.column {
						w_full = true,
						gap = "$space.5",
						caption(function(value) return value.message end),
						-- An empty list would still take a gap above what follows it.
						ui.show(function(): boolean return #sections:get() > 0 end, function(): Node
							return ui.each(sections, section_view, { gap = "$space.5", w_full = true })
						end),
						ui.show(function(): boolean return whole:get() end, function(): Node
							return caption(function(value) return value.internal end)
						end),
					},
				},
				ui.column {
					w_full = true,
					gap = 0,
					ui.row {
						w_full = true,
						items = "center",
						gap = "$space.3",
						ui.show(function(): boolean return expand() ~= "" end, function(): Node
							return ui.row {
								ml = -label_inset,
								shrink = 0,
								Action {
									id = "update-expand",
									tone = "inline",
									rounded = "$radius.md",
									text = function(): string
										return if expanded:get() then "Ver menos" else expand()
									end,
									on_click = function()
										expanded:set(not expanded:peek())
									end,
								},
							}
						end),
						ui.text {
							-- A failure gives its place to the log.
							field(function(value) return if value.stage == "failed" then nil else value.version end),
							literal = true,
							grow = 1,
							basis = 0,
							min_w = 0,
							truncate = true,
							align = "right",
							color = "$text.tertiary",
							text_size = SMALL,
						},
						ui.show(is_stage("failed"), function(): Node
							return ui.row {
								mr = -label_inset,
								shrink = 0,
								Action {
									id = "update-log", text = "Ver registro", tone = "inline", rounded = "$radius.md",
									on_click = function() opts.dispatch("open_update_log") end,
								},
							}
						end),
					},
					-- Last, so its button never lands where the refused one was pressed.
					ui.column {
						id = "update-status",
						role = "status",
						live = "polite",
						w_full = true,
						ui.show(function(): boolean return refusal() ~= "" end, function(): Node
							return ui.column {
								w_full = true,
								gap = "$space.3",
								pt = "$space.5",
								items = "end",
								ui.text { refusal, w_full = true, wrap = true, color = "$text.secondary", text_size = SMALL },
								Action {
									id = "update-restart-anyway", text = "Reiniciar igualmente", tone = "link", rounded = "$radius.md",
									label = "Reiniciar igualmente y perder lo que no se ha guardado",
									on_click = function() opts.dispatch("restart_for_update", true) end,
								},
							}
						end),
					},
				},
			}
		end,
	}
	return ui.div { w = Metrics.sidebar_row(), h = Metrics.sidebar_row(), shrink = 0, popover }
end
