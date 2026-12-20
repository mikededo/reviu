--!strict
-- Visibilidad settings: what to do with each kind of file, empty workspaces and
-- the count of currently hidden files.

require("../../ds/theme")
local Segmented = require("../../ds/segmented")
local Layout = require("./layout")
local Model = require("./model")

export type Props = {
	read: () -> any,
	dispatch: (string, any?) -> (),
}

local KINDS = {
	{ kind = "generated", label = "Generados y compilación" },
	{ kind = "lockfiles", label = "Lockfiles de dependencias" },
	{ kind = "vendored", label = "Código de terceros" },
	{ kind = "agent_config", label = "Configuración de agentes" },
	{ kind = "tests", label = "Tests" },
}

local RULES = {
	{ label = "Mostrar", value = "show" },
	{ label = "Plegar", value = "fold" },
	{ label = "Apartar", value = "apart" },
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

local function rule_of(read: () -> any, kind: string): string
	local rules = snapshot(read).file_rules
	local value = if type(rules) == "table" then rules[kind] else nil
	return if type(value) == "string" then value else "show"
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
	local files: { Node } = {}
	for _, entry in KINDS do
		table.insert(files, Layout.row(entry.label, Segmented.view {
			id = `settings-files-{entry.kind}-control`,
			label = entry.label,
			value = function(): string
				return rule_of(props.read, entry.kind)
			end,
			options = RULES,
			on_change = function(value: string)
				props.dispatch("set_file_rule", { kind = entry.kind, rule = value })
			end,
		}))
	end
	return ui.column {
		id = "settings-visibility",
		w_full = true,
		gap = "$space.7",
		items = "stretch",
		Layout.section("Archivos", Layout.rows(files), ui.text {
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
