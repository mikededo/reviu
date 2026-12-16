--!strict
local shell = require("./screens/shell")
local palette = require("./screens/palette")
local comparison = require("./screens/comparison")
local settings = require("./screens/settings")
local performance = require("./screens/performance")
local Theme = require("./ds/theme")

local shared = ui.shared("app.model", nil :: any)
local model = ui.computed(function(): any
	return shared:get()
end)

local function host_dispatch(kind: string, value: any?)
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

local function is_comma(e: KeyEvent): boolean
	return e.key == "," or e.code == "Comma"
end

local function is_o(e: KeyEvent): boolean
	return string.lower(e.key) == "o" or e.code == "KeyO"
end

local comparison_open = ui.state("comparison.open", false)
local comparison_workspace = ""
local comparison_preset: comparison.Choice? = nil
ui.effect(function()
	if comparison_open:get() then
		local snapshot = model:get()
		if not snapshot or snapshot.route ~= "workspace" or not snapshot.code
			or snapshot.code.workspace_key ~= comparison_workspace then
			comparison_open:set(false)
		end
	end
end)
local settings_open = ui.state("settings.open", false)
local project_error = ui.state("project.error", "")
local project_opening = ui.state("project.opening", false)

local function open_project()
	comparison_open:set(false)
	if project_opening:peek() then
		return
	end
	project_opening:set(true)
	project_error:set("")
	ui.call("project.open"):after(function()
		project_opening:set(false)
	end, function(err: any)
		project_opening:set(false)
		local message = if err == nil then "" else tostring(err)
		if message ~= "" then
			project_error:set(message)
		end
	end)
end

local function open_settings()
	comparison_open:set(false)
	local snapshot = model:peek()
	if snapshot ~= nil and snapshot.palette ~= nil then
		host_dispatch("palette_close")
	end
	settings_open:set(true)
end

local function close_settings()
	if settings_open:peek() then
		settings_open:set(false)
	end
end

local function dispatch(kind: string, value: any?)
	if kind == "list_revisions" then
		local snapshot = model:peek()
		if not snapshot or not snapshot.code or snapshot.route ~= "workspace" then
			return
		end
		comparison_workspace = snapshot.code.workspace_key
		comparison_preset = value
		comparison_open:set(true)
	elseif kind == "palette_open" or kind == "go_home" or kind == "open_workspace" then
		comparison_open:set(false)
	end
	if kind == "open_settings" then
		open_settings()
		return
	end
	if kind == "open_project" then
		open_project()
		return
	end
	if kind == "dismiss_project_error" then
		project_error:set("")
		return
	end
	if kind == "palette_open" and settings_open:peek() then
		close_settings()
	end
	host_dispatch(kind, value)
end

local function toggle_palette()
	local snapshot = model:peek()
	if settings_open:peek() then
		close_settings()
	end
	if snapshot ~= nil and snapshot.palette ~= nil then
		dispatch("palette_close")
	else
		dispatch("palette_open")
	end
end

local function on_key(e: KeyEvent): boolean
	if e.cmd and not e.shift and not e.alt then
		if string.lower(e.key) == "k" then
			if not e["repeat"] then
				toggle_palette()
			end
			return true
		elseif is_comma(e) then
			if not e["repeat"] then
				open_settings()
			end
			return true
		elseif is_o(e) then
			if not e["repeat"] then
				open_project()
			end
			return true
		end
	end
	if comparison_open:peek() then
		if e.key == "Escape" then
			comparison_open:set(false)
			return true
		end
		return false
	end
	if e.key == "Escape" and settings_open:peek() then
		close_settings()
		return true
	end
	if
		settings_open:peek()
		or e.editing
		or e["repeat"]
		or e.cmd
		or e.ctrl
		or e.meta
		or e.alt
		or e.shift
	then
		return false
	end
	if e.key == "1" or e.key == "2" then
		local snapshot = model:peek()
		if snapshot ~= nil and snapshot.route == "workspace" and snapshot.palette == nil then
			local tab = if e.key == "1" then "code" else "guide"
			if snapshot.tab ~= tab then
				dispatch("set_tab", tab)
			end
			return true
		end
	end
	return false
end

ui.command {
	id = "settings.open",
	title = "Ajustes…",
	menu = "Reviu",
	key = "cmd+,",
	reserved = true,
	run = function()
		open_settings()
	end,
}

ui.command {
	id = "project.open",
	title = "Abrir proyecto…",
	menu = "Reviu",
	key = "cmd+o",
	run = function()
		open_project()
	end,
}

return ui.overlay {
	id = "reviu-root",
	w_full = true,
	h_full = true,
	font = "$font.sans",
	color = "$text.primary",
	text_size = "$font.size.md",
	on_key = on_key,
	ui.column {
		id = "reviu-frame",
		w_full = true,
		h_full = true,
		gap = 0,
		items = "stretch",
		ui.column {
			id = "reviu-content",
			w_full = true,
			grow = 1,
			shrink = 1,
			basis = 0,
			min_h = 0,
			shell.view(model, dispatch, project_error),
		},
		performance.view(),
	},
	palette.view(model, dispatch, settings_open),
	settings.view(model, dispatch, settings_open, close_settings),
	comparison.view(model, dispatch, comparison_open, function(): comparison.Choice?
		return comparison_preset
	end, function(): boolean
		local snapshot = model:get()
		return settings_open:get() or (snapshot ~= nil and snapshot.palette ~= nil)
	end),
}
