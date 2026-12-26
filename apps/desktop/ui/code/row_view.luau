--!strict
-- RowView payloads as serialized by reviu-core's app/view.rs and pure copy helpers.

export type LineKind = "context" | "added" | "removed"
export type FileStatus = "added" | "modified" | "deleted" | "renamed" | "copied"
export type FileNote = "binary" | "mode_only" | "renamed_only" | "empty" | "large"

export type SyntaxSpan = {
	start: number,
	finish: number,
	token: string,
}

export type TextMark = {
	start: number,
	finish: number,
}

export type FindMark = {
	start: number,
	finish: number,
	current: boolean,
}

export type Treatment = "plain" | "whitespace" | "moved"

export type MoveLink = {
	destination: { path: string, side: "old" | "new", line: number },
	label: string,
	description: string,
	path: string,
	side: "old" | "new",
	line: number,
	clickable: boolean,
}

-- Without wrapping, the lines of a file move sideways together.
export type Across = {
	path: string,
	-- Characters in the file's longest line.
	columns: number,
}

export type SideLine = {
	kind: LineKind,
	no: number,
	text: string,
	source_indent: string?,
	no_newline: boolean,
	treatment: Treatment,
	marks: { TextMark }?,
	move_link: MoveLink?,
	spans: { SyntaxSpan }?,
}

export type FileHeader = {
	type: "file_header",
	row: number?,
	file: number,
	path: string,
	old_path: string?,
	status: FileStatus,
	additions: number,
	deletions: number,
	-- Shortened for the header, as `196k`.
	additions_text: string,
	deletions_text: string,
	seen: boolean,
	collapsed: boolean,
	selected: boolean,
	-- Its body waits behind the size note.
	held: boolean,
	-- Lines changed since the file was last seen: summary and view toggle.
	seen_label: string?,
	seen_toggle: string?,
	markdown: boolean?,
}

export type FoldId = { path: string, side: "old" | "new", line: number }

export type HunkHeader = {
	identity: FoldId?,
	type: "hunk_header",
	omitted: number?,
	row: number?,
	text: string,
}

export type Tail = { type: "tail", identity: FoldId?, row: number, omitted: number? }

export type SeenGap = { type: "seen_gap", identity: FoldId?, row: number?, omitted: number }

export type Fold = {
	identity: FoldId?,
	type: "fold",
	row: number?,
	context: boolean,
	context_omitted: number?,
	seen: number?,
	text: string,
}

export type Line = {
	type: "line",
	row: number?,
	kind: LineKind,
	old_no: number?,
	new_no: number?,
	text: string,
	source_indent: string?,
	one_sided: boolean,
	digits: number,
	no_newline: boolean,
	treatment: Treatment,
	marks: { TextMark }?,
	move_link: MoveLink?,
	spans: { SyntaxSpan }?,
	across: Across?,
}

export type SplitLine = {
	type: "split_line",
	across: Across?,
	row: number?,
	left: SideLine?,
	right: SideLine?,
	one_sided: boolean,
	digits: number,
}

export type Note = {
	type: "note",
	row: number?,
	file: number,
	note: FileNote,
	lines: string?,
}

export type TestHeader = { type: "test_header", row: number, sort: string }
export type Test = { type: "test", row: number, title: string, status: string, extra: string?, open: boolean }
export type RowView = TestHeader | Test | FileHeader | HunkHeader | Tail | SeenGap | Fold | Line | SplitLine | Note

local TAB = 2

local function expand_tabs(text: string): string
	if not string.find(text, "\t", 1, true) then
		return text
	end
	local out: { string } = {}
	local col = 0
	for ch in string.gmatch(text, utf8.charpattern) do
		if ch == "\t" then
			local n = TAB - col % TAB
			table.insert(out, string.rep(" ", n))
			col += n
		else
			table.insert(out, ch)
			col += 1
		end
	end
	return table.concat(out)
end

-- Indentation belongs to the source, not to the selectable code leaf.
local function code_parts(text: string, wrap: boolean): (string, string, number)
	local indent = if wrap then string.match(text, "^[ \t]*") or "" else ""
	local display = expand_tabs(text)
	local columns = #expand_tabs(indent)
	return indent, string.sub(display, columns + 1), columns
end

local function display_code(text: string, wrap: boolean): string
	local _, display = code_parts(text, wrap)
	return display
end

-- `lines` is the changed-line count a large file shows, already shortened.
local function note_label(note: FileNote, lines: string?): string
	if note == "large" then
		return `No se muestra por su tamaño: {lines or "muchas"} líneas cambiadas`
	elseif note == "binary" then
		return "Archivo binario"
	elseif note == "mode_only" then
		return "Solo cambian los permisos"
	elseif note == "renamed_only" then
		return "Sin cambios de contenido"
	end
	return "Archivo vacío"
end

local function hunk_parts(text: string): (string, string)
	local second = string.find(text, "@@", 3, true)
	local ranges = if second then string.sub(text, 1, second + 1) else text
	local heading = if second then (string.match(string.sub(text, second + 2), "^%s*(.-)%s*$") or "") else ""
	ranges = string.gsub(ranges, "^@@ %-", "@@ −", 1)
	return ranges, heading
end

local function row_text(row: RowView, wrap: boolean): string
	if row.type == "file_header" then
		return row.path
	elseif row.type == "test_header" then
		return "Test"
	elseif row.type == "test" then
		return row.title
	elseif row.type == "hunk_header" then
		return row.text
	elseif row.type == "tail" or row.type == "seen_gap" then
		return ""
	elseif row.type == "fold" then
		return row.text
	elseif row.type == "line" then
		return display_code(row.text, wrap)
	elseif row.type == "split_line" then
		local left = row.left
		local right = row.right
		if left and right then
			return `{display_code(left.text, wrap)}\t{display_code(right.text, wrap)}`
		elseif left then
			return display_code(left.text, wrap)
		elseif right then
			return display_code(right.text, wrap)
		end
		return ""
	end
	-- A held body shows no text: its header says why.
	if row.note == "large" then
		return ""
	end
	return note_label(row.note, row.lines)
end

return {
	expand_tabs = expand_tabs,
	code_parts = code_parts,
	display_code = display_code,
	note_label = note_label,
	hunk_parts = hunk_parts,
	row_text = row_text,
}
