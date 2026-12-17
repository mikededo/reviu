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
export type Body = { first: number, last: number, pieces: { Piece } }

local function zero(): number
	return 0
end

local function view(
	bodies: { [number]: Body },
	layout: "split" | "unified",
	done: () -> (),
	on_wheel: (WheelEvent) -> boolean
): Node
	local remaining = ui.use_state(1)
	ui.effect(function()
		local clip = anime.animate(remaining, {
			value = 0,
			duration = ui.theme.get("motion.duration.fast") :: number,
			ease = ui.theme.get("motion.ease.standard") :: string,
			onComplete = function(_)
				done()
			end,
		})
		ui.on_cleanup(function()
			clip:cancel()
		end)
	end)

	local panels: { Node } = {}
	for _, body in bodies do
		local pieces: { Node } = {}
		for _, piece in body.pieces do
			table.insert(pieces, ui.column {
				absolute = true,
				left = 0,
				right = 0,
				top = piece.y - body.first,
				h = piece.height,
				gap = 0,
				Rows.render(piece.payload, {
					preview = true,
					syntax = piece.syntax,
					layout = layout,
					generation = zero,
					row_index = zero,
					attach_top = piece.attach_top,
				}),
				Comments.inline_preview(piece.drafts, layout),
			})
		end
		table.insert(panels, ui.div {
			absolute = true,
			left = 0,
			right = 0,
			top = body.first,
			h = body.last - body.first,
			bg = "$reviu.surface",
			overflow = "hidden",
			clip_inset_percent = function(): Sides
				return { 0, 0, (1 - remaining:get()) * 100, 0 }
			end,
			-- The clip limits hits as well as paint. Don't let a click
			-- on outgoing code hit a newly packed header behind it.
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

return { view = view }
