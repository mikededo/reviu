--!strict
local shell = require("./screens/shell")
local palette = require("./screens/palette")
local Theme = require("./ds/theme")

local shared = ui.shared("app.model", nil :: any)
local model = ui.computed(function(): any
	return shared:get()
end)

local function dispatch(kind: string, value: any?)
	ui.invoke("app.dispatch", { kind = kind, value = value })
end

local theme_choice = ui.computed(function(): string
	local snapshot = model:get()
	if snapshot ~= nil and type(snapshot.theme_choice) == "string" then
		return snapshot.theme_choice
	end
	return "system"
end)

local applied_theme: string? = nil
ui.effect(function()
	local choice = theme_choice:get()
	if choice == applied_theme then
		return
	end
	applied_theme = choice
	if choice == "system" then
		ui.theme.follow_system { dark = Theme.for_mode("dark"), light = Theme.for_mode("light") }
	elseif choice == "light" then
		ui.theme.set(Theme.for_mode("light"))
	else
		ui.theme.set(Theme.for_mode("dark"))
	end
end)

local function on_key(e: KeyEvent): boolean
	if
		not e["repeat"]
		and e.cmd
		and not e.shift
		and not e.alt
		and string.lower(e.key) == "k"
	then
		local snapshot = model:peek()
		if snapshot ~= nil and snapshot.palette ~= nil then
			dispatch("palette_close")
		else
			dispatch("palette_open")
		end
		return true
	end
	return false
end

return ui.overlay {
	id = "reviu-root",
	w_full = true,
	h_full = true,
	font = "$font.sans",
	color = "$text.primary",
	text_size = "$font.size.md",
	on_key = on_key,
	shell.view(model, dispatch),
	palette.view(model, dispatch),
}
