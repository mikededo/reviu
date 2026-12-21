--!strict
-- Other files: the changed files no stop references, with their counts.

local Button = require("../ds/button")
require("../ds/theme")
local Prose = require("./prose")
local Code = require("./code")

type Dispatch = (string, any?) -> ()

export type Props = {
	position: any,
	read: () -> any,
	dispatch: Dispatch,
	block_gap: () -> number,
}

local KIND_LABEL: { [string]: string } = {
	generated = "Generado",
	lockfile = "Lockfile",
	vendored = "Código de terceros",
	agent_config = "Configuración de agentes",
	test = "Test",
}

local STATUS_LABEL: { [string]: string } = {
	added = "Nuevo",
	modified = "Modificado",
	deleted = "Borrado",
	renamed = "Renombrado",
	copied = "Copiado",
}

-- What the reader learns without a note: the kind of file when it is a known
-- one, otherwise what happened to it.
local function description(file: any): string
	if type(file.note) == "string" and file.note ~= "" then
		return file.note
	end
	return KIND_LABEL[tostring(file.kind)] or STATUS_LABEL[tostring(file.status)] or ""
end

local function path_cell(file: any, props: Props): Node
	local path = tostring(file.path or "")
	local text_props: { [any]: any } = {
		path,
		literal = true,
		grow = 1,
		min_w = 0,
		wrap = true,
		lines = 2,
		truncate = true,
		font = "$font.mono",
		weight = "$font.weight.light",
		text_size = "$font.size.md",
		line_height = "$font.line.lg",
		color = "$text.primary",
	}
	local file_index = if type(file.file) == "number" then file.file else nil
	if file_index ~= nil then
		return Button {
			id = `guide-file-open-{path}`,
			row = true,
			w_full = true,
			min_w = 0,
			min_h = 24,
			px = 0,
			py = 0,
			gap = 0,
			items = "start",
			justify = "start",
			rounded = "$radius.sm",
			bg = "transparent",
			color = "$text.primary",
			cursor = "pointer",
			hover = { color = "$reviu.accent.ink" },
			active = { color = "$reviu.accent.ink" },
			focus = { outline = 2, outline_offset = 2, outline_color = "$focus.ring", border = 0 },
			label = `Abrir {path} en Cambios`,
			on_click = function()
				Code.open_file(props.read, props.dispatch, path, file_index)
			end,
			ui.text(text_props),
		}
	end
	-- As tall as the row of a file that opens, so the rows keep one rhythm.
	return ui.row { w_full = true, min_w = 0, min_h = 24, items = "start", ui.text(text_props) }
end

local function columns_header(): Node
	return ui.row {
		w_full = true,
		items = "center",
		gap = "$space.6",
		pb = "$space.2",
		ui.text { "Archivo", grow = 6, shrink = 1, basis = 0, min_w = 0, text_size = "$font.size.sm", weight = "$font.weight.semibold", color = "$text.secondary" },
		ui.text { "Qué es", grow = 5, shrink = 1, basis = 0, min_w = 0, text_size = "$font.size.sm", weight = "$font.weight.semibold", color = "$text.secondary" },
		ui.row {
			w = ui.raw(122, "the two change count columns"),
			shrink = 0,
			items = "center",
			justify = "end",
			ui.text { "Líneas", text_size = "$font.size.sm", weight = "$font.weight.semibold", color = "$text.secondary" },
		},
	}
end

local function count_column(value: number, short: string, positive: boolean): Node
	local ink = if positive then "$reviu.add" else "$reviu.del"
	local text = if value <= 0 then "" elseif positive then `+{short}` else `−{short}`
	return ui.text {
		text,
		w = ui.raw(48, "file change count column"),
		shrink = 0,
		align = "right",
		font = "$font.mono",
		weight = "$font.weight.light",
		text_size = "$reviu.font.size.12",
		line_height = "$font.line.lg",
		tabular = true,
		color = ink,
	}
end

local function file_row(file: any, props: Props): Node
	local note = description(file)
	return ui.row {
		id = `guide-file-row-{tostring(file.path or "")}`,
		w_full = true,
		items = "start",
		gap = "$space.6",
		py = ui.raw(7, "guide table row padding"),
		ui.column {
			grow = 6,
			shrink = 1,
			basis = 0,
			min_w = 0,
			path_cell(file, props),
		},
		ui.column {
			grow = 5,
			shrink = 1,
			basis = 0,
			min_w = 0,
			Prose.spans(note, {
				literal = true,
				wrap = true,
				w_full = true,
				text_size = "$font.size.lg",
				line_height = "$font.line.lg",
				color = if type(file.note) == "string" and file.note ~= "" then "$text.primary" else "$text.tertiary",
			}),
		},
		ui.row {
			w = ui.raw(122, "the two change count columns"),
			shrink = 0,
			items = "center",
			justify = "end",
			gap = "$space.4",
			count_column(math.floor(tonumber(file.additions) or 0), file.additions_text, true),
			count_column(math.floor(tonumber(file.deletions) or 0), file.deletions_text, false),
		},
	}
end

local function view(props: Props): Node
	local position = props.position
	local files: { any } = if type(position) == "table" and type(position.files) == "table" then position.files else {}
	local title = "Otros archivos"
	local lead = Prose.rich("Ninguna parada los explica.", {
		text_size = ui.raw(17, "lead size"),
		line_height = ui.raw(26.35, "lead line height 1.55"),
		color = "$text.primary",
	})
	local rows: { Node } = {}
	for _, file in files do
		table.insert(rows, file_row(file, props))
	end
	local table_props: { [any]: any } = {
		id = "guide-files-table",
		w_full = true,
		-- Wider than this the counts lose the path they belong to.
		max_w = ui.raw(1120, "widest table of files"),
		items = "stretch",
		gap = 0,
		columns_header(),
	}
	for _, row in rows do
		table.insert(table_props, row)
	end
	return ui.column {
		id = "guide-files",
		w_full = true,
		items = "start",
		gap = props.block_gap,
		ui.column {
			w_full = true,
			items = "start",
			gap = "$space.6",
			ui.text {
				title,
				literal = true,
				wrap = true,
				text_size = ui.raw(32, "stop and overview title size"),
				line_height = ui.raw(36.8, "stop title line height 1.15"),
				weight = "$font.weight.semibold",
				color = "$text.primary",
			},
			lead,
		},
		ui.column(table_props),
	}
end

return {
	view = view,
}
