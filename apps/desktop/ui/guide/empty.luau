--!strict
-- A workspace without a guide: the guide page itself, tilted away and fading
-- into the panel, above the title and the action. Generation is not built, so
-- the action stays disabled and its tooltip says so.

local Metrics = require("../ds/metrics")
local Button = require("../ds/button")
local Tooltip = require("../ds/tooltip")

type Section = { title: string, answers: string }

local SECTIONS: { Section } = {
	{ title = "Intención", answers = "Qué pedía la tarea" },
	{ title = "Enfoque", answers = "Cómo se resolvió" },
	{ title = "Decisiones", answers = "Qué se eligió y qué se descartó" },
	{ title = "Patrones seguidos", answers = "Qué código existente se tomó como base" },
	{ title = "Dudas", answers = "Dónde mirar con más cuidado" },
	{ title = "Eliminaciones e impacto", answers = "Qué se quitó y quién lo usaba" },
	{ title = "Agrupación de cambios", answers = "Qué archivos leer juntos" },
}
local LIT = 3

local ART_W = 680
local ART_H = 300
local SHEET_W = 560
local ROW_H = 66
local SHEET_PAD = 10
local SHEET_H = ROW_H * #SECTIONS + SHEET_PAD * 2
-- The sheet turns about the lit row, which keeps that row in the middle.
local LIT_Y = SHEET_PAD + ROW_H * (LIT - 0.5)
local LIT_X = 0.4

local UNAVAILABLE = "Generar guía no está disponible"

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

local function generate_action(): Node
	local button = Button {
		id = "guide-generate",
		h = 32,
		px = 14,
		py = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		border = 1,
		border_color = "$border.strong",
		bg = "$surface.raised",
		color = "$text.secondary",
		cursor = "default",
		disabled = true,
		pointer_events = "none",
		label = "Generar guía",
		description = UNAVAILABLE,
		ui.text {
			"Generar guía",
			text_size = "$font.size.md",
			weight = "$font.weight.medium",
			color = "$text.secondary",
		},
	}
	-- A disabled node takes the pointer and hovers nothing, its parents included:
	-- the button lets the pointer through to a wrapper that holds the tip.
	return ui.row {
		shrink = 0,
		tooltip = Tooltip.view(UNAVAILABLE),
		tooltip_delay = Tooltip.delay,
		button,
	}
end

local function view(): Node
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
			pb = Metrics.page,
			art(),
			ui.text {
				id = "guide-title",
				"Esta tarea no tiene guía",
				heading = 2,
				mt = Metrics.section,
				mb = "$space.7",
				text_size = "$font.size.xl",
				line_height = "$font.line.xl",
				weight = "$font.weight.semibold",
				letter_spacing = -0.15,
				color = "$text.primary",
			},
			generate_action(),
		},
	}
end

return {
	view = view,
}
