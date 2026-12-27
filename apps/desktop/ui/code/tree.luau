--!strict
-- Changed-files tree pane, mapped from reviu-core's TreeRowView snapshot.

local Metrics = require("../ds/metrics")
local Width = require("../ds/width")
local Hover = require("../ds/hover")
local Button = require("../ds/button")
local Seen = require("../ds/seen")
local Icon = require("../ds/icon")
local Empty = require("../ds/empty")
local FileIcon = require("./file_icon")
local Diff = require("./diff")
local Shortcuts = require("../shortcuts")
local Tooltip = require("../ds/tooltip")
local Resize = require("../ds/resize")

local CHEVRON: number = 10
local ICON: number = 14

export type Dispatch = (kind: string, value: unknown) -> ()

export type TreeRowView = {
	depth: number,
	name: string,
	path: string,
	dir: boolean,
	collapsed: boolean,
	file: number?,
	status: string?,
	additions: number,
	deletions: number,
	-- Shortened for the row, as `196k`.
	additions_text: string,
	deletions_text: string,
	seen: boolean,
	drafts: number,
	selected: boolean,
}

export type Model = {
	state: string?,
	workspace: string,
	workspace_key: string,
	filter: string,
	tree: { TreeRowView },
	selected_count: number,
	files: number,
	seen_count: number,
	seen_ratio: number,
	all_collapsed: boolean?,
	review_error: string?,
}

local EMPTY_MODEL: Model = {
	workspace = "",
	workspace_key = "",
	filter = "",
	tree = {},
	selected_count = 0,
	files = 0,
	seen_count = 0,
	seen_ratio = 0,
	all_collapsed = false,
	review_error = nil,
}

local LETTER: { [string]: string } = {
	added = "A",
	modified = "M",
	deleted = "D",
	renamed = "R",
	copied = "C",
}

local function is_state(value: unknown): boolean
	if type(value) == "userdata" then
		local ok, getter = pcall(function()
			return (value :: any).get
		end)
		return ok and type(getter) == "function"
	end
	if type(value) == "table" then
		local mt = getmetatable(value)
		return mt ~= nil and type((value :: any).get) == "function"
	end
	return false
end

local function model_reader(source: any): () -> Model
	if type(source) == "function" then
		return function(): Model
			local model = (source :: () -> any)()
			return if type(model) == "table" then model else EMPTY_MODEL
		end
	end
	if is_state(source) then
		return function(): Model
			local model = (source :: any):get()
			return if type(model) == "table" then model else EMPTY_MODEL
		end
	end
	local fixed: Model = if type(source) == "table" then source else EMPTY_MODEL
	return function(): Model
		return fixed
	end
end

local function rows_of(model: Model): { TreeRowView }
	local tree: any = model.tree
	return if type(tree) == "table" then tree else EMPTY_MODEL.tree
end

local function status_letter(status: string?): string
	if status == nil then
		return ""
	end
	return LETTER[status] or ""
end

local function status_color(status: string?): string
	if status == "added" then
		return "$success"
	elseif status == "deleted" then
		return "$danger"
	end
	return "$text.tertiary"
end

local function level(): number
	return CHEVRON + Metrics.icon_gap()
end

local function indent(depth: number): number
	return ui.raw(Metrics.block() + depth * level(), "nested chevron lines up with the parent folder icon")
end

local function icon_indent(depth: number): number
	return ui.raw(Metrics.block() + (depth + 1) * level(), "file checkbox lines up with the folder icon at this depth")
end

local function focus_row(row_refs: { [string]: any }, path: string, tries: number?)
	ui.after(0, function()
		local ref = row_refs[path]
		local el = if ref then ref:peek() else nil
		if el then
			el:focus()
		elseif (tries or 0) < 4 then
			focus_row(row_refs, path, (tries or 0) + 1)
		end
	end)
end

local function focus_index(
	rows: State<{ any }>,
	cursor: State<string>,
	list_ref: any,
	row_refs: { [string]: any },
	target: number
)
	local list = rows:peek()
	local count = 0
	for _ in list do
		count += 1
	end
	if count == 0 then
		return
	end
	local index = math.clamp(target, 1, count)
	local chosen = list[index]
	if not chosen then
		return
	end
	cursor:set(chosen.path)
	local list_el = list_ref:peek()
	if list_el then
		list_el:scroll_to_row(index, { align = "nearest" })
	end
	focus_row(row_refs, chosen.path)
end

local function focused_row(rows: { any }, path: string?): any?
	for _, row in rows do
		if row.path == path then
			return row
		end
	end
	return nil
end

local function toggle_dir(
	rows: { any },
	path: string?,
	dispatch: Dispatch,
	kind: string,
	expand: boolean
): boolean
	local row = focused_row(rows, path)
	if not row or not row.dir then
		return false
	end
	local want_open = not row.collapsed
	if want_open == expand then
		return false
	end
	dispatch(kind, row.path)
	return true
end

local function dir_row(
	row_state: State<any>,
	focus_ref: any,
	background: () -> string,
	on_hover: (boolean) -> (),
	on_focus: () -> (),
	on_blur: () -> (),
	on_click: () -> ()
): Node
	return ui.row {
		ref = focus_ref,
		w_full = true,
		h = "$reviu.size.row",
		items = "center",
		pl = function(): any
			return indent(row_state:get().depth)
		end,
		pr = "$space.3",
		gap = "$space.3",
		rounded = 0,
		focusable = true,
		role = "treeitem",
		label = function(): string
			return row_state:get().name
		end,
		expanded = function(): boolean
			return not row_state:get().collapsed
		end,
		color = "$text.secondary",
		cursor = "pointer",
		overflow = "hidden",
		bg = background,
		focus = { outline = 2, outline_color = "$focus.ring", outline_offset = -2 },
		on_hover = on_hover,
		on_focus = on_focus,
		on_blur = on_blur,
		on_click = on_click,
		ui.show(function(): boolean
			return row_state:get().collapsed
		end, Icon.view("chevR", CHEVRON), Icon.view("chevD", CHEVRON)),
		ui.show(function(): boolean
			return row_state:get().collapsed
		end, Icon.view("folder", ICON), Icon.view("folderOpen", ICON)),
		ui.text {
			function(): string
				return row_state:get().name
			end,
			literal = true,
			grow = 1,
			min_w = 0,
			truncate = true,
			text_size = "$reviu.font.size.12",
			color = "$text.secondary",
		},
	}
end

local function file_icon(row_state: State<any>, opacity: (() -> number)?): Node
	local props: any = {
		w = ICON,
		h = ICON,
		shrink = 0,
		items = "center",
		justify = "center",
	}
	if opacity then
		props.opacity = opacity
	end
	table.insert(props, FileIcon.view(row_state:get().name, ICON))
	return ui.div(props)
end

local function file_row(props: { [any]: any }): Node
	local row_state = props.row
	local base: any = {
		ref = props.ref,
		w_full = true,
		h = "$reviu.size.row",
		items = "center",
		pl = function(): any
			return icon_indent(row_state:get().depth)
		end,
		pr = "$space.3",
		gap = "$space.3",
		rounded = 0,
		focusable = true,
		role = "treeitem",
		label = function(): string
			return row_state:get().name
		end,
		selected = props.selected,
		cursor = props.cursor,
		overflow = "hidden",
		bg = props.background,
		focus = { outline = 2, outline_color = "$focus.ring", outline_offset = -2 },
		on_hover = props.on_hover,
		on_focus = props.on_focus,
		on_blur = props.on_blur,
		on_click = props.on_click,
	}
	if props.description then
		base.description = props.description
	end
	for _, child in props.children do
		table.insert(base, child)
	end
	return ui.row(base)
end

local function search_field(props: { [any]: any }): Node
	return ui.input {
		id = props.id,
		ref = props.input_ref,
		value = props.value,
		on_change = props.on_change,
		label = props.label,
		placeholder = props.placeholder,
		placeholder_color = "$text.tertiary",
		w_full = true,
		shrink = 0,
		min_w = 0,
		h = "$reviu.size.bar",
		pl = "$reviu.size.contentInset",
		pr = if props.trailing
			then ui.raw(36, "keeps typed text clear of the collapse-all button")
			else "$reviu.size.contentInset",
		py = 0,
		bg = "#00000000",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$reviu.line",
		rounded = 0,
		color = "$text.primary",
		font = "$font.sans",
		text_size = "$font.size.md",
		focus = { outline = 0 },
		on_key = props.on_key,
	}
end

local function row_heights(rows: State<{ any }>): State<{ number }>
	return ui.computed(function(): { number }
		local out: { number } = {}
		local height = Metrics.row()
		for _ in rows:get() do
			table.insert(out, height)
		end
		return out
	end)
end

local function tree_list(props: { [any]: any }): Node
	return ui.list {
		ref = props.list_ref,
		id = props.id,
		w_full = true,
		h_full = true,
		heights = props.heights,
		overscroll = "contain",
		overscan = 4,
		scrollbar = false,
		data = props.rows,
		key = function(row: any): string
			return tostring(row.path or "")
		end,
		row = props.row,
	}
end

-- One toggle for every file at the end of the filter row. It expands only once
-- all files are collapsed, so a partly collapsed diff collapses first, as on
-- GitHub. The diff's reading row keeps the reader's file in view.
local function collapse_all_button(get_model: () -> any, dispatch: Dispatch): Node
	local function collapsed(): boolean
		return get_model().all_collapsed == true
	end
	local function label(): string
		return if collapsed() then "Expandir todo" else "Colapsar todo"
	end
	return Button {
		id = "collapse-all",
		absolute = true,
		right = 8,
		top = ui.raw(8, "centres the 20 pt button in the 36 pt filter row"),
		w = 20,
		h = 20,
		p = 0,
		items = "center",
		justify = "center",
		bg = "transparent",
		color = "$text.tertiary",
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed", color = "$text.primary" },
		focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
		cursor = "pointer",
		selectable = false,
		disabled = function(): boolean
			local files: any = get_model().files
			return type(files) ~= "number" or files <= 0
		end,
		label = label,
		tooltip = Tooltip.view(label),
		on_click = function()
			dispatch("set_all_collapsed", {
				collapsed = not collapsed(),
				row = Diff.current_row(),
			})
		end,
		ui.show(collapsed, Icon.view("arrows-out-line-vertical", 12), Icon.view("arrows-in-line-vertical", 12)),
	}
end

export type Footer = {
	kind: string,
	label: string,
	button: string?,
	target: { project: string, workspace: string }?,
}

local Tree = ui.component(function(props: {
	model: any,
	dispatch: Dispatch,
	current: () -> number?,
	leading: (() -> Node)?,
	footer: (() -> Footer?)?,
	wants_focus: (() -> boolean)?,
}): Node
	local get_model = model_reader(props.model)
	local dispatch = props.dispatch
	local current_file = props.current
	local cursor = ui.use_state("")
	local focused_path = ui.use_state(nil :: string?)
	local hovered = ui.use_state(false)
	local list_ref = ui.ref()
	local filter_ref = ui.ref()
	local row_refs: { [string]: any } = {}

	local rows = ui.computed(function(): { TreeRowView }
		return rows_of(get_model())
	end)

	local heights = row_heights(rows)

	local seen_count = ui.computed(function(): number
		local value: any = get_model().seen_count
		return if type(value) == "number" then value else 0
	end)

	local file_count = ui.computed(function(): number
		local model = get_model()
		local total: any = model.files
		if type(total) == "number" and total > 0 then
			return total
		end
		local count = 0
		for _, row in rows_of(model) do
			if not row.dir then
				count += 1
			end
		end
		return count
	end)

	local selected_count = ui.computed(function(): number
		local value: any = get_model().selected_count
		return if type(value) == "number" then value else 0
	end)

	local footer_state = ui.computed(function(): Footer?
		local read = props.footer
		return if read and selected_count:get() <= 1 then read() else nil
	end)

	local workspace_key = ui.computed(function(): string
		return get_model().workspace_key
	end)
	local ratio = ui.computed(function(): number
		local value: any = get_model().seen_ratio
		return if type(value) == "number" then math.clamp(value, 0, 1) else 0
	end)
	local progress_visible = ui.computed(function(): boolean
		return selected_count:get() <= 1
	end)
	local fill = ui.use_state(ratio:get())
	local previous_workspace = workspace_key:peek()
	ui.effect(function()
		local goal = ratio:get()
		local key = workspace_key:get()
		local reduced = ui.prefers.reduced_motion:get()
		local visible = progress_visible:get()
		if previous_workspace ~= key or reduced then
			previous_workspace = key
			fill:set(goal)
			return
		end
		if not visible then
			return
		end
		if fill:peek() == goal then
			return
		end
		local clip = anime.animate(fill, {
			value = goal,
			duration = ui.theme.get("motion.duration.fast") :: number,
			ease = ui.theme.get("motion.ease.standard") :: string,
		})
		ui.on_cleanup(function()
			clip:cancel()
		end)
	end)

	local function review_disabled(): boolean
		if get_model().state == "preview" then
			return true
		end
		local error_text: any = get_model().review_error
		return type(error_text) == "string" and error_text ~= ""
	end

	local function row_count(): number
		local count = 0
		for _ in rows:get() do
			count += 1
		end
		return count
	end

	-- Follow the reader independently of keyboard focus and multi-selection.
	-- A filter or folded folder can temporarily hide the pinned file.
	local pinned_row = ui.computed(function(): number?
		local file = current_file()
		if file ~= nil then
			for i, row in rows:get() do
				if not row.dir and row.file == file then
					return i
				end
			end
		end
		return nil
	end)

	ui.effect(function()
		local index = pinned_row:get()
		-- Scrolling a focused row out of a virtual list would unmount it.
		if index and list_ref:get() and not focused_path:get() then
			ui.after(0, function()
				local list = list_ref:peek()
				if list and not focused_path:peek() and pinned_row:peek() == index then
					list:scroll_to_row(index, { align = "nearest" })
				end
			end)
		end
	end)


	local function move(delta: number)
		local list = rows:peek()
		local count = 0
		for _ in list do
			count += 1
		end
		if count == 0 then
			return
		end
		local current_path = cursor:peek()
		local at = 0
		for i, row in list do
			if row.path == current_path then
				at = i
				break
			end
		end
		if at == 0 then
			at = pinned_row:peek() or 0
		end
		if at == 0 then
			for i, row in list do
				if row.file ~= nil and row.selected then
					at = i
					break
				end
			end
		end
		if at == 0 then
			focus_index(rows, cursor, list_ref, row_refs, if delta > 0 then 1 else count)
			return
		end
		focus_index(rows, cursor, list_ref, row_refs, at + delta)
	end


	local function perform(action: string): boolean
		if action == "focus_file_search" then
			local field = filter_ref:peek()
			if not field then
				return false
			end
			field:focus()
		else
			move(if action == "next_tree_item" then 1 else -1)
		end
		return true
	end

	Shortcuts.listen("code_tree", perform)

	local function on_tree_key(e: any): boolean?
		if e.editing then
			return nil
		end
		local key = e.key
		local action = Shortcuts.resolve("code_tree", e)
		if action then
			return perform(action)
		end
		if e.cmd or e.ctrl or e.meta or e.alt or e.shift then
			return nil
		end
		if key == "ArrowDown" then
			return perform("next_tree_item")
		elseif key == "ArrowUp" then
			return perform("prev_tree_item")
		elseif key == "Home" then
			focus_index(rows, cursor, list_ref, row_refs, 1)
			return true
		elseif key == "End" then
			local count = row_count()
			if count > 0 then
				focus_index(rows, cursor, list_ref, row_refs, count)
			end
			return true
		elseif key == "ArrowRight" then
			return toggle_dir(rows:peek(), cursor:peek(), dispatch, "toggle_dir", true)
		elseif key == "ArrowLeft" then
			return toggle_dir(rows:peek(), cursor:peek(), dispatch, "toggle_dir", false)
		elseif key == "Escape" then
			local filter: any = get_model().filter
			if type(filter) == "string" and filter ~= "" then
				dispatch("set_filter", "")
				return true
			end
		end
		return nil
	end

	local function on_filter_key(e: any): boolean?
		if e.key == "Escape" then
			local filter: any = get_model().filter
			if type(filter) == "string" and filter ~= "" then
				dispatch("set_filter", "")
				return true
			end
		elseif e.key == "Enter" or e.key == "ArrowDown" then
			if row_count() > 0 then
				focus_index(rows, cursor, list_ref, row_refs, 1)
				return true
			end
		end
		return false
	end

	local function toggle_seen(file: number?)
		if file == nil or review_disabled() then
			return
		end
		dispatch("toggle_seen", file)
	end

	local function build_row(item: TreeRowView, index: State<number>, row_state: State<TreeRowView>): Node
		local focus_ref = ui.ref()
		row_refs[item.path] = focus_ref
		local function on_focus()
			cursor:set(item.path)
			focused_path:set(item.path)
		end
		local function on_blur()
			if focused_path:peek() == item.path then
				focused_path:set(nil)
			end
		end
		ui.on_cleanup(on_blur)
		local function selected(): boolean
			local row = row_state:get()
			return not row.dir and row.selected == true
		end
		local function current(): boolean
			local row = row_state:get()
			return row.file ~= nil and row.file == current_file()
		end
		local function name_color(): string
			if selected() and selected_count:get() > 1 then
				return "$reviu.accent.ink"
			end
			return if row_state:get().seen then "$text.tertiary" else "$text.primary"
		end
		local background, on_hover = Hover.row(current)

		if item.dir then
			return dir_row(row_state, focus_ref, background, on_hover, on_focus, on_blur, function()
				dispatch("toggle_dir", item.path)
			end)
		end

		return file_row({
			row = row_state,
			ref = focus_ref,
			background = background,
			on_hover = on_hover,
			on_focus = on_focus,
			on_blur = on_blur,
			description = function(): string
				local n = row_state:get().drafts
				return if n == 0 then "" elseif n == 1 then "1 borrador" else `{n} borradores`
			end,
			selected = selected,
			cursor = "default",
			on_click = function(e: any)
				local row = row_state:peek()
				if row.file == nil then
					return
				end
				dispatch("click_file", {
					file = row.file,
					shift = e ~= nil and e.shift == true,
					toggle = e ~= nil and e.cmd == true,
				})
			end,
			children = {
			Seen {
				on_focus = on_focus,
				on_blur = on_blur,
				seen = function(): boolean
					return row_state:get().seen
				end,
				disabled = review_disabled,
				on_toggle = function()
					toggle_seen(row_state:peek().file)
				end,
			},
			file_icon(row_state, function(): number
				return if row_state:get().seen then 0.6 else 1
			end),
			-- Not `ui.rich`, which can strike its text but cuts it at a hyphen:
			-- docs/ZGX-PATTERNS.md, "Truncated rich text".
			ui.row {
				grow = 1,
				basis = 0,
				min_w = 0,
				color = name_color,
				ui.row {
					relative = true,
					shrink = 1,
					min_w = 0,
					ui.text {
						function(): string
							return row_state:get().name
						end,
						literal = true,
						shrink = 1,
						min_w = 0,
						truncate = true,
						text_size = "$reviu.font.size.12",
					},
					ui.show(function(): boolean
						return row_state:get().status == "deleted"
					end, function(): Node
						return ui.div {
							absolute = true,
							left = 0,
							right = 0,
							top = "50%",
							h = Metrics.hairline(),
							bg = name_color,
							pointer_events = "none",
						}
					end),
				},
			},
			ui.show(function(): boolean
				return row_state:get().drafts > 0
			end, function(): Node
				return ui.row {
					id = `tree-drafts-{row_state:peek().file}`,
					shrink = 0,
					items = "center",
					pointer_events = "none",
					Icon.view("chat-circle", 12, "$reviu.mine"),
				}
			end),
			ui.row {
				shrink = 0,
				items = "center",
				gap = "$space.3",
				ui.show(function(): boolean
					return row_state:get().additions > 0
				end, ui.text {
					function(): string
						return `+{row_state:get().additions_text}`
					end,
					literal = true,
					font = "$font.mono",
					weight = "$font.weight.light",
					text_size = "$font.size.sm",
					color = "$success",
					tabular = true,
					shrink = 0,
				}),
				ui.show(function(): boolean
					return row_state:get().deletions > 0
				end, ui.text {
					function(): string
						return `−{row_state:get().deletions_text}`
					end,
					literal = true,
					font = "$font.mono",
					weight = "$font.weight.light",
					text_size = "$font.size.sm",
					color = "$danger",
					tabular = true,
					shrink = 0,
				}),
				ui.show(function(): boolean
					return not Width.compact()
				end, ui.text {
					function(): string
						return status_letter(row_state:get().status)
					end,
					literal = true,
					w = 10,
					shrink = 0,
					align = "center",
					font = "$font.mono",
					weight = "$font.weight.light",
					text_size = "$font.size.xs",
					color = function(): string
						return status_color(row_state:get().status)
					end,
					tabular = true,
				}),
			},
			},
		})
	end

	local function batch_button(): Node
		return Button {
			h = 24,
			px = "$space.4",
			py = 0,
			shrink = 0,
			border = 1,
			border_color = "$border.strong",
			bg = "$surface.raised",
			color = "$text.primary",
			font = "$font.sans",
			text_size = "$font.size.sm",
			weight = "$font.weight.medium",
			hover = { bg = "$pressed" },
			focus = { outline = 2, outline_color = "$focus.ring", outline_offset = -2 },
			disabled = function(): boolean
				return review_disabled()
			end,
			on_click = function()
				if not review_disabled() then
					dispatch("mark_selected_seen")
				end
			end,
			"Marcar vistos",
		}
	end

	local function progress_track(): Node
		return ui.div {
			id = "tree-progress-track",
			w_full = true,
			h = 3,
			mt = "$space.4",
			rounded = ui.raw(2, "the mockup's progress bar radius is 2px"),
			bg = "$pressed",
			overflow = "hidden",
			ui.div {
				id = "tree-progress-fill",
				h_full = true,
				rounded = ui.raw(2, "the mockup's progress bar radius is 2px"),
				bg = "$success",
				opacity = 0.8,
				w = function(): string
					return string.format("%.2f%%", fill:get() * 100)
				end,
			},
		}
	end

	local wants_focus = props.wants_focus
	if wants_focus then
		ui.effect(function()
			if not wants_focus() then
				return
			end
			ui.after(0, function()
				if not wants_focus() then
					return
				end
				local first = rows:peek()[1]
				local ref = if first then row_refs[first.path] else nil
				local row = if ref then ref:peek() else nil
				if row and row:focus({ scroll = false }) then
					return
				end
				local filter = filter_ref:peek()
				if filter then
					filter:focus({ scroll = false })
				end
			end)
		end)
	end

	local action_ref = ui.ref()
	local focused_action: string? = nil
	local action_key = ui.computed(function(): string?
		local footer = footer_state:get()
		if not footer or not footer.button then
			return nil
		end
		local target = footer.target
		return string.format("%q;%q;%q;%q", workspace_key:get(), footer.kind,
			if target then target.project else "", if target then target.workspace else "")
	end)
	ui.effect(function()
		local key = action_key:get()
		if focused_action == nil or focused_action == key then
			return
		end
		focused_action = nil
		ui.after(0, function()
			if key ~= action_key:peek() then
				return
			end
			local button = action_ref:peek()
			if button and button:focus({ scroll = false }) then
				return
			end
			if #rows:peek() > 0 then
				focus_index(rows, cursor, list_ref, row_refs, pinned_row:peek() or 1)
			else
				local filter = filter_ref:peek()
				if filter then
					filter:focus()
				end
			end
		end)
	end)

	local FOOTER_ACTION = 22
	local FEEDBACK_LINE = 13
	local FOOTER_STACK_WIDTH = 240

	local function footer_button(key: string): Node
		local footer = footer_state:peek()
		if not footer or not footer.button then
			return ui.div {}
		end
		local target = footer.target
		local kind = footer.kind
		return Button {
			id = "tree-footer-action",
			ref = action_ref,
			label = function(): string
				local now = footer_state:get()
				return if now and now.button then now.button else ""
			end,
			h = ui.raw(FOOTER_ACTION, "small action centered on the footer text"),
			max_w = if target then "72%" else nil,
			min_w = 0,
			px = "$space.3",
			py = 0,
			border = 1,
			border_color = "$border.strong",
			bg = "$surface.raised",
			color = "$text.primary",
			hover = { bg = "$pressed" },
			active = { bg = "$pressed" },
			focus = { outline = 2, outline_color = "$focus.ring", outline_offset = -2 },
			cursor = "pointer",
			on_focus = function()
				focused_action = key
			end,
			on_blur = function()
				if action_key:peek() == key then
					focused_action = nil
				end
			end,
			on_click = function()
				if kind == "mark_reviewed" then
					dispatch("mark_completed_review")
				elseif kind == "review_comments" then
					dispatch("open_completed_comments")
				elseif target then
					dispatch("open_footer_workspace", {
						project = target.project,
						workspace = target.workspace,
						focus_tree = focused_action == key,
					})
				end
			end,
			ui.text {
				function(): string
					local now = footer_state:get()
					return if now and now.button then now.button else ""
				end,
				literal = true,
				truncate = true,
				min_w = 0,
				text_size = "$font.size.sm",
				weight = "$font.weight.medium",
				color = "$text.primary",
			},
		}
	end

	local function feedback_label(): boolean
		local footer = footer_state:get()
		return footer ~= nil and footer.kind == "review_comments"
	end

	local function footer_label(): string
		if not progress_visible:get() then
			return `{selected_count:get()} seleccionados`
		end
		local footer = footer_state:get()
		if footer then
			return footer.label
		end
		return if get_model().state == "preview" then "Cargando más archivos…" else "Archivos cambiados"
	end

	local footer_trailing = ui.computed(function(): string?
		if not progress_visible:get() then
			return "batch"
		end
		return if footer_state:get() == nil then "count" else action_key:get()
	end)

	-- Beside the button there is no room to read the label in a narrow tree.
	local function stacked(): boolean
		return feedback_label() and Width.files() < FOOTER_STACK_WIDTH
	end

	local footer = ui.column {
		id = "tree-footer",
		w_full = true,
		shrink = 0,
		h = function(): number
			local line = ui.theme.get("font.line.sm") :: number
			local extra = if stacked() then 2 * FEEDBACK_LINE - line + (ui.theme.get("space.3") :: number) + FOOTER_ACTION else 0
			return line + extra + Metrics.group() * 3 + 3
		end,
		px = "$reviu.size.contentInset",
		py = "$space.4",
		ui.row {
			w_full = true,
			h = function(): number
				return if stacked()
					then 2 * FEEDBACK_LINE + (ui.theme.get("space.3") :: number) + FOOTER_ACTION
					else ui.theme.get("font.line.sm") :: number
			end,
			flex_wrap = stacked,
			items = "center",
			gap = "$space.3",
			ui.text {
				id = "tree-footer-label",
				basis = function(): string return if stacked() then "100%" else "auto" end,
				footer_label,
				literal = true,
				live = "polite",
				wrap = feedback_label,
				grow = 1,
				min_w = 0,
				text_size = "$font.size.sm",
				color = "$text.tertiary",
				line_height = function(): number
					return if feedback_label() then FEEDBACK_LINE else ui.theme.get("font.line.sm") :: number
				end,
			},
			ui.presence(footer_trailing, function(key: string): Node
				if key == "batch" then
					return batch_button()
				elseif key == "count" then
					return ui.text {
						id = "tree-footer-count",
						function(): string
							return if get_model().state == "preview" then "" else `{seen_count:get()}/{file_count:get()} vistos`
						end,
						text_size = "$font.size.sm",
						color = "$text.tertiary",
						line_height = "$font.line.sm",
						shrink = 0,
					}
				end
				return footer_button(key)
			end),
		},
		ui.show(function(): boolean
			return progress_visible:get() and not feedback_label()
		end, progress_track),
	}

	return ui.column {
		id = "code-tree",
		relative = true,
		w = Width.files,
		shrink = 0,
		h_full = true,
		min_h = 0,
		bg = "$background",
		color = "$text.primary",
		font = "$font.sans",
		border_sides = { 0, 1, 0, 0 },
		border_color = function(): string
			return if hovered:get() or Width.files_resizing() then "$border.strong" else "$border"
		end,
		role = "tree",
		label = function(): string
			local name: any = get_model().workspace
			return if type(name) == "string" then name else ""
		end,
		on_key = on_tree_key,
		ui.show(props.leading ~= nil, function(): Node
			return (props.leading :: () -> Node)()
		end),
		ui.div {
			w_full = true,
			shrink = 0,
			relative = true,
			search_field({
				id = "filter",
				input_ref = filter_ref,
				value = function(): string
					local filter: any = get_model().filter
					return if type(filter) == "string" then filter else ""
				end,
				on_change = function(text: string)
					dispatch("set_filter", text)
				end,
				label = "Filtrar archivos",
				placeholder = "Filtrar archivos…",
				on_key = on_filter_key,
				trailing = true,
			}),
			collapse_all_button(get_model, dispatch),
		},
		ui.div {
			w_full = true,
			grow = 1,
			min_h = 0,
			relative = true,
			tree_list({
				id = "changes-tree",
				list_ref = list_ref,
				heights = heights,
				rows = rows,
				row = build_row,
			}),
			ui.show(function(): boolean
				return row_count() == 0
			end, ui.column {
				id = "tree-empty",
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				pt = "$space.5",
				items = "start",
				gap = "$space.4",
				px = "$reviu.size.contentInset",
				Empty { icon = "search" },
				ui.text {
					id = "tree-empty-label",
					"Sin resultados",
					text_size = "$font.size.md",
					color = "$text.secondary",
				},
			}),
		},
		footer,
		Resize {
			id = "changes-resize",
			label = "Ancho del árbol de cambios",
			side = "right",
			width = Width.files,
			min = Width.files_min,
			max = Width.files_max,
			focus = { outline = 2, outline_color = "$focus.ring", outline_offset = -2 },
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
			on_live = Width.set_files_live,
			on_commit = function(width: number)
				dispatch("set_files_width", Width.commit_files(width))
			end,
			on_reset = function()
				dispatch("set_files_width", Width.reset_files())
			end,
		},
	}
end)

local M = {}

function M.view(model: any, dispatch: Dispatch, current: () -> number?, leading: (() -> Node)?, footer: (() -> Footer?)?, wants_focus: (() -> boolean)?): Node
	return Tree { model = model, dispatch = dispatch, current = current, leading = leading, footer = footer, wants_focus = wants_focus }
end

M.CHEVRON = CHEVRON
M.ICON = ICON
M.indent = indent
M.icon_indent = icon_indent
M.focus_row = focus_row
M.focus_index = focus_index
M.focused_row = focused_row
M.toggle_dir = toggle_dir
M.dir_row = dir_row
M.file_row = file_row
M.file_icon = file_icon
M.search_field = search_field
M.tree_list = tree_list
M.row_heights = row_heights

return M
