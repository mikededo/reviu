--!strict
-- Guide tab: full-width empty state from the mockup. Generation is not built,
-- so the action stays disabled and says so instead of starting a job.

local Metrics = require("../ds/metrics")
local Button = require("../ds/button")
local Empty = require("../ds/empty")

local SECTIONS: { string } = {
	"Intención",
	"Enfoque",
	"Decisiones",
	"Patrones seguidos",
	"Dudas / revisar primero",
	"Eliminaciones e impacto",
	"Agrupación de cambios",
}

local function include_list(): Node
	local items: { Node } = {}
	for index, label in SECTIONS do
		table.insert(
			items,
			ui.row {
				gap = "$space.4",
				items = "start",
				ui.text {
					tostring(index),
					font = "$font.mono",
					weight = "$font.weight.light",
					text_size = "$font.size.xs",
					line_height = 20,
					color = "$text.disabled",
					shrink = 0,
				},
				ui.text {
					label,
					literal = true,
					text_size = Metrics.body,
					line_height = 19.2,
					color = "$text.secondary",
				},
			}
		)
	end
	return ui.column {
		id = "guide-out",
		items = "start",
		gap = 0,
		mt = Metrics.section,
		ui.text {
			"INCLUYE",
			literal = true,
			mb = "$space.4",
			text_size = "$font.size.xs",
			weight = "$font.weight.semibold",
			letter_spacing = 0.6,
			color = "$text.tertiary",
		},
		ui.column {
			id = "guide-include-list",
			items = "start",
			gap = "$space.1",
			table.unpack(items),
		},
	}
end

local function generate_action(): Node
	return ui.row {
		id = "guide-cta",
		items = "center",
		gap = "$space.5",
		mt = "$space.6",
		Button {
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
			color = "$text.tertiary",
			cursor = "default",
			disabled = true,
			label = "Generar guía",
			tooltip = "Generar guía no está disponible",
			description = "Generar guía no está disponible",
			ui.text {
				"Generar guía",
				text_size = "$font.size.md",
				weight = "$font.weight.medium",
				color = "$text.tertiary",
			},
		},
		ui.text {
			id = "guide-unavailable",
			"No disponible",
			literal = true,
			text_size = "$font.size.sm",
			color = "$text.tertiary",
		},
	}
end

local function view(files_label: () -> string, counts: Node): Node
	return ui.column {
		id = "guide",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "stretch",
		gap = 0,
		bg = "$surface.base",
		ui.row {
			id = "guide-strip",
			w_full = true,
			h = Metrics.bar,
			shrink = 0,
			items = "center",
			pl = "$reviu.size.contentInset",
			pr = "$space.5",
			gap = "$space.4",
			border_sides = { 0, 0, 1, 0 },
			border_color = "$border",
			ui.text {
				"Sin guía",
				literal = true,
				text_size = Metrics.body,
				color = "$text.secondary",
			},
		},
		ui.scroll {
			id = "guide-scroll",
			w_full = true,
			grow = 1,
			basis = 0,
			min_h = 0,
			scrollbar = false,
			ui.column {
				id = "guide-empty",
				w_full = true,
				items = "start",
				gap = 0,
				pt = Metrics.section,
				px = "$reviu.size.contentInset",
				pb = Metrics.page,
				ui.row {
					items = "start",
					mb = "$space.5",
					Empty { icon = "book-open-text" },
				},
				ui.text {
					id = "guide-title",
					"Esta tarea no tiene guía",
					heading = 2,
					text_size = 18,
					weight = "$font.weight.semibold",
					letter_spacing = -0.18,
					line_height = 25.2,
					mb = "$space.3",
					color = "$text.primary",
				},
				ui.row {
					id = "guide-meta",
					items = "center",
					gap = "$space.4",
					counts,
					ui.text {
						id = "guide-files",
						files_label,
						text_size = Metrics.body,
						line_height = 19.44,
						color = "$text.tertiary",
					},
				},
				generate_action(),
				include_list(),
			},
		},
	}
end

return {
	view = view,
}
