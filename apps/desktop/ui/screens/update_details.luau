--!strict
local Action = require("../ds/action")
local Icon = require("../ds/icon")
local IconAction = require("../ds/icon_action")
local Menu = require("../ds/menu")
local Metrics = require("../ds/metrics")
local Tooltip = require("../ds/tooltip")

type Section = { heading: string, items: { string } }
export type Details = {
	stage: "available" | "updating" | "ready" | "failed",
	target: string?,
	label: string,
	title: string,
	hint: string,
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
local AROUND_LIST = 290
local PANEL_WIDTH = 348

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

local function change(text: string): Node
	return ui.row {
		w_full = true,
		items = "start",
		gap = "$space.4",
		ui.div {
			size = 4,
			mt = ui.raw(7, "centres the dot on the first 18 pt line"),
			shrink = 0,
			rounded = "$radius.full",
			bg = "$border.strong",
		},
		ui.text { text, literal = true, wrap = true, grow = 1, basis = 0, min_w = 0 },
	}
end

return function(opts: {
	rail: boolean,
	read: () -> Details?,
	dispatch: (string, any?) -> (),
}): Node
	local open = ui.use_state(false)
	local read = opts.read
	local inset = if opts.rail then 0 else Metrics.sidebar_inset()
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

	return ui.popover {
		open = open,
		anchor = IconAction {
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
		},
		placement = { side = if opts.rail then "right" else "top", align = "end", offset = 6 },
		-- Wider than the sidebar, it is held at the window's edge, where zgx
		-- leaves no margin: the panel sits inside, on the sidebar's own inset.
		w = PANEL_WIDTH + inset,
		max_w = "100%",
		max_h = "100%",
		p = 0,
		pl = inset,
		bg = "transparent",
		border = 0,
		shadow = false,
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
			local function section_view(section: Section): Node
				local items = ui.computed(function(): { string }
					local value = read()
					if expanded:get() or not value then
						return section.items
					end
					return table.move(section.items, 1, math.min(#section.items, value.highlights), 1, {})
				end)
				return ui.column {
					w_full = true,
					gap = "$space.3",
					ui.row {
						gap = "$space.3",
						ui.text { section.heading, literal = true, color = "$text.secondary", text_size = SMALL, weight = "$font.weight.medium" },
						ui.text { tostring(#section.items), literal = true, color = "$text.tertiary", text_size = SMALL, tabular = true },
					},
					ui.each(items, change, {
						w_full = true,
						gap = "$space.2",
						key = function(_: string, index: number): number return index end,
					}),
				}
			end
			return ui.column {
				id = "update-details-panel",
				w_full = true,
				gap = "$space.5",
				p = "$space.6",
				bg = Menu.STYLE.bg,
				border = Menu.STYLE.border,
				border_color = Menu.STYLE.border_color,
				rounded = Menu.STYLE.rounded,
				shadow = Menu.STYLE.shadow,
				ui.row {
					items = "start",
					gap = "$space.4",
					ui.column {
						grow = 1,
						basis = 0,
						min_w = 0,
						gap = "$space.1",
						ui.text { field(function(value) return value.title end), id = "update-details-title", literal = true, weight = "$font.weight.semibold" },
						caption(function(value) return value.hint end),
					},
					ui.div {
						size = ui.raw(18, "the title's line"),
						shrink = 0,
						items = "center",
						justify = "center",
						ui.switch(stage, {
							updating = spinner,
							ready = function(): Node return Icon.view("checkCircle", STAGE_ICON, "$success") end,
							failed = function(): Node return Icon.view("warning", STAGE_ICON, "$danger") end,
						}),
					},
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
						ui.show(function(): boolean
							return expanded:get() or expand() == ""
						end, function(): Node
							return caption(function(value) return value.internal end)
						end),
					},
				},
				ui.show(function(): boolean return expand() ~= "" end, function(): Node
					-- Its label starts on the changes' edge; the fill reaches past it.
					return ui.row {
						ml = -Metrics.compact(),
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
				ui.column {
					w_full = true,
					gap = 0,
					ui.column {
						id = "update-status",
						role = "status",
						live = "polite",
						ui.show(function(): boolean return refusal() ~= "" end, function(): Node
							return ui.column {
								gap = "$space.3",
								pb = "$space.5",
								items = "end",
								ui.text { refusal, w_full = true, wrap = true, color = "$text.secondary", text_size = SMALL },
								Action {
									id = "update-restart-anyway", text = "Reiniciar igualmente", rounded = "$radius.md",
									label = "Reiniciar igualmente y perder lo que no se ha guardado",
									on_click = function() opts.dispatch("restart_for_update", true) end,
								},
							}
						end),
					},
					ui.row {
						items = "center",
						gap = "$space.3",
						ui.text {
							field(function(value) return value.version end),
							literal = true,
							grow = 1,
							basis = 0,
							min_w = 0,
							truncate = true,
							color = "$text.tertiary",
							text_size = SMALL,
						},
						ui.show(is_stage("failed"), function(): Node
							return Action {
								id = "update-log", text = "Ver registro", rounded = "$radius.md",
								on_click = function() opts.dispatch("open_update_log") end,
							}
						end),
						ui.show(function(): boolean return intent() ~= "" end, function(): Node
							return Action {
								id = "update-action", text = action, tone = "primary", rounded = "$radius.md",
								on_click = function() opts.dispatch(intent()) end,
							}
						end),
					},
				},
			}
		end,
	}
end
