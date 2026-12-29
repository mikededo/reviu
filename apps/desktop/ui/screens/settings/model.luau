--!strict
-- Read-only projections the settings pages share. Everything tolerates a
-- missing or unreadable model so the modal still renders around it.

local Theme = require("../../ds/theme")

export type Draft = {
	name: string,
	base: string,
	is_new: boolean,
	dirty: boolean,
	name_error: string?,
	can_save: boolean,
	filter: string,
	tokens: { [string]: string }?,
	groups: { any }?,
}

export type CustomTheme = {
	id: string,
	name: string,
	base: string,
	tokens: { [string]: string }?,
}

export type Offered = {
	kind: "base" | "included" | "custom",
	id: string?,
}

local M = {}

function M.snapshot(read: () -> any): any
	local ok, value = pcall(read)
	if ok and type(value) == "table" then
		return value
	end
	return {}
end

function M.themes(read: () -> any): any
	local snapshot = M.snapshot(read)
	local themes = snapshot.themes
	if type(themes) == "table" then
		return themes
	end
	return {}
end

function M.custom(read: () -> any): { CustomTheme }
	local themes = M.themes(read)
	if type(themes.custom) == "table" then
		return themes.custom
	end
	return {}
end

function M.included(read: () -> any): { CustomTheme }
	local themes = M.themes(read)
	if type(themes.included) == "table" then
		return themes.included
	end
	return {}
end

-- The themes of one appearance in the order the model lists them. Without a
-- model only the base theme is left to offer.
function M.offered(read: () -> any, base: string): { Offered }
	local offered = M.themes(read).offered
	if type(offered) == "table" and type(offered[base]) == "table" then
		return offered[base]
	end
	return { { kind = "base" } }
end

function M.draft(read: () -> any): Draft?
	local themes = M.themes(read)
	local draft = themes.draft
	if type(draft) == "table" then
		return draft
	end
	return nil
end

function M.base_name(base: string): string
	return if base == "light" then "GitHub Light" else "Zeron Dark"
end

function M.default_string(base: string, name: string): string
	local ok, value = pcall(Theme.default, if base == "light" then "light" else "dark", name)
	if ok and value ~= nil then
		return tostring(value)
	end
	return ""
end

function M.draft_tokens(draft: Draft?): { [string]: string }
	if draft == nil or type(draft.tokens) ~= "table" then
		return {}
	end
	return draft.tokens :: { [string]: string }
end

function M.draft_token_text(draft: Draft?, name: string): string
	if draft == nil then
		return ""
	end
	local tokens = M.draft_tokens(draft)
	local value = tokens[name]
	if type(value) == "string" then
		return value
	end
	return M.default_string(draft.base, name)
end

function M.is_overridden(draft: Draft?, name: string): boolean
	if draft == nil then
		return false
	end
	local tokens = M.draft_tokens(draft)
	return type(tokens[name]) == "string"
end

function M.effective_token(base: string, tokens: { [string]: string }?, name: string): string
	if type(tokens) == "table" and type(tokens[name]) == "string" then
		return tokens[name] :: string
	end
	return M.default_string(base, name)
end

function M.token_id(name: string): string
	return "settings-token-" .. string.gsub(name, "[^%w]+", "-")
end

function M.worn_name(snapshot: any): string
	local themes = snapshot.themes
	if type(themes) == "table" then
		local draft = themes.draft
		if type(draft) == "table" and type(draft.name) == "string" then
			return draft.name
		end
		local kind = snapshot.theme == "light" and "light" or "dark"
		local assigned = if kind == "light" then themes.light else themes.dark
		if type(assigned) == "string" then
			for _, key in { "custom", "included" } do
				local list = themes[key]
				if type(list) == "table" then
					for _, theme in list do
						if type(theme) == "table" and theme.id == assigned and type(theme.name) == "string" then
							return theme.name
						end
					end
				end
			end
		end
		return M.base_name(kind)
	end
	return M.base_name(if snapshot.theme == "light" then "light" else "dark")
end

return M
