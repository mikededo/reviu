--!strict
require("./theme")

local function compact(): boolean
	local width = ui.window.size:get().width
	return width > 1 and width <= 1260
end

local function sidebar(): number
	return ui.theme.get(if compact() then "reviu.size.sidebarCompact" else "reviu.size.sidebar") :: number
end

-- The collapsed sidebar: one row button with the sidebar's side padding.
local function rail(): number
	return (ui.theme.get("reviu.size.sidebarRow") :: number) + 2 * (ui.theme.get("reviu.space.4") :: number)
end

local function files(): number
	return ui.theme.get(if compact() then "reviu.size.filesCompact" else "reviu.size.files") :: number
end

return { compact = compact, sidebar = sidebar, rail = rail, files = files }
