--!strict
-- The guide's keys: what each bare key does while the guide shows.

local ACTIONS = { j = "next_stop", k = "prev_stop", n = "read_and_next" }

-- The action a key asks of the guide, if it is one of its keys pressed bare:
-- a text field keeps its typing and a modifier makes it another shortcut.
local function action(e: KeyEvent): string?
	if e.editing or e.cmd or e.ctrl or e.meta or e.alt or e.shift or e["repeat"] then
		return nil
	end
	return ACTIONS[string.lower(e.key)]
end

return {
	action = action,
}
