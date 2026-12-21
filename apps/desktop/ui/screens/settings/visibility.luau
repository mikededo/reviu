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
	{ kind = "tests", label = "Tests", description = "*.test.*, *_test.*, tests/, snapshots" },
	{ kind = "lockfiles", label = "Lockfiles", description = "Cargo.lock, bun.lock, go.sum…" },
	{ kind = "generated", label = "Generados y compilación", description = "dist/, *.min.js, *.pb.go, __generated__/" },
	{ kind = "vendored", label = "Código de terceros", description = "vendor/, node_modules/, third_party/" },
	{ kind = "agent_config", label = "Configuración de agentes", description = "AGENTS.md, CLAUDE.md, .claude/, .cursor/" },
}

-- Changed lines above which a file waits behind a note; "0" holds back none.
local LARGE: { Segmented.Option } = {
	{ label = "2.000", value = "2000" },
	{ label = "5.000", value = "5000" },
	{ label = "10.000", value = "10000" },
	{ label = "Sin límite", value = "0" },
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

local function large_value(read: () -> any): string
	local value = snapshot(read).large_diff_lines
	return if type(value) == "number" and value >= 0 then tostring(math.floor(value)) else "5000"
end

-- 7500 reads 7.500, as the offered options do.
local function thousands(value: string): string
	local out = value
	while true do
		local next, count = string.gsub(out, "^(%d+)(%d%d%d)", "%1.%2")
		if count == 0 then
			return out
		end
		out = next
	end
end

-- A limit set in config.toml outside the presets is an option of its own, in
-- order: with nothing checked, focus would land on the first preset and save it.
local function large_options(read: () -> any): { Segmented.Option }
	local current = large_value(read)
	for _, option in LARGE do
		if option.value == current then
			return LARGE
		end
	end
	local options: { Segmented.Option } = {}
	local placed = false
	for _, option in LARGE do
		local preset = tonumber(option.value) or 0
		if not placed and (preset == 0 or preset > (tonumber(current) or 0)) then
			table.insert(options, { label = thousands(current), value = current })
			placed = true
		end
		table.insert(options, option)
	end
	return options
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
			patterns = true,
			on = hidden,
			on_toggle = function()
				props.dispatch("set_file_hidden", { kind = entry.kind, hidden = not hidden() })
			end,
		})
	end
	table.insert(files, switch("settings-set-apart", "Sacar los archivos ocultos de la revisión", "set_apart",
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
			pr = Layout.LABEL_INSET,
			text_size = "$font.size.sm",
			color = "$text.tertiary",
			tabular = true,
		}),
		Layout.section("Tests", Layout.rows {
			switch("settings-simplified-tests", "Tests simplificados", "simplified_tests",
				"Cada test se lee como su título. Ábrelo para ver su código."),
			Layout.row("Al abrir un test", Segmented.view {
				id = "settings-test-body",
				label = "Al abrir un test",
				value = function(): string
					return snapshot(props.read).test_body or "changes"
				end,
				disabled = function(): boolean
					return not flag(props.read, "simplified_tests")
				end,
				options = {
					{ label = "Solo los cambios", value = "changes" },
					{ label = "Test completo", value = "full" },
				},
				on_change = function(value: string)
					props.dispatch("set_test_body", value)
				end,
			}),
		}),
		Layout.section("Workspaces", Layout.rows {
			switch("settings-hide-empty", "Ocultar los que no tienen cambios", "hide_empty"),
		}),
		ui.column {
			w_full = true,
			gap = "$space.2",
			items = "stretch",
			Layout.section("Archivos grandes", Layout.rows {
				Layout.row("Mostrar hasta", Segmented.view {
					id = "settings-large-diff-lines",
					label = "Mostrar hasta",
					value = function(): string
						return large_value(props.read)
					end,
					-- Read as the page mounts; reopening the page reads a newer value.
					options = large_options(props.read),
					on_change = function(value: string)
						local lines = tonumber(value)
						if lines ~= nil then
							props.dispatch("set_large_diff_lines", math.floor(lines))
						end
					end,
				}),
			}),
			ui.text {
				id = "settings-large-diff-lines-help",
				"Líneas cambiadas. Un archivo con más sale cerrado en el diff, con un botón para mostrarlo.",
				literal = true,
				pl = Layout.LABEL_INSET,
				pr = Layout.LABEL_INSET,
				text_size = "$font.size.sm",
				color = "$text.tertiary",
			},
		},
	}
end)

return { Visibility = Visibility }
