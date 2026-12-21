--!strict
local Action = require("../ds/action")
local Icon = require("../ds/icon")
local IconAction = require("../ds/icon_action")
local Menu = require("../ds/menu")
local Tooltip = require("../ds/tooltip")

export type Details = {
	stage: "available" | "updating" | "ready" | "failed",
	target: string?,
	label: string,
	title: string,
	subtitle: string?,
	message: string?,
	action: string?,
	action_intent: ("install_update" | "restart_for_update")?,
	refusal: string?,
	sections: { { heading: string, items: { string }, more: string? } },
	internal: string?,
}

return function(opts: {
	rail: boolean,
	read: () -> Details?,
	dispatch: (string, any?) -> (),
}): Node
	local open = ui.use_state(false)
	local read = opts.read
	local function field(key: "stage" | "label" | "target" | "title" | "subtitle" | "message" | "action" | "action_intent" | "refusal" | "internal"): () -> string
		return function(): string
			local value = read()
			return if value then value[key] or "" else ""
		end
	end
	local label = field("label")
	local stage = field("stage")
	local target = ui.computed(field("target"))
	ui.effect(function()
		if open:get() and target:get() ~= "" then
			opts.dispatch("update_details")
		end
	end)

	local function caption(key: "subtitle" | "message" | "internal"): Node
		local text = field(key)
		return ui.show(function(): boolean return text() ~= "" end, function(): Node
			return ui.text { text, literal = true, wrap = true, color = "$text.secondary", text_size = "$font.size.sm" }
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
		w = ui.raw(332, "update details width"),
		max_w = "100%",
		max_h = "100%",
		p = "$space.4",
		bg = Menu.STYLE.bg,
		border = Menu.STYLE.border,
		border_color = Menu.STYLE.border_color,
		rounded = Menu.STYLE.rounded,
		shadow = Menu.STYLE.shadow,
		build = function(): Node
			local refusal = field("refusal")
			local action = field("action")
			local intent = field("action_intent")
			local sections = ui.computed(function()
				local value = read()
				return if value then value.sections else {}
			end)
			return ui.column {
				id = "update-details-panel",
				w_full = true,
				gap = "$space.3",
				ui.column {
					gap = "$space.1",
					ui.text { field("title"), id = "update-details-title", literal = true, weight = "$font.weight.semibold" },
					caption("subtitle"),
				},
				ui.scroll {
					id = "update-details-list",
					w_full = true,
					max_h = ui.raw(272, "update details list height"),
					min_h = 0,
					ui.column {
						w_full = true,
						gap = "$space.3",
						caption("message"),
						ui.each(sections, function(section): Node
							local items = {}
							for _, item in section.items do
								table.insert(items, ui.text { item, literal = true, wrap = true, weight = "$font.weight.semibold", text_size = "$font.size.sm" })
							end
							return ui.column {
								gap = "$space.1",
								ui.text { section.heading, literal = true, color = "$text.secondary", text_size = "$font.size.sm" },
								items,
								if section.more then ui.text { section.more, literal = true, color = "$text.secondary", text_size = "$font.size.sm" } else nil,
							}
						end, { gap = "$space.3", w_full = true }),
						caption("internal"),
					},
				},
				ui.column {
					id = "update-status",
					role = "status",
					live = "polite",
					ui.show(function(): boolean return refusal() ~= "" end, function(): Node
						return ui.column {
							gap = "$space.2",
							items = "end",
							ui.text { refusal, w_full = true, wrap = true, color = "$text.secondary", text_size = "$font.size.sm" },
							Action {
								id = "update-restart-anyway", text = "Reiniciar igualmente", rounded = "$radius.md",
								label = "Reiniciar igualmente y perder lo que no se ha guardado",
								on_click = function() opts.dispatch("restart_for_update", true) end,
							},
						}
					end),
				},
				ui.show(function(): boolean return intent() ~= "" end, function(): Node
					return ui.row {
						justify = "end",
						gap = "$space.2",
						ui.show(is_stage("failed"), function(): Node
							return Action {
								id = "update-log", text = "Ver registro", rounded = "$radius.md",
								on_click = function() opts.dispatch("open_update_log") end,
							}
						end),
						Action {
							id = "update-action", text = action, tone = "primary", rounded = "$radius.md",
							on_click = function() opts.dispatch(intent()) end,
						},
					}
				end),
			}
		end,
	}
end
