--!strict
-- Apariencia: the mode, then the themes of each appearance. Choosing a row
-- puts that theme on its appearance.

require("../../ds/theme")
local Action = require("../../ds/action")
local Button = require("../../ds/button")
local Icon = require("../../ds/icon")
local IconAction = require("../../ds/icon_action")
local Segmented = require("../../ds/segmented")
local Layout = require("./layout")
local Model = require("./model")
local Thumb = require("./thumb")

export type Props = {
	read: () -> any,
	dispatch: (string, any?) -> (),
}

type RowProps = {
	row_id: string,
	base: string,
	theme: Model.CustomTheme?,
	worn: () -> boolean,
	locked: () -> boolean,
	dispatch: (string, any?) -> (),
}

local ACTIONS_W = 88
local INCLUDED = "included"

local ThemeRow = ui.component(function(props: RowProps): Node
	local confirming = ui.use_state(false)
	local theme = props.theme
	local name = if theme then theme.name else Model.included_name(props.base)

	local function choose()
		if not props.worn() then
			props.dispatch("theme_assign", { base = props.base, id = if theme then theme.id else nil })
		end
	end
	local function duplicate()
		props.dispatch(
			"theme_create",
			if theme then { source = "custom", id = theme.id } else { source = INCLUDED, base = props.base }
		)
	end

	-- A radio group's arrows choose whatever they reach. A group of their own
	-- keeps them off these buttons.
	local function toolbar(w: number?, children: { Node }): Node
		return ui.row {
			role = "toolbar",
			label = `Acciones de {name}`,
			focus_group = "horizontal",
			w = w,
			shrink = 0,
			gap = "$space.1",
			items = "center",
			justify = "end",
			table.unpack(children),
		}
	end
	local function icon_action(kind: string, label: string, icon: Icon.Name, run: () -> ()): Node
		return IconAction {
			id = `settings-theme-{kind}-{props.row_id}`,
			label = `{label} {name}`,
			tooltip = label,
			size = 28,
			icon = Icon.view(icon, 14),
			disabled = props.locked,
			on_click = run,
		}
	end
	local function actions(): Node
		local items: { Node } = { icon_action("duplicate", "Duplicar", "copy", duplicate) }
		local custom = theme
		if custom then
			table.insert(items, 1, icon_action("edit", "Editar", "pencil-simple", function()
				props.dispatch("theme_edit", custom.id)
			end))
			table.insert(items, icon_action("delete", "Eliminar", "trash", function()
				confirming:set(true)
			end))
		end
		return toolbar(ACTIONS_W, items)
	end
	local function confirmation(): Node
		return toolbar(nil, {
			Action {
				id = `settings-theme-cancel-delete-{props.row_id}`,
				text = "Cancelar",
				tone = "inline",
				on_click = function()
					confirming:set(false)
				end,
			},
			Action {
				id = `settings-theme-confirm-{props.row_id}`,
				text = "Eliminar",
				tone = "inline",
				color = "$danger",
				on_click = function()
					confirming:set(false)
					props.dispatch("theme_delete", (theme :: Model.CustomTheme).id)
				end,
			},
		})
	end

	return ui.row {
		id = `settings-theme-row-{props.row_id}`,
		w_full = true,
		h = Layout.ROW_H,
		relative = true,
		items = "center",
		pr = "$space.4",
		gap = "$space.2",
		Button {
			id = `settings-theme-use-{props.row_id}`,
			role = "radio",
			label = name,
			checked = props.worn,
			grow = 1,
			shrink = 1,
			min_w = 0,
			h_full = true,
			px = "$space.5",
			py = 0,
			gap = "$space.5",
			items = "center",
			justify = "start",
			rounded = 0,
			bg = "transparent",
			color = "$text.primary",
			cursor = "pointer",
			hover = { bg = "$hover" },
			active = { bg = "$pressed" },
			focus = Layout.FOCUS,
			on_click = choose,
			Thumb { base = props.base, tokens = if theme then theme.tokens else nil },
			Layout.label(name),
			ui.row {
				w = 16,
				h = 16,
				shrink = 0,
				items = "center",
				justify = "center",
				opacity = function(): number
					return if props.worn() then 1 else 0
				end,
				Icon.view("check", 14, "$reviu.accent.ink"),
			},
		},
		ui.show(function(): boolean
			return confirming:get()
		end, confirmation, actions),
	}
end)

local function theme_group(title: string, base: string, props: Props): Node
	local custom = ui.computed(function(): { Model.CustomTheme }
		local out = {}
		for _, theme in Model.custom(props.read) do
			if theme.base == base then
				table.insert(out, theme)
			end
		end
		return out
	end)
	local function locked(): boolean
		return Model.themes(props.read).can_edit ~= true
	end
	local function worn_id(): string?
		local themes = Model.themes(props.read)
		return if base == "dark" then themes.dark else themes.light
	end
	return Layout.section(
		title,
		ui.column {
			id = `settings-themes-{base}`,
			role = "radiogroup",
			label = title,
			w_full = true,
			items = "stretch",
			Layout.card {
				ThemeRow {
					row_id = `{INCLUDED}-{base}`,
					base = base,
					worn = function(): boolean
						return worn_id() == nil
					end,
					locked = locked,
					dispatch = props.dispatch,
				},
				ui.each(custom, function(theme: Model.CustomTheme): Node
					return ui.column {
						w_full = true,
						gap = 0,
						items = "stretch",
						Layout.rule(),
						ThemeRow {
							row_id = theme.id,
							base = base,
							theme = theme,
							worn = function(): boolean
								return worn_id() == theme.id
							end,
							locked = locked,
							dispatch = props.dispatch,
						},
					}
				end, {
					key = function(theme: Model.CustomTheme): string
						return theme.id
					end,
					w_full = true,
					gap = 0,
				}),
			},
		},
		Action {
			id = `settings-theme-new-{base}`,
			text = "Nuevo tema",
			tone = "ghost",
			disabled = locked,
			on_click = function()
				props.dispatch("theme_create", { source = INCLUDED, base = base })
			end,
		}
	)
end

return {
	Appearance = ui.component(function(props: Props): Node
		local function strip_test_indent(): boolean
			local code = Model.snapshot(props.read).code
			return type(code) == "table" and code.strip_test_indent == true
		end
		return ui.column {
			id = "settings-appearance",
			w_full = true,
			gap = "$space.7",
			items = "stretch",
			Layout.rows {
				Layout.row("Modo", Segmented.view {
					id = "settings-theme",
					label = "Modo",
					value = function(): string
						return Model.snapshot(props.read).theme_choice or "system"
					end,
					options = {
						{ label = "Sistema", value = "system" },
						{ label = "Oscuro", value = "dark" },
						{ label = "Claro", value = "light" },
					},
					on_change = function(value: string)
						props.dispatch("set_theme", value)
					end,
				}),
			},
			Layout.section("Código", Layout.rows {
				Layout.switch_row {
					id = "settings-strip-test-indent",
					label = "Quitar la sangría de los tests",
					description = "Cada test abierto empieza en el margen, aunque esté dentro de un describe.",
					on = strip_test_indent,
					on_toggle = function()
						props.dispatch("set_strip_test_indent", not strip_test_indent())
					end,
				},
			}),
			theme_group("Temas oscuros", "dark", props),
			theme_group("Temas claros", "light", props),
		}
	end),
}
