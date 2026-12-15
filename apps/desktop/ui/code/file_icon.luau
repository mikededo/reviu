--!strict
-- Language icon and tint, mirroring the mockup's FILE_ICONS table.

local Icon = require("../ds/icon")

export type IconName = Icon.Name

local M = {}

local function ends(text: string, suffix: string): boolean
	return #text >= #suffix and string.sub(text, -#suffix) == suffix
end

local function is_lock(name: string): boolean
	if name == "lock" or string.sub(name, 1, 5) == "lock." then
		return true
	end
	local at = string.find(name, "lock", 1, true)
	while at do
		local before = if at == 1 then "" else string.sub(name, at - 1, at - 1)
		local after = string.sub(name, at + 4, at + 4)
		local before_ok = before == "" or before == "/" or before == "." or before == "-"
		local after_ok = after == "." or after == ""
		if before_ok and after_ok then
			return true
		end
		at = string.find(name, "lock", at + 1, true)
	end
	return false
end

local function extension(name: string): string?
	return string.match(name, "%.([^%.]+)$")
end

local function icon_for(name: string): (IconName, string)
	local lower = string.lower(name)
	if is_lock(lower) then
		return "file", "gray"
	end
	local ext = extension(lower)
	if ext == "tsx" then
		return "file-tsx", "cyan"
	elseif ext == "ts" then
		return "file-ts", "blue"
	elseif ext == "jsx" then
		return "file-jsx", "cyan"
	elseif ext == "js" or ext == "cjs" or ext == "mjs" then
		return "file-js", "yellow"
	elseif ext == "css" or ext == "scss" then
		return "file-css", "violet"
	elseif ext == "html" or ext == "htm" then
		return "file-html", "orange"
	elseif ext == "py" then
		return "file-py", "blue"
	elseif ext == "rs" then
		return "file-rs", "orange"
	elseif ext == "sql" then
		return "file-sql", "green"
	elseif ext == "vue" then
		return "file-vue", "green"
	elseif ext == "md" or ext == "mdx" then
		return "file-md", "gray"
	elseif ext == "c" or ext == "h" then
		return "file-c", "blue"
	elseif ext == "cpp" or ext == "cc" or ext == "hpp" then
		return "file-cpp", "blue"
	elseif ext == "csv" then
		return "file-csv", "green"
	elseif ext == "svg" then
		return "file-svg", "orange"
	elseif ext == "txt" then
		return "file-txt", "gray"
	elseif ext == "json" then
		return "file-code", "yellow"
	elseif ext == "toml" then
		return "file-code", "orange"
	elseif ext == "yaml" or ext == "yml" then
		return "file-code", "red"
	end
	return "file-code", "gray"
end

function M.view(name: string, size: number?): Node
	local icon, hue = icon_for(name)
	return Icon.view(icon, size or 14, `$reviu.hue.{hue}`)
end

return M
