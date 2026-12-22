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
local FOCUS: Styles = { outline = RING, outline_offset = ui.raw(-2, "keep the focus ring inside the row"), outline_color = "$focus.ring" }

local function sign(status: string): Node
	local color = if status == "added" then "$reviu.add" elseif status == "removed" then "$reviu.del" else "$text.secondary"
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

-- Without a dispatch a row is a still copy drawn during motion: nothing in it
-- is pressed or takes focus.
local function pressable(look: { [any]: any }, label: string, on_click: () -> ()): Node
	look.row = true
	look.label = label
	look.hover = { bg = "$hover" }
	look.active = { bg = "$pressed" }
	look.focus = FOCUS
	look.cursor = "pointer"
	look.on_click = on_click
	return Button(look)
end

local function header(live: () -> rv.TestHeader, dispatch: Dispatch?): Node
	local function column(key: string, label: string): Node
		local status = key == "status"
		local hovered = ui.use_state(false)
		local cell: { [any]: any } = {
			h_full = true,
			w = if status then "$reviu.size.gutter" else nil,
			ml = if status then -BLEED else nil,
			pl = BLEED, pr = if status then 0 else BLEED,
			items = "center", justify = "start", gap = "$space.2",
			rounded = 0, bg = "transparent",
			if status then sign("modified") else ui.text { "Test", text_size = "$font.size.sm", color = "$text.secondary" },
			ui.div {
				w = ICON, h = ICON, shrink = 0,
				color = function(): string
					return if live().sort == key then "$text.secondary" else "$text.tertiary"
				end,
				opacity = function(): number return if live().sort == key or hovered:get() then 1 else 0 end,
				Icon.view("down", ICON),
			},
		}
		local send = dispatch
		if not send then
			return ui.row(cell)
		end
		cell.on_hover = function(inside: boolean) hovered:set(inside) end
		return pressable(cell, label, function() send("sort_tests", key) end)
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
	local look: { [any]: any } = {
		w_full = true, h = "$control.height", px = "$reviu.size.contentInset",
		items = "center", justify = "start", gap = 0, rounded = 0, bg = "transparent",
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
	if not dispatch then
		return ui.row(look)
	end
	return pressable(look, row.title, function() dispatch("toggle_test", index()) end)
end

return { view = view }
