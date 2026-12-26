--!strict
-- Code tab composition: changed-files tree beside the continuous diff, with
-- loading, failure, empty and ready states driven by model.code.

local Action = require("../ds/action")
local Empty = require("../ds/empty")
local Width = require("../ds/width")
local Tree = require("./tree")
local Diff = require("./diff")
local Feedback = require("./feedback")

export type Dispatch = (kind: string, value: unknown) -> ()
export type Footer = Tree.Footer

type Props = {
	read: () -> Snapshot,
	dispatch: Dispatch,
	leading: (() -> Node)?,
	footer: (() -> Footer?)?,
	wants_focus: (() -> boolean)?,
}

export type ScrollTo = {
	id: number,
	row: number,
	align: string?,
}

export type Snapshot = {
	workspace: string,
	workspace_key: string,
	reading_key: string?,
	head: string?,
	base: string?,
	drafts: { any }?,
	review: { editable: boolean }?,
	feedback: Feedback.Panel?,
	comments_panel_width: number?,
	state: string,
	error: string?,
	layout: string,
	compact_headers: boolean?,
	wrap: boolean?,
	strip_test_indent: boolean?,
	count: number,
	sticky: { number },
	rows_version: number,
	scroll_to: ScrollTo?,
	filter: string,
	tree: { any },
	selected_count: number,
	files: number,
	seen_count: number,
	seen_ratio: number,
	all_collapsed: boolean?,
	hidden_files: number?,
	review_error: string?,
}

local EMPTY: Snapshot = {
	workspace = "",
	workspace_key = "",
	head = nil,
	base = nil,
	drafts = {},
	state = "loading",
	error = nil,
	layout = "unified",
	compact_headers = false,
	count = 0,
	sticky = {},
	rows_version = 0,
	scroll_to = nil,
	filter = "",
	tree = {},
	selected_count = 0,
	files = 0,
	seen_count = 0,
	seen_ratio = 0,
	all_collapsed = false,
	hidden_files = 0,
	review_error = nil,
}

local function is_state(value: unknown): boolean
	if type(value) == "userdata" then
		local ok, getter = pcall(function()
			return (value :: any).get
		end)
		return ok and type(getter) == "function"
	elseif type(value) == "table" then
		local mt = getmetatable(value)
		return mt ~= nil and type((value :: any).get) == "function"
	end
	return false
end

local function snapshot_reader(source: any): () -> Snapshot
	if type(source) == "function" then
		return function(): Snapshot
			local snapshot = (source :: () -> any)()
			return if type(snapshot) == "table" then snapshot else EMPTY
		end
	end
	if is_state(source) then
		return function(): Snapshot
			local snapshot = (source :: any):get()
			return if type(snapshot) == "table" then snapshot else EMPTY
		end
	end
	local fixed: Snapshot = if type(source) == "table" then source else EMPTY
	return function(): Snapshot
		return fixed
	end
end

local function state_key(read: () -> Snapshot): string
	local state = read().state
	if state == "ready" or state == "preview" then
		return "ready"
	elseif state == "failed" then
		return "failed"
	end
	return "loading"
end

local function skeleton_bar(width: number, height: number): Node
	return ui.div {
		w = ui.raw(width, "loading skeleton placeholder width"),
		h = ui.raw(height, "loading skeleton placeholder height"),
		shrink = 0,
		rounded = "$radius.full",
		bg = "$hover",
	}
end

local function skeleton_rows(widths: { number }): { Node }
	local rows: { Node } = {}
	for _, width in widths do
		table.insert(
			rows,
			ui.row {
				w_full = true,
				h = "$reviu.size.row",
				px = "$space.3",
				items = "center",
				gap = "$space.3",
				ui.div {
					w = 14,
					h = 14,
					shrink = 0,
					rounded = "$radius.sm",
					bg = "$hover",
				},
				skeleton_bar(width, 6),
			}
		)
	end
	return rows
end

local function tree_skeleton_rows(): { Node }
	return skeleton_rows({ 118, 86, 142, 102, 124, 78 })
end

local function diff_skeleton_rows(gutter: number): { Node }
	local rows: { Node } = {}
	for _, width in { 168, 124, 210, 96, 186, 142, 204, 112, 154, 90 } do
		table.insert(
			rows,
			ui.row {
				w_full = true,
				h = "$reviu.font.line.code",
				items = "center",
				gap = "$space.4",
				pl = "$reviu.size.contentInset",
				pr = "$space.6",
				skeleton_bar(gutter, 6),
				skeleton_bar(width, 6),
			}
		)
	end
	return rows
end

local function loading_tree(leading: (() -> Node)?): Node
	local rows = tree_skeleton_rows()

	return ui.column {
		id = "code-loading-tree",
		w = Width.files,
		shrink = 0,
		h_full = true,
		min_h = 0,
		bg = "$background",
		border_sides = { 0, 1, 0, 0 },
		border_color = "$border",
		overflow = "hidden",
		ui.show(leading ~= nil, function(): Node
			return (leading :: () -> Node)()
		end),
		ui.row {
			id = "code-loading-filter",
			w_full = true,
			shrink = 0,
			h = "$reviu.size.bar",
			px = "$reviu.size.contentInset",
			items = "center",
			gap = "$space.3",
			border_sides = { 0, 0, 1, 0 },
			border_color = "$reviu.line",
			ui.div {
				w = 14,
				h = 14,
				shrink = 0,
				rounded = "$radius.sm",
				bg = "$hover",
			},
			skeleton_bar(112, 6),
		},
		ui.column {
			w_full = true,
			grow = 1,
			min_h = 0,
			gap = 0,
			overflow = "hidden",
			rows,
		},
		ui.column {
			w_full = true,
			shrink = 0,
			px = "$reviu.size.contentInset",
			py = "$space.4",
			ui.row {
				w_full = true,
				h = "$font.line.sm",
				items = "center",
				justify = "between",
				gap = "$space.4",
				skeleton_bar(88, 6),
				skeleton_bar(48, 6),
			},
			ui.div {
				w_full = true,
				h = 3,
				mt = "$space.4",
				rounded = ui.raw(2, "the mockup's progress bar radius is 2px"),
				bg = "$pressed",
			},
		},
	}
end

local function loading_diff(): Node
	local rows = diff_skeleton_rows(36)

	return ui.column {
		id = "code-loading-diff",
		grow = 1,
		shrink = 1,
		basis = 0,
		min_w = 0,
		min_h = 0,
		h_full = true,
		bg = "$surface.base",
		overflow = "hidden",
		ui.row {
			w_full = true,
			shrink = 0,
			h = "$reviu.size.bar",
			pl = "$reviu.size.contentInset",
			pr = "$space.5",
			items = "center",
			gap = "$space.3",
			bg = "$reviu.window",
			border_sides = { 0, 0, 1, 0 },
			border_color = "$border",
			ui.div {
				w = 14,
				h = 14,
				shrink = 0,
				rounded = "$radius.sm",
				bg = "$hover",
			},
			skeleton_bar(184, 6),
		},
		rows,
	}
end

local function loading_view(leading: (() -> Node)?): Node
	return ui.row {
		id = "code-loading",
		w_full = true,
		h_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "stretch",
		bg = "$surface.base",
		loading_tree(leading),
		loading_diff(),
	}
end

local function error_view(read: () -> Snapshot, dispatch: Dispatch, retry_ref: any): Node
	local detail = ui.show(function(): boolean
		local text = read().error
		return text ~= nil and text ~= ""
	end, ui.text {
		function(): string
			local text = read().error
			return if text == nil then "" else text
		end,
		literal = true,
		wrap = true,
		max_w = 520,
		text_size = "$font.size.md",
		color = "$text.secondary",
	})

	return ui.column {
		id = "code-error",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "start",
		gap = "$space.4",
		px = "$reviu.size.contentInset",
		pt = "$reviu.space.10",
		bg = "$surface.base",
		Empty { icon = "warning" },
		ui.text {
			"No se pudo cargar el diff",
			heading = 2,
			text_size = "$font.size.xl",
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
		detail,
		Action {
			tone = "raised",
			id = "code-retry",
			ref = retry_ref,
			text = "Reintentar",
			on_click = function()
				dispatch("reload")
			end,
		},
	}
end

local function hidden_files(snapshot: Snapshot): number
	local value: any = snapshot.hidden_files
	return if type(value) == "number" and value > 0 then math.floor(value) else 0
end

local function empty_view(dispatch: Dispatch): Node
	return ui.column {
		id = "code-empty",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "start",
		gap = "$space.5",
		px = "$reviu.size.contentInset",
		pt = "$reviu.space.10",
		bg = "$surface.base",
		Empty { icon = "check-circle" },
		ui.text {
			"Sin cambios",
			heading = 2,
			text_size = "$font.size.xl",
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
		ui.text {
			"No hay diferencias con la base.",
			text_size = "$reviu.font.size.12",
			color = "$text.tertiary",
		},
		Action {
			tone = "raised",
			id = "code-reload",
			text = "Recargar",
			on_click = function()
				dispatch("reload")
			end,
		},
	}
end

local function hidden_view(read: () -> Snapshot, dispatch: Dispatch): Node
	return ui.column {
		id = "code-empty-hidden",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "start",
		gap = "$space.5",
		px = "$reviu.size.contentInset",
		pt = "$reviu.space.10",
		bg = "$surface.base",
		Empty { icon = "eye" },
		ui.text {
			"Sin cambios visibles",
			heading = 2,
			text_size = "$font.size.xl",
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
		ui.text {
			function(): string
				local hidden = hidden_files(read())
				local unit = if hidden == 1 then "archivo oculto" else "archivos ocultos"
				return `{hidden} {unit} por los ajustes.`
			end,
			text_size = "$reviu.font.size.12",
			color = "$text.tertiary",
		},
		Action {
			tone = "raised",
			id = "code-open-settings",
			text = "Abrir ajustes",
			on_click = function()
				dispatch("open_settings")
			end,
		},
	}
end

local function diff_model(snapshot: Snapshot): any
	return {
		workspace = snapshot.workspace,
		workspace_key = snapshot.workspace_key,
		reading_key = snapshot.reading_key,
		head = snapshot.head,
		base = snapshot.base,
		drafts = snapshot.drafts,
		review = snapshot.review,
		feedback = snapshot.feedback,
		comments_panel_width = snapshot.comments_panel_width,
		preview = snapshot.state == "preview",
		review_error = snapshot.review_error,
		layout = snapshot.layout,
		compact_headers = snapshot.compact_headers == true,
		wrap = snapshot.wrap ~= false,
		strip_test_indent = snapshot.strip_test_indent == true,
		state = snapshot.state,
		count = snapshot.count,
		sticky = snapshot.sticky,
		version = snapshot.rows_version,
		scroll_to = snapshot.scroll_to,
	}
end

local Ready = ui.component(function(props: Props): Node
	local read = props.read
	local dispatch = props.dispatch
	local bulk_scroll_id: number? = nil
	local function scroll_id(): number?
		local request = read().scroll_to
		return if request then request.id else nil
	end
	local function dispatch_tree(kind: string, value: any)
		if kind ~= "set_all_collapsed" then
			dispatch(kind, value)
			return
		end
		-- Only the reading-position request created by this action can land
		-- during the fold. A previously pending jump belongs to another action.
		local before = scroll_id()
		dispatch(kind, value)
		local after = scroll_id()
		bulk_scroll_id = if after ~= before then after else nil
	end
	local projection = ui.computed(function(): string
		local snapshot = read()
		return snapshot.reading_key or snapshot.workspace_key
	end)
	local pinned = ui.use_state(nil :: { key: string, file: number }?)
	local leading = props.leading
	local tree = Tree.view(read, dispatch_tree, function(): number?
		local current = pinned:get()
		return if current and current.key == projection:get() then current.file else nil
	end, leading, props.footer, props.wants_focus)
	local function read_diff(): any
		return diff_model(read())
	end
	local diff = ui.presence(function(): string
		return projection:get()
	end, function(key: string): Node
		return Diff.view(read_diff, dispatch, function(file: number)
			pinned:set({ key = key, file = file })
		end, function(): number?
			return bulk_scroll_id
		end)
	end)
	return ui.row {
		id = "code-ready",
		w_full = true,
		h_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "stretch",
		bg = "$surface.base",
		tree,
		ui.column {
			id = "code-ready-diff",
			grow = 1,
			shrink = 1,
			basis = 0,
			min_w = 0,
			min_h = 0,
			h_full = true,
			diff,
		},
	}
end)

local function ready_kind(read: () -> Snapshot): string
	local snapshot = read()
	if hidden_files(snapshot) > 0 and snapshot.count <= 0 then
		return "hidden"
	end
	if snapshot.state ~= "preview" and snapshot.files <= 0 then
		return "empty"
	end
	return "ready"
end

local function with_tabs(leading: (() -> Node)?, body: Node): Node
	if leading == nil then
		return body
	end
	return ui.column {
		w_full = true,
		h_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		leading(),
		body,
	}
end

local function ready_view(props: Props): Node
	local read, dispatch, leading = props.read, props.dispatch, props.leading
	return ui.switch(function(): string
		return ready_kind(read)
	end, {
		hidden = function(): Node
			return with_tabs(leading, hidden_view(read, dispatch))
		end,
		empty = function(): Node
			return with_tabs(leading, empty_view(dispatch))
		end,
		ready = function(): Node
			return Ready(props)
		end,
	})
end

local Pane = ui.component(function(props: Props): Node
	local read = props.read
	local dispatch = props.dispatch
	local leading = props.leading
	local wants_focus = props.wants_focus
	local retry_ref = ui.ref()
	if wants_focus then
		ui.effect(function()
			if state_key(read) ~= "failed" or not wants_focus() then
				return
			end
			ui.after(0, function()
				local retry = retry_ref:peek()
				if retry and wants_focus() then
					retry:focus({ scroll = false })
				end
			end)
		end)
	end
	return ui.switch(function(): string
		return state_key(read)
	end, {
		loading = function(): Node
			return loading_view(leading)
		end,
		failed = function(): Node
			return with_tabs(leading, error_view(read, dispatch, retry_ref))
		end,
		ready = function(): Node
			return ready_view(props)
		end,
	})
end)

local M = {}

function M.view(read: any, dispatch: Dispatch, leading: (() -> Node)?, footer: (() -> Footer?)?, wants_focus: (() -> boolean)?): Node
	return Pane { read = snapshot_reader(read), dispatch = dispatch, leading = leading, footer = footer, wants_focus = wants_focus }
end

M.skeleton_bar = skeleton_bar
M.tree_skeleton_rows = tree_skeleton_rows
M.diff_skeleton_rows = diff_skeleton_rows

return M
