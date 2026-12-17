--!strict
-- A workspace without a guide: the guide page itself, tilted away and fading
-- into the panel, above the title and the request action.

local Pill = require("../ds/pill")
local RequestStatus = require("./request_status")
require("../ds/theme")

type Dispatch = (string, any?) -> ()

export type Props = {
	read: () -> any,
	dispatch: Dispatch,
}

type Section = { title: string, answers: string }

local SECTIONS: { Section } = {
	{ title = "Todo el cambio", answers = "Qué mejora y para quién" },
	{ title = "Antes y ahora", answers = "Qué cambia al usarlo" },
	{ title = "El código", answers = "Las líneas que lo hacen" },
	{ title = "Decisiones", answers = "Qué se eligió y por qué" },
	{ title = "Preguntas", answers = "Lo que el agente no sabe" },
	{ title = "Pruebas", answers = "Qué queda comprobado" },
	{ title = "Otros archivos", answers = "Lo que no necesita explicación" },
}
local LIT = 3

local ART_W = 680
local ART_H = 300
local SHEET_W = 560
local ROW_H = 66
local SHEET_PAD = 10
local SHEET_H = ROW_H * #SECTIONS + SHEET_PAD * 2
local LIT_Y = SHEET_PAD + ROW_H * (LIT - 0.5)
local LIT_X = 0.4

local function section_row(section: Section, index: number): Node
	local lit = index == LIT
	return ui.row {
		w_full = true,
		h = ROW_H,
		shrink = 0,
		items = "center",
		gap = "$space.5",
		px = "$space.8",
		bg = if lit then "$hover" else nil,
		opacity = if lit then 1 else 0.5,
		ui.text {
			tostring(index),
			w = "$space.7",
			shrink = 0,
			text_size = "$font.size.md",
			line_height = 24,
			mb = "$space.7",
			color = "$text.tertiary",
		},
		ui.column {
			gap = 0,
			ui.text {
				section.title,
				literal = true,
				text_size = ui.raw(17, "the tilt shrinks the sheet's titles to about body size"),
				line_height = 24,
				weight = "$font.weight.semibold",
				color = if lit then "$text.primary" else "$text.tertiary",
			},
			ui.text {
				section.answers,
				literal = true,
				text_size = "$font.size.lg",
				line_height = 20,
				color = if lit then "$text.secondary" else "$text.tertiary",
			},
		},
	}
end

local function art(): Node
	local rows: { Node } = {}
	for index, section in SECTIONS do
		table.insert(rows, section_row(section, index))
	end
	return ui.div {
		id = "guide-art",
		relative = true,
		w = ART_W,
		max_w = "100%",
		h = ART_H,
		shrink = 0,
		overflow = "hidden",
		fade_sides = { 120, 260, 130, 200 },
		pointer_events = "none",
		selectable = false,
		aria_hidden = true,
		ui.column {
			absolute = true,
			left = "50%",
			ml = -SHEET_W * LIT_X,
			top = ART_H / 2 - LIT_Y,
			w = SHEET_W,
			h = SHEET_H,
			py = SHEET_PAD,
			gap = 0,
			origin = { LIT_X, LIT_Y / SHEET_H },
			perspective = 1100,
			rotate = -30,
			rotate_x = 48,
			rotate_y = 22,
			border = 1,
			border_color = "$border.strong",
			rounded = "$radius.xl",
			bg = "$surface.raised",
			shadow = "$shadow.md",
			table.unpack(rows),
		},
	}
end

local function view(props: Props): Node
	return ui.scroll {
		id = "guide-scroll",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		scrollbar = false,
		ui.column {
			id = "guide-empty",
			w_full = true,
			min_h = "100%",
			items = "center",
			justify = "center",
			gap = 0,
			px = "$reviu.size.contentInset",
			pt = "$space.6",
			pb = "$reviu.space.10",
			art(),
			ui.text {
				id = "guide-title",
				"Esta tarea no tiene guía",
				heading = 2,
				mt = "$reviu.space.9",
				mb = "$space.7",
				text_size = "$font.size.xl",
				line_height = "$font.line.xl",
				weight = "$font.weight.semibold",
				letter_spacing = -0.15,
				color = "$text.primary",
			},
			ui.row {
				min_h = ui.raw(32, "guide request action height"),
				max_w = 520,
				items = "center",
				justify = "center",
				ui.switch(function(): string
					return if RequestStatus.read(props.read) == nil then "generate" else "request"
				end, {
					generate = function(): Node
						return Pill {
							id = "guide-generate",
							text = "Generar guía",
							on_click = function()
								RequestStatus.send(props.read, props.dispatch)
							end,
						}
					end,
					request = function(): Node
						return RequestStatus.view(props.read, props.dispatch)
					end,
				}),
			},
		},
	}
end

return {
	view = view,
}
