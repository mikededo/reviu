--!strict
-- Local draft comments: inline cards under the anchored diff lines, a side
-- panel listing every draft, and one composer for new and edited text.

local Metrics = require("../ds/metrics")
local Icon = require("../ds/icon")
local Action = require("../ds/action")
local IconAction = require("../ds/icon_action")
local Empty = require("../ds/empty")
local Feedback = require("./feedback")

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

local COMPOSER_MAX: number = 720
local COMPOSER_MIN: number = 320
local COMPOSER_W = ui.raw(COMPOSER_MAX, "maximum width of the comment editor")
local COMPOSER_INPUT_H = ui.raw(72, "compact multi-line composer field")
local COMPOSER_RISE: number = 8
local function panel_width(): number
	return (ui.theme.get("reviu.size.panel") :: number?) or 448
end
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
local composer_ref = ui.ref()
local slot_ref = ui.ref()
local host_ref = ui.ref()
local list_width = ui.state("comments.list_width", nil :: number?)
local body_width_state = ui.state("comments.body_width", nil :: number?)
local focused_composer: string? = nil
local revealed_composer: number? = nil
local composer_session = ui.state("comments.composer_session", 0)
local inline_mounted = ui.state("comments.inline_mounted", 0)
local inline_shown = ui.state("comments.inline_shown", 0)
local closing_mode = ui.state("comments.closing_mode", "")
local closing_placement = ui.state("comments.closing_placement", nil :: any)
local inline_copy = ui.state("comments.inline_copy", 0)
local current_placement: any = nil
local session_dispatch: Dispatch? = nil
local M = {}

local function send_composer_session()
	if session_dispatch then
		session_dispatch("set_composer_session", composer_session:peek())
	end
end

local function new_composer_session()
	local value = ui.call_sync("draft.new_session")
	local session = if type(value) == "number" and value > 0 then math.floor(value) else 0
	closing_target:set(nil)
	closing_mode:set("")
	closing_placement:set(nil)
	composer_session:set(session)
	revealed_composer = nil
	inline_mounted:set(0)
	inline_shown:set(0)
	inline_copy:set(0)
	send_composer_session()
end

local function clear_composer_session()
	if composer_session:peek() == 0 and inline_shown:peek() == 0 then
		return
	end
	composer_session:set(0)
	revealed_composer = nil
	inline_mounted:set(0)
	inline_shown:set(0)
	send_composer_session()
end

function M.set_list_width(width: number?)
	if list_width:peek() ~= width then
		list_width:set(width)
	end
end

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
		closing_mode:set("")
		closing_placement:set(nil)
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
-- Keep a removed workspace reachable until its editor closes. Text stays in Luau.
local composing = ui.shared("comments.composing", {} :: { [string]: boolean })
ui.effect(function()
	local key = scope_key:get()
	if key ~= "" then
		composing:set_key(key, target_state:get() ~= nil or parked ~= nil)
	end
end)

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
	closing_mode:set("")
	closing_placement:set(nil)
	target_state:set(session.target)
	body_state:set(session.body or "")
	selection:set(session.selection)
	anchor:set(session.anchor)
	pending_state:set(session.pending)
	if type(session.target) == "table" then
		new_composer_session()
	else
		clear_composer_session()
	end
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

local function draft_excerpt(draft: any): string
	return if type(draft.excerpt) == "string" then draft.excerpt else ""
end

local function review_of(snapshot: any): any
	if type(snapshot) == "table" and type(snapshot.review) == "table" then
		return snapshot.review
	end
	return { note = "", message = "", editable = false, responses = {} }
end

local function review_editable(snapshot: any): boolean
	return review_of(snapshot).editable == true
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

local anchor_cache = { key = "", row = nil :: number? }

local function find_draft(snapshot: any, id: string): any
	for _, draft in drafts_of(snapshot) do
		if type(draft) == "table" and draft.id == id then
			return draft
		end
	end
	return nil
end

local function inline_anchor_row(target: any, snapshot: any): number?
	if type(target) ~= "table" or type(snapshot) ~= "table" then
		return nil
	end
	if target.side ~= "old" and target.side ~= "new" then
		return nil
	end
	if target.outdated == true then
		return nil
	end
	local last = if type(target["end"]) == "number"
		then math.floor(target["end"])
		elseif type(target.line) == "number" then math.floor(target.line)
		else nil
	if last == nil or last <= 0 then
		return nil
	end
	if type(target.workspace) ~= "string" or type(target.path) ~= "string" then
		return nil
	end
	if
		type(target.workspace_key) == "string"
		and type(snapshot.workspace_key) == "string"
		and target.workspace_key ~= snapshot.workspace_key
	then
		return nil
	end
	local draft_id: string? = nil
	if target.mode == "edit" then
		if type(target.id) ~= "string" then
			return nil
		end
		local current = find_draft(snapshot, target.id)
		if not current or current.outdated == true then
			return nil
		end
		if
			draft_path(current) ~= target.path
			or current.side ~= target.side
			or current["end"] ~= last
			or (type(target.start) == "number" and current.start ~= target.start)
		then
			return nil
		end
		draft_id = target.id
	end
	local base = if type(target.base) == "string" then target.base else nil
	local head = if type(target.head) == "string" then target.head else nil
	local generation = if type(snapshot.rows_version) == "number"
		then snapshot.rows_version
		elseif type(snapshot.version) == "number" then snapshot.version
		else 0
	local key = table.concat({
		tostring(snapshot.workspace_key or ""),
		tostring(generation),
		tostring(snapshot.base or ""),
		tostring(snapshot.head or ""),
		tostring(snapshot.layout or ""),
		tostring(snapshot.count or 0),
		tostring(target.mode or ""),
		tostring(draft_id or ""),
		tostring(target.workspace_key or ""),
		tostring(target.workspace or ""),
		tostring(base or ""),
		tostring(head or ""),
		target.path,
		target.side,
		tostring(last),
	}, "\0")
	if anchor_cache.key == key then
		return anchor_cache.row
	end
	local ok, value = pcall(function()
		return ui.call_sync("diff.composer_row", {
			workspace = target.workspace,
			base = base,
			head = head,
			path = target.path,
			side = target.side,
			line = last,
			outdated = target.outdated == true,
			draft_id = draft_id,
		})
	end)
	local row: number? = if ok and type(value) == "number" then math.floor(value) else nil
	anchor_cache.key = key
	anchor_cache.row = row
	return row
end

local placement_cache = {
	key = "",
	value = { mode = "docked", width = COMPOSER_MIN, align = "center" },
}

local function composer_target_key(target: any): string
	if type(target) ~= "table" then
		return ""
	end
	return table.concat({
		tostring(target.mode or ""),
		tostring(target.id or ""),
		tostring(target.workspace_key or ""),
		tostring(target.workspace or ""),
		tostring(target.path or ""),
		tostring(target.side or ""),
		tostring(target.start or 0),
		tostring(target["end"] or 0),
	}, "|")
end

local function composer_placement(read: () -> any, has_anchor: boolean): any
	local snapshot = read()
	local layout = if type(snapshot) == "table" and snapshot.layout == "split" then "split" else "unified"
	local indent = if layout == "split" then Metrics.split_start() else Metrics.unified_start()
	local panel_open = list_open:get() or panel_progress:get() > 0
	local width = list_width:get()
	local body = body_width_state:get()
	local key = `{tostring(has_anchor)}|{tostring(panel_open)}|{tostring(width)}|{layout}|{tostring(body)}`
	if placement_cache.key == key then
		return placement_cache.value
	end
	local ok, value = pcall(function()
		return ui.call_sync("diff.composer_layout", {
			has_anchor = has_anchor,
			panel_open = panel_open,
			list_width = width,
			indent = indent,
			panel_width = panel_width(),
			body_width = body,
			padding = ui.theme.get("space.6") :: number,
		})
	end)
	local placement = { mode = "docked", width = COMPOSER_MIN, align = "center" }
	if ok and type(value) == "table" and type(value.width) == "number" and value.width > 0 then
		placement = {
			mode = if value.mode == "inline" then "inline" else "docked",
			width = math.min(COMPOSER_MAX, value.width),
			align = if value.align == "start" then "start" else "center",
		}
	end
	placement_cache.key = key
	placement_cache.value = placement
	return placement
end

local function remember_composer_focus()
	if composer_return_focus == nil then
		composer_return_focus = ui.focus_snapshot()
	end
end

local function close_composer()
	local target = target_state:peek()
	local session = composer_session:peek()
	local placement = current_placement
	local mode = if session ~= 0 and inline_copy:peek() == session
		then "inline"
		else "docked"
	if type(placement) ~= "table" or placement.mode ~= mode then
		placement = if mode == "inline"
			then { mode = "inline", width = COMPOSER_MAX, align = "start" }
			else { mode = "docked", width = COMPOSER_MAX, align = "center" }
	end
	closing_mode:set(mode)
	closing_placement:set({
		mode = mode,
		width = placement.width,
		align = placement.align,
	})
	focused_composer = nil
	revealed_composer = nil
	closing_target:set(target)
	target_state:set(nil)
	clear_composer_session()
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

local function begin_edit(draft: any, snapshot: any, workspace_key: string)
	local workspace = workspace_of(snapshot)
	if type(draft) ~= "table" or type(draft.id) ~= "string" or workspace == "" or workspace_key == "" then
		return
	end
	activate_scope(workspace_key)
	if type(target_state:peek()) == "table" then
		return
	end
	local current = find_draft(snapshot, draft.id)
	if not current then
		return
	end
	selection:set(nil)
	anchor:set(nil)
	pending_state:set(nil)
	body_state:set(draft_body(current))
	target_state:set({
		mode = "edit",
		id = current.id,
		original_body = draft_body(current),
		workspace_key = workspace_key,
		workspace = workspace,
		base = if type(snapshot.base) == "string" then snapshot.base else "",
		head = if type(snapshot.head) == "string" then snapshot.head else "",
		path = draft_path(current),
		side = current.side,
		start = current.start,
		["end"] = current["end"],
		outdated = current.outdated == true,
	})
	new_composer_session()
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

local function set_review_note(read: () -> any, dispatch: Dispatch, text: string)
	local snapshot = read()
	local workspace = workspace_of(snapshot)
	local workspace_key = snapshot_key(snapshot)
	if workspace == "" or workspace_key == "" or not review_editable(snapshot) then
		return
	end
	dispatch("set_review_note", {
		workspace = workspace,
		workspace_key = workspace_key,
		note = text,
	})
end

local function clear_guide_response(read: () -> any, dispatch: Dispatch, id: string)
	local snapshot = read()
	local workspace = workspace_of(snapshot)
	local workspace_key = snapshot_key(snapshot)
	if workspace == "" or workspace_key == "" or id == "" or not review_editable(snapshot) then
		return
	end
	dispatch("clear_guide_response", {
		workspace = workspace,
		workspace_key = workspace_key,
		id = id,
	})
end

local function edit_draft(draft: any, read: () -> any, dispatch: Dispatch)
	local snapshot = read()
	local workspace = workspace_of(snapshot)
	local key = snapshot_key(snapshot)
	if type(draft) ~= "table" or type(draft.id) ~= "string" or workspace == "" or key == "" then
		return
	end
	activate_scope(key)
	if type(target_state:peek()) == "table" then
		return
	end
	local current = find_draft(snapshot, draft.id)
	if not current then
		return
	end
	begin_edit(current, snapshot, key)
	local session = composer_session:peek()
	if session ~= 0 then
		dispatch("scroll_to_draft", {
			workspace = workspace,
			workspace_key = key,
			id = current.id,
			session = session,
		})
	end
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
		if not seen[target.id] and trimmed == target.original_body then
			close_composer()
			return
		end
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
	dispatch(if target.side == nil then "add_file_draft" else "add_draft", {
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

local function restore_panel_focus()
	local snapshot = panel_return_focus
	panel_return_focus = nil
	if snapshot ~= nil then
		snapshot:restore()
	end
end

local function inline_card(draft: any, indent: number | (() -> number), read: () -> any, dispatch: Dispatch): Node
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
					weight = "$font.weight.light",
					text_size = "$font.size.sm",
					color = "$reviu.mine.text",
				},
				ui.div { grow = 1, min_w = 0 },
				Action {
					tone = "inline",
					id = `comment-edit-{id}`,
					label = "Editar comentario",
					text = "Editar",
					color = "$reviu.mine.text",
					on_click = function()
						edit_draft(draft, read, dispatch)
					end,
				},
				Action {
					tone = "inline",
					id = `comment-delete-{id}`,
					label = "Eliminar comentario",
					text = "Eliminar",
					color = "$text.tertiary",
					on_click = function()
						delete_draft(draft, read, dispatch)
					end,
				},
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
				weight = "$font.weight.light",
				text_size = "$font.size.sm",
				color = "$text.secondary",
			},
			ui.show(range ~= "", function(): Node
				return ui.text {
					range,
					literal = true,
					shrink = 0,
					font = "$font.mono",
					weight = "$font.weight.light",
					text_size = "$font.size.sm",
					color = "$reviu.mine.text",
				}
			end),
		},
		ui.show(draft_excerpt(draft) ~= "", function(): Node
			return ui.text {
				id = `comment-excerpt-{id}`,
				`> {draft_excerpt(draft)}`,
				literal = true,
				truncate = true,
				w_full = true,
				font = "$font.mono",
				weight = "$font.weight.light",
				text_size = "$font.size.sm",
				color = "$text.tertiary",
			}
		end),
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
			Action {
				tone = "inline",
				id = `comment-list-edit-{id}`,
				label = "Editar comentario",
				text = "Editar",
				color = "$reviu.mine.text",
				on_click = function()
					edit_draft(draft, read, dispatch)
				end,
			},
			Action {
				tone = "inline",
				id = `comment-list-delete-{id}`,
				label = "Eliminar comentario",
				text = "Eliminar",
				color = "$text.tertiary",
				on_click = function()
					delete_draft(draft, read, dispatch)
				end,
			},
		},
	}
end

local function response_key(response: any): string
	local id = if type(response.id) == "string" then response.id else ""
	local label = if type(response.label) == "string" then response.label else ""
	local text = if type(response.text) == "string" then response.text else ""
	return `{id}|{label}|{text}`
end

local function response_card(response: any, read: () -> any, dispatch: Dispatch): Node
	local id = response.id
	local label = if type(response.label) == "string" then response.label else ""
	local text = if type(response.text) == "string" then response.text else ""
	local detail = if text ~= "" then `{label}: {text}` else label
	return ui.column {
		id = `review-response-{id}`,
		role = "article",
		label = `Decisión {id}`,
		w_full = true,
		bg = "$reviu.guide.bg",
		rounded = "$radius.md",
		px = "$space.3",
		py = "$space.3",
		gap = "$space.2",
		ui.text {
			`Decisión {id}`,
			literal = true,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$font.size.sm",
			color = "$reviu.guide.text",
		},
		ui.show(detail ~= "", function(): Node
			return ui.text {
				detail,
				literal = true,
				wrap = true,
				w_full = true,
				text_size = "$font.size.md",
				color = "$text.primary",
			}
		end),
		ui.row {
			w_full = true,
			justify = "end",
			Action {
				tone = "inline",
				id = `review-response-clear-{id}`,
				label = "Retirar respuesta de la guía",
				text = "Retirar",
				color = "$text.tertiary",
				disabled = function(): boolean
					return not review_editable(read())
				end,
				on_click = function()
					clear_guide_response(read, dispatch, id)
				end,
			},
		},
	}
end

local function panel_body(read: () -> any, dispatch: Dispatch): Node
	local function feedback()
		return Feedback.read(read())
	end
	ui.effect(function()
		local panel = feedback()
		local open = panel ~= nil and panel.open
		if open == list_open:peek() then
			return
		end
		list_open:set(open)
		if open then
			panel_return_focus = panel_return_focus or ui.focus_snapshot()
		else
			restore_panel_focus()
		end
	end)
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
	local responses = ui.computed(function(): { any }
		local list = review_of(read()).responses
		local out: { any } = {}
		if type(list) ~= "table" then
			return out
		end
		for _, response in list do
			if type(response) == "table" and type(response.id) == "string" then
				table.insert(out, response)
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
				weight = "$font.weight.light",
				text_size = "$font.size.sm",
				color = "$text.tertiary",
			},
			IconAction {
				id = "comments-close",
				label = "Cerrar comentarios",
				size = "$control.height",
				icon = Icon.view("x", 12),
				on_click = function()
					dispatch("feedback_close")
				end,
			},
		},
		ui.scroll {
			id = "comments-list",
			w_full = true,
			grow = 1,
			basis = 0,
			min_h = 0,
			scrollbar = false,
			px = "$space.3",
			pb = "$space.4",
			ui.column {
				w_full = true,
				gap = "$space.4",
				Feedback.targets(feedback, dispatch),
				Feedback.sent(feedback),
				ui.show(function(): boolean
					local panel = feedback()
					return #drafts:get() == 0 and (panel == nil or panel.sent == nil and not panel.pending)
				end, function(): Node
					return ui.column {
						w_full = true,
						px = "$space.4",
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
				ui.show(function(): boolean
					return #responses:get() > 0
				end, function(): Node
					return ui.column {
						id = "review-responses",
						w_full = true,
						gap = "$space.2",
						ui.text {
							"Decisiones de la guía",
							text_size = "$font.size.sm",
							weight = "$font.weight.medium",
							color = "$reviu.guide.text",
						},
						ui.each(responses, function(response: any): Node
							return response_card(response, read, dispatch)
						end, {
							key = response_key,
							gap = "$space.2",
						}),
					}
				end),
				ui.column {
					w_full = true,
					gap = "$space.2",
					ui.text {
						"Nota general",
						text_size = "$font.size.sm",
						weight = "$font.weight.medium",
						color = "$text.secondary",
					},
					ui.textarea {
						id = "review-note",
						value = function(): string
							local note = review_of(read()).note
							return if type(note) == "string" then note else ""
						end,
						on_change = function(text: string)
							set_review_note(read, dispatch, text)
						end,
						label = "Nota general",
						placeholder = "Nota general…",
						placeholder_color = "$text.tertiary",
						wrap = true,
						h = 72,
						w_full = true,
						read_only = function(): boolean
							return not review_editable(read())
						end,
						bg = "$surface.sunken",
						color = "$text.primary",
						font = "$font.sans",
						text_size = "$font.size.md",
						px = "$space.4",
						py = "$space.3",
						rounded = "$radius.md",
						border = 0,
						focus = { border = 0, outline = 0 },
					},
				},
				ui.show(function(): boolean
					local message = review_of(read()).message
					return type(message) == "string" and message ~= ""
				end, function(): Node
					return ui.column {
						w_full = true,
						gap = "$space.2",
						ui.text {
							"Vista previa",
							text_size = "$font.size.sm",
							weight = "$font.weight.medium",
							color = "$text.secondary",
						},
						ui.text {
							id = "review-preview",
							function(): string
								local message = review_of(read()).message
								return if type(message) == "string" then message else ""
							end,
							literal = true,
							wrap = true,
							w_full = true,
							font = "$font.mono",
							weight = "$font.weight.light",
							text_size = "$font.size.sm",
							line_height = "$font.line.md",
							color = "$text.secondary",
						},
					}
				end),
			},
		},
		Feedback.footer(feedback, dispatch),
	}
end

function M.panel(read: any, dispatch: Dispatch): Node
	return ui.column {
		id = "comments-panel-slot",
		absolute = true,
		top = 0,
		right = 0,
		bottom = 0,
		w = panel_width,
		max_w = "100%",
		z = 8,
		x = function(): number
			return (1 - panel_progress:get()) * panel_width()
		end,
		panel_body(read, dispatch),
	}
end

local function composer_body(
	read: () -> any,
	dispatch: Dispatch,
	in_code: () -> boolean,
	max_width: (() -> number)?
): Node
	local editing = function(): boolean
		local target = target_state:get() or closing_target:get()
		return type(target) == "table" and target.mode == "edit"
	end
	local visible = ui.computed(function(): boolean
		return composer_progress:get() > 0 and (in_code() or editing())
	end)
	ui.effect(function()
		local now = target_state:get()
		if not visible:get() or type(now) ~= "table" then
			return
		end
		local snapshot = read()
		local row = inline_anchor_row(now, snapshot)
		local placement = composer_placement(read, row ~= nil)
		local mode = if row ~= nil and placement.mode == "inline" then "inline" else "docked"
		local key = `{composer_target_key(now)}|{mode}`
		if focused_composer == key then
			return
		end
		focused_composer = key
		ui.after(0, function()
			local input = input_ref:peek()
			if input and visible:peek() and target_state:peek() ~= nil and focused_composer == key then
				input:focus({ scroll = false })
			end
		end)
	end)
	return ui.column {
		id = "comment-composer",
		ref = composer_ref,
		role = "group",
		label = function(): string
			return if editing() then "Editar comentario" else "Nuevo comentario"
		end,
		w_full = true,
		max_w = max_width or COMPOSER_W,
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
			focus = { border = 0, outline = 0 },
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
			Action {
				tone = "inline",
				id = "comment-composer-cancel",
				label = "Cancelar comentario",
				text = "Cancelar",
				color = "$text.secondary",
				on_click = close_composer,
			},
			Action {
				tone = "primary",
				id = "comment-composer-save",
				label = "Guardar comentario",
				text = "Guardar",
				on_click = function()
					try_save(read, dispatch)
				end,
				disabled = function(): boolean
					return trim_body(body_state:get()) == ""
				end,
			},
		},
	}
end

function M.composer(read: any, dispatch: Dispatch, in_code: () -> boolean): Node
	session_dispatch = dispatch
	local bound_key = ""
	ui.effect(function()
		local key = snapshot_key(read())
		local remounted = key ~= bound_key
		bound_key = key
		if key == "" then
			return
		end
		if remounted and scope_key:peek() == key and composer_session:peek() ~= 0 then
			-- A visit to Home drops the core session, not the editor's local state.
			send_composer_session()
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
	ui.effect(function()
		local width = host_ref.width
		local next_width = if type(width) == "number" and width > 0 then width else nil
		if body_width_state:peek() ~= next_width then
			body_width_state:set(next_width)
		end
	end)
	local was_in_code = false
	ui.effect(function()
		local in_code_now = in_code()
		if in_code_now and not was_in_code then
			if inline_shown:peek() ~= 0 then
				inline_shown:set(0)
			end
			if inline_mounted:peek() ~= 0 then
				inline_mounted:set(0)
			end
		end
		was_in_code = in_code_now
		if not in_code_now then
			focused_composer = nil
		end
	end)
	local function active_inline(): boolean
		local target = target_state:get()
		if type(target) ~= "table" or not in_code() then
			return false
		end
		local session = composer_session:get()
		if session == 0 then
			return false
		end
		if inline_mounted:get() ~= session and inline_shown:get() ~= session then
			return false
		end
		local row = inline_anchor_row(target, read())
		if row == nil then
			return false
		end
		return composer_placement(read, true).mode == "inline"
	end
	ui.effect(function()
		local target = target_state:get()
		if type(target) == "table" then
			if active_inline() then
				current_placement = composer_placement(read, true)
			else
				current_placement = composer_placement(read, false)
			end
		elseif type(closing_target:get()) ~= "table" then
			current_placement = nil
		end
	end)
	local function docked_placement(): any
		if target_state:get() == nil and type(closing_target:get()) == "table" then
			local frozen = closing_placement:get()
			if type(frozen) == "table" then
				return frozen
			end
		end
		return composer_placement(read, false)
	end
	return ui.column {
		id = "comment-composer-host",
		ref = host_ref,
		absolute = true,
		left = 0,
		right = 0,
		bottom = 0,
		z = 10,
		items = function(): string
			return docked_placement().align
		end,
		px = "$space.6",
		pb = "$space.5",
		pointer_events = "none",
		ui.show(function(): boolean
			if target_state:get() == nil then
				if type(closing_target:get()) == "table" then
					return closing_mode:get() ~= "inline"
				end
				return true
			end
			return not active_inline()
		end, function(): Node
			return composer_body(read, dispatch, in_code, function(): number
				return docked_placement().width
			end)
		end),
	}
end

function M.composer_slot(
	read: () -> any,
	dispatch: Dispatch,
	row: number | (() -> number),
	old: number?,
	new: number?,
	layout: string,
	list_ref: Ref
): Node
	local function row_now(): number
		if type(row) == "function" then
			return math.floor((row :: () -> number)())
		end
		return math.floor(row :: number)
	end
	local function is_anchor(): boolean
		local active = target_state:get()
		local target = active
		if type(active) ~= "table" then
			if closing_mode:get() ~= "inline" then
				return false
			end
			target = closing_target:get()
		end
		if type(target) ~= "table" then
			return false
		end
		if type(active) == "table" then
			local session = composer_session:get()
			if
				session == 0
				or (inline_mounted:get() ~= session and inline_shown:get() ~= session)
				or composer_placement(read, true).mode ~= "inline"
			then
				return false
			end
		end
		local line = if target.side == "old" then old elseif target.side == "new" then new else nil
		local last = if type(target["end"]) == "number" then math.floor(target["end"]) else nil
		if line == nil or last == nil or line ~= last then
			return false
		end
		return inline_anchor_row(target, read()) == row_now()
	end
	ui.effect(function()
		local target = target_state:get()
		local session = composer_session:get()
		if type(target) ~= "table" or session == 0 then
			return
		end
		local line = if target.side == "old" then old elseif target.side == "new" then new else nil
		local last = if type(target["end"]) == "number" then math.floor(target["end"]) else nil
		if line == nil or last == nil or line ~= last then
			return
		end
		if inline_anchor_row(target, read()) ~= row_now() then
			return
		end
		if inline_mounted:peek() ~= session then
			inline_mounted:set(session)
		end
		ui.on_cleanup(function()
			if inline_mounted:peek() == session then
				inline_mounted:set(0)
			end
		end)
	end)
	local indent = if layout == "split" then Metrics.split_start else Metrics.unified_start
	local function max_width(): number
		if target_state:get() == nil and type(closing_target:get()) == "table" then
			local frozen = closing_placement:get()
			if type(frozen) == "table" and type(frozen.width) == "number" then
				return math.min(COMPOSER_MAX, frozen.width)
			end
		end
		local placement = composer_placement(read, true)
		if placement.mode == "inline" then
			current_placement = placement
			return placement.width
		end
		return COMPOSER_MAX
	end
	return ui.show(is_anchor, function(): Node
		ui.effect(function()
			local session = composer_session:get()
			if session == 0 then
				return
			end
			if inline_copy:peek() ~= session then
				inline_copy:set(session)
			end
			if inline_shown:peek() ~= session then
				inline_shown:set(session)
			end
			ui.on_cleanup(function()
				if inline_copy:peek() == session then
					inline_copy:set(0)
				end
			end)
		end)
		ui.effect(function()
			local target = target_state:get()
			local session = composer_session:get()
			if
				type(target) ~= "table"
				or session == 0
				or composer_progress:get() <= 0
				or inline_mounted:get() ~= session
				or revealed_composer == session
			then
				return
			end
			local cancel = ui.after(0, function()
				local current = target_state:peek()
				if
					type(current) ~= "table"
					or composer_session:peek() ~= session
					or revealed_composer == session
				then
					return
				end
				local slot = slot_ref:get()
				local composer = composer_ref:get()
				local list = list_ref:get()
				if not slot or not composer or not list then
					return
				end
				local pad = ui.theme.get("space.4") :: number?
				if type(pad) ~= "number" then
					pad = 8
				end
				local delta = ui.call_sync("diff.composer_reveal_delta", {
					anchor_bottom = slot.y + pad,
					composer_height = composer.height,
					viewport_top = list.y,
					viewport_bottom = list.y + list.height,
				})
				revealed_composer = session
				if type(delta) ~= "number" or delta == 0 then
					return
				end
				local snapshot = read()
				dispatch("scroll_to_composer", {
					workspace = snapshot.workspace,
					workspace_key = snapshot.workspace_key,
					row = row_now(),
					session = session,
					delta = delta,
				})
			end)
			ui.on_cleanup(cancel)
		end)
		return ui.column {
			ref = slot_ref,
			w_full = true,
			pl = indent,
			pr = "$space.6",
			pt = "$space.4",
			pb = "$space.4",
			hidden = function(): boolean
				return composer_progress:get() <= 0
			end,
			composer_body(read, dispatch, function(): boolean
				return true
			end, max_width),
		}
	end)
end

function M.inline(
	read: () -> any,
	drafts: State<{ any }>,
	row: number | (() -> number),
	old: number?,
	new: number?,
	layout: string,
	dispatch: Dispatch
): Node
	local indent = if layout == "split" then Metrics.split_start else Metrics.unified_start
	local function row_now(): number
		if type(row) == "function" then
			return math.floor((row :: () -> number)())
		end
		return math.floor(row :: number)
	end
	local cards = ui.computed(function(): { any }
		local out: { any } = {}
		local current = row_now()
		for _, draft in drafts:get() do
			local line = if draft.side == "old" then old else new
			if line and draft.outdated ~= true and draft["end"] == line then
				local target = target_at(current, draft.side)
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

function M.compose_file(snapshot: any, path: string)
	local key = snapshot_key(snapshot)
	if key == "" or snapshot.review_error ~= nil or not snapshot.base or not snapshot.head then
		return
	end
	activate_scope(key)
	local current = target_state:peek()
	if current then
		if current.mode ~= "create" or current.side ~= nil then
			return
		end
		-- Only an explicit click can move unsaved text to a new comparison.
		if current.base == snapshot.base and current.head == snapshot.head then
			return
		end
	else
		body_state:set("")
	end
	anchor:set(nil)
	selection:set(nil)
	pending_state:set(nil)
	local previous_key = if type(current) == "table" then composer_target_key(current) else ""
	local next_target = {
		mode = "create",
		workspace_key = key,
		workspace = snapshot.workspace,
		base = snapshot.base,
		head = snapshot.head,
		path = path,
	}
	target_state:set(next_target)
	if previous_key ~= composer_target_key(next_target) then
		new_composer_session()
	end
	remember_composer_focus()
end

local function compose(target: Target, first: Target?)
	activate_scope(target.workspace_key)
	local current = target_state:peek()
	if type(current) == "table" and (current.mode == "edit" or current.side == nil) then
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
	local previous_key = if type(current) == "table" then composer_target_key(current) else ""
	local next_target = {
		mode = "create",
		workspace_key = target.workspace_key,
		workspace = target.workspace,
		head = target.head,
		base = target.base,
		path = target.path,
		side = target.side,
		start = selected.start,
		["end"] = selected["end"],
	}
	target_state:set(next_target)
	if previous_key ~= composer_target_key(next_target) then
		new_composer_session()
	end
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
	if not target or (active and (active.mode == "edit" or active.side == nil)) then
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

function M.selected_reader(
	row: number | (() -> number),
	side: string,
	line: number?
): (() -> boolean)?
	if not line then
		return nil
	end
	local function row_now(): number
		if type(row) == "function" then
			return math.floor((row :: () -> number)())
		end
		return math.floor(row :: number)
	end
	local target: Target? = nil
	local target_stamp: string? = nil
	local selected = ui.computed(function(): boolean
		local current = preview:get() or selection:get()
		if not current or current.side ~= side or line < current.start or line > current["end"] then
			return false
		end
		local at = row_now()
		local stamp = `{at}|{side}|{tostring(current.workspace_key)}|{tostring(current.workspace)}|{tostring(current.head)}|{tostring(current.base)}`
		if target_stamp ~= stamp then
			target = nil
			target_stamp = stamp
		end
		target = target or target_at(at, side)
		return same_target(current, target)
	end)
	return function(): boolean
		return selected:get()
	end
end

function M.is_list_open(): boolean
	return list_open:get()
end

function M.toggle_list(dispatch: Dispatch)
	panel_return_focus = if list_open:peek() then nil else ui.focus_snapshot()
	dispatch("feedback_toggle")
end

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
