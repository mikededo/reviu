--!strict
-- Closing the window with unsaved work asks first, over whatever is open.
local Action = require("../ds/action")
local Dialog = require("../ds/dialog")

type Props = {
	model: any,
	dispatch: (kind: string, value: any?) -> (),
}

return ui.component(function(props: Props): Node
	local function keep()
		props.dispatch("keep_editing")
	end
	return Dialog {
		id = "close-question",
		label = "¿Cerrar Reviu?",
		open = function(): boolean
			local snapshot = props.model:get()
			return snapshot ~= nil and snapshot.asks_before_closing == true
		end,
		replaced = function(): boolean
			return false
		end,
		close = keep,
		on_key = function(_): boolean
			return false
		end,
		body = function(opacity, scale): Node
			return ui.column {
				id = "close-question-card",
				w = ui.raw(360, "both answers on one line beside the text's two"),
				p = "$space.6",
				gap = "$space.4",
				items = "stretch",
				bg = "$surface.overlay",
				border = 1,
				border_color = "$border.strong",
				rounded = ui.raw(12, "same radius as Settings"),
				shadow = "$shadow.lg",
				opacity = opacity,
				scale = scale,
				origin = { 0.5, 0.5 },
				ui.text { "¿Cerrar Reviu?", text_size = "$font.size.xl", weight = "$font.weight.semibold" },
				ui.text {
					"Hay cambios sin guardar. Si cierras ahora, se perderán.",
					wrap = true,
					text_size = "$reviu.font.size.12",
					color = "$text.secondary",
				},
				ui.row {
					w_full = true,
					pt = "$space.2",
					gap = "$space.3",
					justify = "end",
					-- First, so it takes the focus and Return keeps the text.
					Action {
						id = "close-keep-editing",
						text = "Seguir editando",
						on_click = keep,
					},
					Action {
						id = "close-anyway",
						text = "Cerrar igualmente",
						tone = "inline",
						color = "$danger",
						on_click = function()
							props.dispatch("close_anyway")
						end,
					},
				},
			}
		end,
	}
end)
