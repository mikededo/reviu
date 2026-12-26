--!strict
local Action = require("../ds/action")
local Tooltip = require("../ds/tooltip")
local Button = require("../ds/button")
local Icon = require("../ds/icon")
local Metrics = require("../ds/metrics")

local Feedback = {}
type Dispatch = (string, any?) -> ()
type Choice = { id: string?, label: string, status: string, waiting: boolean, selected: boolean }
type Notice = { text: string, url: string?, warning: boolean }
export type Panel = {
	open: boolean,
	ticket: number,
	target: Choice,
	choices: { Choice },
	load_error: string?,
	notice: Notice?,
	sent: Notice?,
	show_empty: boolean,
	count: number,
	send_label: string,
	send_description: string,
	can_copy: boolean,
	can_send: boolean,
	sending: boolean,
}

local RING: Styles = { outline = 2, outline_offset = -2, outline_color = "$focus.ring" }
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

local function open_link(url: string, on_open: ((string) -> boolean)?): Node
	return ui.rich {
		id = "feedback-open-thread",
		on_link_open = on_open,
		text_size = "$reviu.font.size.12",
		color = "$reviu.accent.ink",
		ui.span { "Abrir hilo", href = url },
	}
end

local function notice_row(value: Notice, read: () -> Panel?, dispatch: Dispatch): Node
	return ui.row {
		id = "feedback-notice",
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
			if value.url then open_link(value.url, function(url: string): boolean
				local panel = read()
				if panel then
					dispatch("feedback_thread_opened", { ticket = panel.ticket, url = url })
				end
				return true
			end) else nil,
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
			label = function(): string
				return if target().selected then `Cambiar hilo: {target().label}` else target().label
			end,
			expanded = menu,
			w = function(): string return if target().selected then "auto" else "100%" end,
			min_w = 0,
			h = "$reviu.space.9",
			px = "$space.4",
			py = 0,
			gap = "$space.3",
			items = "center",
			border = 1,
			border_color = function(): string return if target().selected then "transparent" else "$border.strong" end,
			bg = function(): string
				if menu:get() then
					return "$hover"
				end
				return if target().selected then "transparent" else "$surface.raised"
			end,
			hover = { bg = "$hover" },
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
			ui.show(function(): boolean return target().selected end, function(): Node
				return ui.text { "Cambiar", color = "$text.secondary", text_size = "$reviu.font.size.12" }
			end, function(): Node
				return ui.row {
					w_full = true, items = "center", gap = "$space.3",
					choice_text(target),
					Icon.view("caret-down", 12, "$text.secondary"),
				}
			end),
		},
		placement = { side = "top", align = "end", offset = MENU_OFFSET },
		match_anchor_width = true,
		min_w = "$reviu.size.filesCompact",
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
					hover = { bg = "$hover" },
					active = { bg = "$pressed" },
					focus = { bg = "$hover", border = 0 },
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
			if sent.url then open_link(sent.url, nil) else nil,
		}
	end)
end

local function send(panel: Panel?, dispatch: Dispatch)
	if panel and panel.open and panel.can_send then
		dispatch("feedback_send", panel.ticket)
	end
end

function Feedback.submit_key(e: KeyEvent): boolean
	return e.key == "Enter" and e.cmd and not e.shift and not e.alt and not (e.ctrl and e.meta)
end

function Feedback.send_shortcut(e: KeyEvent, panel: Panel?, dispatch: Dispatch): boolean
	if not Feedback.submit_key(e) or not panel or not panel.open then return false end
	if not e["repeat"] then send(panel, dispatch) end
	return true
end

local function listing_error(read: () -> Panel?, dispatch: Dispatch): Node
	return ui.column {
		w_full = true,
		items = "start",
		ui.text {
			id = "feedback-load-error",
			function(): string
				local panel = read()
				return if panel then panel.load_error or "" else ""
			end,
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
			on_click = function()
				local panel = read()
				if panel then dispatch("feedback_retry_candidates", panel.ticket) end
			end,
		},
	}
end

local function notices(read: () -> Panel?, dispatch: Dispatch): Node
	return ui.show(function(): boolean
		local panel = read()
		return panel ~= nil and (panel.load_error ~= nil or panel.notice ~= nil)
	end, function(): Node
		return ui.scroll {
			id = "feedback-notices",
			w_full = true,
			max_h = Metrics.notices,
			scrollbar = false,
			ui.column {
				w_full = true,
				gap = "$reviu.space.compact",
				ui.show(function(): boolean
					local panel = read()
					return panel ~= nil and panel.load_error ~= nil
				end, function(): Node return listing_error(read, dispatch) end),
				ui.presence(function(): string?
					local panel = read()
					local notice = if panel then panel.notice else nil
					return if notice then `{notice.text}|{notice.url or ""}|{tostring(notice.warning)}` else nil
				end, function(): Node
					local panel = read()
					local notice = if panel then panel.notice else nil
					return if notice then notice_row(notice, read, dispatch) else ui.div {}
				end),
			},
		}
	end)
end

function Feedback.footer(read: () -> Panel?, message: () -> string, dispatch: Dispatch): Node
	local copied = ui.use_state(false)
	local cancel_hint: (() -> ())? = nil
	local function target(): Choice
		local panel = read()
		return if panel then panel.target else NO_THREAD
	end
	local function enabled(): boolean
		local panel = read()
		return panel ~= nil and panel.can_send
	end
	local function send_description(): string
		local panel = read()
		return if panel then panel.send_description else ""
	end
	return ui.column {
		id = "feedback-footer",
		w_full = true,
		shrink = 0,
		px = "$space.6",
		pt = "$space.5",
		pb = "$reviu.size.contentInset",
		gap = "$reviu.space.compact",
		border_sides = { 1, 0, 0, 0 },
		border_color = "$border",
		ui.show(function(): boolean
			local panel = read()
			return panel ~= nil and panel.sent == nil
		end, function(): Node
			return ui.column {
				w_full = true,
				gap = "$reviu.space.compact",
				notices(read, dispatch),
				ui.row {
					w_full = true,
					items = "center",
					gap = "$space.4",
					ui.show(function(): boolean return target().selected end, function(): Node
						return ui.row {
							grow = 1,
							min_w = 0,
							items = "center",
							gap = "$space.3",
							ui.text { "Enviar a", shrink = 0, text_size = "$font.size.md" },
							ui.text {
								function(): string return target().label end,
								literal = true,
								min_w = 0,
								truncate = true,
								text_size = "$font.size.md",
								weight = "$font.weight.medium",
							},
							ui.text {
								function(): string return target().status end,
								literal = true,
								shrink = 0,
								text_size = "$font.size.sm",
								color = function(): string
									return if target().waiting then "$warning" else "$text.tertiary"
								end,
							},
						}
					end),
					picker(read, dispatch),
				},
			}
		end),
		ui.row {
			w_full = true,
			items = "center",
			gap = "$space.4",
			ui.text {
				id = "feedback-copy-hint",
				function(): string return if copied:get() then "Copiado" else "" end,
				live = "polite",
				grow = 1,
				min_w = 0,
				text_size = "$reviu.font.size.12",
				color = "$text.tertiary",
			},
			Button {
				id = "feedback-copy",
				h = "$reviu.space.9",
				px = "$space.5",
				py = 0,
				items = "center",
				border = 1,
				border_color = "$border.strong",
				color = "$text.secondary",
				bg = "transparent",
				hover = { bg = "$hover" },
				active = { bg = "$pressed" },
				focus = RING,
				cursor = "pointer",
				disabled = function(): boolean
					local panel = read()
					return panel == nil or not panel.can_copy
				end,
				on_click = function()
					if ui.clipboard.write(message()) then
						if cancel_hint then cancel_hint() end
						copied:set(true)
						cancel_hint = ui.after(1500, function() copied:set(false) end)
					end
				end,
				ui.text { "Copiar", text_size = "$font.size.md" },
			},
			Button {
				id = "feedback-send",
				h = "$reviu.space.9",
				px = "$space.5",
				py = 0,
				gap = "$space.4",
				items = "center",
				cursor = "pointer",
				border = 1,
				border_color = function(): string return if enabled() then "$reviu.mine.line" else "transparent" end,
				bg = function(): string return if enabled() then "$reviu.mine.bg" else "$surface.raised" end,
				color = function(): string return if enabled() then "$reviu.mine.text" else "$text.secondary" end,
				hover = { bg = "$reviu.mine.line", border_color = "$reviu.mine" },
				active = { opacity = 0.82 },
				focus = RING,
				disabled = function(): boolean return not enabled() end,
				description = send_description,
				tooltip = ui.show(function(): boolean
					return send_description() ~= ""
				end, Tooltip.view(send_description)),
				on_click = function() send(read(), dispatch) end,
				Icon.view("send", 13),
				ui.text {
					id = "feedback-send-label",
					function(): string
						local panel = read()
						return if panel then panel.send_label else ""
					end,
					text_size = "$font.size.md",
					weight = "$font.weight.medium",
				},
				ui.text { "⌘↵", font = "$font.mono", text_size = "$font.size.sm", opacity = 0.7 },
			},
		},
	}
end

return Feedback
