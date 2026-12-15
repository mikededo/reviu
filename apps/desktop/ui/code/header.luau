--!strict
-- The continuous diff's file header (mockup .dtb): icon, path, kind, counts,
-- layout segmented control and seen toggle.

local _theme = require("../ds/theme")
local icon = require("../ds/icon")
local FileIcon = require("./file_icon")
local rv = require("./row_view")

type FileHeader = rv.FileHeader
type Dispatch = (string, any) -> ()
type Layout = "split" | "unified"

export type Env = {
	layout: Layout,
	dispatch: Dispatch,
	on_visible: ((boolean) -> ())?,
}

local function path_nodes(payload: FileHeader): { Node }
	local path = payload.path
	local slash = string.find(path, "/[^/]*$")
	local dir = if slash then string.sub(path, 1, slash) else ""
	local name = if slash then string.sub(path, slash + 1) else path
	local nodes: { Node } = {}
	if payload.old_path and payload.old_path ~= path then
		table.insert(nodes, ui.text {
			payload.old_path,
			literal = true,
			shrink = 1,
			min_w = 0,
			truncate = true,
			font = "$font.mono",
			text_size = "$reviu.font.size.12",
			color = "$text.tertiary",
		})
		table.insert(nodes, ui.text {
			"→",
			shrink = 0,
			font = "$font.mono",
			text_size = "$reviu.font.size.12",
			color = "$text.tertiary",
		})
	end
	if dir ~= "" then
		table.insert(nodes, ui.text {
			dir,
			literal = true,
			shrink = 1,
			min_w = 0,
			truncate = true,
			font = "$font.mono",
			text_size = "$reviu.font.size.12",
			color = "$text.tertiary",
		})
	end
	table.insert(nodes, ui.text {
		name,
		literal = true,
		shrink = 1,
		min_w = 0,
		truncate = true,
		font = "$font.mono",
		text_size = "$reviu.font.size.12",
		weight = "$font.weight.medium",
		color = "$text.primary",
	})
	return nodes
end

local function counts(additions: number, deletions: number): Node
	local props: { [any]: any } = {
		font = "$font.mono",
		text_size = "$font.size.sm",
		tabular = true,
		color = "$text.tertiary",
		shrink = 0,
	}
	if additions > 0 then
		table.insert(props, ui.span { `+{additions}`, literal = true, color = "$reviu.add" })
	end
	if additions > 0 and deletions > 0 then
		table.insert(props, ui.span { " ", literal = true })
	end
	if deletions > 0 then
		table.insert(props, ui.span { `−{deletions}`, literal = true, color = "$reviu.del" })
	end
	if #props == 0 then
		return ui.text { "", font = "$font.mono", text_size = "$font.size.sm", shrink = 0 }
	end
	return ui.rich(props)
end

local function layout_button(label: string, value: Layout, icon_name: icon.Name, active: boolean, dispatch: Dispatch): Node
	return ui.button {
		h = ui.raw(20, "mockup .seg button height 20px"),
		px = "$space.4",
		items = "center",
		justify = "center",
		gap = ui.raw(5, "mockup .seg button gap 5px"),
		rounded = "$radius.sm",
		bg = if active then "$reviu.raised" else "transparent",
		color = if active then "$text.primary" else "$text.tertiary",
		hover = { color = "$text.primary" },
		outline = if active then 1 else 0,
		outline_offset = 0,
		outline_color = "$border.strong",
		focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
		cursor = "pointer",
		selectable = false,
		pressed = active,
		label = label,
		on_click = function()
			dispatch("set_layout", value)
		end,
		icon.view(icon_name, 12),
		ui.text { label, literal = true, font = "$font.sans", text_size = "$font.size.sm", weight = "$font.weight.regular" },
	}
end

local function layout_control(layout: Layout, dispatch: Dispatch): Node
	return ui.row {
		items = "center",
		gap = ui.raw(1, "mockup .seg gap 1px"),
		p = "$space.1",
		border = 1,
		border_color = "$reviu.line",
		rounded = "$radius.md",
		bg = "$reviu.inset",
		shrink = 0,
		selectable = false,
		role = "radiogroup",
		label = "Vista",
		layout_button("Unificado", "unified", "unified", layout == "unified", dispatch),
		layout_button("Dividido", "split", "split", layout == "split", dispatch),
	}
end

local function seen_button(payload: FileHeader, dispatch: Dispatch): Node
	local seen = payload.seen
	local title = if seen then "Marcar como no visto" else "Marcar como visto"
	return ui.button {
		w = 14,
		h = 14,
		p = 0,
		items = "center",
		justify = "center",
		shrink = 0,
		rounded = "$radius.sm",
		border = 1,
		border_color = if seen then "$reviu.add.line" else "$reviu.line.strong",
		bg = if seen then "$reviu.add.gut" else "transparent",
		color = if seen then "$reviu.add" else "transparent",
		hover = { border_color = if seen then "$reviu.add.line" else "$text.tertiary" },
		focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
		cursor = "pointer",
		selectable = false,
		pressed = seen,
		label = title,
		tooltip = title,
		on_click = function()
			dispatch("toggle_seen", payload.file)
		end,
		icon.view("check", 10),
	}
end

local function view(payload: FileHeader, env: Env): Node
	local collapse_label = if payload.collapsed then "Expandir archivo" else "Colapsar archivo"
	local status = payload.status
	local status_color = if status == "added"
		then "$reviu.add"
		elseif status == "deleted" then "$reviu.del" else "$text.tertiary"
	local title = if payload.old_path and payload.old_path ~= payload.path
		then `{payload.old_path} → {payload.path}`
		else payload.path
	local props: { [any]: any } = {
		w_full = true,
		min_h = "$reviu.size.bar",
		pl = ui.raw(14, "mockup .dtb padding-left 14px"),
		pr = "$space.5",
		py = "$space.3",
		items = "center",
		gap = "$space.4",
		bg = "$reviu.window",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$reviu.line",
		on_visible = env.on_visible,
		ui.button {
			w = 14,
			h = 14,
			p = 0,
			shrink = 0,
			mr = ui.raw(-4, "mockup .dtb .fi margin-right -4px"),
			items = "center",
			justify = "center",
			bg = "transparent",
			rounded = "$radius.sm",
			focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
			cursor = "pointer",
			selectable = false,
			label = collapse_label,
			tooltip = collapse_label,
			on_click = function()
				env.dispatch("toggle_collapsed", payload.file)
			end,
			FileIcon.view(payload.path, 14),
		},
		ui.row {
			shrink = 1,
			min_w = 0,
			items = "center",
			gap = 0,
			tooltip = title,
			path_nodes(payload),
		},
		ui.text {
			rv.status_label(status),
			literal = true,
			shrink = 0,
			font = "$font.sans",
			text_size = "$font.size.sm",
			color = status_color,
		},
		counts(payload.additions, payload.deletions),
		ui.div { grow = 1, min_w = "$space.4" },
		layout_control(env.layout, env.dispatch),
		seen_button(payload, env.dispatch),
	}
	return ui.row(props)
end

return {
	view = view,
}
