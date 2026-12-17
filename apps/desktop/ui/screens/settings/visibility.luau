--!strict
-- Visibilidad settings: generated files, lockfiles, empty workspaces and the
-- count of currently hidden files.

require("../../ds/theme")
local Layout = require("./layout")
local Model = require("./model")

export type Props = {
	read: () -> any,
	dispatch: (string, any?) -> (),
}

local function snapshot(read: () -> any): any
	return Model.snapshot(read)
end

local function flag(read: () -> any, key: string): boolean
	return snapshot(read)[key] == true
end

local function hidden_files(read: () -> any): number
	local code = snapshot(read).code
	if type(code) == "table" and type(code.hidden_files) == "number" and code.hidden_files > 0 then
		return math.floor(code.hidden_files)
	end
	return 0
end

local Visibility = ui.component(function(props: Props): Node
	local function switch(id: string, label: string, key: string): Node
		return Layout.switch_row {
			id = id,
			label = label,
			on = function(): boolean
				return flag(props.read, key)
			end,
			on_toggle = function()
				props.dispatch(`set_{key}`, not flag(props.read, key))
			end,
		}
	end
	return ui.column {
		id = "settings-visibility",
		w_full = true,
		gap = "$space.7",
		items = "stretch",
		Layout.section("Ocultar archivos", Layout.rows {
			switch("settings-hide-generated", "Generados y compilación", "hide_generated"),
			switch("settings-hide-lockfiles", "Lockfiles de dependencias", "hide_lockfiles"),
		}, ui.text {
			id = "settings-hidden-files",
			function(): string
				local hidden = hidden_files(props.read)
				return if hidden == 1 then "1 archivo oculto" else `{hidden} archivos ocultos`
			end,
			pr = "$space.5",
			text_size = "$font.size.sm",
			color = "$text.tertiary",
			tabular = true,
		}),
		Layout.section("Ocultar workspaces", Layout.rows {
			switch("settings-hide-empty", "Sin cambios", "hide_empty"),
		}),
	}
end)

return { Visibility = Visibility }
