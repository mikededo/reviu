--!strict
-- Local draft comments: inline cards under the anchored diff lines, a side
-- panel listing every draft, and one docked composer for new and edited text.

local Icon = require("../ds/icon")
local Empty = require("../ds/empty")
require("../ds/theme")

type Dispatch = (string, any?) -> ()

export type Target = {
	workspace_key: string,
	workspace: string,
	head: string,
	base: string,
	path: string,
	side: string,
	line: number,
}

local RING: Styles = {
	outline = 2,
	outline_color = "$focus.ring",
	outline_offset = 1,
	border = 0,
}

local BUTTON_PX = ui.raw(10, "button horizontal inset shared with the app's header actions")
local COMPOSER_W = ui.raw(720, "maximum width of the docked comment editor")
local COMPOSER_INPUT_H = ui.raw(72, "compact multi-line composer field")
local COMPOSER_RISE: number = 8
local PANEL_W: number = (ui.theme.get("reviu.size.panel") :: number?) or 448
local Button = require("../ds/button")
local progress = require("../ds/progress")
local panel_progress = ui.state("comments.panel_progress", 0)
local composer_progress = ui.state("comments.composer_progress", 0)
local list_open = ui.state("comments.list_open", false)
local scope_key = ui.state("comments.scope_key", "")
local sessions = ui.state("comments.sessions", {} :: { [string]: any })
local target_state = ui.state("comments.target", nil :: any)
local closing_target = ui.state("comments.closing_target", nil :: any)
local body_state = ui.state("comments.body", "")
local preview = ui.state("comments.range_preview", nil :: any)
local selection = ui.state("comments.selection", nil :: any)
local anchor = ui.state("comments.anchor", nil :: any)
local pending_state = ui.state("comments.pending_save", nil :: any)
local input_ref = ui.ref()
local M = {}

local panel_return_focus: any = nil
local composer_return_focus: any = nil

progress(panel_progress, function(): boolean
	return list_open:get()
end)

progress(composer_progress, function(): boolean
	local key = scope_key:get()
	local target = target_state:get()
	return key ~= "" and type(target) == "table" and target.workspace_key == key
end)

ui.effect(function()
	if composer_progress:get() == 0 and target_state:get() == nil then
		closing_target:set(nil)
		body_state:set("")
	end
end)

local function snapshot_key(snapshot: any): string
	if type(snapshot) == "table" and type(snapshot.workspace_key) == "string" then
		return snapshot.workspace_key
	end
	return ""
end

local parked: any = nil

local function capture_composer(): any
	return {
		target = target_state:peek(),
		body = if target_state:peek() ~= nil then body_state:peek() else "",
		selection = selection:peek(),
		anchor = anchor:peek(),
		pending = pending_state:peek(),
	}
end

local function restore_composer(session: any)
	composer_return_focus = nil
	closing_target:set(nil)
	target_state:set(session.target)
	body_state:set(session.body or "")
	selection:set(session.selection)
	anchor:set(session.anchor)
	pending_state:set(session.pending)
end

local function activate_scope(key: string)
	local previous = scope_key:peek()
	if key == "" or previous == key then
		return
	end
	if previous ~= "" then
		local session = capture_composer()
		session.parked = parked
		sessions:set_key(previous, session)
	end
	local session = sessions:peek()[key] or {}
	scope_key:set(key)
	parked = session.parked
	restore_composer(session)
end

local function drafts_of(snapshot: any): { any }
	if type(snapshot) ~= "table" then
		return {}
	end
	local drafts = snapshot.drafts
	if type(drafts) ~= "table" then
		return {}
	end
	return drafts :: any
end

local function range_label(side: any, start: any, finish: any): string
	if type(start) ~= "number" then
		return ""
	end
	local first = math.floor(start)
	local last = if type(finish) == "number" and finish ~= start then math.floor(finish) else nil
	local text = if last then `L{first}–L{last}` else `L{first}`
	if side == "old" then
		return `{text} (anterior)`
	end
	return text
end

local function draft_range(draft: any): string
	return range_label(draft.side, draft.start, draft["end"])
end

local function draft_path(draft: any): string
	return if type(draft.path) == "string" then draft.path else ""
end

local function draft_body(draft: any): string
	return if type(draft.body) == "string" then draft.body else ""
end

local function draft_key(draft: any): string
	return `{draft.id}|{draft.side}|{draft_path(draft)}|{tostring(draft.start)}|{tostring(draft["end"])}|{tostring(draft.outdated)}|{draft_body(draft)}`
end

local function draft_label(draft: any, outdated_prefix: boolean): string
	local range = draft_range(draft)
	local path = draft_path(draft)
	local prefix = if outdated_prefix and draft.outdated == true then "Borrador desactualizado" else "Borrador"
	if range ~= "" and path ~= "" then
		return `{prefix} en {path} · {range}`
	elseif path ~= "" then
		return `{prefix} en {path}`
	elseif range ~= "" then
		return `{prefix} · {range}`
	end
	return prefix
end

local function target_range(target: any): string
	if type(target) ~= "table" then
		return ""
	end
	if type(target.start) == "number" then
		return range_label(target.side, target.start, target["end"])
	end
	if type(target.line) == "number" then
		return range_label(target.side, target.line, target.line)
	end
	return ""
end

local function target_label(target: any): string
	local path = if type(target) == "table" and type(target.path) == "string" then target.path else ""
	local range = target_range(target)
	if path ~= "" and range ~= "" then
		return `{path} · {range}`
	elseif path ~= "" then
		return path
	end
	return range
end

local function target_at(row: any, side: string, origin: number?): Target?
	if type(row) ~= "number" or (side ~= "old" and side ~= "new") then
		return nil
	end
	local ok, value = pcall(function()
		return ui.call_sync("diff.target", { row = row, side = side, origin = origin })
	end)
	if not ok or type(value) ~= "table" then
		return nil
	end
	local raw = value :: any
	if type(raw.workspace_key) ~= "string" or raw.workspace_key == "" then
		return nil
	end
	if type(raw.workspace) ~= "string" or type(raw.head) ~= "string" then
		return nil
	end
	if type(raw.path) ~= "string" or type(raw.line) ~= "number" then
		return nil
	end
	if raw.side ~= "old" and raw.side ~= "new" then
		return nil
	end
	local base = ""
	if raw.base ~= nil then
		if type(raw.base) ~= "string" then
			return nil
		end
		base = raw.base
	end
	return {
		workspace_key = raw.workspace_key,
		workspace = raw.workspace,
		head = raw.head,
		base = base,
		path = raw.path,
		side = raw.side,
		line = math.floor(raw.line),
	}
end

local function same_target(first: any, second: any): boolean
	if type(first) ~= "table" or type(second) ~= "table" then
		return false
	end
	return first.workspace_key == second.workspace_key
		and first.workspace == second.workspace
		and first.head == second.head
		and first.base == second.base
		and first.path == second.path
		and first.side == second.side
end

local function remember_composer_focus()
	if composer_return_focus == nil then
		composer_return_focus = ui.focus_snapshot()
	end
end

local function close_composer()
	closing_target:set(target_state:peek())
	target_state:set(nil)
	selection:set(nil)
	anchor:set(nil)
	pending_state:set(nil)
	local snapshot = composer_return_focus
	composer_return_focus = nil
	if snapshot ~= nil then
		snapshot:restore()
	end
end

local function trim_body(body: string): string
	-- Use the same Unicode whitespace rules as draft persistence.
	return ui.call_sync("draft.trim", body)
end

local function workspace_of(snapshot: any): string
	if type(snapshot) == "table" and type(snapshot.workspace) == "string" then
		return snapshot.workspace :: string
	end
	return ""
end

local function begin_edit(draft: any, workspace: string, workspace_key: string)
	if type(draft) ~= "table" or type(draft.id) ~= "string" or workspace == "" or workspace_key == "" then
		return
	end
	activate_scope(workspace_key)
	if type(target_state:peek()) == "table" then
		return
	end
	selection:set(nil)
	anchor:set(nil)
	pending_state:set(nil)
	body_state:set(draft_body(draft))
	target_state:set({
		mode = "edit",
		id = draft.id,
		workspace_key = workspace_key,
		workspace = workspace,
		path = draft_path(draft),
		side = draft.side,
		start = draft.start,
		["end"] = draft["end"],
		outdated = draft.outdated == true,
	})
	remember_composer_focus()
end

local function delete_draft(draft: any, read: () -> any, dispatch: Dispatch)
	local snapshot = read()
	local workspace = workspace_of(snapshot)
	local workspace_key = snapshot_key(snapshot)
	if
		workspace == ""
		or workspace_key == ""
		or type(draft) ~= "table"
		or type(draft.id) ~= "string"
	then
		return
	end
	dispatch("delete_draft", {
		workspace = workspace,
		workspace_key = workspace_key,
		id = draft.id,
	})
end

local function edit_draft(draft: any, read: () -> any)
	local snapshot = read()
	begin_edit(draft, workspace_of(snapshot), snapshot_key(snapshot))
end

local function seen_draft_ids(snapshot: any): { [string]: boolean }
	local seen: { [string]: boolean } = {}
	for _, draft in drafts_of(snapshot) do
		if type(draft) == "table" and type(draft.id) == "string" then
			seen[draft.id] = true
		end
	end
	return seen
end

local function try_save(read: () -> any, dispatch: Dispatch)
	local target = target_state:peek()
	if type(target) ~= "table" then
		return
	end
	local snapshot = read()
	local snap = if type(snapshot) == "table" then (snapshot :: any) else {}
	local workspace_key = snapshot_key(snap)
	if
		workspace_key == ""
		or target.workspace_key ~= workspace_key
		or snap.workspace ~= target.workspace
	then
		return
	end
	local body = body_state:peek()
	local trimmed = trim_body(body)
	if trimmed == "" then
		return
	end
	if target.mode == "edit" then
		local seen = seen_draft_ids(snap)
		dispatch("edit_draft", {
			workspace = target.workspace,
			workspace_key = workspace_key,
			id = target.id,
			body = body,
		})
		pending_state:set({
			mode = "edit",
			workspace = target.workspace,
			workspace_key = workspace_key,
			id = target.id,
			body = trimmed,
			raw_body = body,
			seen = seen,
		})
		return
	end
	local seen = seen_draft_ids(snap)
	dispatch("add_draft", {
		workspace = target.workspace,
		workspace_key = workspace_key,
		head = target.head,
		base = target.base,
		path = target.path,
		side = target.side,
		start = target.start,
		["end"] = target["end"],
		body = body,
	})
	pending_state:set({
		mode = target.mode,
		workspace = target.workspace,
		workspace_key = workspace_key,
		path = target.path,
		side = target.side,
		start = target.start,
		["end"] = target["end"],
		body = trimmed,
		raw_body = body,
		seen = seen,
	})
end

local function pending_confirmed(pending: any, snapshot: any): boolean
	if type(pending) ~= "table" or type(snapshot) ~= "table" then
		return false
	end
	if snapshot.workspace ~= pending.workspace or snapshot.workspace_key ~= pending.workspace_key then
		return false
	end
	if type(snapshot.review_error) == "string" then
		return false
	end
	for _, draft in drafts_of(snapshot) do
		if type(draft) == "table" and type(draft.id) == "string" and type(draft.body) == "string" then
			if pending.mode == "edit" then
				if draft.id == pending.id and draft.body == pending.body then
					return true
				end
			elseif
				not pending.seen[draft.id]
				and draft.path == pending.path
				and draft.side == pending.side
				and draft.start == pending.start
				and draft["end"] == pending["end"]
				and draft.body == pending.body
			then
				return true
			end
		end
	end
	return false
end

local function pending_matches_composer(pending: any): boolean
	local current = target_state:peek()
	if type(current) ~= "table" or pending == nil or current.mode ~= pending.mode then
		return false
	end
	if current.workspace_key ~= pending.workspace_key then
		return false
	end
	if body_state:peek() ~= pending.raw_body then
		return false
	end
	if pending.mode == "edit" then
		return current.id == pending.id and current.workspace == pending.workspace
	end
	return current.workspace == pending.workspace
		and current.path == pending.path
		and current.side == pending.side
		and current.start == pending.start
		and current["end"] == pending["end"]
end

local function text_button(
	id: string,
	text: string,
	accessible: string,
	color: string,
	on_click: () -> ()
): Node
	return Button {
		id = id,
		label = accessible,
		h = "$control.height",
		px = BUTTON_PX,
		py = 0,
		gap = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		border = 1,
		border_color = "transparent",
		bg = "transparent",
		color = color,
		cursor = "pointer",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = RING,
		on_click = on_click,
		ui.text {
			text,
			literal = true,
			text_size = "$font.size.sm",
			weight = "$font.weight.medium",
			color = color,
		},
	}
end

local function primary_button(
	id: string,
	text: string,
	accessible: string,
	on_click: () -> (),
	disabled: (() -> boolean)?
): Node
	return Button {
		id = id,
		label = accessible,
		h = "$control.height",
		px = BUTTON_PX,
		py = 0,
		gap = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		border = 1,
		border_color = "$reviu.mine.line",
		bg = "$reviu.mine.bg",
		color = "$reviu.mine.text",
		cursor = "pointer",
		disabled = disabled,
		hover = { bg = "$reviu.mine.line", border_color = "$reviu.mine" },
		active = { bg = "$pressed", border_color = "$reviu.mine", scale = 0.97 },
		focus = RING,
		on_click = on_click,
		ui.text {
			text,
			literal = true,
			text_size = "$font.size.sm",
			weight = "$font.weight.medium",
			color = "$reviu.mine.text",
		},
	}
end

local function close_list()
	if not list_open:peek() then
		return
	end
	list_open:set(false)
	local snapshot = panel_return_focus
	panel_return_focus = nil
	if snapshot ~= nil then
		snapshot:restore()
	end
end

local function close_button(): Node
	return Button {
		id = "comments-close",
		label = "Cerrar comentarios",
		w = "$control.height",
		h = "$control.height",
		p = 0,
		gap = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		border = 1,
		border_color = "transparent",
		bg = "transparent",
		color = "$text.tertiary",
		cursor = "pointer",
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed", color = "$text.primary" },
		focus = RING,
		on_click = close_list,
		Icon.view("x", 12),
	}
end

local function inline_card(draft: any, indent: string, read: () -> any, dispatch: Dispatch): Node
	local id = draft.id
	local body = draft_body(draft)
	return ui.column {
		w_full = true,
		pl = indent,
		pr = "$space.6",
		py = "$space.2",
		ui.column {
			id = `comment-card-{id}`,
			role = "article",
			label = draft_label(draft, false),
			w_full = true,
			bg = "$reviu.mine.bg",
			rounded = "$radius.md",
			px = "$space.4",
			py = "$space.3",
			gap = "$space.2",
			ui.row {
				w_full = true,
				items = "center",
				gap = "$space.3",
				Icon.view("chat-circle", 12, "$reviu.mine"),
				ui.text {
					draft_range(draft),
					literal = true,
					shrink = 0,
					font = "$font.mono",
					text_size = "$font.size.sm",
					color = "$reviu.mine.text",
				},
				ui.div { grow = 1, min_w = 0 },
				text_button(
					`comment-edit-{id}`,
					"Editar",
					"Editar comentario",
					"$reviu.mine.text",
					function()
						edit_draft(draft, read)
					end
				),
				text_button(
					`comment-delete-{id}`,
					"Eliminar",
					"Eliminar comentario",
					"$text.tertiary",
					function()
						delete_draft(draft, read, dispatch)
					end
				),
			},
			ui.text {
				body,
				literal = true,
				wrap = true,
				w_full = true,
				text_size = "$font.size.md",
				line_height = "$font.line.md",
				color = "$text.primary",
			},
		},
	}
end

local function list_card(draft: any, read: () -> any, dispatch: Dispatch): Node
	local id = draft.id
	local body = draft_body(draft)
	local outdated = draft.outdated == true
	local range = draft_range(draft)
	return ui.column {
		id = `comment-list-card-{id}`,
		role = "article",
		label = draft_label(draft, true),
		w_full = true,
		bg = "$reviu.mine.bg",
		rounded = "$radius.md",
		px = "$space.3",
		py = "$space.3",
		gap = "$space.2",
		ui.row {
			w_full = true,
			items = "center",
			gap = "$space.3",
			Icon.view("chat-circle", 12, "$reviu.mine"),
			ui.text {
				draft_path(draft),
				literal = true,
				truncate = true,
				grow = 1,
				min_w = 0,
				font = "$font.mono",
				text_size = "$font.size.sm",
				color = "$text.secondary",
			},
			ui.show(range ~= "", function(): Node
				return ui.text {
					range,
					literal = true,
					shrink = 0,
					font = "$font.mono",
					text_size = "$font.size.sm",
					color = "$reviu.mine.text",
				}
			end),
		},
		ui.text {
			body,
			literal = true,
			wrap = true,
			w_full = true,
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			color = "$text.primary",
		},
		ui.row {
			w_full = true,
			items = "center",
			gap = "$space.2",
			ui.show(outdated, function(): Node
				return ui.text {
					id = `comment-outdated-{id}`,
					"Desactualizado",
					literal = true,
					shrink = 0,
					text_size = "$font.size.xs",
					color = "$warning",
				}
			end),
			ui.div { grow = 1, min_w = 0 },
			text_button(
				`comment-list-edit-{id}`,
				"Editar",
				"Editar comentario",
				"$reviu.mine.text",
				function()
					edit_draft(draft, read)
				end
			),
			text_button(
				`comment-list-delete-{id}`,
				"Eliminar",
				"Eliminar comentario",
				"$text.tertiary",
				function()
					delete_draft(draft, read, dispatch)
				end
			),
		},
	}
end

local function panel_body(read: () -> any, dispatch: Dispatch): Node
	local drafts = ui.computed(function(): { any }
		local list = drafts_of(read())
		local out: { any } = {}
		for _, draft in list do
			if type(draft) == "table" and type(draft.id) == "string" then
				table.insert(out, draft)
			end
		end
		return out
	end)
	return ui.column {
		id = "comments-panel",
		role = "group",
		label = "Comentarios",
		w_full = true,
		shrink = 0,
		h_full = true,
		min_h = 0,
		bg = "$surface.base",
		border_sides = { 0, 0, 0, 1 },
		border_color = "$border",
		opacity = function(): number
			return panel_progress:get()
		end,
		hidden = function(): boolean
			return panel_progress:get() <= 0
		end,
		pointer_events = function(): "auto" | "none"
			return if list_open:get() then "auto" else "none"
		end,
		ui.row {
			w_full = true,
			shrink = 0,
			items = "center",
			gap = "$space.3",
			pl = "$reviu.size.contentInset",
			pr = "$space.4",
			pt = "$space.4",
			pb = "$space.3",
			ui.text {
				"Comentarios",
				grow = 1,
				min_w = 0,
				text_size = "$font.size.md",
				weight = "$font.weight.medium",
				color = "$text.primary",
			},
			ui.text {
				id = "comments-count",
				function(): string
					return tostring(#drafts:get())
				end,
				shrink = 0,
				font = "$font.mono",
				text_size = "$font.size.sm",
				color = "$text.tertiary",
			},
			close_button(),
		},
		ui.show(function(): boolean
			return #drafts:get() == 0
		end, function(): Node
			return ui.column {
				w_full = true,
				px = "$reviu.size.contentInset",
				py = "$space.5",
				gap = "$space.4",
				items = "start",
				Empty { icon = "chat-circle" },
				ui.text {
					id = "comments-empty",
					"Sin borradores",
					text_size = "$font.size.md",
					color = "$text.secondary",
				},
			}
		end),
		ui.scroll {
			id = "comments-list",
			w_full = true,
			grow = 1,
			basis = 0,
			min_h = 0,
			scrollbar = false,
			px = "$space.3",
			pb = "$space.4",
			ui.show(function(): boolean
				return #drafts:get() > 0
			end, function(): Node
				return ui.each(drafts, function(draft: any): Node
					return list_card(draft, read, dispatch)
				end, {
					key = draft_key,
					gap = "$space.2",
				})
			end),
		},
	}
end

function M.panel(read: any, dispatch: Dispatch): Node
	return ui.column {
		id = "comments-panel-slot",
		absolute = true,
		top = 0,
		right = 0,
		bottom = 0,
		w = PANEL_W,
		max_w = "100%",
		z = 8,
		x = function(): number
			return (1 - panel_progress:get()) * PANEL_W
		end,
		panel_body(read, dispatch),
	}
end

local function composer_body(read: () -> any, dispatch: Dispatch, in_code: () -> boolean): Node
	local editing = function(): boolean
		local target = target_state:get() or closing_target:get()
		return type(target) == "table" and target.mode == "edit"
	end
	local visible = ui.computed(function(): boolean
		return composer_progress:get() > 0 and (in_code() or editing())
	end)
	ui.effect(function()
		if visible:get() and target_state:get() ~= nil then
			ui.after(0, function()
				local input = input_ref:peek()
				if input and visible:peek() and target_state:peek() ~= nil then
					input:focus()
				end
			end)
		end
	end)
	return ui.column {
		id = "comment-composer",
		role = "group",
		label = function(): string
			return if editing() then "Editar comentario" else "Nuevo comentario"
		end,
		w_full = true,
		max_w = COMPOSER_W,
		opacity = function(): number
			return if visible:get() then composer_progress:get() else 0
		end,
		y = function(): number
			return (1 - composer_progress:get()) * COMPOSER_RISE
		end,
		hidden = function(): boolean
			return not visible:get()
		end,
		pointer_events = function(): "auto" | "none"
			return if visible:get() and target_state:get() ~= nil then "auto" else "none"
		end,
		bg = "$surface.raised",
		border = 0,
		rounded = "$radius.lg",
		shadow = "$shadow.md",
		p = "$space.4",
		gap = "$space.3",
		ui.text {
			id = "comment-composer-target",
			function(): string
				local target = target_state:get() or closing_target:get()
				if type(target) ~= "table" then
					return ""
				end
				local lead = if target.mode == "edit" then "Editar comentario" else "Nuevo comentario"
				local detail = target_label(target)
				return if detail ~= "" then `{lead} · {detail}` else lead
			end,
			literal = true,
			truncate = true,
			grow = 1,
			min_w = 0,
			text_size = "$font.size.sm",
			weight = "$font.weight.medium",
			color = "$text.primary",
		},
		ui.textarea {
			id = "comment-composer-input",
			ref = input_ref,
			value = body_state,
			label = function(): string
				return if editing() then "Editar comentario" else "Comentario"
			end,
			placeholder = "Escribe un comentario…",
			wrap = true,
			h = COMPOSER_INPUT_H,
			w_full = true,
			bg = "$surface.sunken",
			color = "$text.primary",
			font = "$font.sans",
			text_size = "$font.size.md",
			px = "$space.4",
			py = "$space.3",
			rounded = "$radius.md",
			border = 0,
			focus = { border = 0, outline = 0, bg = "$reviu.mine.bg" },
			on_submit = function(_text: string)
				try_save(read, dispatch)
			end,
			on_key = function(e: KeyEvent): boolean
				if e.key == "Escape" then
					close_composer()
					return true
				end
				return false
			end,
		},
		ui.row {
			w_full = true,
			items = "center",
			gap = "$space.2",
			ui.div { grow = 1, min_w = 0 },
			text_button(
				"comment-composer-cancel",
				"Cancelar",
				"Cancelar comentario",
				"$text.secondary",
				close_composer
			),
			primary_button(
				"comment-composer-save",
				"Guardar",
				"Guardar comentario",
				function()
					try_save(read, dispatch)
				end,
				function(): boolean
					return trim_body(body_state:get()) == ""
				end
			),
		},
	}
end

function M.composer(read: any, dispatch: Dispatch, in_code: () -> boolean): Node
	ui.effect(function()
		local key = snapshot_key(read())
		if key == "" then
			return
		end
		activate_scope(key)
		-- Guide can edit saved drafts while a new line comment waits in Code.
		local target = target_state:get()
		if in_code() then
			if not target and parked then
				local saved = parked
				parked = nil
				restore_composer(saved)
			end
		elseif target and target.mode == "create" then
			parked = capture_composer()
			restore_composer({})
		end
	end)
	ui.effect(function()
		local snapshot = read()
		local key = snapshot_key(snapshot)
		if key == "" or scope_key:get() ~= key then
			return
		end
		local pending = pending_state:get()
		if type(pending) ~= "table" or pending.workspace_key ~= key then
			return
		end
		if pending_confirmed(pending, snapshot) then
			local matches = pending_matches_composer(pending)
			pending_state:set(nil)
			if matches then
				close_composer()
			end
		end
	end)
	return ui.column {
		id = "comment-composer-host",
		absolute = true,
		left = 0,
		right = 0,
		bottom = 0,
		z = 10,
		items = "center",
		px = "$space.6",
		pb = "$space.5",
		pointer_events = "none",
		composer_body(read, dispatch, in_code),
	}
end

function M.inline(
	read: () -> any,
	drafts: State<{ any }>,
	row: number,
	old: number?,
	new: number?,
	layout: string,
	dispatch: Dispatch
): Node
	local indent = if layout == "split" then "$reviu.size.gutter" else "$reviu.size.unifiedGutter"
	local cards = ui.computed(function(): { any }
		local out: { any } = {}
		for _, draft in drafts:get() do
			local line = if draft.side == "old" then old else new
			if line and draft.outdated ~= true and draft["end"] == line then
				local target = target_at(row, draft.side)
				if target and draft.path == target.path then
					table.insert(out, draft)
				end
			end
		end
		return out
	end)
	return ui.each(cards, function(draft: any): Node
		return inline_card(draft, indent, read, dispatch)
	end, {
		key = draft_key,
	})
end

local function compose(target: Target, first: Target?)
	activate_scope(target.workspace_key)
	local current = target_state:peek()
	if type(current) == "table" and current.mode == "edit" then
		return
	end
	local selected = {
		workspace_key = target.workspace_key,
		workspace = target.workspace,
		head = target.head,
		base = target.base,
		path = target.path,
		side = target.side,
		start = target.line,
		["end"] = target.line,
	}
	if first then
		selected.start = math.min(first.line, target.line)
		selected["end"] = math.max(first.line, target.line)
	end
	anchor:set(first or target)
	selection:set(selected)
	if type(current) ~= "table" or current.mode ~= "create" then
		body_state:set("")
	end
	pending_state:set(nil)
	target_state:set({
		mode = "create",
		workspace_key = target.workspace_key,
		workspace = target.workspace,
		head = target.head,
		base = target.base,
		path = target.path,
		side = target.side,
		start = selected.start,
		["end"] = selected["end"],
	})
	remember_composer_focus()
end

function M.gutter_click(row: number, side: string, shift: boolean)
	local target = target_at(row, side)
	if target then
		local first = anchor:peek()
		compose(target, if shift and same_target(first, target) then first else nil)
	end
end

function M.drag_start(row: number?, side: string, generation: number): any
	local target = target_at(row, side)
	local active = target_state:peek()
	if not target or (active and active.mode == "edit") then
		return nil
	end
	return { origin = row, first = target, generation = generation }
end

function M.clear_preview()
	preview:set(nil)
end

function M.leave_row(row: number?, generation: number)
	-- zgx enters the next row before it sends leave to the previous one.
	local current = preview:peek()
	if current and current.row == row and current.generation == generation then
		M.clear_preview()
	end
end

function M.range_end(payload: any, row: number?, generation: number, commit: boolean): boolean
	if type(payload) ~= "table" or payload.generation ~= generation or type(payload.first) ~= "table" then
		return false
	end
	local current = preview:peek()
	if not commit and current and current.row == row and current.origin == payload.origin then
		return true
	end
	local first = payload.first
	local target = target_at(row, first.side, payload.origin)
	if not target or not same_target(first, target) then
		M.clear_preview()
		return false
	end
	if commit then
		compose(target, first)
	else
		local range = table.clone(first)
		range.row = row
		range.generation = generation
		range.origin = payload.origin
		range.start = math.min(first.line, target.line)
		range["end"] = math.max(first.line, target.line)
		preview:set(range)
	end
	return true
end

function M.selected_reader(row: number, side: string, line: number?): (() -> boolean)?
	if not line then
		return nil
	end
	local target: Target? = nil
	local selected = ui.computed(function(): boolean
		local current = preview:get() or selection:get()
		if not current or current.side ~= side or line < current.start or line > current["end"] then
			return false
		end
		target = target or target_at(row, side)
		return same_target(current, target)
	end)
	return function(): boolean
		return selected:get()
	end
end

function M.is_list_open(): boolean
	return list_open:get()
end

function M.toggle_list()
	if list_open:peek() then
		panel_return_focus = nil
		list_open:set(false)
		return
	end
	panel_return_focus = ui.focus_snapshot()
	list_open:set(true)
end

M.close_list = close_list

function M.count(snapshot: any): number
	local list = drafts_of(snapshot)
	local count = 0
	for _, draft in list do
		if type(draft) == "table" and type(draft.id) == "string" then
			count += 1
		end
	end
	return count
end

return M
