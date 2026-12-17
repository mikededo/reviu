--!strict
local Rows = require("./rows")
local rv = require("./row_view")
local Comments = require("./comments")

export type Piece = {
	y: number,
	height: number,
	payload: rv.RowView,
	attach_top: boolean,
	drafts: { any },
	syntax: Rows.SyntaxPaint?,
}
-- `header` is where its header row sat in the list, when it was laid out.
export type Body = { first: number, last: number, header: number?, pieces: { Piece } }
-- A body in the order it folds: `start` is where its visible part begins in
-- the old viewport, `height` how much the rows after `after` (its header's row
-- in the new list) rise once it is gone, and `above` the sum of the heights of
-- the folds before it.
export type Fold = { after: number, start: number, height: number, above: number, body: Body }

local function zero(): number
	return 0
end

-- How far the row at `index` sat from its final place when the fold began:
-- the bodies above it, less `drift`, how far the list moved everything down
-- when it could no longer scroll that far.
local function shift(folds: { Fold }, index: number, drift: number): number
	local total = -drift
	for _, fold in folds do
		if fold.after < index then
			total += fold.height
		end
	end
	return total
end

local function view(
	folds: { Fold },
	layout: "split" | "unified",
	remaining: State<number>,
	drift: State<number>,
	scrolled: () -> number,
	scope: string,
	done: () -> (),
	on_wheel: (WheelEvent) -> boolean
): Node
	ui.effect(function()
		local clip = anime.animate(remaining, {
			value = 0,
			duration = ui.theme.get("motion.duration.fold") :: number,
			ease = ui.theme.get("motion.ease.fold") :: string,
			onComplete = function(_)
				done()
			end,
		})
		ui.on_cleanup(function()
			clip:cancel()
		end)
	end)

	local panels: { Node } = {}
	for _, fold in folds do
		local pieces: { Node } = {}
		for _, piece in fold.body.pieces do
			table.insert(pieces, ui.column {
				absolute = true,
				left = 0,
				right = 0,
				top = piece.y - fold.start,
				h = piece.height,
				gap = 0,
				Rows.render(piece.payload, {
					preview = true,
					syntax = piece.syntax,
					layout = layout,
					scope = scope,
					generation = zero,
					row_index = zero,
					attach_top = piece.attach_top,
				}),
				Comments.inline_preview(piece.drafts, layout),
			})
		end
		-- The body closes toward its header while the files after it rise with
		-- its bottom edge, as an accordion does. Its header moves with the
		-- folds above it, with the list's drift and with any scroll since the
		-- fold began.
		table.insert(panels, ui.div {
			absolute = true,
			left = 0,
			right = 0,
			top = function(): number
				return fold.start + (drift:get() - fold.above) * (1 - remaining:get()) - scrolled()
			end,
			h = function(): number
				return fold.height * remaining:get()
			end,
			bg = "$reviu.surface",
			overflow = "hidden",
			-- A click on outgoing code ends the fold rather than reaching the
			-- rows that are rising into its place.
			on_press = function(_)
				done()
			end,
			on_wheel = on_wheel,
			pieces,
		})
	end
	return ui.div {
		id = "diff-collapsing-body",
		absolute = true,
		top = 0,
		bottom = 0,
		left = 0,
		right = 0,
		z = 4,
		pointer_events = "none",
		selectable = false,
		aria_hidden = true,
		overflow = "hidden",
		panels,
	}
end

return { view = view, shift = shift }
