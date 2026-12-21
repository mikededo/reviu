--!strict

local Tooltip = require("../ds/tooltip")
local IconAction = require("../ds/icon_action")
local Icon = require("../ds/icon")
local InlineAction = require("./inline_action")
require("../ds/theme")

type Dispatch = (string, any?) -> ()

local function guide(read: () -> any): any
	local snapshot = read()
	return if type(snapshot) == "table" then snapshot.guide else nil
end

local function ignore(read: () -> any, dispatch: Dispatch): Node
	return IconAction {
		id = "guide-ignore",
		label = "Ignorar",
		tooltip = "Ignorar",
		icon = Icon.view("x", 14),
		on_click = function()
			local view = guide(read)
			if type(view) == "table" then
				dispatch("ignore_guide_notice", view.workspace_key)
			end
		end,
	}
end

local M = {}

function M.read(read: () -> any): any
	local view = guide(read)
	return if type(view) == "table" then view.request else nil
end

function M.can_request(read: () -> any): boolean
	local request = M.read(read)
	return type(request) ~= "table" or request.state ~= "unavailable"
end

function M.send(read: () -> any, dispatch: Dispatch)
	local view = guide(read)
	if type(view) == "table" and M.can_request(read) then
		dispatch("request_guide", view.workspace_key)
	end
end

function M.view(read: () -> any, dispatch: Dispatch, place: "page" | "center" | "bar"): Node
	local function field(key: string): string
		local request = M.read(read)
		return if type(request) == "table" and type(request[key]) == "string" then request[key] else ""
	end
	local function retryable(): boolean
		return field("state") == "stopped" or field("state") == "failed" or field("state") == "uncertain"
	end
	local function text(): string
		local state = field("state")
		if state == "sending" then
			return "Pidiendo la guía…"
		elseif state == "failed" or state == "uncertain" then
			return field("error")
		elseif state == "stopped" then
			local view = guide(read)
			if type(view) == "table" and view.state == "failed" then
				return `«{field("thread_title")}» ha terminado, pero su guía no se puede leer.`
			end
			return `«{field("thread_title")}» terminó sin guardar la guía.`
		elseif state == "waiting" then
			-- The empty guide has its own place for it.
			local view = guide(read)
			if field("said") ~= "" and type(view) == "table" and view.state ~= "empty" then
				return `«{field("thread_title")}»: {field("said")}`
			end
			return `Pedida a «{field("thread_title")}»`
		end
		return ""
	end
	local one_line = place == "bar"
	return ui.row {
		id = "guide-request-status",
		justify = if place == "center" then "center" else "start",
		items = "center",
		gap = "$space.2",
		flex_wrap = not one_line,
		shrink = 1,
		min_w = 0,
		ui.text {
			text,
			literal = true,
			wrap = not one_line,
			truncate = one_line,
			shrink = 1,
			min_w = 1,
			tooltip = if one_line then Tooltip.view(text) else nil,
			tooltip_delay = Tooltip.delay,
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			align = if place == "center" then "center" else "start",
			color = "$text.secondary",
		},
		ui.show(function(): boolean
			return field("state") ~= "sending" and field("thread_url") ~= ""
		end, function(): Node
			local href = field("thread_url")
			return ui.rich {
				wrap = false,
				shrink = 0,
				text_size = "$font.size.md",
				line_height = "$font.line.md",
				color = "$reviu.accent.ink",
				ui.span { "Abrir hilo", literal = true, href = href },
			}
		end),
		ui.show(retryable, function(): Node
			return InlineAction("guide-request-again", function(): string
				return if field("state") == "failed" then "Reintentar" else "Pedir otra vez"
			end, function()
				M.send(read, dispatch)
			end)
		end),
		ui.show(function(): boolean
			-- One that may have arrived is still awaited.
			return one_line and retryable() and field("state") ~= "uncertain"
		end, function(): Node
			return ignore(read, dispatch)
		end),
	}
end

-- What the reader should know of the guide on screen, in the row of the tabs.
function M.bar(read: () -> any, dispatch: Dispatch): Node
	local function ready(): any
		local view = guide(read)
		return if type(view) == "table" and view.state == "ready" then view else nil
	end
	local function state(): string
		local view = ready()
		if view == nil then
			return ""
		elseif view.request ~= nil and M.can_request(read) then
			return "request"
		end
		return if view.stale_notice == true then "stale" else ""
	end
	return ui.row {
		id = "guide-status",
		grow = 1,
		shrink = 1,
		basis = 0,
		min_w = 0,
		items = "center",
		justify = "end",
		gap = "$space.2",
		pl = "$space.6",
		pr = "$space.6",
		ui.switch(state, {
			request = function(): Node
				return M.view(read, dispatch, "bar")
			end,
			stale = function(): Node
				return ui.row {
					items = "center",
					gap = "$space.2",
					shrink = 1,
					min_w = 0,
					ui.text {
						id = "guide-stale",
						"El código ha cambiado",
						literal = true,
						truncate = true,
						shrink = 1,
						min_w = 1,
						tooltip = Tooltip.view("El código ha cambiado desde que se escribió esta guía"),
						tooltip_delay = Tooltip.delay,
						text_size = "$font.size.md",
						line_height = "$font.line.md",
						color = "$text.secondary",
					},
					ui.show(function(): boolean return M.can_request(read) end, function(): Node
						return InlineAction("guide-update", "Actualizar guía", function()
							M.send(read, dispatch)
						end)
					end),
					ignore(read, dispatch),
				}
			end,
		}),
	}
end

return M
