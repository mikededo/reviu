--!strict
-- Icon view over the mockup's Phosphor set (MIT; see icon_svgs.luau).
-- Mockup names map to Phosphor names; <= 12 px uses the bold cut as in the mockup.

export type Name =
	-- Phosphor names
	"arrow-clockwise"
	| "arrow-counter-clockwise"
	| "arrow-down"
	| "arrow-left"
	| "arrow-right"
	| "arrow-square-out"
	| "arrow-u-down-left"
	| "arrow-up"
	| "arrows-in-line-vertical"
	| "arrows-out-line-vertical"
	| "book-open-text"
	| "caret-down"
	| "caret-left"
	| "caret-right"
	| "chat-circle"
	| "chat-teardrop-text"
	| "check"
	| "check-circle"
	| "circle-dashed"
	| "code"
	| "columns"
	| "copy"
	| "dots-three"
	| "eye"
	| "file"
	| "file-c"
	| "file-code"
	| "file-cpp"
	| "file-css"
	| "file-csv"
	| "file-html"
	| "file-js"
	| "file-jsx"
	| "file-md"
	| "file-py"
	| "file-rs"
	| "file-sql"
	| "file-svg"
	| "file-ts"
	| "file-tsx"
	| "file-txt"
	| "file-vue"
	| "folder"
	| "folder-open"
	| "gear"
	| "git-branch"
	| "git-merge"
	| "git-pull-request"
	| "hash"
	| "house"
	| "magnifying-glass"
	| "moon"
	| "palette"
	| "paper-plane-tilt"
	| "pencil-simple"
	| "rows"
	| "sidebar-simple"
	| "signpost"
	| "sun"
	| "trash"
	| "warning"
	| "x"
	| "x-circle"
	| "github-mark"
	| "linear-mark"
	-- Mockup aliases
	| "search"
	| "chevD"
	| "chevR"
	| "folderOpen"
	| "checkCircle"
	| "branch"
	| "comment"
	| "send"
	| "unfold"
	| "guide"
	| "warn"
	| "arrow"
	| "refresh"
	| "split"
	| "unified"
	| "wrap"
	| "ext"
	| "decision"
	| "section"
	| "down"
	| "up"

local ALIASES: { [string]: string } = {
	search = "magnifying-glass",
	chevD = "caret-down",
	chevR = "caret-right",
	folderOpen = "folder-open",
	checkCircle = "check-circle",
	branch = "git-branch",
	comment = "chat-teardrop-text",
	send = "paper-plane-tilt",
	unfold = "arrows-out-line-vertical",
	guide = "book-open-text",
	warn = "warning",
	arrow = "arrow-right",
	refresh = "arrow-clockwise",
	split = "columns",
	unified = "rows",
	wrap = "arrow-u-down-left",
	ext = "arrow-square-out",
	decision = "signpost",
	section = "hash",
	down = "arrow-down",
	up = "arrow-up",
}

local SVGS: { [string]: string } = require("@self/icon_svgs")

local M = {}

local function glyph(name: string, size: number): string
	local base = ALIASES[name] or name
	if SVGS[base] == nil then
		error(`icon.view: unknown icon "{name}"`)
	end
	local bold = base .. "-bold"
	return if size <= 12 and SVGS[bold] ~= nil then SVGS[bold] else SVGS[base]
end

function M.view(name: Name, size: number?, color: string?): Node
	local px = size or 14
	return ui.svg {
		code = glyph(name, px),
		w = px,
		h = px,
		shrink = 0,
		aria_hidden = true,
		tint = "currentColor",
		color = color,
	}
end

function M.code(name: Name, size: number): string
	return glyph(name, size)
end

return M
