--!strict
-- Geometry from code/rows.luau's hunk and ds/seen.luau's 14 pt square.
-- Native keyboard activation as in Zeron's ds/button.luau.
local Button = require("../ds/button")
local Icon = require("../ds/icon")
local rv = require("./row_view")

type Dispatch = (string, any?) -> ()
local RING = ui.raw(2, "match the inset focus ring on diff controls")
local Metrics = require("../ds/metrics")
local SQUARE = Metrics.status()
local STROKE = Metrics.hairline()
local ICON = Metrics.body()
local BLEED = Metrics.icon_gap()
local FOCUS = { outline = RING, outline_offset = ui.raw(-2, "keep the focus ring inside the row"), outline_color = "$focus.ring" }

local function sign(status: string, tone: (() -> string)?): Node
	local color = tone or (if status == "added" then "$reviu.add" elseif status == "removed" then "$reviu.del" else "$text.secondary")
	return ui.div {
		w = SQUARE, h = SQUARE, shrink = 0,
		items = "center", justify = "center",
		rounded = "$radius.sm", border = STROKE, border_color = color,
		ui.text {
			if status == "added" then "+" elseif status == "removed" then "−" else "±",
			color = color, text_size = "$font.size.sm",
		},
	}
end

local function header(live: () -> rv.TestHeader, dispatch: Dispatch?): Node
	local function column(key: string, label: string): Node
		local status = key == "status"
		local hovered = ui.use_state(false)
		local function tone(): string
			return if hovered:get() then "$text.primary" else "$text.secondary"
		end
		return Button {
			row = true,
			label = label,
			h_full = true,
			w = if status then "$reviu.size.gutter" else nil,
			ml = if status then -BLEED else nil,
			pl = BLEED, pr = if status then 0 else BLEED,
			items = "center", justify = "start", gap = "$space.2",
			rounded = 0, bg = "transparent",
			hover = { bg = "transparent" }, active = { bg = "transparent" },
			focus = FOCUS, cursor = "pointer",
			on_hover = function(inside: boolean) hovered:set(inside) end,
			on_click = function()
				if dispatch then dispatch("sort_tests", key) end
			end,
			if status then sign("modified", tone) else ui.text { "Test", text_size = "$font.size.sm", color = tone },
			ui.div {
				w = ICON, h = ICON, shrink = 0,
				color = function(): string
					return if live().sort == key then tone() else "$text.tertiary"
				end,
				opacity = function(): number return if live().sort == key or hovered:get() then 1 else 0 end,
				Icon.view("down", ICON),
			},
		}
	end
	return ui.row {
		w_full = true, h = "$control.height", items = "center",
		px = "$reviu.size.contentInset", bg = "$reviu.hunk",
		column("status", "Ordenar por estado"),
		column("title", "Ordenar por título"),
	}
end

local function view(row: rv.TestHeader | rv.Test, index: () -> number, dispatch: Dispatch?, live: () -> any): Node
	if row.type == "test_header" then return header(live, dispatch) end
	return Button {
		row = true, label = row.title,
		w_full = true, h = "$control.height", px = "$reviu.size.contentInset",
		items = "center", justify = "start", gap = 0, rounded = 0, bg = "transparent",
		hover = { bg = "$hover" }, active = { bg = "$pressed" },
		focus = FOCUS, cursor = "pointer",
		on_click = function()
			if dispatch then dispatch("toggle_test", index()) end
		end,
		ui.row { w = "$reviu.size.gutter", shrink = 0, items = "center", sign(row.status) },
		ui.text {
			row.title, literal = true, min_w = 0, shrink = 1, truncate = true,
			text_size = "$font.size.md",
			color = if row.status == "removed" then "$text.secondary" else "$text.primary",
		},
		ui.row {
			pl = "$space.3", gap = "$space.3", items = "center", shrink = 0,
			ui.show(function(): boolean
				return live().open
			end, Icon.view("chevD", ICON, "$text.tertiary"), Icon.view("chevR", ICON, "$text.tertiary")),
			if row.extra then ui.text { row.extra, literal = true, text_size = "$font.size.sm", color = "$text.tertiary" } else nil,
		},
	}
end

return { view = view }
