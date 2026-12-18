--!strict
-- Review status as one circle that fills up, after Linear's issue states.
-- The shapes share an outline, so a column of them reads as one line.

require("./theme")

export type Status = "working" | "new" | "changed" | "sent" | "done" | "empty"

local SIZE = 14

local function drawing(shapes: string): string
	return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 14 14">{shapes}</svg>`
end

local OUTLINE = '<circle cx="7" cy="7" r="6" fill="none" stroke="currentColor" stroke-width="1.5"/>'

local SVGS: { [Status]: string } = {
	working = drawing(
		'<path fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" d="M11.24 2.76A6 6 0 1 1 2.76 2.76"/>'
	),
	empty = drawing(
		'<circle cx="7" cy="7" r="6" fill="none" stroke="currentColor" stroke-width="1.5" stroke-dasharray="1.57 1.57"/>'
	),
	new = drawing(OUTLINE),
	changed = drawing(OUTLINE .. '<path fill="currentColor" d="M7 3a4 4 0 0 1 0 8Z"/>'),
	sent = drawing(OUTLINE .. '<path fill="currentColor" d="M7 3a4 4 0 1 1-4 4h4Z"/>'),
	done = drawing(
		'<path fill="currentColor" fill-rule="evenodd" d="M7 .25a6.75 6.75 0 1 0 0 13.5A6.75 6.75 0 0 0 7 .25Zm3.53 5.03a.75.75 0 0 0-1.06-1.06L6 7.69 4.53 6.22a.75.75 0 0 0-1.06 1.06l2 2a.75.75 0 0 0 1.06 0l4-4Z"/>'
	),
}

local INK: { [Status]: string } = {
	working = "$text.tertiary",
	empty = "$text.tertiary",
	new = "$text.secondary",
	changed = "$warning",
	sent = "$reviu.hue.blue",
	done = "$success",
}

local function circle(status: Status, size: number): () -> Node
	return function(): Node
		return ui.svg {
			code = SVGS[status],
			w = size,
			h = size,
			shrink = 0,
			aria_hidden = true,
			tint = "currentColor",
			color = INK[status],
		}
	end
end

local M = {}

function M.view(status: () -> Status, size: number?): Node
	local px = size or SIZE
	return ui.switch(status, {
		working = circle("working", px),
		empty = circle("empty", px),
		new = circle("new", px),
		changed = circle("changed", px),
		sent = circle("sent", px),
		done = circle("done", px),
	})
end

return M
