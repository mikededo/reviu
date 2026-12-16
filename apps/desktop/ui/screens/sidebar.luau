--!strict
require("../ds/theme")
local Icon = require("../ds/icon")

local function app_color(name: string): string
	return ui.raw(ui.theme.get(name) :: string, `theme token {name} has no standard alias`)
end

local function app_number(name: string): number
	return ui.raw(ui.theme.get(name) :: number, `theme token {name} is not in the standard scale aliases`)
end

local BODY_SIZE = app_number("reviu.font.size.12")
local SIDEBAR_WIDTH = app_number("reviu.size.sidebar")
local SPACE_5 = ui.theme.get("reviu.space.5") :: number
local MOTION_FAST = (ui.theme.get("motion.duration.fast") :: number?) or 120
local MOTION_EASE = ui.theme.get("motion.ease.standard") :: string

export type Item = {
	name: string,
	status: string,
	working: boolean,
	active: boolean,
	hidden: boolean,
}

export type Options = {
	collapsed: State<boolean>?,
	on_collapse: (() -> ())?,
}

type Snapshot = {
	theme: "dark" | "light",
	route: string,
	sidebar: { Item },
	home: { reviewed: number, total: number },
	palette: any?,
}

local TRANSPARENT = "#00000000"

local STATUS_LABEL: { [string]: string } = {
	new = "Sin revisar",
	changed = "Nuevos cambios",
	sent = "Feedback enviado",
	working = "Trabajando",
	done = "Revisado",
}

local RING: Styles = {
	outline = 2,
	outline_color = "$focus.ring",
	outline_offset = 1,
	border = 0,
}

local MENU_STYLE: Styles = {
	bg = "$surface.raised",
	border = 1,
	border_color = "$border",
	p = "$space.2",
	rounded = "$radius.lg",
	shadow = "$shadow.md",
}

local function status_key(status: string, working: boolean): string
	if working then
		return "working"
	end
	if status == "unreviewed" then
		return "new"
	elseif status == "new_changes" then
		return "changed"
	elseif status == "feedback_sent" then
		return "sent"
	elseif status == "reviewed" then
		return "done"
	end
	return "new"
end

local function branch_color(key: string): string
	if key == "new" then
		return "$accent"
	elseif key == "changed" then
		return "$warning"
	elseif key == "sent" then
		return app_color("reviu.accent.ink")
	elseif key == "done" then
		return "$success"
	elseif key == "working" then
		return "$text.disabled"
	end
	return "$text.tertiary"
end

local function status_mark(display: () -> string): Node
	local done = ui.row {
		items = "center",
		opacity = 0.8,
		Icon.view("done", 12, "$success"),
	}
	local dot = ui.div {
		w = 7,
		h = 7,
		shrink = 0,
		rounded = "$radius.full",
		border = 1.5,
		border_color = function(): string
			return if display() == "sent" then "$accent" else TRANSPARENT
		end,
		bg = function(): string
			local key = display()
			if key == "new" then
				return "$accent"
			elseif key == "changed" then
				return "$warning"
			elseif key == "working" then
				return "$text.tertiary"
			end
			return TRANSPARENT
		end,
	}
	return ui.show(function(): boolean
		return display() == "done"
	end, done, dot)
end

local function context_items(
	name: string,
	status: string,
	working: boolean,
	hidden: boolean,
	dispatch: (kind: string, value: any?) -> ()
): { Node }
	local reviewed = status == "reviewed"
	local toggle = if reviewed then "No revisado" else "Revisado"
	local hide = if hidden then "Mostrar" else "Ocultar"
	return {
		ui.menu_item {
			toggle,
			disabled = working,
			rounded = "$radius.sm",
			on_click = function()
				dispatch("set_reviewed", { workspace = name, reviewed = not reviewed })
			end,
		},
		ui.menu_item {
			hide,
			rounded = "$radius.sm",
			on_click = function()
				dispatch("set_hidden", { workspace = name, hidden = not hidden })
			end,
		},
	}
end

local function reader(model: any): (() -> Snapshot, () -> Snapshot)
	if type(model) == "function" then
		local read = model :: () -> Snapshot
		return read, read
	end
	local is_state = false
	if type(model) == "userdata" then
		local ok, getter = pcall(function()
			return (model :: any).get
		end)
		is_state = ok and type(getter) == "function"
	elseif type(model) == "table" and getmetatable(model) ~= nil and type(model.get) == "function" then
		is_state = true
	end
	if is_state then
		local state = model :: any
		return function(): Snapshot
			return state:get()
		end, function(): Snapshot
			return state:peek()
		end
	end
	local fixed = model :: Snapshot
	local function same(): Snapshot
		return fixed
	end
	return same, same
end

local function workspace_row(item: Item, dispatch: (kind: string, value: any?) -> ()): Node
	local key = status_key(item.status, item.working)
	local click: (() -> ())? = nil
	if not item.working then
		click = function()
			dispatch("open_workspace", item.name)
		end
	end
	local hover: Styles? = nil
	local active: Styles? = nil
	if not item.working then
		hover = if item.active then { bg = "$selection.item" } else { bg = "$hover" }
		active = { bg = "$pressed" }
	end
	return ui.button {
		id = `workspace-{item.name}`,
		w_full = true,
		h = 30,
		px = "$space.4",
		py = 0,
		gap = "$space.4",
		items = "center",
		justify = "start",
		rounded = "$radius.md",
		bg = if item.active then "$selection.item" else TRANSPARENT,
		cursor = if item.working then "default" else "pointer",
		opacity = if item.working then 0.5 elseif item.hidden then 0.55 else 1,
		hover = hover,
		active = active,
		focus = RING,
		description = STATUS_LABEL[key],
		color = function(): string
			return branch_color(key)
		end,
		on_click = click,
		context_menu = function()
			return context_items(item.name, item.status, item.working, item.hidden, dispatch)
		end,
		context_menu_style = MENU_STYLE,
		Icon.view("branch", 14),
		ui.text {
			item.name,
			literal = true,
			text_size = BODY_SIZE,
			color = if key == "done" then "$text.secondary" else "$text.primary",
			truncate = true,
			min_w = 0,
		},
	}
end

local function titlebar_inset(): number
	local area = ui.window.titlebar_area:get()
	return if area then area.x + SPACE_5 else ui.raw(14, "mockup sidebar top left inset")
end

local function icon_button(
	id: string,
	label: string,
	glyph: Node,
	on_click: (() -> ())?,
	description: any?
): Node
	return ui.button {
		id = id,
		w = 24,
		h = 24,
		p = 0,
		gap = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.md",
		bg = TRANSPARENT,
		color = "$text.tertiary",
		cursor = "pointer",
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed", color = "$text.primary" },
		focus = RING,
		label = label,
		tooltip = label,
		description = description,
		on_click = on_click,
		glyph,
	}
end

local function collapsed_titlebar(on_reopen: () -> ()): Node
	return ui.row {
		id = "collapsed-titlebar",
		w_full = true,
		h = 44,
		shrink = 0,
		pl = titlebar_inset,
		pr = "$space.5",
		gap = "$space.5",
		items = "center",
		window_drag = true,
		icon_button(
			"sidebar-reopen",
			"Expandir barra lateral",
			Icon.view("sidebar-simple", 14),
			on_reopen
		),
		ui.div { grow = 1 },
	}
end

local function view(model: any, dispatch: (kind: string, value: any?) -> (), opts: Options?): Node
	local read, peek = reader(model)
	local collapsed = if opts ~= nil then opts.collapsed else nil
	local on_collapse = if opts ~= nil then opts.on_collapse else nil
	local function is_collapsed(): boolean
		return collapsed ~= nil and collapsed:get()
	end
	local motion_ms = if ui.prefers.reduced_motion:get() then 0 else MOTION_FAST

	local items = ui.computed(function(): { Item }
		local m = read()
		local list: { Item } = if m.sidebar then m.sidebar else {}
		return list
	end)

	local function row(item: Item): Node
		return workspace_row(item, dispatch)
	end

	local search_ref = ui.ref()
	local inicio_ref = ui.ref()
	local palette_open = ui.computed(function(): boolean
		local snapshot = read()
		return snapshot ~= nil and snapshot.palette ~= nil
	end)
	local was_open = false
	ui.effect(function()
		local open = palette_open:get()
		if was_open and not open then
			ui.after(0, function()
				if ui.focus_snapshot() ~= nil then
					return
				end
				local target = inicio_ref:peek() or search_ref:peek()
				if target ~= nil then
					target:focus()
				end
			end)
		end
		was_open = open
	end)

	local theme_button = icon_button(
		"theme-btn",
		"Tema",
		ui.row {
			items = "center",
			ui.show(function(): boolean
				return ui.theme.kind() == "light"
			end, Icon.view("sun", 14), Icon.view("moon", 14)),
		},
		function()
			local mode = ui.theme.kind()
			dispatch("set_theme", if mode == "light" then "dark" else "light")
		end,
		function(): string
			return if ui.theme.kind() == "light" then "Tema: GitHub Light" else "Tema: Zeron Dark"
		end
	)

	local top_props: { [any]: any } = {
		w_full = true,
		h = 44,
		pl = titlebar_inset,
		pr = "$space.5",
		gap = "$space.5",
		items = "center",
		shrink = 0,
		window_drag = true,
		theme_button,
		ui.div { grow = 1 },
	}
	if on_collapse ~= nil then
		table.insert(
			top_props,
			icon_button(
				"sidebar-collapse",
				"Contraer barra lateral",
				Icon.view("sidebar-simple", 14),
				on_collapse
			)
		)
	end
	local top = ui.row(top_props)

	local search = ui.row {
		w_full = true,
		shrink = 0,
		px = "$space.4",
		mb = "$space.4",
		ui.button {
			id = "sidebar-search",
			ref = search_ref,
			w_full = true,
			h = "$control.height",
			py = 0,
			pl = "$space.4",
			pr = "$space.3",
			gap = "$space.3",
			items = "center",
			justify = "start",
			shrink = 0,
			rounded = "$radius.md",
			border = 1,
			border_color = "$border",
			bg = "$hover",
			color = "$text.tertiary",
			cursor = "pointer",
			hover = { bg = "$hover", border_color = "$border.strong", color = "$text.secondary" },
			active = { bg = "$pressed", border_color = "$border.strong", color = "$text.secondary" },
			focus = RING,
			tooltip = "Abrir la paleta de comandos",
			on_click = function()
				dispatch("palette_open")
			end,
			Icon.view("search", 14),
			ui.text {
				"Buscar…",
				grow = 1,
				min_w = 0,
				text_size = BODY_SIZE,
				color = "$text.tertiary",
				truncate = true,
			},
		},
	}

	local list = ui.scroll {
		id = "sidebar-list",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		px = "$space.4",
		pb = "$space.5",
		scrollbar = false,
		ui.column {
			w_full = true,
			gap = 0,
			ui.each(items, row, {
				key = function(item: Item): string
					return item.name
				end,
			}),
		},
	}

	local inicio = ui.button {
		id = "inicio",
		ref = inicio_ref,
		grow = 1,
		shrink = 1,
		min_w = 0,
		h = 30,
		py = 0,
		px = "$space.4",
		gap = "$space.3",
		items = "center",
		justify = "start",
		rounded = "$radius.md",
		bg = TRANSPARENT,
		color = "$text.secondary",
		cursor = "pointer",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = RING,
		on_click = function()
			dispatch("go_home")
		end,
		ui.text {
			"Inicio",
			text_size = BODY_SIZE,
			color = "$text.secondary",
		},
		ui.text {
			function(): string
				local m = read()
				if m.home == nil then
					return "0/0"
				end
				return `{m.home.reviewed}/{m.home.total}`
			end,
			font = "$font.mono",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
			tabular = true,
		},
	}

	local settings_button = icon_button(
		"settings-btn",
		"Ajustes",
		Icon.view("gear", 14),
		function()
			dispatch("open_settings")
		end
	)

	local footer = ui.row {
		id = "sidebar-footer",
		w_full = true,
		shrink = 0,
		items = "center",
		gap = "$space.3",
		px = "$space.4",
		pt = "$space.2",
		pb = "$space.3",
		inicio,
		settings_button,
	}

	local reveal = ui.computed(function(): number
		return if is_collapsed() then 0 else 1
	end)

	return ui.column {
		id = "sidebar",
		w = function(): number
			return if is_collapsed() then 0 else SIDEBAR_WIDTH
		end,
		shrink = 0,
		h_full = true,
		gap = 0,
		items = "stretch",
		overflow = "hidden",
		ui.column {
			w = SIDEBAR_WIDTH,
			h_full = true,
			gap = 0,
			items = "stretch",
			shrink = 0,
			invisible = is_collapsed,
			pointer_events = function(): string
				return if is_collapsed() then "none" else "auto"
			end,
			opacity = ui.tween(reveal, { from = 0.6, to = 1, duration = motion_ms, ease = MOTION_EASE }),
			top,
			search,
			list,
			footer,
		},
	}
end

return {
	STATUS_LABEL = STATUS_LABEL,
	RING = RING,
	MENU_STYLE = MENU_STYLE,
	status_key = status_key,
	branch_color = branch_color,
	status_mark = status_mark,
	context_items = context_items,
	collapsed_titlebar = collapsed_titlebar,
	view = view,
}
