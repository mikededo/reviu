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
	-- Set on rows captured whole, headers included, for an unfold.
	index: number?,
	header: boolean?,
}
-- `header` is where its header row sat in the list, when it was laid out.
export type Body = { first: number, last: number, header: number?, pieces: { Piece } }
-- A body in the order it folds: `start` is where its visible part begins in
-- the old viewport, `height` how much the rows after `after` (its header's row
-- in the new list) rise once it is gone, and `above` the sum of the heights of
-- the folds before it.
export type Fold = { after: number, start: number, height: number, above: number, body: Body }

-- A body opening under its header. `start` is the header's bottom in the new
-- layout and `shown` how far its body reaches into the window. `below` are the
-- rows that showed under the closed header, `old_start` its bottom then: they
-- slide down from the header as the body appears above them.
export type Unfold = { start: number, shown: number, old_start: number, below: { Piece } }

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
				Comments.inline_preview(piece.drafts, Rows.code_start(piece.payload, layout)),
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

-- The rows that were under an opening body's header, pushed down by it: the
-- real body shows above them, the list's final rows wait under them. A body
-- that fits the window ends with them exactly over those rows.
local function unfold_view(
	unfold: Unfold,
	layout: "split" | "unified",
	progress: State<number>,
	scope: string,
	header: (any) -> Node,
	done: () -> (),
	on_wheel: (WheelEvent) -> boolean
): Node
	ui.effect(function()
		local clip = anime.animate(progress, {
			value = 1,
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
	local pieces: { Node } = {}
	for _, piece in unfold.below do
		table.insert(pieces, ui.column {
			absolute = true,
			left = 0,
			right = 0,
			top = piece.y - unfold.old_start,
			h = piece.height,
			gap = 0,
			if piece.header
				then header(piece.payload)
				else Rows.render(piece.payload, {
					preview = true,
					syntax = piece.syntax,
					layout = layout,
					scope = scope,
					generation = zero,
					row_index = zero,
					attach_top = piece.attach_top,
				}),
			if piece.header then nil else Comments.inline_preview(piece.drafts, Rows.code_start(piece.payload, layout)),
		})
	end
	return ui.div {
		id = "diff-opening-body",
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
		ui.div {
			absolute = true,
			left = 0,
			right = 0,
			bottom = 0,
			top = function(): number
				return unfold.start + unfold.shown * progress:get()
			end,
			bg = "$reviu.surface",
			overflow = "hidden",
			-- A click on the rows sliding down ends the motion rather than
			-- reaching the body behind them.
			on_press = function(_)
				done()
			end,
			on_wheel = function(e: WheelEvent): boolean
				done()
				return on_wheel(e)
			end,
			pieces,
		},
	}
end

return { view = view, shift = shift, unfold_view = unfold_view }
