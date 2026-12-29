--!strict
-- Apariencia: the mode, then the themes of each appearance as preview cards.
-- Choosing a card puts that theme on its appearance.

require("../../ds/theme")
local Action = require("../../ds/action")
local Button = require("../../ds/button")
local Hover = require("../../ds/hover")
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

type Card = {
	row_id: string,
	kind: "base" | "included" | "custom",
	id: string?,
	name: string,
	base: string,
	tokens: { [string]: string }?,
}

type CardProps = {
	card: Card,
	worn: () -> boolean,
	locked: () -> boolean,
	dispatch: (string, any?) -> (),
}

local ThemeCard = ui.component(function(props: CardProps): Node
	local card = props.card
	local confirming = ui.use_state(false)
	local hovered = ui.use_state(false)
	local focused = ui.use_state(false)
	local function focus_on()
		focused:set(true)
	end
	local function focus_off()
		focused:set(false)
	end

	local function choose()
		if not props.locked() and not props.worn() then
			props.dispatch("theme_assign", { base = card.base, id = card.id })
		end
	end
	local function duplicate()
		if card.kind == "base" then
			props.dispatch("theme_create", { source = "base", base = card.base })
		elseif card.kind == "included" then
			props.dispatch("theme_create", { source = "included", id = card.id })
		else
			props.dispatch("theme_create", { source = "custom", id = card.id })
		end
	end

	local function icon_action(kind: string, label: string, icon: Icon.Name, run: () -> ()): Node
		return IconAction {
			id = `settings-theme-{kind}-{card.row_id}`,
			label = `{label} {card.name}`,
			tooltip = label,
			size = 22,
			icon = Icon.view(icon, 13),
			disabled = props.locked,
			on_focus = focus_on,
			on_blur = focus_off,
			on_click = run,
		}
	end

	-- Where focus returns when the delete question is cancelled.
	local delete_ref = ui.ref()
	local reveal = ui.computed(function(): boolean
		return hovered:get() or focused:get()
	end)
	local actions_ref = ui.ref()
	local fade = Hover.motion(actions_ref, { opacity = { 0, 1 } })
	local revealed = false
	ui.effect(function()
		local on = reveal:get()
		if on ~= revealed then
			revealed = on
			fade(on)
		end
	end)
	local function pill_opacity(): number
		return if reveal:get() then 1 else 0
	end

	local function actions(): Node
		local items: { Node } = { icon_action("duplicate", "Duplicar", "copy", duplicate) }
		if card.kind == "custom" then
			table.insert(items, 1, icon_action("edit", "Editar", "pencil-simple", function()
				props.dispatch("theme_edit", card.id)
			end))
			table.insert(items, ui.row {
				ref = delete_ref,
				icon_action("delete", "Eliminar", "trash", function()
					confirming:set(true)
				end),
			})
		end
		return ui.row {
			role = "toolbar",
			label = `Acciones de {card.name}`,
			focus_group = "horizontal",
			ref = actions_ref,
			absolute = true,
			top = 10,
			right = 10,
			p = 2,
			gap = 0,
			items = "center",
			rounded = "$radius.md",
			border = 1,
			border_color = "$border",
			bg = "$surface.overlay",
			opacity = pill_opacity,
			table.unpack(items),
		}
	end

	-- The name chooses the theme as the preview does. It adds no Tab stop:
	-- the preview is the radio.
	local function caption(): Node
		return ui.row {
			id = `settings-theme-name-{card.row_id}`,
			w_full = true,
			h = 24,
			shrink = 0,
			px = 4,
			gap = "$space.2",
			items = "center",
			cursor = "pointer",
			focusable = false,
			on_click = choose,
			Layout.label(card.name),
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
		}
	end

	local function confirmation(): Node
		return ui.row {
			role = "toolbar",
			label = `Acciones de {card.name}`,
			focus_group = "horizontal",
			w_full = true,
			h = 24,
			shrink = 0,
			px = 4,
			gap = "$space.1",
			items = "center",
			justify = "end",
			-- Focus goes to «Cancelar» as the question appears, which also
			-- scrolls it into view: zgx scrolls to a control it focuses on a
			-- press, and a press that moved its button is no click.
			on_mount = function(el: any)
				el:focus()
			end,
			Action {
				id = `settings-theme-cancel-delete-{card.row_id}`,
				text = "Cancelar",
				tone = "inline",
				on_click = function()
					confirming:set(false)
					local trigger = delete_ref:get()
					if trigger ~= nil then
						trigger:focus()
					end
				end,
			},
			Action {
				id = `settings-theme-confirm-{card.row_id}`,
				text = "Eliminar",
				tone = "inline",
				color = "$danger",
				on_click = function()
					confirming:set(false)
					if card.id ~= nil then
						props.dispatch("theme_delete", card.id)
					end
				end,
			},
		}
	end

	return ui.column {
		id = `settings-theme-row-{card.row_id}`,
		relative = true,
		w_full = true,
		gap = "$space.2",
		items = "stretch",
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		ui.column {
			w_full = true,
			p = 2,
			border = 2,
			rounded = 11,
			border_color = function(): string
				return if props.worn() then "$accent" else "transparent"
			end,
			items = "stretch",
			Button {
				id = `settings-theme-use-{card.row_id}`,
				role = "radio",
				label = card.name,
				checked = props.worn,
				disabled = props.locked,
				w_full = true,
				h = 84,
				p = 0,
				gap = 0,
				rounded = "$radius.lg",
				overflow = "hidden",
				border = 1,
				border_color = "$border",
				hover = { border_color = "$border.strong" },
				bg = "transparent",
				cursor = "pointer",
				focus = Layout.FOCUS,
				on_click = choose,
				Thumb { base = card.base, tokens = card.tokens },
			},
			actions(),
		},
		ui.show(function(): boolean
			return confirming:get()
		end, confirmation, caption),
	}
end)

local function theme_group(title: string, base: string, props: Props): Node
	local cards = ui.computed(function(): { Card }
		local themes: { [string]: { [string]: Model.CustomTheme } } = { included = {}, custom = {} }
		for _, theme in Model.included(props.read) do
			themes.included[theme.id] = theme
		end
		for _, theme in Model.custom(props.read) do
			themes.custom[theme.id] = theme
		end
		local out: { Card } = {}
		for _, offered in Model.offered(props.read, base) do
			if offered.kind == "base" then
				local card: Card = {
					row_id = `base-{base}`,
					kind = "base",
					name = Model.base_name(base),
					base = base,
				}
				table.insert(out, card)
				continue
			end
			local listed = themes[offered.kind]
			local theme = if listed ~= nil and offered.id ~= nil then listed[offered.id] else nil
			if theme ~= nil then
				local card: Card = {
					row_id = theme.id,
					kind = offered.kind,
					id = theme.id,
					name = theme.name,
					base = theme.base,
					tokens = theme.tokens,
				}
				table.insert(out, card)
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
			grid = true,
			cols = "repeat(auto-fill, minmax(132, 1fr))",
			gap_x = "$space.2",
			gap_y = "$space.4",
			mx = -4,
			items = "stretch",
			ui.each(cards, function(card: Card): Node
				return ThemeCard {
					card = card,
					worn = function(): boolean
						return worn_id() == card.id
					end,
					locked = locked,
					dispatch = props.dispatch,
				}
			end, {
				key = function(card: Card): string
					return card.row_id
				end,
				display = "contents",
			}),
		},
		Action {
			id = `settings-theme-new-{base}`,
			text = "Nuevo tema",
			tone = "ghost",
			disabled = locked,
			on_click = function()
				props.dispatch("theme_create", { source = "base", base = base })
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
