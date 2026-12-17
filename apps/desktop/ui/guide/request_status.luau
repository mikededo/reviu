--!strict

local Button = require("../ds/button")
require("../ds/theme")

type Dispatch = (string, any?) -> ()

local function guide(read: () -> any): any
	local snapshot = read()
	return if type(snapshot) == "table" then snapshot.guide else nil
end

local M = {}

function M.read(read: () -> any): any
	local view = guide(read)
	return if type(view) == "table" then view.request else nil
end

function M.send(read: () -> any, dispatch: Dispatch)
	local view = guide(read)
	if type(view) == "table" then
		dispatch("request_guide", view.workspace_key)
	end
end

function M.view(read: () -> any, dispatch: Dispatch, centered: boolean?): Node
	local function field(key: string): string
		local request = M.read(read)
		return if type(request) == "table" and type(request[key]) == "string" then request[key] else ""
	end
	local function retryable(): boolean
		return field("state") == "stopped" or field("state") == "failed" or field("state") == "uncertain"
	end
	return ui.row {
		id = "guide-request-status",
		justify = if centered then "center" else "start",
		items = "center",
		gap = "$space.2",
		flex_wrap = true,
		ui.text {
			function(): string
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
			end,
			literal = true,
			wrap = true,
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			align = if centered then "center" else "start",
			color = "$text.secondary",
		},
		ui.show(function(): boolean
			return field("state") ~= "sending" and field("thread_url") ~= ""
		end, function(): Node
			local href = field("thread_url")
			return ui.rich {
				wrap = false,
				text_size = "$font.size.md",
				line_height = "$font.line.md",
				color = "$reviu.accent.ink",
				ui.span { "Ver hilo", literal = true, href = href },
			}
		end),
		ui.show(retryable, function(): Node
			return Button {
				id = "guide-request-again",
				h = 24,
				px = "$space.3",
				py = 0,
				gap = 0,
				shrink = 0,
				items = "center",
				justify = "center",
				rounded = "$radius.full",
				bg = "transparent",
				color = "$reviu.accent.ink",
				cursor = "pointer",
				hover = { bg = "$reviu.accent.soft" },
				active = { bg = "$pressed" },
				focus = { outline = 2, outline_offset = 1, outline_color = "$focus.ring", border = 0 },
				on_click = function()
					M.send(read, dispatch)
				end,
				ui.text { function(): string
					return if field("state") == "failed" then "Reintentar" else "Pedir otra vez"
				end, literal = true, text_size = "$font.size.md", weight = "$font.weight.medium" },
			}
		end),
	}
end

return M
