--!strict
local Metrics = require("./metrics")

-- Where a connector turns, the corner is a quarter circle in the same opaque
-- stroke. It is a box with one border width and one radius all round, clipped
-- so only its left side, one horizontal side and the corner between them
-- show: zgx c968d019 gives a box corners of its own for a per-corner radius or
-- for a rounded box with borders per side, and once any box has them, every
-- later `ui.svg` draws at its intrinsic size.
--
-- `from = "above"` turns a line coming down into one going right (╰): `top` is
-- where the arc starts, two radii above the horizontal line's bottom edge.
-- `from = "below"` turns a line coming up (╭): `top` is the horizontal line's
-- top edge. `left` is the vertical line's left edge; `width` runs to where the
-- horizontal line ends.
return function(id: string, from: "above" | "below", left: () -> number, top: () -> number, width: () -> number): Node
	local radius = Metrics.connector_radius()
	return ui.div {
		id = id,
		absolute = true,
		left = left,
		top = top,
		w = width,
		h = radius * 2,
		overflow = "hidden",
		aria_hidden = true,
		ui.div {
			id = `{id}-arc`,
			absolute = true,
			left = 0,
			top = if from == "above" then -radius * 2 else 0,
			w = function(): number return width() + radius * 4 end,
			h = radius * 4,
			border = Metrics.connector(),
			border_color = "$reviu.stack.connector",
			rounded = radius,
		},
	}
end
