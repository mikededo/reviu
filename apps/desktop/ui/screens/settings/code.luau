--!strict
-- Código settings: diff layout and compact file actions.

require("../../ds/theme")
local Segmented = require("../../ds/segmented")
local Layout = require("./layout")
local Model = require("./model")

export type Props = {
	read: () -> any,
	dispatch: (string, any?) -> (),
}

local function code(read: () -> any): any
	local snapshot = Model.snapshot(read)
	local value = snapshot.code
	return if type(value) == "table" then value else {}
end

local Code = ui.component(function(props: Props): Node
	local function compact(): boolean
		return code(props.read).compact_headers == true
	end
	local function wrap(): boolean
		return code(props.read).wrap ~= false
	end
	return ui.column {
		id = "settings-code",
		w_full = true,
		items = "stretch",
		Layout.section("Diff", Layout.rows {
			Layout.row("Vista", Segmented.view {
				id = "settings-layout",
				label = "Vista",
				value = function(): string
					local layout = code(props.read).layout
					return if layout == "split" then "split" else "unified"
				end,
				options = {
					{ label = "Unificado", value = "unified" },
					{ label = "Dividido", value = "split" },
				},
				on_change = function(value: string)
					props.dispatch("set_layout", value)
				end,
			}),
			Layout.switch_row {
				id = "settings-wrap-code",
				label = "Ajustar las líneas largas",
				on = wrap,
				on_toggle = function()
					props.dispatch("set_wrap_code", not wrap())
				end,
			},
			Layout.switch_row {
				id = "settings-compact-headers",
				label = "Acciones de archivo compactas",
				description = "Solo iconos en la cabecera de cada archivo.",
				on = compact,
				on_toggle = function()
					props.dispatch("set_compact_headers", not compact())
				end,
			},
		}),
	}
end)

return { Code = Code }
