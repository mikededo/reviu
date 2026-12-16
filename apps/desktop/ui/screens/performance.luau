--!strict
-- Performance bar: a compact full-width strip at the bottom of the window.
-- Values are formatted by the Rust host in app.performance.

require("../ds/theme")
local Tooltip = require("../ds/tooltip")

export type Metric = {
	key: string,
	label: string,
	value: string,
	description: string,
}

local metrics = ui.shared("app.performance", {} :: { Metric })

local BAR_HEIGHT = ui.raw(24, "compact performance bar height, below the 36 pt tab bar token")
local ITEM_GAP = ui.raw(9, "separates metric pairs without moving neighbours as values change")
local PAIR_GAP = ui.raw(4, "gap between a metric label and its formatted value")

-- Reserve ten monospace digits for live values. Unavailable counters only need the dash.
local widths: { [string]: number } = { cpu_percent = 52, memory_bytes = 68, diff_ms = 61, syntax_ms = 61 }

local function metric_item(metric: Metric, _: number, row: State<Metric>): Node
	return ui.row {
		id = `performance-{metric.key}`,
		shrink = 0,
		items = "center",
		gap = PAIR_GAP,
		label = metric.label,
		description = metric.description,
		tooltip = Tooltip.view(metric.description),
		tooltip_delay = Tooltip.delay,
		ui.text {
			metric.label,
			literal = true,
			font = "$font.sans",
			text_size = "$font.size.xs",
			color = "$text.tertiary",
			shrink = 0,
		},
		ui.text {
			id = `performance-{metric.key}-value`,
			w = widths[metric.key],
			truncate = true,
			function(): string
				return row:get().value
			end,
			literal = true,
			font = "$font.mono",
			text_size = "$font.size.xs",
			tabular = true,
			color = "$text.secondary",
			shrink = 0,
		},
	}
end

local function view(): Node
	return ui.row {
		id = "performance-bar",
		role = "group",
		label = "Rendimiento",
		w_full = true,
		h = BAR_HEIGHT,
		shrink = 0,
		items = "center",
		gap = 0,
		px = "$space.5",
		bg = "$surface.sunken",
		border_sides = { 1, 0, 0, 0 },
		border_color = "$border",
		ui.each(metrics, metric_item, {
			w_full = true,
			items = "center",
			justify = "start",
			gap = ITEM_GAP,
			key = function(metric: Metric): string
				return metric.key
			end,
		}),
	}
end

return { view = view }
