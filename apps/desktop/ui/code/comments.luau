--!strict
-- Local draft comments: inline cards under the anchored diff lines, a side
-- panel listing every draft, and one composer for new and edited text.

local Metrics = require("../ds/metrics")
local Icon = require("../ds/icon")
local Action = require("../ds/action")
local IconAction = require("../ds/icon_action")
local Empty = require("../ds/empty")
local Width = require("../ds/width")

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

local COMPOSER_W = ui.raw(720, "maximum width of the comment editor")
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
local placement_version = ui.state("comments.placement_version", 0)
type AnchorSpace = { below: number, left: number }
local measure_anchor: (() -> AnchorSpace?)? = nil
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
						edit_draft(draft, read)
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
					edit_draft(draft, read)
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
				on_click = close_list,
			},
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
			ui.column {
				w_full = true,
				gap = "$space.4",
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
		ref = composer_ref,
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
	local position = ui.use_state({ bottom = 0, left = 0 })
	ui.effect(function()
		local _version = placement_version:get()
		local measure = measure_anchor
		local height = composer_ref.height
		if not measure or not in_code() or not height or height <= 0 then
			position:set({ bottom = 0, left = 0 })
			return
		end
		-- Follow scrolling and sizing, then measure the line in the new layout.
		measure()
		local cancel = ui.after(0, function()
			local room = measure()
			local padding = ui.theme.get("space.5") :: number
			local below = if room then room.below - Metrics.compact() - height - padding else 0
			position:set({ bottom = math.max(0, below), left = if room and below > 0 then room.left else 0 })
		end)
		ui.on_cleanup(cancel)
	end)
	return ui.column {
		id = "comment-composer-host",
		absolute = true,
		left = function(): number
			return position:get().left
		end,
		right = 0,
		bottom = function(): number
			return position:get().bottom
		end,
		z = 10,
		items = "center",
		px = "$space.6",
		pb = "$space.5",
		pointer_events = "none",
		composer_body(read, dispatch, in_code),
	}
end

function M.place_composer(row: number, old: number?, new: number?, layout: string, line_ref: Ref, list_ref: Ref, offset: State<number>)
	ui.effect(function()
		local current = target_state:get() or closing_target:get()
		if not current or current.mode ~= "create" or not current.side then
			return
		end
		local line_no = if current.side == "old" then old else new
		if line_no ~= current["end"] or not same_target(current, target_at(row, current.side)) then
			return
		end
		local function room_below(): AnchorSpace?
			local _offset = offset:get()
			local line, list = line_ref:get(), list_ref:get()
			local line_h, list_h, list_w = line_ref.height, list_ref.height, list_ref.width
			local line_y, list_y = if line then line.y else nil, if list then list.y else nil
			if not line_y or not line_h or not list_y or not list_h or not list_w then
				return nil
			end
			local end_y = line_y + line_h - list_y
			if end_y <= Metrics.bar() or end_y >= list_h then
				return nil
			end
			-- Keep the active gutter free so the reader can extend the range.
			local indent = if layout == "unified" then Metrics.unified_start()
				elseif current.side == "new" then list_w / 2 + Metrics.split_start()
				else Metrics.split_start()
			-- Leave room for both actions rather than clipping them in a narrow split.
			if list_w - indent < 220 then
				return nil
			end
			return { below = list_h - end_y, left = Width.files() + indent }
		end
		measure_anchor = room_below
		placement_version:set(placement_version:peek() + 1)
		ui.on_cleanup(function()
			if measure_anchor == room_below then
				measure_anchor = nil
				placement_version:set(placement_version:peek() + 1)
			end
		end)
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
	target_state:set({
		mode = "create",
		workspace_key = key,
		workspace = snapshot.workspace,
		base = snapshot.base,
		head = snapshot.head,
		path = path,
	})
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
