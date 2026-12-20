--!strict
-- Settings navigation and fixed header. While a theme is open the column lists
-- its token groups and the header carries its name and actions.

require("../../ds/theme")
local Action = require("../../ds/action")
local Button = require("../../ds/button")
local Icon = require("../../ds/icon")
local IconAction = require("../../ds/icon_action")
local Layout = require("./layout")
local Model = require("./model")

local SEARCH_ICON = 14

local NAV_ITEMS = {
	{ value = "appearance", label = "Apariencia", icon = "palette" },
	{ value = "code", label = "Código", icon = "code" },
	{ value = "guide", label = "Guías", icon = "guide" },
	{ value = "visibility", label = "Visibilidad", icon = "eye" },
}

export type NavProps = {
	section: () -> string,
	choose: (string) -> (),
}

export type GroupsProps = {
	read: () -> any,
	dispatch: (string, any?) -> (),
	group: () -> string,
	choose: (string) -> (),
	back: () -> (),
}

export type HeaderProps = {
	dispatch: (string, any?) -> (),
	section: () -> string,
	draft: () -> Model.Draft?,
	pending: () -> string?,
	can_save: () -> boolean,
	on_cancel: () -> (),
	on_save: () -> (),
	on_discard: () -> (),
	on_continue: () -> (),
	on_close: () -> (),
}

local M = {}

local function nav_row(item: { value: string, label: string, icon: any }, props: NavProps, refs: any): Node
	local function selected(): boolean
		return props.section() == item.value
	end
	local function move(step: number): boolean
		local index = 1
		for i, candidate in NAV_ITEMS do
			if candidate.value == item.value then
				index = i
				break
			end
		end
		local next = NAV_ITEMS[((index - 1 + step) % #NAV_ITEMS) + 1]
		props.choose(next.value)
		local target = refs[next.value]:get()
		if target ~= nil then
			target:focus()
		end
		return true
	end
	return Button {
		id = `settings-nav-{item.value}`,
		row = true,
		ref = refs[item.value],
		role = "tab",
		label = item.label,
		selected = selected,
		w_full = true,
		h = 30,
		px = "$space.4",
		py = 0,
		gap = "$space.4",
		shrink = 0,
		items = "center",
		justify = "start",
		rounded = "$radius.md",
		bg = function(): string
			return if selected() then "$selection.item" else "transparent"
		end,
		color = function(): string
			return if selected() then "$text.primary" else "$text.secondary"
		end,
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed", color = "$text.primary" },
		focus = Layout.FOCUS,
		cursor = "pointer",
		on_click = function()
			props.choose(item.value)
		end,
		on_key = function(e: KeyEvent): boolean
			if e.key == "ArrowDown" then
				return move(1)
			elseif e.key == "ArrowUp" then
				return move(-1)
			end
			return false
		end,
		Icon.view(item.icon, 14),
		ui.text {
			item.label,
			literal = true,
			text_size = "$font.size.md",
			color = function(): string
				return if selected() then "$text.primary" else "$text.secondary"
			end,
		},
	}
end

local function column(id: string, ...: Node): Node
	return ui.column {
		id = id,
		w = 200,
		shrink = 0,
		h_full = true,
		bg = "$background",
		border_sides = { 0, 1, 0, 0 },
		border_color = "$border",
		px = "$space.4",
		pt = "$space.4",
		pb = "$space.4",
		gap = 0,
		items = "stretch",
		...,
	}
end

function M.Nav(props: NavProps): Node
	local refs: { [string]: Ref } = {}
	for _, item in NAV_ITEMS do
		refs[item.value] = ui.ref()
	end
	local props_row: { [any]: any } = {
		id = "settings-nav-rows",
		w_full = true,
		role = "tablist",
		label = "Secciones",
		focus_group = "vertical",
		gap = "$space.1",
		items = "stretch",
	}
	for _, item in NAV_ITEMS do
		table.insert(props_row, nav_row(item, props, refs))
	end
	return column("settings-nav", ui.column(props_row))
end

local function group_count(group: any): number
	local count = 0
	for _, token in group.tokens do
		if token.overridden then
			count += 1
		end
	end
	return count
end

local function group_row(group: any, props: GroupsProps): Node
	local id = group.id
	local function selected(): boolean
		local draft = Model.draft(props.read)
		return props.group() == id and draft ~= nil and draft.filter == ""
	end
	local function count(): number
		local draft = Model.draft(props.read)
		for _, candidate in (if draft then draft.groups or {} else {}) do
			if candidate.id == id then
				return group_count(candidate)
			end
		end
		return 0
	end
	return Button {
		id = `settings-group-nav-{id}`,
		row = true,
		role = "tab",
		label = group.title,
		selected = selected,
		w_full = true,
		h = 28,
		px = "$space.4",
		py = 0,
		gap = "$space.4",
		shrink = 0,
		items = "center",
		justify = "start",
		rounded = "$radius.md",
		bg = function(): string
			return if selected() then "$selection.item" else "transparent"
		end,
		color = function(): string
			return if selected() then "$text.primary" else "$text.secondary"
		end,
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed", color = "$text.primary" },
		focus = Layout.FOCUS,
		cursor = "pointer",
		on_click = function()
			props.choose(id)
		end,
		ui.text {
			group.title,
			literal = true,
			grow = 1,
			shrink = 1,
			min_w = 0,
			truncate = true,
			text_size = "$font.size.md",
		},
		ui.text {
			function(): string
				local changed = count()
				return if changed > 0 then tostring(changed) else ""
			end,
			shrink = 0,
			tabular = true,
			text_size = "$font.size.sm",
			color = "$text.tertiary",
		},
	}
end

function M.Groups(props: GroupsProps): Node
	local groups = ui.computed(function(): { any }
		local draft = Model.draft(props.read)
		return if draft then draft.groups or {} else {}
	end)
	return column("settings-groups",
		Button {
			id = "settings-theme-back",
			label = "Volver a Apariencia",
			w_full = true,
			h = 30,
			px = "$space.4",
			py = 0,
			gap = "$space.4",
			shrink = 0,
			items = "center",
			justify = "start",
			rounded = "$radius.md",
			bg = "transparent",
			color = "$text.secondary",
			hover = { bg = "$hover", color = "$text.primary" },
			active = { bg = "$pressed", color = "$text.primary" },
			focus = Layout.FOCUS,
			cursor = "pointer",
			on_click = props.back,
			Icon.view("caret-left", 14),
			ui.text { "Apariencia", literal = true, text_size = "$font.size.md" },
		},
		ui.row {
			w_full = true,
			h = "$control.height",
			my = "$space.4",
			shrink = 0,
			relative = true,
			items = "center",
			ui.input {
				id = "settings-theme-filter",
				label = "Buscar token",
				value = function(): string
					local draft = Model.draft(props.read)
					return if draft then draft.filter else ""
				end,
				on_change = function(text: string)
					props.dispatch("theme_filter", text)
				end,
				placeholder = "Buscar token…",
				placeholder_color = "$text.tertiary",
				w_full = true,
				h = "$control.height",
				pl = 28,
				pr = "$space.4",
				py = 0,
				bg = "$surface.sunken",
				border = 1,
				border_color = "$border",
				rounded = "$radius.md",
				color = "$text.primary",
				font = "$font.sans",
				text_size = "$font.size.md",
				focus = { border_color = "$accent" },
			},
			ui.div {
				absolute = true,
				left = 8,
				top = function(): number
					return ((ui.theme.get("control.height") :: number) - SEARCH_ICON) / 2
				end,
				pointer_events = "none",
				color = "$text.tertiary",
				Icon.view("magnifying-glass", SEARCH_ICON),
			},
		},
		ui.scroll {
			id = "settings-group-list",
			w_full = true,
			grow = 1,
			shrink = 1,
			basis = 0,
			min_h = 0,
			scrollbar = false,
			-- The third parameter keeps a row mounted while its count changes.
			ui.each(groups, function(group: any, _index: any, _now: any): Node
				return group_row(group, props)
			end, {
				key = function(group: any): string
					return group.id
				end,
				id = "settings-group-rows",
				role = "tablist",
				label = "Grupos de tokens",
				focus_group = "vertical",
				w_full = true,
				gap = "$space.1",
				items = "stretch",
			}),
		}
	)
end

local function crumb(text: string | (() -> string), tone: string, shrink: number?): Node
	local props: { [any]: any } = {
		literal = type(text) == "string",
		shrink = shrink or 0,
		min_w = 0,
		truncate = true,
		-- The page's title: the size of the theme's name, which takes its place while editing.
		text_size = "$font.size.lg",
		color = tone,
	}
	if type(text) == "function" then
		table.insert(props, text)
	else
		table.insert(props, text)
	end
	return ui.text(props)
end

local function breadcrumb(props: HeaderProps): Node
	local items: { [any]: any } = {
		id = "settings-breadcrumb",
		grow = 1,
		shrink = 1,
		min_w = 0,
		items = "center",
		gap = "$space.3",
		crumb("Ajustes", "$text.tertiary"),
		crumb("/", "$text.tertiary"),
		crumb(function(): string
			local current = props.section()
			if current == "code" then
				return "Código"
			elseif current == "guide" then
				return "Guías"
			elseif current == "visibility" then
				return "Visibilidad"
			end
			return "Apariencia"
		end, "$text.primary", 1),
	}
	return ui.row(items)
end

local function theme_name(props: HeaderProps): Node
	local focused = ui.use_state(false)
	local function problem(): string?
		local draft = props.draft()
		return if draft then draft.name_error else nil
	end
	local function message(): string
		return if props.pending() == nil then problem() or "" else ""
	end
	return ui.row {
		grow = 1,
		shrink = 1,
		min_w = 0,
		gap = "$space.4",
		items = "center",
		ui.input {
			id = "settings-theme-name",
			label = "Nombre del tema",
			value = function(): string
				local draft = props.draft()
				return if draft then draft.name else ""
			end,
			on_change = function(text: string)
				props.dispatch("theme_rename", text)
			end,
			on_focus = function()
				focused:set(true)
			end,
			on_blur = function()
				focused:set(false)
			end,
			placeholder = "Nombre del tema",
			placeholder_color = "$text.tertiary",
			w = 220,
			min_w = 96,
			shrink = 1,
			h = "$control.height",
			px = "$space.4",
			py = 0,
			bg = function(): string
				return if focused:get() then "$surface.sunken" else "transparent"
			end,
			border = 1,
			border_color = function(): string
				if problem() then
					return "$danger"
				end
				return if focused:get() then "$accent" else "transparent"
			end,
			hover = { bg = "$hover" },
			rounded = "$radius.md",
			color = "$text.primary",
			font = "$font.sans",
			text_size = "$font.size.lg",
			weight = "$font.weight.semibold",
			error = problem,
		},
		ui.text {
			id = "settings-theme-name-error",
			message,
			shrink = 1,
			min_w = 0,
			truncate = true,
			text_size = "$font.size.sm",
			color = "$danger",
		},
	}
end

local function action_row(children: { Node }): Node
	local props: { [any]: any } = {
		shrink = 0,
		items = "center",
		gap = "$space.2",
	}
	for _, child in children do
		table.insert(props, child)
	end
	return ui.row(props)
end

local function prompt_actions(props: HeaderProps): Node
	local function problem(): string?
		local draft = props.draft()
		return if draft then draft.name_error else nil
	end
	return action_row {
		ui.text {
			function(): string
				return problem() or "¿Guardar los cambios?"
			end,
			shrink = 0,
			text_size = "$font.size.sm",
			color = function(): string
				return if problem() then "$danger" else "$text.secondary"
			end,
		},
		Action {
			id = "settings-theme-discard",
			text = "Descartar",
			tone = "ghost",
			on_click = props.on_discard,
		},
		Action {
			id = "settings-theme-continue",
			text = "Seguir editando",
			tone = "ghost",
			on_click = props.on_continue,
		},
		Action {
			id = "settings-theme-save",
			text = "Guardar",
			tone = "primary",
			disabled = function(): boolean
				return not props.can_save()
			end,
			on_click = props.on_save,
		},
	}
end

local function editor_actions(props: HeaderProps): Node
	return action_row {
		Action {
			id = "settings-theme-cancel",
			text = "Cancelar",
			tone = "ghost",
			on_click = props.on_cancel,
		},
		Action {
			id = "settings-theme-save",
			text = "Guardar",
			tone = "primary",
			disabled = function(): boolean
				return not props.can_save()
			end,
			on_click = props.on_save,
		},
	}
end

function M.Header(props: HeaderProps): Node
	local function editing(): boolean
		return props.draft() ~= nil and props.section() == "appearance"
	end
	return ui.row {
		id = "settings-header",
		w_full = true,
		h = 48,
		shrink = 0,
		pl = function(): string
			return if editing() then "$space.4" else "$space.6"
		end,
		pr = "$space.5",
		gap = "$space.4",
		items = "center",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$border",
		ui.row {
			grow = 1,
			shrink = 1,
			basis = 0,
			min_w = 0,
			items = "center",
			gap = "$space.4",
			ui.show(editing, function(): Node
				return theme_name(props)
			end, function(): Node
				return breadcrumb(props)
			end),
		},
		ui.show(editing, function(): Node
			return ui.show(function(): boolean
				return props.pending() ~= nil
			end, function(): Node
				return prompt_actions(props)
			end, function(): Node
				return editor_actions(props)
			end)
		end),
		IconAction {
			id = "settings-close",
			label = "Cerrar ajustes",
			tooltip = "Cerrar",
			icon = Icon.view("x", 14),
			on_click = props.on_close,
		},
	}
end

return M
