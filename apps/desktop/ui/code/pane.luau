--!strict
-- Code tab composition: changed-files tree beside the continuous diff, with
-- loading, failure, empty and ready states driven by model.code.

local _theme = require("../ds/theme")
local Button = require("../ds/button")
local Width = require("../ds/width")
local Tree = require("./tree")
local Diff = require("./diff")

export type Dispatch = (kind: string, value: unknown) -> ()

export type ScrollTo = {
	id: number,
	row: number,
}

export type Snapshot = {
	workspace: string,
	workspace_key: string,
	head: string?,
	base: string?,
	drafts: { any }?,
	state: string,
	error: string?,
	layout: string,
	compact_headers: boolean?,
	count: number,
	sticky: { number },
	rows_version: number,
	scroll_to: ScrollTo?,
	filter: string,
	tree: { any },
	selected_count: number,
	files: number,
	seen_count: number,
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
	hidden_files = 0,
	review_error = nil,
}

local BODY_SIZE = ui.raw(
	ui.theme.get("reviu.font.size.12") :: number,
	"theme token reviu.font.size.12 has no standard alias"
)
local SPACE_9 = ui.raw(
	ui.theme.get("reviu.space.9") :: number,
	"theme token reviu.space.9 is not in the standard scale aliases"
)
local SPACE_10 = ui.raw(
	ui.theme.get("reviu.space.10") :: number,
	"theme token reviu.space.10 is not in the standard scale aliases"
)

local RING: Styles = {
	outline = 2,
	outline_color = "$focus.ring",
	outline_offset = 1,
	border = 0,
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
	if state == "ready" then
		return "ready"
	elseif state == "failed" then
		return "failed"
	end
	return "loading"
end

local ROW: number = (ui.theme.get("reviu.size.row") :: number?) or 26

local function skeleton_bar(width: number, height: number): Node
	return ui.div {
		w = ui.raw(width, "loading skeleton placeholder width"),
		h = ui.raw(height, "loading skeleton placeholder height"),
		shrink = 0,
		rounded = "$radius.full",
		bg = "$hover",
	}
end

local function loading_tree(): Node
	local rows: { Node } = {}
	for _, width in { 118, 86, 142, 102, 124, 78 } do
		table.insert(
			rows,
			ui.row {
				w_full = true,
				h = ROW,
				px = "$space.3",
				items = "center",
				gap = ui.raw(5, "the mockup's tree row gap is 5px"),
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
		ui.row {
			w_full = true,
			shrink = 0,
			px = ui.raw(10, "the mockup's filter padding is 10px horizontally"),
			py = "$space.4",
			items = "center",
			border_sides = { 0, 0, 1, 0 },
			border_color = "$border",
			ui.row {
				w_full = true,
				h = "$control.height",
				items = "center",
				gap = "$space.3",
				pl = "$space.4",
				ui.div {
					w = 14,
					h = 14,
					shrink = 0,
					rounded = "$radius.sm",
					bg = "$hover",
				},
				skeleton_bar(112, 6),
			},
		},
		ui.column {
			w_full = true,
			grow = 1,
			min_h = 0,
			mt = "$space.2",
			mb = "$space.8",
			gap = 0,
			overflow = "hidden",
			rows,
		},
		ui.column {
			w_full = true,
			shrink = 0,
			px = ui.raw(10, "the mockup's footer padding is 10px horizontally"),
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
				mt = ui.raw(7, "the mockup's progress bar sits 7px under the label"),
				rounded = ui.raw(2, "the mockup's progress bar radius is 2px"),
				bg = "$pressed",
			},
		},
	}
end

local function loading_diff(): Node
	local rows: { Node } = {}
	for _, width in { 168, 124, 210, 96, 186, 142, 204, 112, 154, 90 } do
		table.insert(
			rows,
			ui.row {
				w_full = true,
				h = "$reviu.font.line.code",
				items = "center",
				gap = "$space.4",
				pl = ui.raw(14, "mockup .dl padding-left 14px"),
				pr = "$space.6",
				skeleton_bar(36, 6),
				skeleton_bar(width, 6),
			}
		)
	end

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
			h = ui.raw(39, "mockup file header min-height 39px"),
			pl = ui.raw(14, "mockup .dtb padding-left 14px"),
			pr = "$space.5",
			items = "center",
			gap = "$space.4",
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

local function loading_view(): Node
	return ui.row {
		id = "code-loading",
		w_full = true,
		h_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "stretch",
		bg = "$surface.base",
		loading_tree(),
		loading_diff(),
	}
end

local function action_button(id: string, label: string, kind: string, dispatch: Dispatch): Node
	return Button {
		id = id,
		h = "$control.height",
		px = ui.raw(10, "mockup button inset"),
		py = 0,
		gap = "$space.3",
		shrink = 0,
		items = "center",
		justify = "center",
		border = 1,
		border_color = "$border.strong",
		bg = "$surface.raised",
		color = "$text.primary",
		cursor = "pointer",
		hover = { bg = "$pressed" },
		active = { bg = "$selection.item" },
		focus = RING,
		on_click = function()
			dispatch(kind)
		end,
		ui.text {
			label,
			text_size = BODY_SIZE,
			weight = "$font.weight.medium",
		},
	}
end

local function retry_button(id: string, label: string, dispatch: Dispatch): Node
	return action_button(id, label, "reload", dispatch)
end

local function error_view(read: () -> Snapshot, dispatch: Dispatch): Node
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
		px = SPACE_9,
		pt = SPACE_10,
		bg = "$surface.base",
		ui.text {
			"No se pudo cargar el diff",
			heading = 2,
			text_size = "$font.size.xl",
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
		detail,
		retry_button("code-retry", "Reintentar", dispatch),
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
		px = SPACE_9,
		pt = SPACE_10,
		bg = "$surface.base",
		ui.text {
			"Sin cambios",
			heading = 2,
			text_size = "$font.size.xl",
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
		ui.text {
			"No hay diferencias con la base.",
			text_size = BODY_SIZE,
			color = "$text.tertiary",
		},
		retry_button("code-reload", "Recargar", dispatch),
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
		px = SPACE_9,
		pt = SPACE_10,
		bg = "$surface.base",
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
			text_size = BODY_SIZE,
			color = "$text.tertiary",
		},
		action_button("code-open-settings", "Abrir ajustes", "open_settings", dispatch),
	}
end

local function diff_model(snapshot: Snapshot): any
	return {
		workspace = snapshot.workspace,
		workspace_key = snapshot.workspace_key,
		head = snapshot.head,
		base = snapshot.base,
		drafts = snapshot.drafts,
		review_error = snapshot.review_error,
		layout = snapshot.layout,
		compact_headers = snapshot.compact_headers == true,
		count = snapshot.count,
		sticky = snapshot.sticky,
		version = snapshot.rows_version,
		scroll_to = snapshot.scroll_to,
	}
end

local function ready_content(read: () -> Snapshot, dispatch: Dispatch): Node
	local tree = Tree.view(read, dispatch)
	local function read_diff(): any
		return diff_model(read())
	end
	local diff = ui.presence(function(): string
		local snapshot = read()
		return `{snapshot.workspace_key}:{snapshot.rows_version}`
	end, function(_key: string): Node
		return Diff.view(read_diff, dispatch)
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
end

local function ready_kind(read: () -> Snapshot): string
	local snapshot = read()
	if hidden_files(snapshot) > 0 and snapshot.count <= 0 then
		return "hidden"
	end
	if snapshot.files <= 0 then
		return "empty"
	end
	return "ready"
end

local function ready_view(read: () -> Snapshot, dispatch: Dispatch): Node
	return ui.switch(function(): string
		return ready_kind(read)
	end, {
		hidden = function(): Node
			return hidden_view(read, dispatch)
		end,
		empty = function(): Node
			return empty_view(dispatch)
		end,
		ready = function(): Node
			return ready_content(read, dispatch)
		end,
	})
end

local Pane = ui.component(function(props: { read: () -> Snapshot, dispatch: Dispatch }): Node
	local read = props.read
	local dispatch = props.dispatch
	return ui.switch(function(): string
		return state_key(read)
	end, {
		loading = function(): Node
			return loading_view()
		end,
		failed = function(): Node
			return error_view(read, dispatch)
		end,
		ready = function(): Node
			return ready_view(read, dispatch)
		end,
	})
end)

local M = {}

function M.view(read: any, dispatch: Dispatch): Node
	return Pane { read = snapshot_reader(read), dispatch = dispatch }
end

return M
