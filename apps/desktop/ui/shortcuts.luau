--!strict
local handlers: { [string]: (string) -> boolean } = {}

local function resolve(surface: string, e: KeyEvent): string?
	local action = ui.call_sync("shortcut.resolve", {
		surface = surface,
		key = e.key,
		shift = e.shift,
		editing = e.editing,
		modified = e.cmd or e.ctrl or e.meta or e.alt,
		["repeat"] = e["repeat"],
	})
	return if type(action) == "string" then action else nil
end

local function listen(surface: string, handler: (string) -> boolean)
	ui.effect(function()
		handlers[surface] = handler
		ui.on_cleanup(function()
			if handlers[surface] == handler then
				handlers[surface] = nil
			end
		end)
	end)
end

local function perform(surface: string, action: string): boolean
	local handler = handlers[surface]
	return if handler then handler(action) else false
end

return { resolve = resolve, listen = listen, perform = perform }
