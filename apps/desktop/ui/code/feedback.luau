--!strict
local Action = require("../ds/action")
local Button = require("../ds/button")
local Icon = require("../ds/icon")

local Feedback = {}
type Dispatch = (string, any?) -> ()
type Choice = { id: string?, label: string, status: string, waiting: boolean, selected: boolean }
type Notice = { text: string, url: string?, warning: boolean }
type Panel = {
	open: boolean,
	ticket: number,
	target: Choice,
	choices: { Choice },
	load_error: string?,
	notice: Notice?,
	sent: Notice?,
	pending: boolean,
	count: number,
	send_label: string,
	can_send: boolean,
	sending: boolean,
}

local RING: Styles = { outline = 2, outline_offset = -2, outline_color = "$focus.ring" }
local PICKER_HEIGHT = ui.raw(40, "height of the mockup's thread picker")
local MENU_OFFSET = 4
local NO_THREAD: Choice = { label = "", status = "", waiting = false, selected = false }

function Feedback.read(code: any): Panel?
	return if type(code) == "table" then code.feedback else nil
end

local function choice_text(read: () -> Choice): Node
	return ui.column {
		grow = 1,
		min_w = 0,
		ui.text {
			function(): string return read().label end,
			literal = true,
			w_full = true,
			truncate = true,
			text_size = "$reviu.font.size.12",
			weight = "$font.weight.medium",
		},
		ui.show(function(): boolean return read().status ~= "" end, function(): Node
			return ui.text {
				function(): string return read().status end,
				literal = true,
				w_full = true,
				truncate = true,
				text_size = "$font.size.sm",
				color = function(): string return if read().waiting then "$warning" else "$text.tertiary" end,
			}
		end),
	}
end

local function open_link(url: string): Node
	return ui.rich {
		id = "feedback-open-thread",
		text_size = "$reviu.font.size.12",
		color = "$reviu.mine.text",
		ui.span { "Abrir hilo", href = url },
	}
end

local function notice_row(value: Notice, id: string): Node
	return ui.row {
		id = id,
		w_full = true,
		items = "start",
		gap = "$space.4",
		px = "$reviu.space.compact",
		py = "$space.4",
		bg = if value.warning then "$reviu.warn.bg" else "$surface.sunken",
		border = if value.warning then 1 else 0,
		border_color = "$reviu.warn.line",
		rounded = "$radius.lg",
		Icon.view("warning", 14, if value.warning then "$warning" else "$text.tertiary"),
		ui.column {
			grow = 1,
			min_w = 0,
			gap = "$space.2",
			ui.text {
				value.text,
				literal = true,
				w_full = true,
				wrap = true,
				text_size = "$reviu.font.size.12",
				color = "$text.secondary",
			},
			if value.url then open_link(value.url) else nil,
		},
	}
end

local function picker(read: () -> Panel?, dispatch: Dispatch): Node
	local menu = ui.use_state(false)
	local last_ticket: number? = nil
	local choices = ui.computed(function(): { Choice }
		local panel = read()
		return if panel then panel.choices else {}
	end)
	local function target(): Choice
		local panel = read()
		return if panel then panel.target else NO_THREAD
	end
	ui.effect(function()
		local panel = read()
		if not panel or panel.ticket ~= last_ticket or not panel.open or panel.sending or panel.sent ~= nil then
			menu:set(false)
		end
		last_ticket = if panel then panel.ticket else nil
	end)
	return ui.menu {
		open = menu,
		label = "Enviar al hilo",
		anchor = Button {
			id = "feedback-picker",
			label = function(): string return `Enviar al hilo: {target().label}` end,
			expanded = menu,
			w_full = true,
			h = PICKER_HEIGHT,
			px = "$reviu.space.compact",
			py = 0,
			gap = "$space.4",
			items = "center",
			rounded = "$radius.lg",
			border = 1,
			border_color = "$border.strong",
			bg = "$surface.raised",
			hover = { border_color = "$text.tertiary" },
			active = { bg = "$pressed" },
			focus = RING,
			cursor = "pointer",
			disabled = function(): boolean
				local panel = read()
				return panel == nil or panel.sending
			end,
			on_click = ui.toggle(menu),
			on_key = function(e: KeyEvent): boolean
				if e.key == "ArrowDown" or e.key == "ArrowUp" then
					menu:set(true)
					return true
				end
				return false
			end,
			choice_text(target),
			Icon.view("caret-down", 12, "$text.secondary"),
		},
		placement = { side = "bottom", align = "start", offset = MENU_OFFSET },
		match_anchor_width = true,
		bg = "$surface.raised",
		border = 1,
		border_color = "$border.strong",
		rounded = "$radius.lg",
		shadow = "$shadow.md",
		p = "$space.2",
		build = function(): Node
			return ui.each(choices, function(choice: Choice, index: number): Node
				local panel = read()
				local ticket = if panel then panel.ticket else 0
				return ui.menu_item {
					id = if choice.id then `feedback-choice-{index}` else "feedback-new-thread",
					label = if choice.status == "" then choice.label else `{choice.label}, {choice.status}`,
					px = "$space.4",
					py = "$space.3",
					gap = "$space.4",
					rounded = "$radius.md",
					on_click = function()
						dispatch("feedback_choose", { ticket = ticket, id = choice.id })
					end,
					choice_text(function(): Choice return choice end),
					if choice.selected then Icon.view("check", 12, "$reviu.accent.ink") else nil,
				}
			end, {
				key = function(choice: Choice): string
					local panel = read()
					return `{if panel then panel.ticket else 0}|{if choice.id then "thread:" .. choice.id else "new"}|{choice.label}|{choice.status}|{tostring(choice.selected)}`
				end,
			})
		end,
	}
end

function Feedback.targets(read: () -> Panel?, dispatch: Dispatch): Node
	return ui.show(function(): boolean
		local panel = read()
		return panel ~= nil and panel.sent == nil
	end, function(): Node
		return ui.column {
			w_full = true,
			shrink = 0,
			pt = "$space.3",
			gap = "$space.3",
			ui.text {
				"ENVIAR AL HILO",
				color = "$text.tertiary",
				text_size = "$font.size.xs",
				weight = "$font.weight.semibold",
				letter_spacing = ui.raw(0.6, "mockup tracking of the uppercase section label"),
			},
			picker(read, dispatch),
			ui.presence(function(): string?
				local panel = read()
				return if panel then panel.load_error else nil
			end, function(error: string): Node
				return ui.column {
					w_full = true,
					items = "start",
					ui.text {
						id = "feedback-load-error",
						error,
						w_full = true,
						wrap = true,
						literal = true,
						text_size = "$reviu.font.size.12",
						color = "$text.secondary",
					},
					Action {
						id = "feedback-retry-list",
						text = "Reintentar",
						tone = "inline",
						color = "$reviu.mine.text",
						on_click = function()
							local panel = read()
							if panel then dispatch("feedback_retry_candidates", panel.ticket) end
						end,
					},
				}
			end),
			ui.presence(function(): string?
				local panel = read()
				local value = if panel then panel.notice else nil
				return if value then `{value.text}|{value.url or ""}|{tostring(value.warning)}` else nil
			end, function(): Node
				local panel = read()
				local value = if panel then panel.notice else nil
				return if value then notice_row(value, "feedback-notice") else ui.div {}
			end),
		}
	end)
end

function Feedback.sent(read: () -> Panel?): Node
	return ui.presence(function(): string?
		local panel = read()
		local sent = if panel then panel.sent else nil
		return if sent then `{sent.text}|{sent.url or ""}` else nil
	end, function(): Node
		local panel = read()
		local sent = if panel then panel.sent else nil
		if not sent then return ui.div {} end
		return ui.column {
			w_full = true,
			pt = "$space.4",
			pb = "$space.5",
			gap = "$space.3",
			Icon.view("check-circle", 20, "$success"),
			ui.text {
				id = "feedback-sent",
				sent.text,
				literal = true,
				w_full = true,
				truncate = true,
				text_size = "$font.size.md",
				color = "$text.primary",
			},
			if sent.url then open_link(sent.url) else nil,
		}
	end)
end

function Feedback.footer(read: () -> Panel?, dispatch: Dispatch): Node
	local function enabled(): boolean
		local panel = read()
		return panel ~= nil and panel.can_send
	end
	return ui.row {
		id = "feedback-footer",
		w_full = true,
		shrink = 0,
		px = "$reviu.size.contentInset",
		py = "$reviu.space.compact",
		items = "center",
		justify = "end",
		border_sides = { 1, 0, 0, 0 },
		border_color = "$border",
		ui.button {
			id = "feedback-send",
			h = "$control.height",
			rounded = "$radius.full",
			px = "$reviu.space.compact",
			py = 0,
			gap = "$space.3",
			items = "center",
			cursor = "pointer",
			bg = function(): string return if enabled() then "$reviu.primary.bg" else "$surface.raised" end,
			color = function(): string return if enabled() then "$reviu.primary.text" else "$text.secondary" end,
			hover = { bg = "$reviu.primary.hover" },
			active = { opacity = 0.82 },
			focus = RING,
			dim = false,
			disabled = function(): boolean return not enabled() end,
			on_click = function()
				local panel = read()
				if panel then dispatch("feedback_send", panel.ticket) end
			end,
			Icon.view("send", 14),
			ui.text {
				id = "feedback-send-label",
				function(): string
					local panel = read()
					return if panel then panel.send_label else "Enviar"
				end,
				text_size = "$reviu.font.size.12",
				weight = "$font.weight.semibold",
			},
			ui.show(function(): boolean
				local panel = read()
				return panel ~= nil and panel.count > 0
			end, function(): Node
				return ui.text {
					id = "feedback-send-count",
					function(): string
						local panel = read()
						return tostring(if panel then panel.count else 0)
					end,
					px = "$space.2",
					rounded = "$radius.sm",
					bg = "$pressed",
					text_size = "$font.size.sm",
					font = "$font.mono",
				}
			end),
		},
	}
end

return Feedback
