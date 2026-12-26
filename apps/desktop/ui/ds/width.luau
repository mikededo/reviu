--!strict
require("./theme")

type Limits = { min: number, max: number, compact: number, regular: number }
local specs = ui.call_sync("pane.widths") :: { sidebar: Limits, files: Limits }
local MIN_CONTENT = 240

local pref_sidebar = ui.state("widths.sidebar", nil :: number?)
local pref_files = ui.state("widths.files", nil :: number?)
local live_sidebar = ui.state("widths.sidebar_live", nil :: number?)
local live_files = ui.state("widths.files_live", nil :: number?)
local folded = ui.state("widths.sidebar_fold", 0)
local tree_shown = ui.state("widths.tree_shown", false)

local function window_width(): number
	local width = ui.window.size:get().width
	return if width > 1 then width else math.huge
end

local function compact(): boolean
	return window_width() <= 1260
end

local function as_width(value: any): number?
	return if type(value) == "number" and value > 0 then value else nil
end

local function themed_width(limits: Limits, token: string): number
	local small = compact()
	local value = as_width(ui.theme.get(if small then token .. "Compact" else token))
	return math.clamp(value or (if small then limits.compact else limits.regular), limits.min, limits.max)
end

local function default_sidebar(): number
	return themed_width(specs.sidebar, "reviu.size.sidebar")
end

-- The collapsed sidebar: one row button with the sidebar's side padding.
local function rail(): number
	return (ui.theme.get("reviu.size.sidebarRow") :: number) + 2 * (ui.theme.get("reviu.space.4") :: number)
end

local function default_files(): number
	return themed_width(specs.files, "reviu.size.files")
end

local function budget(): number
	local chrome = (ui.theme.get("space.4") :: number) + 2
	return window_width() - chrome - MIN_CONTENT
end

local function bounded_max(limits: Limits, room: number): number
	return math.clamp(room, limits.min, limits.max)
end

local function wanted_files(): number
	return live_files:get() or pref_files:get() or default_files()
end

local function sidebar_max(): number
	if not tree_shown:get() then
		return bounded_max(specs.sidebar, budget())
	end
	local files = math.clamp(wanted_files(), specs.files.min, bounded_max(specs.files, budget() - specs.sidebar.min))
	return bounded_max(specs.sidebar, budget() - files)
end

local function sidebar(): number
	local width = live_sidebar:get() or pref_sidebar:get() or default_sidebar()
	return math.clamp(width, specs.sidebar.min, sidebar_max())
end

local function files_max(): number
	local expanded = sidebar() - rail()
	return bounded_max(specs.files, budget() - rail() - expanded * (1 - folded:get()))
end

local function files(): number
	return math.clamp(wanted_files(), specs.files.min, files_max())
end

local function set_preferences(sidebar_width: any, files_width: any)
	local sidebar = as_width(sidebar_width)
	local files = as_width(files_width)
	if pref_sidebar:peek() ~= sidebar then
		pref_sidebar:set(sidebar)
	end
	if pref_files:peek() ~= files then
		pref_files:set(files)
	end
end

local function save_sidebar(width: number): number
	local rounded = math.floor(width)
	if rounded <= 0 or rounded == math.floor(default_sidebar()) then
		return 0
	end
	return rounded
end

local function save_files(width: number): number
	local rounded = math.floor(width)
	if rounded <= 0 or rounded == math.floor(default_files()) then
		return 0
	end
	return rounded
end

local function commit_sidebar(width: number): number
	local saved = save_sidebar(width)
	pref_sidebar:set(if saved > 0 then saved else nil)
	return saved
end

local function commit_files(width: number): number
	local saved = save_files(width)
	pref_files:set(if saved > 0 then saved else nil)
	return saved
end

return {
	compact = compact,
	sidebar = sidebar,
	sidebar_min = function(): number
		return specs.sidebar.min
	end,
	sidebar_max = sidebar_max,
	default_sidebar = default_sidebar,
	rail = rail,
	files = files,
	files_min = function(): number
		return specs.files.min
	end,
	files_max = files_max,
	default_files = default_files,
	set_preferences = set_preferences,
	set_tree_shown = function(value: boolean) tree_shown:set(value) end,
	set_sidebar_fold = function(value: number) folded:set(value) end,
	save_sidebar = save_sidebar,
	save_files = save_files,
	commit_sidebar = commit_sidebar,
	commit_files = commit_files,
	reset_sidebar = function(): number
		pref_sidebar:set(nil)
		return 0
	end,
	reset_files = function(): number
		pref_files:set(nil)
		return 0
	end,
	set_sidebar_live = function(width: number?)
		live_sidebar:set(width)
	end,
	set_files_live = function(width: number?)
		live_files:set(width)
	end,
	sidebar_resizing = function(): boolean
		return live_sidebar:get() ~= nil
	end,
	files_resizing = function(): boolean
		return live_files:get() ~= nil
	end,
}
