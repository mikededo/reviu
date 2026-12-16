--!strict
-- Settings modal (⌘,): theme, diff layout, compact controls and file visibility.
-- UI-local: opening and closing lives in app.luau; every control forwards a
-- real core action through dispatch.

require("../ds/theme")
local Button = require("../ds/button")

local Icon = require("../ds/icon")
local Sidebar = require("./sidebar")

export type Dispatch = (kind: string, value: any?) -> ()

export type Model = {
	theme_choice: string?,
	code: {
		layout: string?,
		compact_headers: boolean?,
		hidden_files: number?,
	}?,
	hide_generated: boolean?,
	hide_lockfiles: boolean?,
	hide_empty: boolean?,
}

local PANEL_W = 520
local PANEL_RADIUS = ui.raw(12, "settings panel radius matches the command palette")
local ROW_H = 36
local SWITCH_W = 32
local SWITCH_H = 18
local SWITCH_KNOB = 14
local SWITCH_INSET = 2
local SWITCH_TRAVEL = SWITCH_W - SWITCH_KNOB - SWITCH_INSET * 2

local MOTION_FAST = (ui.theme.get("motion.duration.fast") :: number?) or 120
local MOTION_EASE = (ui.theme.get("motion.ease.standard") :: string?) or "out(3)"

local TRANSPARENT = "transparent"

local function reader(model: any): () -> any
	if type(model) == "function" then
		return model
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
		return function(): any
			return state:get()
		end
	end
	local fixed = model
	return function(): any
		return fixed
	end
end

local function snapshot_of(read: () -> any): any
	local snapshot = read()
	if type(snapshot) == "table" then
		return snapshot
	end
	return {}
end

local function theme_choice(read: () -> any): string
	local snapshot = snapshot_of(read)
	if type(snapshot.theme_choice) == "string" then
		return snapshot.theme_choice
	end
	return "system"
end

local function code_field(read: () -> any, key: string, fallback: any): any
	local snapshot = snapshot_of(read)
	local code = snapshot.code
	if type(code) == "table" and code[key] ~= nil then
		return code[key]
	end
	return fallback
end

local function flag(read: () -> any, key: string): boolean
	local snapshot = snapshot_of(read)
	local value = snapshot[key]
	return type(value) == "boolean" and value
end

local function hidden_files(read: () -> any): number
	local value = code_field(read, "hidden_files", 0)
	if type(value) == "number" and value > 0 then
		return math.floor(value)
	end
	return 0
end

local function section_label(label: string): Node
	return ui.text {
		label,
		literal = true,
		px = "$space.4",
		mb = "$space.2",
		text_size = "$font.size.xs",
		weight = "$font.weight.semibold",
		letter_spacing = 0.6,
		color = "$text.tertiary",
	}
end

local function choice_row(label: string, control: Node): Node
	return ui.row {
		w_full = true,
		min_h = ROW_H,
		px = "$space.4",
		py = "$space.2",
		items = "center",
		justify = "between",
		gap = "$space.4",
		ui.text {
			label,
			text_size = "$font.size.md",
			color = "$text.primary",
			shrink = 0,
		},
		control,
	}
end

local function theme_control(read: () -> any, dispatch: Dispatch): Node
	return ui.segmented {
		id = "settings-theme",
		label = "Tema",
		value = function(): string
			return theme_choice(read)
		end,
		options = {
			{ label = "Sistema", value = "system" },
			{ label = "Oscuro", value = "dark" },
			{ label = "Claro", value = "light" },
		},
		on_change = function(value: any)
			if type(value) == "string" then
				dispatch("set_theme", value)
			end
		end,
	}
end

local function layout_control(read: () -> any, dispatch: Dispatch): Node
	return ui.segmented {
		id = "settings-layout",
		label = "Vista",
		value = function(): string
			local value = code_field(read, "layout", "unified")
			return if value == "split" then "split" else "unified"
		end,
		options = {
			{ label = "Unificado", value = "unified" },
			{ label = "Dividido", value = "split" },
		},
		on_change = function(value: any)
			if type(value) == "string" then
				dispatch("set_layout", value)
			end
		end,
	}
end

type SwitchProps = {
	id: string,
	label: string,
	on: () -> boolean,
	on_toggle: () -> (),
}

local function switch_row(props: SwitchProps): Node
	local on_state = ui.computed(function(): boolean
		return props.on()
	end)
	local function track_bg(): string
		return if on_state:get() then "$accent" else "$surface.sunken"
	end
	local function knob_x(): number
		return if on_state:get() then SWITCH_TRAVEL else 0
	end
	local track_ref = ui.ref()
	local knob_ref = ui.ref()
	local track_animation: any = nil
	local knob_animation: any = nil
	local shown = on_state:get()
	local function stop_track()
		if track_animation ~= nil then
			anime.utils.cleanInlineStyles(track_animation)
			track_animation:cancel()
			track_animation = nil
		end
	end
	local function stop_knob()
		if knob_animation ~= nil then
			anime.utils.cleanInlineStyles(knob_animation)
			knob_animation:cancel()
			knob_animation = nil
		end
	end
	ui.effect(function()
		local reduced = ui.prefers.reduced_motion:get()
		local on = on_state:get()
		if reduced then
			stop_track()
			stop_knob()
			shown = on
			return
		end
		if on == shown then
			return
		end
		local before = shown
		shown = on
		local track = track_ref:get()
		local knob = knob_ref:get()
		if track == nil or knob == nil then
			return
		end
		stop_track()
		stop_knob()
		local from_color = ui.theme.get(if before then "accent" else "surface.sunken") :: string
		local to_color = ui.theme.get(if on then "accent" else "surface.sunken") :: string
		local track_clip: any
		track_clip = anime.animate(track, {
			backgroundColor = {
				from = from_color,
				to = to_color,
				duration = MOTION_FAST,
				ease = MOTION_EASE,
			},
			onComplete = function()
				if track_animation == track_clip then
					anime.utils.cleanInlineStyles(track_clip)
					track_animation = nil
				end
			end,
		})
		track_animation = track_clip
		local knob_clip: any
		knob_clip = anime.animate(knob, {
			x = {
				from = if before then SWITCH_TRAVEL else 0,
				to = if on then SWITCH_TRAVEL else 0,
				duration = MOTION_FAST,
				ease = MOTION_EASE,
			},
			onComplete = function()
				if knob_animation == knob_clip then
					anime.utils.cleanInlineStyles(knob_clip)
					knob_animation = nil
				end
			end,
		})
		knob_animation = knob_clip
	end)
	ui.on_cleanup(function()
		if track_animation ~= nil then
			track_animation:cancel()
			track_animation = nil
		end
		if knob_animation ~= nil then
			knob_animation:cancel()
			knob_animation = nil
		end
	end)
	return Button {
		id = props.id,
		role = "switch",
		label = props.label,
		checked = on_state,
		w_full = true,
		min_h = ROW_H,
		px = "$space.4",
		py = 0,
		gap = "$space.4",
		items = "center",
		justify = "between",
		rounded = "$radius.md",
		bg = TRANSPARENT,
		color = "$text.primary",
		cursor = "pointer",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = Sidebar.RING,
		on_click = function()
			props.on_toggle()
		end,
		ui.text {
			props.label,
			literal = true,
			grow = 1,
			shrink = 1,
			min_w = 0,
			truncate = true,
			text_size = "$font.size.md",
			color = "$text.primary",
		},
		ui.row {
			ref = track_ref,
			w = SWITCH_W,
			h = SWITCH_H,
			shrink = 0,
			relative = true,
			rounded = "$radius.full",
			border = 1,
			border_color = function(): string
				return if on_state:get() then "$accent" else "$border.strong"
			end,
			bg = track_bg,
			ui.div {
				ref = knob_ref,
				absolute = true,
				top = SWITCH_INSET,
				left = SWITCH_INSET,
				w = SWITCH_KNOB,
				h = SWITCH_KNOB,
				rounded = "$radius.full",
				bg = function(): string
					return if on_state:get() then "$reviu.accent.on" else "$text.secondary"
				end,
				x = knob_x,
			},
		},
	}
end

type BodyProps = {
	read: () -> any,
	dispatch: Dispatch,
	close: () -> (),
}

local SettingsBody = ui.component(function(props: BodyProps): Node
	local read = props.read
	local dispatch = props.dispatch
	local panel_ref = ui.ref()
	local entrance: any = nil
	local entered = false
	local function stop_entrance()
		if entrance ~= nil then
			anime.utils.cleanInlineStyles(entrance)
			entrance:cancel()
			entrance = nil
		end
	end
	ui.effect(function()
		local reduced = ui.prefers.reduced_motion:get()
		if reduced then
			stop_entrance()
			entered = true
			return
		end
		if entered then
			return
		end
		local el = panel_ref:get()
		if el == nil then
			return
		end
		entered = true
		local clip: any
		clip = anime.animate(el, {
			y = { from = 6, to = 0, duration = MOTION_FAST, ease = MOTION_EASE },
			opacity = { from = 0.7, to = 1, duration = MOTION_FAST, ease = MOTION_EASE },
			onComplete = function()
				if entrance == clip then
					anime.utils.cleanInlineStyles(clip)
					entrance = nil
				end
			end,
		})
		entrance = clip
	end)
	ui.on_cleanup(function()
		if entrance ~= nil then
			entrance:cancel()
			entrance = nil
		end
	end)

	local header = ui.row {
		w_full = true,
		shrink = 0,
		px = "$space.6",
		pt = ui.raw(12, "settings header top inset"),
		pb = "$space.2",
		items = "center",
		gap = "$space.3",
		color = "$text.tertiary",
		Icon.view("gear", 16),
		ui.text {
			"Ajustes",
			heading = 2,
			text_size = "$font.size.xl",
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
		ui.div { grow = 1, min_w = "$space.4" },
		Button {
			id = "settings-close",
			w = 24,
			h = 24,
			p = 0,
			gap = 0,
			shrink = 0,
			items = "center",
			justify = "center",
			bg = TRANSPARENT,
			color = "$text.tertiary",
			cursor = "pointer",
			hover = { bg = "$hover", color = "$text.primary" },
			active = { bg = "$pressed", color = "$text.primary" },
			focus = Sidebar.RING,
			label = "Cerrar ajustes",
			tooltip = "Cerrar",
			on_click = function()
				props.close()
			end,
			Icon.view("x", 14),
		},
	}

	local appearance = ui.column {
		w_full = true,
		gap = 0,
		items = "stretch",
		section_label("APARIENCIA"),
		choice_row("Tema", theme_control(read, dispatch)),
	}

	local code = ui.column {
		w_full = true,
		gap = 0,
		items = "stretch",
		section_label("CÓDIGO"),
		choice_row("Vista", layout_control(read, dispatch)),
		switch_row {
			id = "settings-compact-headers",
			label = "Controles compactos",
			on = function(): boolean
				return code_field(read, "compact_headers", false) == true
			end,
			on_toggle = function()
				dispatch("set_compact_headers", code_field(read, "compact_headers", false) ~= true)
			end,
		},
	}

	local visibility = ui.column {
		w_full = true,
		gap = 0,
		items = "stretch",
		section_label("VISIBILIDAD"),
		switch_row {
			id = "settings-hide-generated",
			label = "Archivos generados y compilación",
			on = function(): boolean
				return flag(read, "hide_generated")
			end,
			on_toggle = function()
				dispatch("set_hide_generated", not flag(read, "hide_generated"))
			end,
		},
		switch_row {
			id = "settings-hide-lockfiles",
			label = "Lockfiles de dependencias",
			on = function(): boolean
				return flag(read, "hide_lockfiles")
			end,
			on_toggle = function()
				dispatch("set_hide_lockfiles", not flag(read, "hide_lockfiles"))
			end,
		},
		switch_row {
			id = "settings-hide-empty",
			label = "Workspaces sin cambios",
			on = function(): boolean
				return flag(read, "hide_empty")
			end,
			on_toggle = function()
				dispatch("set_hide_empty", not flag(read, "hide_empty"))
			end,
		},
		ui.row {
			id = "settings-hidden-files",
			w_full = true,
			h = 26,
			px = "$space.4",
			items = "center",
			gap = "$space.3",
			color = "$text.tertiary",
			Icon.view("eye", 12),
			ui.text {
				function(): string
					local hidden = hidden_files(read)
					local unit = if hidden == 1 then "archivo oculto" else "archivos ocultos"
					return `{hidden} {unit}`
				end,
				text_size = "$font.size.sm",
				color = "$text.tertiary",
				tabular = true,
			},
		},
	}

	local body = ui.column {
		w_full = true,
		gap = "$space.4",
		items = "stretch",
		px = "$space.4",
		pb = "$space.4",
		appearance,
		code,
		visibility,
	}

	return ui.column {
		id = "settings-panel",
		ref = panel_ref,
		w_full = true,
		gap = 0,
		items = "stretch",
		y = 0,
		opacity = 1,
		header,
		body,
	}
end)

local function view(
	model: any,
	dispatch: Dispatch,
	open: State<boolean>,
	close: () -> ()
): Node
	local read = reader(model)
	local function on_key(e: KeyEvent): boolean
		if
			e.cmd
			and not e.shift
			and not e.alt
			and string.lower(e.key) == "k"
		then
			if not e["repeat"] then
				dispatch("palette_open")
			end
			return true
		end
		return false
	end
	return ui.modal {
		id = "settings-modal",
		label = "Ajustes",
		open = function(): boolean
			return open:get()
		end,
		on_close = close,
		placement = { x = "center", y = "center" },
		w = PANEL_W,
		p = 0,
		gap = 0,
		bg = "$surface.overlay",
		rounded = PANEL_RADIUS,
		border = 1,
		border_color = "$border.strong",
		shadow = "$shadow.lg",
		overflow = "hidden",
		color = "$text.primary",
		font = "$font.sans",
		text_size = "$font.size.md",
		on_key = on_key,
		build = function(): Node
			return SettingsBody { read = read, dispatch = dispatch, close = close }
		end,
	}
end

return {
	view = view,
}
