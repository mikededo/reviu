--!strict
-- Guide comments: one in-place composer per block or code line, saved drafts as
-- the blue cards of Code, and the same add/edit/delete flow as the diff.

local Action = require("../ds/action")
local Icon = require("../ds/icon")
local Feedback = require("../code/feedback")
require("../ds/theme")

type Dispatch = (string, any?) -> ()

local sessions = ui.state("guide.comments.sessions", {} :: { [string]: any })
local active = ui.state("guide.comments.active", {} :: { [string]: string })
local buffer_version = ui.state("guide.comments.buffer_version", 0)
local return_focus: any = nil
local available_slots: { [string]: { [string]: boolean } } = {}

local M = {}

local function workspace(read: () -> any): (string, string)
	local snapshot = read()
	local guide = if type(snapshot) == "table" then snapshot.guide else nil
	local name = if type(guide) == "table" and type(guide.workspace) == "string" then guide.workspace
		else if type(snapshot) == "table" and type(snapshot.workspace) == "string" then snapshot.workspace else ""
	local key = if type(guide) == "table" and type(guide.workspace_key) == "string" then guide.workspace_key
		else if type(snapshot) == "table" and type(snapshot.code) == "table" and type(snapshot.code.workspace_key) == "string" then snapshot.code.workspace_key else name
	return name, key
end

local function global_key(workspace_key: string, slot: string): string
	return workspace_key .. "\n" .. slot
end

local function copy_table(source: any): any
	local out: any = {}
	if type(source) == "table" then
		for key, value in pairs(source) do
			out[key] = value
		end
	end
	return out
end

local function write_session(gkey: string, value: any)
	local next_all = copy_table(sessions:peek())
	next_all[gkey] = value
	sessions:set(next_all)
end

local function patch_session(gkey: string, fields: { [string]: any })
	local current = sessions:peek()[gkey]
	if type(current) ~= "table" then
		return
	end
	local next_session = copy_table(current)
	for key, value in pairs(fields) do
		next_session[key] = value
	end
	write_session(gkey, next_session)
end

local function remove_session(gkey: string)
	local all = sessions:peek()
	if all[gkey] == nil then
		return
	end
	local next_all = copy_table(all)
	local removed = next_all[gkey]
	next_all[gkey] = nil
	sessions:set(next_all)
	if type(removed) == "table" and type(removed.ws_key) == "string" and removed.ws_key ~= "" then
		local next_active = copy_table(active:peek())
		if next_active[removed.ws_key] == gkey then
			next_active[removed.ws_key] = nil
			active:set(next_active)
		end
	end
end

local function activate(ws_key: string, gkey: string)
	local current = active:peek()
	if current[ws_key] == gkey then
		return
	end
	local next_active = copy_table(current)
	next_active[ws_key] = gkey
	active:set(next_active)
end

local function remember_focus()
	if return_focus == nil then
		return_focus = ui.focus_snapshot()
	end
end

local function restore_focus()
	local snapshot = return_focus
	return_focus = nil
	if snapshot ~= nil then
		snapshot:restore()
	end
end

function M.key_string(key: any): string
	if type(key) ~= "table" then
		return ""
	end
	return `{tostring(key.list)}|{tostring(key.stop)}|{tostring(key.change or "")}|{tostring(key.index)}`
end

function M.text_slot(point: string): string
	return "text:" .. point
end

function M.line_slot(key: any, side: string, number: number): string
	return `line:{M.key_string(key)}:{side}:{number}`
end

function M.point_drafts(read: () -> any, point: string): { any }
	local snapshot = read()
	local code = if type(snapshot) == "table" then snapshot.code else nil
	local drafts = if type(code) == "table" and type(code.drafts) == "table" then code.drafts else {}
	local out: { any } = {}
	for _, draft in drafts do
		if type(draft) == "table" and draft.point == point and draft.side == nil then
			table.insert(out, draft)
		end
	end
	return out
end

function M.line_drafts(read: () -> any, reference: any): { any }
	local snapshot = read()
	local code = if type(snapshot) == "table" then snapshot.code else nil
	local drafts = if type(code) == "table" and type(code.drafts) == "table" then code.drafts else {}
	local shown: { [string]: boolean } = {}
	if type(reference) == "table" and type(reference.rows) == "table" then
		for _, row in reference.rows do
			if type(row) == "table" and row.type == "line" then
				if type(row.left) == "table" then
					shown[`old:{row.left.number}`] = true
				end
				if type(row.right) == "table" then
					shown[`new:{row.right.number}`] = true
				end
			end
		end
	end
	local path = if type(reference) == "table" and type(reference.path) == "string" then reference.path else ""
	local out: { any } = {}
	for _, draft in drafts do
		if
			type(draft) == "table"
			and draft.path == path
			and (draft.side == "old" or draft.side == "new")
			and shown[`{draft.side}:{tostring(draft.start)}`] == true
		then
			table.insert(out, draft)
		end
	end
	return out
end

local function active_at(ws_key: string, slot: string): string?
	local gkey = active:get()[ws_key]
	local session = if gkey then sessions:get()[gkey] else nil
	return if session and session.slot == slot then gkey else nil
end

function M.is_active(read: () -> any, slot: string): boolean
	local _, ws_key = workspace(read)
	return active_at(ws_key, slot) ~= nil
end

local function buffer_place(session: any): string
	return if session.mode == "edit" then `guide:edit:{session.draft_id}` else `guide:new:{session.slot}`
end

local function buffer_text(session: any): string?
	buffer_version:get()
	local text = ui.call_sync("draft.buffer", {
		op = "read", workspace = session.ws_key, place = buffer_place(session),
	})
	return if type(text) == "string" then text else nil
end

function M.body(read: () -> any, slot: string): string
	local _, ws_key = workspace(read)
	if ws_key == "" then
		return ""
	end
	local gkey = active_at(ws_key, slot)
	local session = if gkey then sessions:get()[gkey] else nil
	if type(session) == "table" then
		return buffer_text(session) or session.saved or ""
	end
	return ""
end

function M.set_body(read: () -> any, slot: string, text: string)
	local _, ws_key = workspace(read)
	local gkey = active_at(ws_key, slot)
	local session = if gkey then sessions:peek()[gkey] else nil
	if type(session) ~= "table" then
		return
	end
	ui.call_sync("draft.buffer", {
		op = "keep", workspace = ws_key, place = buffer_place(session),
		body = text, original = session.saved or "",
	})
	buffer_version:set(buffer_version:peek() + 1)
end

local function unfinished(session: any): boolean
	return type(session) == "table" and buffer_text(session) ~= nil
end

function M.has_unsaved_text(read: () -> any): boolean
	local all = sessions:get()
	if next(all) == nil then
		table.clear(available_slots)
		return false
	end
	local snapshot = read()
	local guide = if type(snapshot) == "table" then snapshot.guide else nil
	if type(guide) == "table" and type(guide.workspace_key) == "string" then
		if guide.state == "ready" or guide.state == "empty" then
			local slots: { [string]: boolean } = {}
			for _, point in guide.comment_points or {} do
				slots[M.text_slot(point)] = true
			end
			for _, line in guide.comment_lines or {} do
				slots[M.line_slot(line.key, line.side, line.number)] = true
			end
			available_slots[guide.workspace_key] = slots
		end
	end
	for _, session in pairs(all) do
		local slots = available_slots[session.ws_key]
		if unfinished(session) and (slots == nil or slots[session.slot]) then
			return true
		end
	end
	return false
end

function M.open_text(read: () -> any, point: string, title: string)
	local ws, ws_key = workspace(read)
	if ws_key == "" then
		return
	end
	local slot = M.text_slot(point)
	local gkey = global_key(ws_key, slot)
	local current = sessions:peek()[gkey]
	if not unfinished(current) then
		write_session(gkey, {
			ws = ws,
			ws_key = ws_key,
			slot = slot,
			kind = "text",
			point = point,
			title = title,
			mode = "create",
		})
	end
	activate(ws_key, gkey)
	remember_focus()
end

function M.open_line(read: () -> any, key: any, side: string, number: number, path: string, text: string)
	local ws, ws_key = workspace(read)
	if ws_key == "" then
		return
	end
	local slot = M.line_slot(key, side, number)
	local gkey = global_key(ws_key, slot)
	local current = sessions:peek()[gkey]
	if not unfinished(current) then
		local key_copy: any = {
			list = key.list,
			stop = key.stop,
			index = key.index,
		}
		if key.change ~= nil then
			key_copy.change = key.change
		end
		write_session(gkey, {
			ws = ws,
			ws_key = ws_key,
			slot = slot,
			kind = "line",
			key = key_copy,
			path = path,
			text = text,
			side = side,
			number = number,
			mode = "create",
		})
	end
	activate(ws_key, gkey)
	remember_focus()
end

function M.open_edit(read: () -> any, slot: string, draft: any)
	local ws, ws_key = workspace(read)
	if ws_key == "" or type(draft) ~= "table" or type(draft.id) ~= "string" then
		return
	end
	local gkey = global_key(ws_key, `edit:{draft.id}`)
	if not unfinished(sessions:peek()[gkey]) then
		local body = if type(draft.body) == "string" then draft.body else ""
		write_session(gkey, {
			ws = ws,
			ws_key = ws_key,
			slot = slot,
			kind = "edit",
			draft_id = draft.id,
			mode = "edit",
			saved = body,
		})
	end
	activate(ws_key, gkey)
	remember_focus()
end

function M.cancel(read: () -> any, slot: string)
	local _, ws_key = workspace(read)
	local gkey = active_at(ws_key, slot)
	if not gkey then
		return
	end
	if unfinished(sessions:peek()[gkey]) then
		local next_active = copy_table(active:peek())
		next_active[ws_key] = nil
		active:set(next_active)
	else
		remove_session(gkey)
	end
	restore_focus()
end

local function trim_body(body: string): string
	return ui.call_sync("draft.trim", body)
end

function M.save(read: () -> any, dispatch: Dispatch, slot: string)
	local _, ws_key = workspace(read)
	local gkey = active_at(ws_key, slot)
	if not gkey then
		return
	end
	local session = sessions:peek()[gkey]
	if type(session) ~= "table" then
		return
	end
	local body = buffer_text(session) or session.saved or ""
	local trimmed = trim_body(body)
	if trimmed == "" then
		return
	end
	local ws = tostring(session.ws or "")
	if session.mode == "edit" then
		if type(session.draft_id) ~= "string" then
			return
		end
		dispatch("edit_draft", {
			workspace = ws,
			workspace_key = ws_key,
			id = session.draft_id,
			body = body,
		})
		patch_session(gkey, {
			pending = {
				id = session.draft_id,
				body = trimmed,
				raw_body = body,
			},
		})
		return
	end
	local id = ui.call_sync("draft.new_id")
	local args: any = { id = id, workspace = ws, workspace_key = ws_key, body = body }
	if session.kind == "line" then
		args.key = session.key
		args.side = session.side
		args.number = session.number
		args.path = session.path
		args.text = session.text
	else
		args.point = session.point
		args.title = session.title
	end
	patch_session(gkey, { pending = { id = id, body = trimmed, raw_body = body } })
	dispatch("add_guide_draft", args)
end

function M.delete_draft(read: () -> any, dispatch: Dispatch, draft: any)
	if type(draft) ~= "table" or type(draft.id) ~= "string" then
		return
	end
	local ws, ws_key = workspace(read)
	if ws == "" or ws_key == "" then
		return
	end
	dispatch("delete_draft", { workspace = ws, workspace_key = ws_key, id = draft.id })
end

local function pending_found(pending: any, drafts: { any }): boolean
	if type(pending) ~= "table" then
		return false
	end
	for _, draft in drafts do
		if type(draft) == "table" and draft.id == pending.id and draft.body == pending.body then
			return true
		end
	end
	return false
end

function M.sync(read: () -> any)
	ui.effect(function()
		local all = sessions:get()
		local snapshot = read()
		local code = if type(snapshot) == "table" then snapshot.code else nil
		local drafts = if type(code) == "table" and type(code.drafts) == "table" then code.drafts else {}
		local changed = false
		local next_all = copy_table(all)
		local next_active: any = nil
		for gkey, session in pairs(all) do
			if type(session) == "table" and session.pending ~= nil then
				if pending_found(session.pending, drafts) then
					changed = true
					local body = buffer_text(session) or session.saved or ""
					if body ~= session.pending.raw_body then
						local updated = copy_table(session)
						updated.pending = nil
						next_all[gkey] = updated
					else
						ui.call_sync("draft.buffer", {
							op = "take", workspace = session.ws_key, place = buffer_place(session),
						})
						next_all[gkey] = nil
						if type(session.ws_key) == "string" and session.ws_key ~= "" then
							if next_active == nil then
								next_active = copy_table(active:peek())
							end
							if next_active[session.ws_key] == gkey then
								next_active[session.ws_key] = nil
							end
						end
					end
				end
			end
		end
		if changed then
			sessions:set(next_all)
			if next_active ~= nil then
				active:set(next_active)
				restore_focus()
			end
		end
	end)
end

local function range_label(draft: any): string
	if draft.side ~= "old" and draft.side ~= "new" then
		return ""
	end
	local start = draft.start
	if type(start) ~= "number" then
		return ""
	end
	local first = math.floor(start)
	local finish = draft["end"]
	local text = if type(finish) == "number" and finish ~= start then `L{first}–L{math.floor(finish)}` else `L{first}`
	return if draft.side == "old" then `{text} · anterior` else text
end

local function card(read: () -> any, dispatch: Dispatch, slot: string, draft: any, inset: number): Node
	local id = tostring(draft.id)
	local body = if type(draft.body) == "string" then draft.body else ""
	local range = range_label(draft)
	return ui.column {
		id = `comment-card-{id}`,
		role = "article",
		label = if range ~= "" then `Borrador · {range}` else "Borrador",
		w_full = true,
		pl = if inset > 0 then inset else nil,
		pr = if inset > 0 then inset else nil,
		ui.column {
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
					range,
					hidden = range == "",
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
						M.open_edit(read, slot, draft)
					end,
				},
				Action {
					tone = "inline",
					id = `comment-delete-{id}`,
					label = "Eliminar comentario",
					text = "Eliminar",
					color = "$text.tertiary",
					on_click = function()
						M.delete_draft(read, dispatch, draft)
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

function M.list(read: () -> any, dispatch: Dispatch, drafts: any, slot: string, inset: number): Node
	return ui.each(drafts, function(draft: any): Node
		return card(read, dispatch, slot, draft, inset)
	end, {
		w_full = true,
		gap = "$space.2",
		key = function(draft: any): string
			return tostring(draft.id)
		end,
	})
end

type ComposerProps = {
	read: () -> any,
	dispatch: Dispatch,
	slot: string,
}

local Composer = ui.component(function(props: ComposerProps): Node
	local read = props.read
	local dispatch = props.dispatch
	local slot = props.slot
	local input_ref = ui.ref()
	local function close()
		M.cancel(read, slot)
	end
	local function save()
		M.save(read, dispatch, slot)
	end
	ui.on_mount(function()
		ui.after(0, function()
			local input = input_ref:get()
			if input ~= nil then
				input:focus()
			end
		end)
	end)
	return ui.column {
		id = "guide-comment-composer",
		role = "group",
		label = "Nuevo comentario",
		on_key = function(e: KeyEvent): boolean
			if Feedback.submit_key(e) then
				if not e["repeat"] then save() end
				return true
			elseif e.key == "Escape" then
				close()
				return true
			end
			return false
		end,
		w_full = true,
		bg = "$reviu.mine.bg",
		rounded = "$radius.md",
		px = "$space.4",
		py = "$space.3",
		gap = "$space.3",
		ui.textarea {
			id = "guide-comment-input",
			ref = input_ref,
			value = function(): string
				return M.body(read, slot)
			end,
			on_change = function(text: string)
				M.set_body(read, slot, text)
			end,
			label = "Comentario",
			placeholder = "Escribe un comentario…",
			wrap = true,
			h = ui.raw(72, "compact multi-line composer field"),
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
				id = "guide-comment-cancel",
				label = "Cancelar comentario",
				text = "Cancelar",
				color = "$text.secondary",
				on_click = close,
			},
			Action {
				tone = "note",
				id = "guide-comment-save",
				label = "Guardar comentario",
				text = "Guardar",
				on_click = save,
				disabled = function(): boolean
					return trim_body(M.body(read, slot)) == ""
				end,
			},
		},
	}
end)

function M.composer(read: () -> any, dispatch: Dispatch, slot: string): Node
	return Composer { read = read, dispatch = dispatch, slot = slot }
end

return M
