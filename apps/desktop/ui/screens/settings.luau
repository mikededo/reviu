--!strict
-- Settings modal (⌘,): a 200 pt navigation column and one scrolling page.
-- An open theme replaces Apariencia and lists its token groups in the column;
-- leaving with unsaved changes asks first in the header.

require("../ds/theme")
local Dialog = require("../ds/dialog")
local Chrome = require("./settings/chrome")
local Model = require("./settings/model")
local AppearancePage = require("./settings/appearance")
local CodePage = require("./settings/code")
local GuidePage = require("./settings/guide")
local VisibilityPage = require("./settings/visibility")
local EditorPage = require("./settings/editor")
local Preview = require("./settings/preview")

export type Dispatch = (kind: string, value: any?) -> ()

export type Model = any

local section = ui.state("settings.section", "appearance")
local pending_exit = ui.state("settings.pending_exit", nil :: string?)
local new_baseline = ui.state("settings.new_baseline", nil :: string?)

local PAGE_W = 620
-- Below this the sample would leave too few token rows.
local PREVIEW_MIN_PANEL = 520
local FIRST_GROUP = "surfaces"
local theme_group = ui.state("settings.theme_group", FIRST_GROUP)

local PANEL_RADIUS = ui.raw(12, "reference T3 settings panel radius")

local function reader(model: any): () -> any
	if type(model) == "function" then
		return model
	end
	local is_state = false
	if type(model) == "userdata" then
		local ok, getter = pcall(function()
			return (model :: any).get
		end)
		is_state = ok and type(getter) == "function"
	elseif type(model) == "table" and getmetatable(model) ~= nil and type(model.get) == "function" then
		is_state = true
	end
	if is_state then
		local state = model :: any
		return function(): any
			return state:get()
		end
	end
	local fixed = model
	return function(): any
		return fixed
	end
end

local function window_size(): { width: number, height: number }
	local size = ui.window.size:get()
	if size.width > 1 and size.height > 1 then
		return size
	end
	return { width = 1100, height = 720 }
end

local function panel_width(): number
	local size = window_size()
	return math.max(0, math.min(960, size.width - 64))
end

local function panel_height(): number
	local size = window_size()
	return math.max(0, math.min(680, size.height - 64))
end

type SettingsProps = {
	read: () -> any,
	update: (string, any?) -> (),
	request: (string) -> (),
	save: () -> (),
	discard: () -> (),
	keep_editing: () -> (),
	close: () -> (),
	opacity: () -> number,
	scale: () -> number,
}

local SettingsBody = ui.component(function(props: SettingsProps): Node
	local function editing(): boolean
		return section:get() == "appearance" and Model.draft(props.read) ~= nil
	end
	ui.effect(function()
		if not editing() then
			theme_group:set(FIRST_GROUP)
		end
	end)
	local page_key = ui.computed(function(): string
		local draft = Model.draft(props.read)
		if section:get() ~= "appearance" or draft == nil then
			return section:get()
		end
		return `editor/{theme_group:get()}/{draft.filter}`
	end)
	local page_offset = ui.use_state(0)
	ui.effect(function()
		page_key:get()
		page_offset:set(0)
	end)
	local header = Chrome.Header {
		dispatch = props.update,
		section = function(): string
			return section:get()
		end,
		draft = function(): Model.Draft?
			return Model.draft(props.read)
		end,
		pending = function(): string?
			return pending_exit:get()
		end,
		can_save = function(): boolean
			local draft = Model.draft(props.read)
			return draft ~= nil and draft.can_save
		end,
		on_cancel = function()
			props.request("appearance")
		end,
		on_save = function()
			props.save()
		end,
		on_discard = function()
			props.discard()
		end,
		on_continue = function()
			props.keep_editing()
		end,
		on_close = function()
			props.request("close")
		end,
	}

	local nav = ui.show(editing, function(): Node
		return Chrome.Groups {
			read = props.read,
			dispatch = props.update,
			group = function(): string
				return theme_group:get()
			end,
			choose = function(id: string)
				theme_group:set(id)
				props.update("theme_filter", "")
			end,
			back = function()
				props.request("appearance")
			end,
		}
	end, function(): Node
		return Chrome.Nav {
			section = function(): string
				return section:get()
			end,
			choose = function(value: string)
				if value ~= section:get() then
					props.request(value)
				end
			end,
		}
	end)

	local pages = ui.show(editing, function(): Node
		return EditorPage.Editor {
			read = props.read,
			dispatch = props.update,
			group = function(): string
				return theme_group:get()
			end,
		}
	end, function(): Node
		return ui.show(function(): boolean
			return section:get() == "appearance"
		end, function(): Node
			return AppearancePage.Appearance { read = props.read, dispatch = props.update }
		end, function(): Node
			return ui.show(function(): boolean
				return section:get() == "code"
			end, function(): Node
				return CodePage.Code { read = props.read, dispatch = props.update }
			end, function(): Node
				return ui.show(function(): boolean
					return section:get() == "guide"
				end, function(): Node
					return GuidePage.Guide { read = props.read, dispatch = props.update }
				end, function(): Node
					return VisibilityPage.Visibility { read = props.read, dispatch = props.update }
				end)
			end)
		end)
	end)

	local page = ui.column {
		id = "settings-page",
		w_full = true,
		max_w = PAGE_W,
		self = "center",
		shrink = 0,
		gap = "$space.6",
		items = "stretch",
		pages,
	}
	local content = ui.scroll {
		id = "settings-content",
		offset = page_offset,
		w_full = true,
		grow = 1,
		shrink = 1,
		basis = 0,
		min_h = 0,
		scrollbar = false,
		px = "$space.8",
		pt = "$space.6",
		pb = "$space.8",
		page,
	}
	local right = ui.column {
		id = "settings-content-column",
		grow = 1,
		shrink = 1,
		basis = 0,
		min_w = 0,
		min_h = 0,
		bg = "$surface.base",
		gap = 0,
		items = "stretch",
		header,
		ui.show(function(): boolean
			return editing() and panel_height() >= PREVIEW_MIN_PANEL
		end, function(): Node
			return ui.row {
				w_full = true,
				shrink = 0,
				px = "$space.8",
				pt = "$space.6",
				justify = "center",
				ui.column { w_full = true, max_w = PAGE_W, items = "stretch", Preview.view() },
			}
		end),
		content,
	}
	return ui.row {
		id = "settings-panel",
		w = panel_width,
		h = panel_height,
		shrink = 0,
		bg = "$surface.base",
		rounded = PANEL_RADIUS,
		border = 1,
		border_color = "$border.strong",
		shadow = "$shadow.lg",
		overflow = "hidden",
		gap = 0,
		items = "stretch",
		opacity = props.opacity,
		scale = props.scale,
		origin = { 0.5, 0.5 },
		nav,
		right,
	}
end)

local function needs_prompt(draft: Model.Draft): boolean
	if draft.is_new == true then
		local tokens = draft.tokens
		local empty = type(tokens) ~= "table" or next(tokens) == nil
		local baseline = new_baseline:peek()
		if empty and (baseline == nil or draft.name == baseline) then
			return false
		end
		return true
	end
	return draft.dirty == true
end

local function view(
	model: any,
	dispatch: Dispatch,
	open: State<boolean>,
	close: () -> ()
): Node
	local read = reader(model)
	local function update(kind: string, value: any?)
		if open:peek() then
			dispatch(kind, value)
		end
	end

	ui.effect(function()
		local draft = Model.draft(read)
		if draft == nil then
			if new_baseline:peek() ~= nil then
				new_baseline:set(nil)
			end
			if pending_exit:peek() ~= nil then
				pending_exit:set(nil)
			end
			return
		end
		if draft.is_new == true then
			if new_baseline:peek() == nil then
				new_baseline:set(if type(draft.name) == "string" then draft.name else "")
			end
		elseif new_baseline:peek() ~= nil then
			new_baseline:set(nil)
		end
	end)

	local function finish_leave(kind: string)
		if kind == "close" then
			close()
		elseif kind == "palette" then
			dispatch("palette_open")
		else
			section:set(kind)
		end
	end

	local function request_leave(kind: string)
		update("save_guide_rules")
		update("save_repo_guide_rules")
		local draft = Model.draft(read)
		if draft == nil then
			if kind == "palette" then
				if open:peek() then
					dispatch("palette_open")
				end
			elseif kind == "close" then
				close()
			else
				section:set(kind)
			end
			return
		end
		if needs_prompt(draft) then
			pending_exit:set(kind)
			return
		end
		pending_exit:set(nil)
		update("theme_discard")
		finish_leave(kind)
	end

	local function save_with_exit()
		local kind = pending_exit:peek()
		pending_exit:set(nil)
		update("theme_save")
		if kind ~= nil then
			finish_leave(kind)
		end
	end

	local function discard_with_exit()
		local kind = pending_exit:peek() or "appearance"
		pending_exit:set(nil)
		update("theme_discard")
		finish_leave(kind)
	end

	local function on_key(e: KeyEvent): boolean
		if
			e.cmd
			and not e.shift
			and not e.alt
			and string.lower(e.key) == "k"
		then
			if not e["repeat"] then
				request_leave("palette")
			end
			return true
		end
		return false
	end

	return Dialog {
		id = "settings-modal",
		label = "Ajustes",
		open = function(): boolean
			return open:get()
		end,
		replaced = function(): boolean
			local snapshot = read()
			return snapshot ~= nil and snapshot.palette ~= nil
		end,
		close = function()
			request_leave("close")
		end,
		on_key = on_key,
		body = function(opacity, scale): Node
			return SettingsBody {
				read = read,
				update = update,
				request = request_leave,
				save = save_with_exit,
				discard = discard_with_exit,
				keep_editing = function()
					pending_exit:set(nil)
				end,
				close = close,
				opacity = opacity,
				scale = scale,
			}
		end,
	}
end

return {
	view = view,
}
