--!strict
-- Visibilidad settings: what to do with each kind of file, empty workspaces and
-- the count of currently hidden files.

require("../../ds/theme")
local Layout = require("./layout")
local Model = require("./model")

export type Props = {
	read: () -> any,
	dispatch: (string, any?) -> (),
}

local KINDS = {
	{ kind = "tests", label = "Tests", description = "*.test.*, *_test.*, tests/, snapshots" },
	{ kind = "lockfiles", label = "Lockfiles", description = "Cargo.lock, bun.lock, go.sum…" },
	{ kind = "generated", label = "Generados y compilación", description = "dist/, *.min.js, *.pb.go, __generated__/" },
	{ kind = "vendored", label = "Código de terceros", description = "vendor/, node_modules/, third_party/" },
	{ kind = "agent_config", label = "Configuración de agentes", description = "AGENTS.md, CLAUDE.md, .claude/, .cursor/" },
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
	local function switch(id: string, label: string, key: string, description: string?): Node
		return Layout.switch_row {
			id = id,
			label = label,
			description = description,
			on = function(): boolean
				return flag(props.read, key)
			end,
			on_toggle = function()
				props.dispatch(if key == "set_apart" then key else `set_{key}`, not flag(props.read, key))
			end,
		}
	end
	local files: { Node } = {}
	for _, entry in KINDS do
		local function hidden(): boolean
			local rules = snapshot(props.read).file_rules
			return type(rules) == "table" and rules[entry.kind] == true
		end
		table.insert(files, Layout.switch_row {
			id = `settings-files-{entry.kind}-control`,
			label = entry.label,
			description = entry.description,
			on = hidden,
			on_toggle = function()
				props.dispatch("set_file_hidden", { kind = entry.kind, hidden = not hidden() })
			end,
		})
	end
	table.insert(files, switch("settings-set-apart", "Apartar los archivos ocultos", "set_apart",
		"Encendido: salen del árbol, del diff y de los recuentos. Apagado: se quedan en su sitio, plegados."))
	return ui.column {
		id = "settings-visibility",
		w_full = true,
		gap = "$space.7",
		items = "stretch",
		Layout.section("Qué ocultar", Layout.rows(files), ui.text {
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
		Layout.section("Tests", Layout.rows {
			switch("settings-simplified-tests", "Tests simplificados", "simplified_tests",
				"Cada test se lee como su título. Ábrelo para ver su código."),
		}),
		Layout.section("Workspaces", Layout.rows {
			switch("settings-hide-empty", "Ocultar los que no tienen cambios", "hide_empty"),
		}),
	}
end)

return { Visibility = Visibility }
