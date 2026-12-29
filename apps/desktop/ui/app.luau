--!strict
local shell = require("./screens/shell")
local palette = require("./screens/palette")
local comparison = require("./screens/comparison")
local pull_request = require("./screens/pull_request")
local CloseQuestion = require("./screens/close_question")
local settings = require("./screens/settings.luau")
local Theme = require("./ds/theme")
local FileTree = require("./files/tree")
local Diff = require("./code/diff")
local Feedback = require("./code/feedback")
local Guide = require("./screens/guide")
local Comments = require("./code/comments")
local GuideComments = require("./guide/comments")
local Shortcuts = require("./shortcuts")

local find_model = ui.shared("diff.find.model", nil :: Diff.FindModel?)
local shared = ui.shared("app.model", nil :: any)
local model = ui.computed(function(): any
	return shared:get()
end)

local function host_dispatch(kind: string, value: any?)
	local row = if string.sub(kind, 1, 8) == "palette_" or string.sub(kind, 1, 5) == "find_"
		then Diff.current_row()
		else nil
	ui.invoke("app.dispatch", { kind = kind, value = value, reading_row = row })
end

local function is_comma(e: KeyEvent): boolean
	return e.key == "," or e.code == "Comma"
end

local function is_o(e: KeyEvent): boolean
	return string.lower(e.key) == "o" or e.code == "KeyO"
end

local function is_p(e: KeyEvent): boolean
	return string.lower(e.key) == "p" or e.code == "KeyP"
end

local function is_w(e: KeyEvent): boolean
	return string.lower(e.key) == "w" or e.code == "KeyW"
end

local function is_f(e: KeyEvent): boolean
	return string.lower(e.key) == "f" or e.code == "KeyF"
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
local settings_shown = ui.shared("app.settings_open", false)
ui.effect(function()
	settings_shown:set(settings_open:get())
end)
local unsaved_text = ui.shared("app.unsaved_text", false)
ui.effect(function()
	local guide_dirty = GuideComments.has_unsaved_text(function() return model:get() end)
	unsaved_text:set(Comments.has_unsaved_text() or guide_dirty)
end)

local project_opening = ui.state("project.opening", false)

local function run_project_action(action: string, arg: any?)
	comparison_open:set(false)
	if project_opening:peek() then
		return
	end
	project_opening:set(true)
	host_dispatch("project_action_started")
	ui.call(action, arg):after(function()
		project_opening:set(false)
	end, function(err: any)
		project_opening:set(false)
		local message = if err == nil then "" else tostring(err)
		if message ~= "" then
			host_dispatch("project_action_failed", message)
		end
	end)
end

local function open_project()
	run_project_action("project.open")
end

local function open_settings()
	comparison_open:set(false)
	host_dispatch("close_pull_request")
	local snapshot = model:peek()
	if snapshot ~= nil and snapshot.palette ~= nil then
		host_dispatch("palette_close")
	end
	settings_open:set(true)
end

local function close_settings()
	if settings_open:peek() then
		host_dispatch("save_guide_rules")
		host_dispatch("save_repo_guide_rules")
		settings_open:set(false)
	end
end

local function dispatch(kind: string, value: any?)
	if kind == "list_revisions" then
		local snapshot = model:peek()
		if not snapshot or not snapshot.code or snapshot.route ~= "workspace" then
			return
		end
		host_dispatch("close_pull_request")
		comparison_workspace = snapshot.code.workspace_key
		comparison_preset = value
		comparison_open:set(true)
	elseif kind == "open_pull_request" then
		comparison_open:set(false)
	elseif kind == "palette_open" or kind == "go_home" or kind == "open_workspace" then
		host_dispatch("close_pull_request")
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
	if kind == "switch_project" then
		run_project_action("project.switch", value)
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

local function pull_request_open(): boolean
	local snapshot = model:peek()
	return snapshot ~= nil
		and type(snapshot.pull_request) == "table"
		and snapshot.pull_request.dialog ~= nil
end

local function dialog_open(): boolean
	if comparison_open:peek() or settings_open:peek() or pull_request_open() then
		return true
	end
	local snapshot = model:peek()
	return snapshot ~= nil and snapshot.palette ~= nil
end

Shortcuts.listen("workspace", function(action: string): boolean
	if action == "toggle_comments" then
		Comments.toggle_list(dispatch)
	elseif action == "open_next_pending" then
		dispatch("open_next_pending")
	else
		dispatch("set_tab", string.sub(action, 5))
	end
	return true
end)

local function on_key(e: KeyEvent): boolean
	-- A text field answers ⌘↵ itself (composers save, the note sends); one that
	-- lets it through, such as the file filter, must not send the review.
	if Feedback.submit_key(e) and not e.editing and not dialog_open() then
		local snapshot = model:peek()
		if snapshot and snapshot.route == "workspace" then
			return Feedback.send_shortcut(e, Feedback.read(snapshot.code), dispatch)
		end
	end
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
		elseif is_f(e) then
			local snapshot = model:peek()
			if
				snapshot ~= nil
				and snapshot.route == "workspace"
				and snapshot.tab == "code"
				and not dialog_open()
				and not comparison_open:peek()
				and not settings_open:peek()
			then
				if not e["repeat"] then
					dispatch("find_open")
				end
				return true
			end
			return false
		end
	end
	if e.ctrl and not e.meta and not e.alt and (e.key == "Tab" or e.code == "Tab") then
		if not e["repeat"] and not dialog_open() then
			local snapshot = model:peek()
			if snapshot ~= nil and snapshot.route == "workspace" then
				dispatch("files_step", if e.shift then -1 else 1)
				return true
			end
		end
		return false
	end
	if e.cmd and not e.shift and not e.alt and (is_p(e) or is_w(e)) then
		if not e["repeat"] and not dialog_open() then
			local snapshot = model:peek()
			if snapshot ~= nil and snapshot.route == "workspace" then
				if is_p(e) then
					dispatch("set_tab", "files")
					FileTree.request_focus()
					return true
				elseif
					snapshot.tab == "files"
					and type(snapshot.files) == "table"
					and type(snapshot.files.file) == "table"
				then
					local path = snapshot.files.file.path
					if type(path) == "string" and path ~= "" then
						dispatch("files_close", path)
						return true
					end
				end
			end
		end
		return false
	end
	if comparison_open:peek() then
		if e.key == "Escape" then
			comparison_open:set(false)
			return true
		end
		return false
	end
	if pull_request_open() then
		if e.key == "Escape" then
			host_dispatch("close_pull_request")
			return true
		end
		return false
	end
	if e.key == "Escape" and settings_open:peek() then
		return true
	end
	if dialog_open() then
		return false
	end
	local snapshot = model:peek()
	if snapshot == nil or snapshot.route ~= "workspace" then
		return false
	end
	local find_open = find_model:peek() ~= nil
	if find_open and e.key == "Escape" then
		dispatch("find_close")
		Diff.request_focus()
		return true
	end
	if find_open and e.cmd and not e.alt and string.lower(e.key) == "g" then
		if not e["repeat"] then
			dispatch(if e.shift then "find_prev" else "find_next")
		end
		return true
	end
	local workspace_action = Shortcuts.resolve("workspace", e)
	if workspace_action ~= nil then
		if workspace_action == "toggle_comments" or snapshot.tab ~= string.sub(workspace_action, 5) then
			Shortcuts.perform("workspace", workspace_action)
		end
		return true
	end
	if snapshot.tab == "guide" then
		return Guide.on_key(function() return snapshot end, dispatch, e)
	elseif snapshot.tab == "code" then
		local action = Shortcuts.resolve("code", e)
		if action == "comment_line" or action == "grow_comment" or action == "shrink_comment" then
			return Shortcuts.perform("code", action)
		end
	end
	return false
end

ui.effect(function()
	local snapshot = model:get()
	local request = if snapshot ~= nil then snapshot.palette_shortcut else nil
	if request == nil then
		return
	end
	ui.after(0, function()
		local current = model:peek()
		if current == nil or current.palette_shortcut == nil or current.palette_shortcut.id ~= request.id then
			return
		end
		local current_target = ui.call_sync("shortcut.current", { id = request.id, reading_row = Diff.current_row() }) == true
		dispatch("palette_shortcut_handled", request.id)
		if not current_target then
			return
		end
		if request.surface == "guide" then
			Guide.shortcut(function() return model:peek() end, dispatch, request.action)
		else
			Shortcuts.perform(request.surface, request.action)
		end
	end)
end)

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

ui.command {
	id = "theme_use_default",
	title = "Usar temas por defecto",
	menu = "Reviu",
	run = function()
		host_dispatch("theme_use_default")
	end,
}

local registered_stamps: { [string]: string } = {}
local registered_names: { [string]: string } = {}
local failed_stamps: { [string]: string } = {}
local applied_theme_key: string? = nil

local function tokens_stamp(tokens: any): string
	if type(tokens) ~= "table" then
		return ""
	end
	local names = {}
	for name in pairs(tokens) do
		table.insert(names, tostring(name))
	end
	table.sort(names)
	local parts = {}
	for _, name in names do
		local value = tokens[name]
		if type(value) == "string" then
			table.insert(parts, `{name}={value}`)
		end
	end
	return table.concat(parts, "\0")
end

local function register_custom(key: string, mode: string, tokens: any): (string?, boolean)
	local base_mode = if mode == "light" then "light" else "dark"
	local stamp = base_mode .. "|" .. tokens_stamp(tokens)
	if registered_stamps[key] == stamp then
		return registered_names[key], false
	end
	if failed_stamps[key] == stamp then
		return nil, false
	end
	local ok, name = pcall(
		Theme.register_custom,
		key,
		base_mode,
		if type(tokens) == "table" then tokens else {}
	)
	if ok and type(name) == "string" then
		local changed = registered_stamps[key] ~= nil
		registered_stamps[key] = stamp
		registered_names[key] = name
		failed_stamps[key] = nil
		return name, changed
	end
	failed_stamps[key] = stamp
	return nil, false
end

ui.effect(function()
	local snapshot = model:get()
	if type(snapshot) ~= "table" then
		return
	end
	local themes = if type(snapshot.themes) == "table" then snapshot.themes else {}
	local custom = if type(themes.custom) == "table" then themes.custom else {}
	local included = if type(themes.included) == "table" then themes.included else {}
	local function find_theme(id: any): any
		if type(id) ~= "string" then
			return nil
		end
		for _, list in { custom, included } do
			for _, theme in list do
				if type(theme) == "table" and theme.id == id then
					return theme
				end
			end
		end
		return nil
	end
	local re_registered = false
	local function register_tracked(key: string, mode: string, tokens: any): string?
		local name, changed = register_custom(key, mode, tokens)
		if changed then
			re_registered = true
		end
		return name
	end
	local function assigned_name(appearance: "dark" | "light"): string
		local id = if appearance == "dark" then themes.dark else themes.light
		local theme = find_theme(id)
		if theme ~= nil and (theme.base == "dark" or theme.base == "light") then
			local name = register_tracked(appearance, theme.base, theme.tokens)
			if name ~= nil then
				return name
			end
		end
		return Theme.for_mode(appearance)
	end
	local ok, choice_mode, target_mode, target_name, dark_name, light_name = pcall(function(): (string, string, string?, string, string)
		local dark = assigned_name("dark")
		local light = assigned_name("light")
		local draft = if type(themes.draft) == "table" then themes.draft else nil
		if draft ~= nil then
			local base = if draft.base == "light" then "light" else "dark"
			local draft_name = register_tracked("draft", base, draft.tokens)
			return "draft", "set", draft_name or Theme.for_mode(base), dark, light
		end
		local choice = if snapshot.theme_choice == "light" or snapshot.theme_choice == "dark"
			then snapshot.theme_choice
			else "system"
		if choice == "system" then
			return "system", "follow", nil, dark, light
		elseif choice == "light" then
			return "light", "set", light, dark, light
		end
		return "dark", "set", dark, dark, light
	end)
	if not ok then
		local mode = if snapshot.theme_choice == "light" then "light" elseif snapshot.theme_choice == "dark" then "dark" else nil
		if mode ~= nil then
			pcall(ui.theme.set, Theme.for_mode(mode))
		else
			pcall(ui.theme.follow_system, { dark = Theme.for_mode("dark"), light = Theme.for_mode("light") })
		end
		return
	end
	local target_key = if target_mode == "follow"
		then `follow:{dark_name}|{light_name}`
		else `set:{target_mode == "draft" and ("draft:" .. tostring(choice_mode)) or tostring(choice_mode)}:{target_name}`
	if applied_theme_key == target_key and not re_registered then
		return
	end
	applied_theme_key = target_key
	local applied = pcall(function()
		if target_mode == "follow" then
			ui.theme.follow_system { dark = dark_name, light = light_name }
		else
			assert(target_name ~= nil)
			ui.theme.set(target_name)
		end
	end)
	if not applied then
		applied_theme_key = nil
		pcall(function()
			if snapshot.theme_choice == "light" then
				ui.theme.set(Theme.for_mode("light"))
			elseif snapshot.theme_choice == "dark" then
				ui.theme.set(Theme.for_mode("dark"))
			else
				ui.theme.follow_system { dark = Theme.for_mode("dark"), light = Theme.for_mode("light") }
			end
		end)
	end
end)

return ui.overlay {
	id = "reviu-root",
	w_full = true,
	h_full = true,
	font = "$font.sans",
	color = "$text.primary",
	text_size = "$font.size.md",
	on_key = on_key,
	shell.view(model, dispatch),
	palette.view(model, dispatch, settings_open),
	settings.view(model, dispatch, settings_open, close_settings),
	comparison.view(model, dispatch, comparison_open, function(): comparison.Choice?
		return comparison_preset
	end, function(): boolean
		local snapshot = model:get()
		return settings_open:get() or (snapshot ~= nil and snapshot.palette ~= nil)
	end),
	pull_request.view(model, dispatch, function(): boolean
		local snapshot = model:get()
		return settings_open:get() or comparison_open:get() or (snapshot ~= nil and snapshot.palette ~= nil)
	end),
	CloseQuestion { model = model, dispatch = host_dispatch },
}
