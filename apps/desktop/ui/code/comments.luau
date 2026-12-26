--!strict
-- Local draft comments: inline cards under the anchored diff lines, a side
-- panel listing every draft, and one composer for new and edited text.

local Metrics = require("../ds/metrics")
local Markdown = require("../markdown/document")
local Icon = require("../ds/icon")
local Action = require("../ds/action")
local IconAction = require("../ds/icon_action")
local Empty = require("../ds/empty")
local Button = require("../ds/button")
local Tooltip = require("../ds/tooltip")
local Feedback = require("./feedback")
local Shortcuts = require("../shortcuts")

type Dispatch = (string, any?) -> ()
type ComposerReveal = "pending" | "revealed" | "cancelled"
type PlacementMode = "inline" | "docked"
type Placement = { mode: PlacementMode, width: number, align: "start" | "center" }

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
local COMPOSER_INPUT_MAX = 72
local COMPOSER_INPUT_H = ui.raw(COMPOSER_INPUT_MAX, "compact multi-line composer field")
local COMPOSER_RISE: number = 8
local drag_width = ui.state("comments.drag_width", nil :: number?)
local function panel_min_width(): number
	return ui.theme.get("reviu.size.panel") :: number
end

local function clamp_panel_width(width: number): number
	local minimum = panel_min_width()
	return math.clamp(width, minimum, math.max(minimum, ui.window.size:get().width * 0.4))
end

local function panel_width(snapshot: any): number
	return clamp_panel_width(drag_width:get() or snapshot.comments_panel_width or panel_min_width())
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
local composer_ref = ui.ref()
local host_ref = ui.ref()
local list_width = ui.state("comments.list_width", nil :: number?)
local body_width_state = ui.state("comments.body_width", nil :: number?)
local focused_session = 0
local focus_placement = ""
local focus_reserved_for_reader = false
local composer_reveal: ComposerReveal = "pending"
local composer_session = ui.state("comments.composer_session", 0)
local inline_mounted = ui.state("comments.inline_mounted", 0)
-- Whether the row a composer opened under has one number column. It outlives the row, which a
-- scroll can recycle while the composer stays open.
local anchor_geometry = ui.state("comments.anchor_geometry", { session = 0, one_sided = false, digits = 1 })
local inline_shown = ui.state("comments.inline_shown", 0)
local closing_mode = ui.state("comments.closing_mode", "")
local closing_placement = ui.state<<Placement?>>("comments.closing_placement", nil)
local inline_copy = ui.state("comments.inline_copy", 0)
local current_placement: Placement? = nil
local session_dispatch: Dispatch? = nil
local M = {}

local function send_composer_session()
	if not session_dispatch then
		return
	end
	local session = composer_session:peek()
	local target = target_state:peek()
	if session ~= 0 and type(target) == "table" and target.mode == "create" and target.side ~= nil then
		session_dispatch("set_line_composer_session", { session = session, target = target })
	else
		session_dispatch("set_composer_session", session)
	end
end

local function new_composer_session(reveal: ComposerReveal?)
	local value = ui.call_sync("draft.new_session")
	local session = if type(value) == "number" and value > 0 then math.floor(value) else 0
	closing_target:set(nil)
	closing_mode:set("")
	closing_placement:set(nil)
	composer_reveal = reveal or "pending"
	focus_reserved_for_reader = false
	composer_session:set(session)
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
	composer_reveal = "pending"
	inline_mounted:set(0)
	inline_shown:set(0)
	send_composer_session()
end

function M.cancel_composer_reveal()
	composer_reveal = "cancelled"
end

function M.composer_reveal_cancelled(): boolean
	return composer_reveal == "cancelled"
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

local parked = ui.state("comments.parked", nil :: any)
local note_pending = ui.state("comments.note_pending", false)

local function edited(target: any, body: string): boolean
	return type(target) == "table" and body ~= (target.original_body or "")
end

local function buffer(target: any, op: string, body: string?): any
	return ui.call_sync("draft.buffer", {
		op = op, workspace = target.workspace_key,
		place = if target.mode == "edit" then `diff:edit:{target.id}`
			elseif target.mode == "reply" then `diff:reply:{target.reply_to}` else nil,
		diff = if target.mode == "create" then target else nil,
		body = body, original = target.original_body or "",
	})
end

local function keep_body(target: any)
	if type(target) == "table" then
		buffer(target, "keep", body_state:peek())
	end
end

local function take_body(target: any): string
	if type(target) ~= "table" then
		return ""
	end
	local text = buffer(target, "take", nil)
	return if type(text) == "string" then text else target.original_body or ""
end

function M.has_unsaved_text(): boolean
	return note_pending:get() or edited(target_state:get(), body_state:get())
		or ui.call_sync("draft.has_diff_buffers") == true
end
-- Keep a removed workspace reachable until its editor closes.
local composing = ui.shared("comments.composing", {} :: { [string]: boolean })
ui.effect(function()
	local key = scope_key:get()
	if key ~= "" then
		composing:set_key(key, target_state:get() ~= nil or parked:get() ~= nil)
	end
end)

local function capture_composer(): any
	local target = target_state:peek()
	keep_body(target)
	return {
		target = target,
		selection = selection:peek(),
		anchor = anchor:peek(),
		pending = pending_state:peek(),
		reveal_cancelled = composer_reveal == "cancelled",
	}
end

local function restore_composer(session: any)
	composer_return_focus = nil
	closing_target:set(nil)
	closing_mode:set("")
	closing_placement:set(nil)
	target_state:set(session.target)
	body_state:set(take_body(session.target))
	selection:set(session.selection)
	anchor:set(session.anchor)
	pending_state:set(session.pending)
	if type(session.target) == "table" then
		new_composer_session(if session.reveal_cancelled then "cancelled" else "pending")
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
		session.parked = parked:peek()
		sessions:set_key(previous, session)
	end
	local session = sessions:peek()[key] or {}
	sessions:set_key(key, nil)
	scope_key:set(key)
	parked:set(session.parked)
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

local function review_of(snapshot: any): any
	if type(snapshot) == "table" and type(snapshot.review) == "table" then
		return snapshot.review
	end
	return {
		note = "",
		message = "",
		revision = "",
		editable = false,
		files = {},
		guide = {},
		sent = { files = {}, guide = {} },
	}
end

local function review_editable(snapshot: any): boolean
	return review_of(snapshot).editable == true
end

local function draft_title(draft: any): string
	return if type(draft.title) == "string" then draft.title else ""
end

local function draft_key(draft: any): string
	return `{draft.id}|{draft.side}|{draft_path(draft)}|{tostring(draft.start)}|{tostring(draft["end"])}|{tostring(draft.outdated)}|{tostring(draft.point)}|{draft_title(draft)}|{draft_body(draft)}|{tostring(draft.reply_to)}`
end

local function draft_label(draft: any): string
	local range = draft_range(draft)
	local path = draft_path(draft)
	local title = draft_title(draft)
	if range ~= "" and path ~= "" then
		return `Borrador en {path} · {range}`
	elseif path ~= "" then
		return `Borrador en {path}`
	elseif title ~= "" then
		return `Borrador · {title}`
	elseif range ~= "" then
		return `Borrador · {range}`
	end
	return "Borrador"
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
	local title = if type(target) == "table" and type(target.title) == "string" then target.title else ""
	if path ~= "" and range ~= "" then
		return `{path} · {range}`
	elseif path ~= "" then
		return path
	elseif title ~= "" then
		return title
	end
	return range
end

local function target_at(row: any, side: string?, origin: (number | Target)?): Target?
	if type(row) ~= "number" then
		return nil
	end
	local ok, value = pcall(function()
		return ui.call_sync("diff.target", if side then { row = row, side = side, origin = origin } else { cursor = row })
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
	if target.mode == "reply" then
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

local placement_cache: { key: string, value: Placement } = {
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

local function composer_placement(read: () -> any, has_anchor: boolean): Placement
	local snapshot = read()
	local layout = if type(snapshot) == "table" and snapshot.layout == "split" then "split" else "unified"
	local anchored = anchor_geometry:get()
	local current = has_anchor and anchored.session == composer_session:get()
	local indent = Metrics.code_start(layout, current and anchored.one_sided, if current then anchored.digits else nil)
	local panel_open = list_open:get() or panel_progress:get() > 0
	local width = list_width:get()
	local body = body_width_state:get()
	local panel = if panel_open then panel_width(snapshot) else 0
	local key = `{tostring(has_anchor)}|{tostring(panel_open)}|{tostring(width)}|{layout}|{indent}|{tostring(body)}|{panel}`
	if placement_cache.key == key then
		return placement_cache.value
	end
	local ok, value = pcall(function()
		return ui.call_sync("diff.composer_layout", {
			has_anchor = has_anchor,
			panel_open = panel_open,
			list_width = width,
			indent = indent,
			panel_width = panel,
			body_width = body,
			padding = ui.theme.get("space.6") :: number,
		})
	end)
	local placement: Placement = { mode = "docked", width = COMPOSER_MIN, align = "center" }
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
	local current = current_placement
	local mode: PlacementMode = if session ~= 0 and inline_copy:peek() == session
		then "inline"
		else "docked"
	local placement: Placement = if current ~= nil and current.mode == mode then current
		else { mode = mode, width = COMPOSER_MAX, align = if mode == "inline" then "start" else "center" }
	closing_mode:set(mode)
	closing_placement:set({
		mode = mode,
		width = placement.width,
		align = placement.align,
	})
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

local function park_composer()
	local target = target_state:peek()
	keep_body(target)
	close_composer()
	if type(target) == "table" and target.mode == "reply" and session_dispatch then
		session_dispatch("park_reply", {
			workspace = target.workspace,
			workspace_key = target.workspace_key,
			id = target.reply_to,
		})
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
	local current = find_draft(snapshot, draft.id)
	if not current then
		return
	end
	local active = target_state:peek()
	if type(active) == "table" then
		if active.mode == "edit" and active.id == draft.id then
			return
		end
		park_composer()
	end
	selection:set(nil)
	anchor:set(nil)
	pending_state:set(nil)
	local target = {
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
	}
	body_state:set(take_body(target))
	target_state:set(target)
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

local function reveal_sent(item: any, read: () -> any, dispatch: Dispatch)
	local snapshot = read()
	local workspace = workspace_of(snapshot)
	local workspace_key = snapshot_key(snapshot)
	if workspace == "" or workspace_key == "" or type(item) ~= "table" or type(item.id) ~= "string" then
		return
	end
	focus_reserved_for_reader = true
	dispatch("reveal_sent_comment", {
		workspace = workspace,
		workspace_key = workspace_key,
		id = item.id,
	})
end

local function resolve_sent(item: any, read: () -> any, dispatch: Dispatch)
	local snapshot = read()
	local workspace = workspace_of(snapshot)
	local workspace_key = snapshot_key(snapshot)
	if workspace == "" or workspace_key == "" or type(item) ~= "table" or type(item.id) ~= "string" then
		return
	end
	dispatch("resolve_sent_comment", {
		workspace = workspace,
		workspace_key = workspace_key,
		id = item.id,
	})
end

local function resolve_all_sent(read: () -> any, dispatch: Dispatch)
	local snapshot = read()
	local workspace = workspace_of(snapshot)
	local workspace_key = snapshot_key(snapshot)
	if workspace == "" or workspace_key == "" then
		return
	end
	dispatch("resolve_all_sent", {
		workspace = workspace,
		workspace_key = workspace_key,
	})
end

local function reply_sent(item: any, path: string?, read: () -> any)
	local snapshot = read()
	local workspace = workspace_of(snapshot)
	local workspace_key = snapshot_key(snapshot)
	if
		workspace == ""
		or workspace_key == ""
		or type(item) ~= "table"
		or type(item.id) ~= "string"
	then
		return
	end
	activate_scope(workspace_key)
	local current = target_state:peek()
	if type(current) == "table" then
		if current.mode == "reply" and current.reply_to == item.id then
			return
		end
		park_composer()
	end
	anchor:set(nil)
	selection:set(nil)
	pending_state:set(nil)
	local target = {
		mode = "reply",
		reply_to = item.id,
		original_body = "",
		workspace_key = workspace_key,
		workspace = workspace,
		base = if type(snapshot.base) == "string" then snapshot.base else "",
		head = if type(snapshot.head) == "string" then snapshot.head else "",
		path = if type(path) == "string" then path else "",
		side = item.side,
		start = item.start,
		["end"] = item["end"],
		title = item.stop_title or item.title or "",
	}
	body_state:set(take_body(target))
	target_state:set(target)
	new_composer_session()
	remember_composer_focus()
end

local NOTE_SAVE_DELAY = 600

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

local NOTE_PAD_X = 10
local NOTE_PAD_Y = 8
local NOTE_BORDER = 1
local NOTE_FALLBACK_WIDTH = 360
local NOTE_MEASURE_BYTES = 4096

local NoteField = ui.component(function(props: {
	read: () -> any,
	review: () -> any,
	dispatch: Dispatch,
}): Node
	local draft = ui.use_state(nil :: string?)
	local waiting: (() -> ())? = nil
	local ref = ui.ref()
	local function line_height(): number
		return (ui.theme.get("font.line.md") :: number?) or 18.2
	end
	local function inset_height(): number
		return 2 * NOTE_PAD_Y + 2 * NOTE_BORDER
	end
	local function value(): string
		local typed = draft:get()
		return if typed ~= nil then typed else props.review().note
	end
	local content_h = ui.computed(function(): number
		local text = value()
		local line = line_height()
		local max_h = math.max(line, COMPOSER_INPUT_MAX - inset_height())
		if #text > NOTE_MEASURE_BYTES then
			return max_h
		end
		local first = 1
		for hard_break = 1, math.ceil(max_h / line) - 1 do
			local newline = string.find(text, "\n", first, true)
			if not newline then break end
			first = newline + 1
			if (hard_break + 1) * line >= max_h then
				return max_h
			end
		end
		local outer = ref.width or NOTE_FALLBACK_WIDTH
		local width = math.max(1, outer - 2 * NOTE_PAD_X - 2 * NOTE_BORDER)
		local size = ui.measure_text(text, {
			font = ui.theme.get("font.sans") :: string,
			size = ui.theme.get("font.size.md") :: number,
			line_height = line,
			max_w = width,
		})
		return math.clamp(size.h, line, max_h)
	end)
	local function cancel()
		if waiting ~= nil then
			waiting()
			waiting = nil
		end
	end
	local function flush()
		cancel()
		local text = draft:peek()
		if text == nil then
			return
		end
		set_review_note(props.read, props.dispatch, text)
	end
	ui.effect(function()
		if draft:get() == props.review().note then
			draft:set(nil)
		end
		note_pending:set(draft:peek() ~= nil)
	end)
	ui.on_cleanup(function()
		flush()
		note_pending:set(false)
	end)
	return ui.textarea {
		id = "review-note",
		ref = ref,
		value = value,
		on_change = function(note: string)
			if not review_editable(props.read()) then
				return
			end
			draft:set(note)
			cancel()
			waiting = ui.after(NOTE_SAVE_DELAY, function()
				waiting = nil
				flush()
			end)
		end,
		on_blur = flush,
		label = "Nota general",
		placeholder = "Nota general…",
		placeholder_color = "$text.tertiary",
		wrap = true,
		h = function(): number
			return content_h:get() + inset_height()
		end,
		w_full = true,
		read_only = function(): boolean
			return not review_editable(props.read())
		end,
		bg = "$surface.raised",
		color = "$text.primary",
		font = "$font.sans",
		text_size = "$font.size.md",
		line_height = "$font.line.md",
		px = "$reviu.space.compact",
		py = "$space.4",
		rounded = "$radius.lg",
		border = NOTE_BORDER,
		border_color = "$border",
		focus = { outline = 2, outline_color = "$focus.ring" },
	}
end)

local function edit_draft_in_place(draft: any, read: () -> any): any?
	local snapshot = read()
	local key = snapshot_key(snapshot)
	if type(draft) ~= "table" or type(draft.id) ~= "string" or workspace_of(snapshot) == "" or key == "" then
		return nil
	end
	local current = find_draft(snapshot, draft.id)
	if not current then
		return nil
	end
	begin_edit(current, snapshot, key)
	return current
end

local function edit_draft(draft: any, read: () -> any, dispatch: Dispatch)
	local current = edit_draft_in_place(draft, read)
	local session = composer_session:peek()
	if current and session ~= 0 then
		local snapshot = read()
		local workspace = workspace_of(snapshot)
		local key = snapshot_key(snapshot)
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
	if target.mode == "reply" then
		local seen = seen_draft_ids(snap)
		dispatch("add_reply_draft", {
			workspace = target.workspace,
			workspace_key = workspace_key,
			sent_id = target.reply_to,
			body = body,
		})
		pending_state:set({
			mode = "reply",
			workspace = target.workspace,
			workspace_key = workspace_key,
			reply_to = target.reply_to,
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
			elseif pending.mode == "reply" then
				if not pending.seen[draft.id]
					and draft.reply_to == pending.reply_to
					and draft.body == pending.body
				then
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
	if pending.mode == "reply" then
		return current.reply_to == pending.reply_to and current.workspace == pending.workspace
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

type InlineActions = { read: () -> any, dispatch: Dispatch }

local function inline_card(draft: any, indent: () -> number, actions: InlineActions?): Node
	local id = if actions then draft.id else nil
	local body = draft_body(draft)
	return ui.column {
		w_full = true,
		pl = indent,
		pr = "$space.6",
		py = "$space.2",
		ui.column {
			id = if id then `comment-card-{id}` else nil,
			role = if actions then "article" else nil,
			label = if actions then draft_label(draft) else nil,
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
					id = if id then `comment-edit-{id}` else nil,
					label = if actions then "Editar comentario" else nil,
					text = "Editar",
					color = "$reviu.mine.text",
					on_click = if actions then function()
						edit_draft_in_place(draft, actions.read)
					end else nil,
				},
				Action {
					tone = "inline",
					id = if id then `comment-delete-{id}` else nil,
					label = if actions then "Eliminar comentario" else nil,
					text = "Eliminar",
					color = "$text.tertiary",
					on_click = if actions then function()
						delete_draft(draft, actions.read, actions.dispatch)
					end else nil,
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

local PANEL_TEXT = "$font.size.sm"
local PANEL_FOCUS: Styles = { outline = 2, outline_offset = -2, outline_color = "$focus.ring" }

local function list_card(item: any, path: string?, read: () -> any, dispatch: Dispatch): Node
	local id = item.id
	local anchor_label = if path then item.range or "Archivo" else item.stop_title
	local destination = if path and item.range then `{item.range} en {path}` else path or anchor_label
	local revealable = item.revealable == true
	return ui.column {
		id = `comment-list-card-{id}`,
		role = "article",
		label = destination,
		w_full = true,
		bg = "$surface.raised",
		border = 1,
		border_color = "$border",
		rounded = "$radius.lg",
		overflow = "hidden",
		Button {
			id = `comment-list-reveal-{id}`,
			-- Without a destination the strip stays a plain label: no action to offer.
			label = if revealable then `Ir a {destination}` else destination,
			w_full = true,
			items = "center",
			px = "$reviu.space.compact",
			py = "$space.3",
			gap = "$reviu.space.compact",
			bg = "$surface.sunken",
			border_sides = { 0, 0, 1, 0 },
			border_color = "$border",
			rounded = 0,
			cursor = if revealable then "pointer" else "default",
			hover = if revealable then { bg = "$hover" } else nil,
			active = if revealable then { bg = "$pressed" } else nil,
			focus = PANEL_FOCUS,
			disabled = not revealable,
			dim = false,
			on_click = function()
				local snapshot = read()
				focus_reserved_for_reader = true
				dispatch("reveal_draft", {
					workspace = workspace_of(snapshot),
					workspace_key = snapshot_key(snapshot),
					id = id,
				})
			end,
			ui.text {
				anchor_label,
				literal = true,
				min_w = 0,
				shrink = if path then 0 else 1,
				truncate = path == nil,
				font = "$font.mono",
				text_size = PANEL_TEXT,
				color = if path then "$reviu.mine.text" else "$text.primary",
			},
			if item.excerpt and item.excerpt ~= "" then ui.text {
				id = `comment-excerpt-{id}`,
				item.excerpt,
				literal = true,
				grow = 1,
				min_w = 0,
				truncate = true,
				font = "$font.mono",
				text_size = PANEL_TEXT,
				color = "$text.secondary",
			} else nil,
		},
		if type(item.reply_to) == "string" and item.reply_to ~= "" then ui.row {
			w_full = true,
			px = "$reviu.space.compact",
			pt = "$reviu.space.compact",
			ui.text {
				id = `comment-list-reply-{id}`,
				"En respuesta a tu comentario enviado",
				text_size = "$font.size.xs",
				color = "$reviu.mine.text",
			},
		} else nil,
		ui.text {
			item.body,
			literal = true,
			wrap = true,
			w_full = true,
			px = "$reviu.space.compact",
			pt = "$reviu.space.compact",
			pb = "$space.3",
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			color = "$text.primary",
		},
		ui.row {
			w_full = true,
			items = "center",
			gap = "$space.1",
			px = "$space.2",
			pb = "$space.2",
			if item.outdated then ui.row {
				id = `comment-outdated-{id}`,
				px = "$space.2",
				gap = "$space.2",
				shrink = 0,
				items = "center",
				rounded = "$radius.md",
				bg = "$reviu.warn.bg",
				border = 1,
				border_color = "$reviu.warn.line",
				Icon.view("warning", 12, "$warning"),
				ui.text { "Desactualizado", text_size = "$font.size.xs", color = "$warning" },
			} else nil,
			ui.div { grow = 1, min_w = 0 },
			Action {
				tone = "inline",
				id = `comment-list-edit-{id}`,
				label = "Editar comentario",
				text = "Editar",
				on_click = function()
					edit_draft(item, read, dispatch)
				end,
			},
			Action {
				tone = "inline",
				id = `comment-list-delete-{id}`,
				label = "Eliminar comentario",
				text = "Eliminar",
				on_click = function()
					delete_draft(item, read, dispatch)
				end,
			},
		},
	}
end

local function card_key(item: any): string
	-- A card is built once per key; a header that gains or loses its
	-- destination is a different control, so it builds again.
	return if item.revealable then item.id else `{item.id}:label`
end

local function file_group(group: any, read: () -> any, dispatch: Dispatch): Node
	return ui.column {
		w_full = true,
		gap = "$space.4",
		ui.row {
			w_full = true,
			items = "center",
			tooltip = Tooltip.view(group.path),
			tooltip_delay = Tooltip.delay,
			ui.text {
				group.dir, literal = true, truncate = true, min_w = 0,
				font = "$font.mono", text_size = PANEL_TEXT, color = "$text.tertiary",
			},
			ui.text {
				group.name, literal = true, shrink = 0,
				font = "$font.mono", text_size = PANEL_TEXT, weight = "$font.weight.medium",
			},
		},
		ui.each(group.items, function(item: any): Node
			return list_card(item, group.path, read, dispatch)
		end, { key = card_key, gap = "$space.4" }),
	}
end

local function sent_key(item: any): string
	return `{item.id}|{item.body or ""}|{item.answer or ""}|{item.range or ""}|{item.stop_title or ""}|{tostring(item.code)}|{tostring(item.revealable)}`
end

local function sent_card(item: any, path: string?, read: () -> any, dispatch: Dispatch): Node
	local id = item.id
	local anchor_label = if path then item.range or "Archivo" else item.stop_title
	local destination = if path and item.range then `{item.range} en {path}` else path or anchor_label
	local revealable = item.revealable == true
	return ui.column {
		id = `sent-card-{id}`,
		role = "article",
		label = destination,
		w_full = true,
		gap = 0,
		overflow = "hidden",
		Button {
			id = `sent-reveal-{id}`,
			label = if revealable then `Ir a {destination}` else destination,
			w_full = true,
			items = "center",
			px = "$reviu.space.compact",
			py = "$space.3",
			gap = "$reviu.space.compact",
			bg = "transparent",
			border = 0,
			rounded = 0,
			cursor = if revealable then "pointer" else "default",
			hover = if revealable then { bg = "$hover" } else nil,
			active = if revealable then { bg = "$pressed" } else nil,
			focus = PANEL_FOCUS,
			disabled = not revealable,
			on_click = function()
				reveal_sent(item, read, dispatch)
			end,
			ui.text {
				anchor_label,
				literal = true,
				min_w = 0,
				shrink = if path then 0 else 1,
				truncate = path == nil,
				font = "$font.mono",
				text_size = PANEL_TEXT,
				color = "$text.secondary",
			},
		},
		ui.text {
			item.body,
			literal = true,
			wrap = true,
			w_full = true,
			px = "$reviu.space.compact",
			pb = "$space.3",
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			color = "$text.secondary",
		},
		if type(item.answer) == "string" and item.answer ~= "" then ui.column {
			id = `sent-answer-{id}`,
			w_full = true,
			px = "$reviu.space.compact",
			pb = "$space.3",
			ui.column {
				w_full = true,
				gap = "$space.1",
				px = "$space.4",
				py = "$space.3",
				bg = "$surface.sunken",
				rounded = "$radius.md",
				ui.text {
					id = `sent-answer-label-{id}`,
					"Respuesta",
					text_size = "$font.size.xs",
					weight = "$font.weight.medium",
					color = "$text.tertiary",
				},
				if item.answer_formatted then Markdown.view {
					id = `sent-answer-body-{id}`,
					text = item.answer,
					variant = "answer",
				} else ui.text {
					id = `sent-answer-body-{id}`,
					item.answer,
					literal = true,
					wrap = true,
					w_full = true,
					selectable = true,
					text_size = "$font.size.md",
					line_height = "$font.line.md",
					color = "$text.primary",
				},
			},
		} else nil,
		ui.row {
			w_full = true,
			items = "center",
			gap = "$space.1",
			pl = "$reviu.space.compact",
			pr = "$space.2",
			pb = "$space.2",
			if item.code == "changed" then ui.row {
				id = `sent-changed-{id}`,
				px = "$space.2",
				gap = "$space.2",
				shrink = 0,
				items = "center",
				rounded = "$radius.md",
				bg = "$reviu.warn.bg",
				border = 1,
				border_color = "$reviu.warn.line",
				Icon.view("warning", 12, "$warning"),
				ui.text { "El código ha cambiado", text_size = "$font.size.xs", color = "$warning" },
			} else nil,
			ui.div { grow = 1, min_w = 0 },
			if type(item.answer) == "string" and item.answer ~= "" then Action {
				tone = "inline",
				id = `sent-reply-{id}`,
				label = "Contestar al comentario",
				text = "Contestar",
				disabled = function(): boolean
					return not review_editable(read())
				end,
				on_click = function()
					reply_sent(item, path, read)
				end,
			} else nil,
			Action {
				tone = "inline",
				id = `sent-resolve-{id}`,
				label = "Marcar comentario como resuelto",
				text = "Resuelto",
				disabled = function(): boolean
					return not review_editable(read())
				end,
				on_click = function()
					resolve_sent(item, read, dispatch)
				end,
			},
		},
	}
end

local function sent_file_group(group: any, read: () -> any, dispatch: Dispatch): Node
	return ui.column {
		w_full = true,
		gap = "$space.3",
		ui.row {
			w_full = true,
			items = "center",
			tooltip = Tooltip.view(group.path),
			tooltip_delay = Tooltip.delay,
			ui.text {
				group.dir, literal = true, truncate = true, min_w = 0,
				font = "$font.mono", text_size = PANEL_TEXT, color = "$text.tertiary",
			},
			ui.text {
				group.name, literal = true, shrink = 0,
				font = "$font.mono", text_size = PANEL_TEXT, weight = "$font.weight.medium",
				color = "$text.secondary",
			},
		},
		ui.each(group.items, function(item: any): Node
			return sent_card(item, group.path, read, dispatch)
		end, { key = sent_key, gap = "$space.2" }),
	}
end

local function panel_header(read: () -> any, review: () -> any, dispatch: Dispatch): Node
	return ui.column {
		id = "comments-header",
		w_full = true,
		shrink = 0,
		gap = "$space.5",
		px = "$space.6",
		pt = "$reviu.size.contentInset",
		pb = "$space.5",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$border",
		ui.row {
			w_full = true,
			items = "center",
			gap = "$space.4",
			ui.text {
				"Comentarios",
				text_size = "$font.size.xl",
				weight = "$font.weight.semibold",
			},
			ui.text {
				id = "comments-count",
				function(): string
					local panel = Feedback.read(read())
					return tostring(if panel then panel.count else 0)
				end,
				px = "$space.3",
				bg = "$pressed",
				rounded = "$radius.full",
				font = "$font.mono",
				text_size = PANEL_TEXT,
				color = "$text.secondary",
			},
			ui.div { grow = 1, min_w = 0 },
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
		ui.row {
			w_full = true,
			items = "center",
			gap = "$space.4",
			ui.text {
				function(): string return workspace_of(read()) end,
				literal = true, min_w = 0, truncate = true,
				font = "$font.mono", text_size = PANEL_TEXT, color = "$text.secondary",
			},
			ui.text {
				function(): string return `rev {review().revision}` end,
				literal = true, shrink = 0,
				font = "$font.mono", text_size = PANEL_TEXT, color = "$text.tertiary",
			},
		},
		ui.column {
			w_full = true,
			gap = "$space.4",
			-- The root shortcut skips text fields, so the note sends here.
			on_key = function(e: KeyEvent): boolean
				return Feedback.send_shortcut(e, Feedback.read(read()), dispatch)
			end,
			ui.text {
				"Nota general",
				text_size = "$reviu.font.size.12",
				weight = "$font.weight.medium",
				color = "$text.secondary",
			},
			NoteField { read = read, review = review, dispatch = dispatch },
		},
	}
end

local function panel_body(read: () -> any, dispatch: Dispatch, edge_color: () -> string): Node
	local function feedback() return Feedback.read(read()) end
	local function review() return review_of(read()) end
	local function sent() return review().sent end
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
		border_color = edge_color,
		opacity = function(): number return panel_progress:get() end,
		hidden = function(): boolean return panel_progress:get() <= 0 end,
		pointer_events = function(): "auto" | "none"
			return if list_open:get() then "auto" else "none"
		end,
		panel_header(read, review, dispatch),
		ui.scroll {
			id = "comments-list",
			w_full = true,
			grow = 1,
			basis = 0,
			min_h = 0,
			scrollbar = false,
			p = "$space.6",
			ui.column {
				w_full = true,
				gap = "$space.7",
				ui.show(function(): boolean
					local panel = feedback()
					return panel ~= nil and panel.sent ~= nil
				end, function(): Node return Feedback.sent(feedback) end),
				ui.show(function(): boolean return #review().files > 0 end, function(): Node
					return ui.each(ui.computed(function(): { any } return review().files end), function(group: any): Node
						return file_group(group, read, dispatch)
					end, { key = function(group: any): string return group.path end, gap = "$space.7" })
				end),
				ui.show(function(): boolean return #review().guide > 0 end, function(): Node
					return ui.column {
						w_full = true,
						gap = "$space.4",
						ui.text { "Guía", font = "$font.mono", text_size = PANEL_TEXT, weight = "$font.weight.medium" },
						ui.each(ui.computed(function(): { any } return review().guide end), function(item: any): Node
							return list_card(item, nil, read, dispatch)
						end, { key = card_key, gap = "$space.4" }),
					}
				end),
				ui.show(function(): boolean
					local items = sent()
					return #items.files > 0 or #items.guide > 0
				end, function(): Node
					return ui.column {
						id = "sent-section",
						w_full = true,
						gap = "$space.4",
						ui.row {
							w_full = true,
							items = "center",
							gap = "$space.4",
							ui.text {
								"Enviados",
								font = "$font.mono",
								text_size = PANEL_TEXT,
								weight = "$font.weight.medium",
								color = "$text.secondary",
							},
							ui.div { grow = 1, min_w = 0 },
							Action {
								tone = "inline",
								id = "sent-resolve-all",
								label = "Resolver todos los comentarios enviados",
								text = "Resolver todos",
								disabled = function(): boolean
									return not review_editable(read())
								end,
								on_click = function()
									resolve_all_sent(read, dispatch)
								end,
							},
						},
						ui.each(ui.computed(function(): { any } return sent().files end), function(group: any): Node
							return sent_file_group(group, read, dispatch)
						end, { key = function(group: any): string
							local keys = {}
							for _, item in group.items do
								table.insert(keys, sent_key(item))
							end
							return `{group.path}|{table.concat(keys, ";")}`
						end, gap = "$space.7" }),
						ui.show(function(): boolean return #sent().guide > 0 end, function(): Node
							return ui.column {
								w_full = true,
								gap = "$space.3",
								ui.text {
									"Guía",
									font = "$font.mono",
									text_size = PANEL_TEXT,
									weight = "$font.weight.medium",
									color = "$text.tertiary",
								},
								ui.each(ui.computed(function(): { any } return sent().guide end), function(item: any): Node
									return sent_card(item, nil, read, dispatch)
								end, { key = sent_key, gap = "$space.2" }),
							}
						end),
					}
				end),
				ui.show(function(): boolean
					local panel = feedback()
					return panel ~= nil and panel.show_empty
				end, function(): Node
					return ui.column {
						w_full = true,
						gap = "$space.4",
						items = "start",
						Empty { icon = "chat-circle" },
						ui.text {
							id = "comments-empty",
							"Sin comentarios",
							text_size = "$font.size.md",
							color = "$text.tertiary",
						},
					}
				end),
			},
		},
		Feedback.footer(feedback, function(): string return review().message end, dispatch),
	}
end

function M.panel(read: () -> any, dispatch: Dispatch, top: () -> number): Node
	local hovered = ui.use_state(false)
	local drag: { x: number, width: number }? = nil
	local function save_width(width: number)
		dispatch("set_comments_panel_width", if width <= panel_min_width() then 0 else math.floor(width))
	end
	local function cancel_resize()
		drag = nil
		drag_width:set(nil)
		hovered:set(false)
	end
	ui.effect(function()
		if not ui.window.active:get() or not list_open:get() then
			cancel_resize()
		end
	end)
	ui.on_cleanup(cancel_resize)

	return ui.column {
		id = "comments-panel-slot",
		absolute = true,
		top = top,
		right = 0,
		bottom = 0,
		w = function(): number return panel_width(read()) end,
		max_w = "100%",
		z = 8,
		-- The guide's bare keys stay with what has focus in the drawer: they
		-- would act on the guide behind it from the app's root. With nothing
		-- focused (a press on its blank space) they are the app's, as 1-3 are.
		on_key = function(e: KeyEvent): boolean
			return Shortcuts.resolve("guide", e) ~= nil
		end,
		x = function(): number
			return (1 - panel_progress:get()) * panel_width(read())
		end,
		panel_body(read, dispatch, function(): string
			return if hovered:get() or drag_width:get() ~= nil then "$border.strong" else "$border"
		end),
		ui.div {
			id = "comments-resize",
			absolute = true,
			top = 0,
			bottom = 0,
			left = function(): number return -(ui.theme.get("space.3") :: number) / 2 end,
			w = "$space.3",
			hidden = function(): boolean return not list_open:get() or panel_progress:get() < 1 end,
			cursor = "col_resize",
			focusable = true,
			role = "group",
			label = "Ancho del panel",
			focus = PANEL_FOCUS,
			on_hover = function(inside: boolean) hovered:set(inside) end,
			on_press = function(e: PointerEvent)
				if e.clicks == 2 then return end
				local width = panel_width(read())
				drag = { x = e.x, width = width }
				drag_width:set(width)
			end,
			on_pointer_move = function(e: PointerEvent)
				local start = drag
				if start then drag_width:set(clamp_panel_width(start.width + start.x - e.x)) end
			end,
			on_release = function(e: PointerEvent)
				local start = drag
				drag = nil
				drag_width:set(nil)
				if start then
					local width = clamp_panel_width(start.width + start.x - e.x)
					if width ~= start.width then save_width(width) end
				end
			end,
			on_double_click = function() save_width(panel_min_width()) end,
			on_key = function(e: KeyEvent): boolean
				if e.key ~= "ArrowLeft" and e.key ~= "ArrowRight" then return false end
				local width = panel_width(read())
				local step = ui.theme.get("space.6") :: number
				local next_width = clamp_panel_width(width + (if e.key == "ArrowLeft" then step else -step))
				if next_width ~= width then save_width(next_width) end
				return true
			end,
		},
	}
end

local function composer_body(
	read: () -> any,
	dispatch: Dispatch,
	in_code: () -> boolean,
	mode: PlacementMode,
	max_width: (() -> number)?
): Node
	local editing = function(): boolean
		local target = target_state:get() or closing_target:get()
		return type(target) == "table" and target.mode == "edit"
	end
	local replying = function(): boolean
		local target = target_state:get() or closing_target:get()
		return type(target) == "table" and target.mode == "reply"
	end
	local stays_open = function(): boolean
		local target = target_state:get() or closing_target:get()
		return type(target) == "table" and target.mode ~= "create"
	end
	local visible = ui.computed(function(): boolean
		return composer_progress:get() > 0 and (in_code() or stays_open())
	end)
	-- A resize may replace this input while the focus callback is queued.
	-- Only record the placement once its own input has taken focus.
	local input_ref = ui.ref()
	ui.effect(function()
		local session = composer_session:get()
		local target = target_state:get()
		if session == 0 or not visible:get() or type(target) ~= "table" then
			return
		end
		if focus_reserved_for_reader or (session == focused_session and mode == focus_placement) then
			return
		end
		local cancel = ui.after(0, function()
			local input = input_ref:peek()
			if input and visible:peek() and not focus_reserved_for_reader
				and composer_session:peek() == session and input:focus({ scroll = false }) then
				focused_session = session
				focus_placement = mode
			end
		end)
		ui.on_cleanup(cancel)
	end)
	return ui.column {
		id = "comment-composer",
		ref = composer_ref,
		role = "group",
		label = function(): string
			return if replying() then "Contestar comentario"
				elseif editing() then "Editar comentario" else "Nuevo comentario"
		end,
		on_key = function(e: KeyEvent): boolean
			if Feedback.submit_key(e) then
				if not e["repeat"] then try_save(read, dispatch) end
				return true
			elseif e.key == "Escape" then
				park_composer()
				return true
			end
			return false
		end,
		w_full = true,
		max_w = max_width or COMPOSER_W,
		opacity = function(): number
			return if visible:get() then composer_progress:get() else 0
		end,
		hidden = function(): boolean
			return not visible:get()
		end,
		pointer_events = function(): "auto" | "none"
			return if visible:get() and target_state:get() ~= nil then "auto" else "none"
		end,
		bg = "$surface.raised",
		border = 1,
		border_color = "$border.strong",
		rounded = "$radius.lg",
		p = "$space.4",
		gap = "$space.3",
		ui.row {
			id = "comment-composer-target",
			grow = 1,
			min_w = 0,
			items = "center",
			gap = "$space.2",
			ui.text {
				function(): string
					local target = target_state:get() or closing_target:get()
					if type(target) ~= "table" then
						return ""
					end
					local lead = if target.mode == "reply" then "Contestar comentario"
						elseif target.mode == "edit" then "Editar comentario" else "Nuevo comentario"
					return if target_label(target) ~= "" then `{lead} ·` else lead
				end,
				literal = true,
				shrink = 0,
				text_size = "$font.size.sm",
				weight = "$font.weight.medium",
				color = "$text.primary",
			},
			ui.text {
				id = "comment-composer-place",
				function(): string
					local target = target_state:get() or closing_target:get()
					return if type(target) == "table" then target_label(target) else ""
				end,
				literal = true,
				truncate = true,
				grow = 1,
				min_w = 0,
				font = "$font.mono",
				weight = "$font.weight.light",
				text_size = "$font.size.sm",
				color = "$text.primary",
			},
		},

		ui.textarea {
			id = "comment-composer-input",
			ref = input_ref,
			value = body_state,
			on_focus = function() focus_reserved_for_reader = false end,
			on_blur = function() focus_reserved_for_reader = true end,
			label = function(): string
				return if replying() then "Respuesta"
					elseif editing() then "Editar comentario" else "Comentario"
			end,
			placeholder = function(): string
				return if replying() then "Escribe tu respuesta…" else "Escribe un comentario…"
			end,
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
				on_click = park_composer,
			},
			Action {
				tone = "note",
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
			local saved = parked:peek()
			if not target and saved then
				parked:set(nil)
				restore_composer(saved)
			end
		elseif target and target.mode == "create" then
			parked:set(capture_composer())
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
	local function docked_placement(): Placement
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
		y = function(): number
			return (1 - composer_progress:get()) * COMPOSER_RISE
		end,
		items = function(): Align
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
			return composer_body(read, dispatch, in_code, "docked", function(): number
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
	one_sided: boolean,
	digits: number,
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
		local anchored = anchor_geometry:peek()
		if anchored.session ~= session or anchored.one_sided ~= one_sided or anchored.digits ~= digits then
			anchor_geometry:set({ session = session, one_sided = one_sided, digits = digits })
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
	local function indent(): number
		local snapshot = read()
		local layout = if type(snapshot) == "table" and snapshot.layout == "split" then "split" else "unified"
		return Metrics.code_start(layout, one_sided, digits)
	end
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
		local slot_ref = ui.ref()
		local clip_ref = ui.ref()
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
			local height = clip_ref.height
			if
				type(target) ~= "table"
				or session == 0
				or not height
				or height <= 0
				or inline_mounted:get() ~= session
				or composer_reveal ~= "pending"
			then
				return
			end
			local cancel = ui.after(0, function()
				local current = target_state:peek()
				if
					type(current) ~= "table"
					or composer_session:peek() ~= session
					or composer_reveal ~= "pending"
				then
					return
				end
				local slot = slot_ref:get()
				local composer = composer_ref:get()
				local list = list_ref:get()
				if not slot or not composer or not list then
					return
				end
				local space = ui.theme.get("space.4")
				local pad = if type(space) == "number" then space else 8
				local composer_height, anchor_y = composer.height, slot.y
				local viewport_top, viewport_height = list.y, list.height
				assert(composer_height ~= nil and anchor_y ~= nil and viewport_top ~= nil and viewport_height ~= nil)
				local visible_height = math.min(height - pad, composer_height)
				local delta = ui.call_sync("diff.composer_reveal_delta", {
					anchor_bottom = anchor_y + pad,
					composer_height = visible_height,
					viewport_top = viewport_top,
					viewport_bottom = viewport_top + viewport_height,
				})
				local slot_height = slot.height
				assert(slot_height ~= nil)
				if height >= slot_height then
					composer_reveal = "revealed"
				end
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
			ref = clip_ref,
			w_full = true,
			h = function(): number
				return (slot_ref.height or 0) * composer_progress:get()
			end,
			overflow = function(): "visible" | "hidden"
				return if composer_progress:get() >= 1 then "visible" else "hidden"
			end,
			ui.column {
				ref = slot_ref,
				w_full = true,
				shrink = 0,
				pl = indent,
				pr = "$space.6",
				pt = "$space.4",
				pb = "$space.4",
				composer_body(read, dispatch, function(): boolean
					return true
				end, "inline", max_width),
			},
		}
	end)
end

function M.inline_preview(drafts: { any }, indent: () -> number): { Node }
	local cards: { Node } = {}
	for _, draft in drafts do
		table.insert(cards, inline_card(draft, indent, nil))
	end
	return cards
end

function M.inline(
	read: () -> any,
	drafts: State<{ any }>,
	row: number | (() -> number),
	old: number?,
	new: number?,
	indent: () -> number,
	dispatch: Dispatch
): (Node, () -> { any })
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
	local actions = { read = read, dispatch = dispatch }
	return ui.each(cards, function(draft: any): Node
		return inline_card(draft, indent, actions)
	end, {
		key = draft_key,
	}), function(): { any }
		return cards:peek()
	end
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
	if not current or current.path ~= path or buffer(next_target, "read", nil) ~= nil then
		keep_body(current)
		body_state:set(take_body(next_target))
	end
	target_state:set(next_target)
	if previous_key ~= composer_target_key(next_target) then
		new_composer_session()
	end
	remember_composer_focus()
end

local function compose(target: Target, first: Target?)
	activate_scope(target.workspace_key)
	local current = target_state:peek()
	if type(current) == "table" and (current.mode ~= "create" or current.side == nil) then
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
	if same_target(current, next_target) and current.start == next_target.start and current["end"] == next_target["end"] then
		return
	end
	local previous_anchor = anchor:peek()
	if first and same_target(current, next_target) and same_target(previous_anchor, first) and previous_anchor.line == first.line then
		if buffer(next_target, "read", nil) ~= nil then
			return
		end
	else
		keep_body(current)
		body_state:set(take_body(next_target))
	end
	anchor:set(first or target)
	selection:set(selected)
	pending_state:set(nil)
	target_state:set(next_target)
	new_composer_session()
	remember_composer_focus()
end

function M.gutter_click(row: number, side: string, shift: boolean)
	local target = target_at(row, side)
	if not target then
		return
	end
	local first = anchor:peek()
	if shift and same_target(first, target) then
		local ranged = target_at(row, side, first)
		if not ranged then
			return
		end
		compose(ranged, first)
		return
	end
	compose(target, nil)
end

function M.compose_at_cursor(snapshot: any, row: number?)
	if not review_editable(snapshot) or target_state:peek() ~= nil then
		return
	end
	local target = target_at(row, nil)
	if target then
		compose(target, nil)
	end
end

function M.resize_range(grow: boolean): boolean
	local current = target_state:peek()
	if not current or current.mode ~= "create" or current.side == nil then
		return false
	end
	local finish = ui.call_sync("diff.comment_end", {
		workspace = current.workspace, base = current.base, head = current.head,
		path = current.path, side = current.side, line = current.start,
		["end"] = current["end"], grow = grow,
	})
	if type(finish) ~= "number" then
		return false
	end
	local next_target = table.clone(current)
	next_target["end"] = finish
	selection:set(next_target)
	target_state:set(next_target)
	send_composer_session()
	return true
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

-- How far the comments drawer reaches over the workspace's right edge now.
function M.covered(code: any): number
	if type(code) ~= "table" or code.state == "preview" then
		return 0
	end
	local progress = panel_progress:get()
	return if progress > 0 then panel_width(code) * progress else 0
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
