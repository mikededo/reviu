--!strict
-- The Guide tab: a rail of stops beside the current position, over a fixed footer, and
-- the image overlay.

local Action = require("../ds/action")
local EmptyMotif = require("../ds/empty")
local Icon = require("../ds/icon")
local Width = require("../ds/width")
require("../ds/theme")
local EmptyState = require("../guide/empty")
local Rail = require("../guide/rail")
local Overview = require("../guide/overview")
local Stop = require("../guide/stop")
local Files = require("../guide/files")
local RequestStatus = require("../guide/request_status")
local InlineAction = require("../guide/inline_action")
local ImageOverlay = require("../guide/image_overlay")
local CodeComments = require("../code/comments")
local Shortcuts = require("../shortcuts")
local Comments = require("../guide/comments")

type Dispatch = (string, any?) -> ()

export type Props = {
	read: () -> any,
	dispatch: Dispatch,
}

local SCROLL_OFFSETS: { [string]: number } = {}
local SKIP_SIGNATURE: { [string]: boolean } = {
	drafts = true,
	visual_drafts = true,
	read = true,
}

local function encode(value: any): string
	local kind = type(value)
	if kind == "nil" then
		return "n"
	elseif kind == "boolean" then
		return if value then "t" else "f"
	elseif kind == "number" then
		return "d" .. tostring(value)
	elseif kind == "string" then
		return `s{#value}:{value}`
	elseif kind == "table" then
		local keys: { any } = {}
		for key in pairs(value) do
			if not (type(key) == "string" and SKIP_SIGNATURE[key]) then
				table.insert(keys, key)
			end
		end
		table.sort(keys, function(a: any, b: any): boolean
			return tostring(a) < tostring(b)
		end)
		local parts: { string } = {}
		for _, key in keys do
			table.insert(parts, `{tostring(key)}={encode(value[key])}`)
		end
		return "{" .. table.concat(parts, ";") .. "}"
	end
	return "?"
end

local function guide_of(read: () -> any): any
	local snapshot = read()
	return if type(snapshot) == "table" then snapshot.guide else nil
end

local function position_key(position: any): string
	if type(position) ~= "table" then
		return "none"
	end
	if position.type == "stop" then
		return "stop:" .. tostring(position.id or "")
	end
	return tostring(position.type or "overview")
end

local function scroll_key(read: () -> any): string
	local guide = guide_of(read)
	if type(guide) ~= "table" then
		return ""
	end
	local workspace_key = if type(guide.workspace_key) == "string" and guide.workspace_key ~= ""
		then guide.workspace_key
		else tostring(guide.workspace or "")
	return workspace_key .. "|" .. position_key(guide.position)
end

-- The rail and the guide together.
local function initial_area(): number
	local window = ui.window.size:get()
	if type(window) ~= "table" or type(window.width) ~= "number" then
		return 848
	end
	local compact = Width.compact()
	local sidebar = if compact then 232 else 288
	return math.max(0, window.width - sidebar - 16)
end

local Ready = ui.component(function(props: Props): Node
	local read = props.read
	local dispatch = props.dispatch
	local scroll_offset = ui.use_state(SCROLL_OFFSETS[scroll_key(read)] or 0)
	local area = ui.use_state(initial_area())
	local content_width = ui.use_state(math.max(0, area:peek() - Rail.width(read, area:peek())))
	local last_key = scroll_key(read)
	local arriving = EmptyState.take_awaited(read) and not ui.prefers.reduced_motion:peek()
	local arrival = ui.use_state(if arriving then 0 else 1)
	if arriving then
		anime.animate(arrival, { value = 1, duration = 640, ease = "out(4)" })
	end

	ui.effect(function()
		local key = scroll_key(read)
		if key ~= last_key then
			if last_key ~= "" then
				SCROLL_OFFSETS[last_key] = scroll_offset:peek()
			end
			last_key = key
			local saved = SCROLL_OFFSETS[key] or 0
			if math.abs(scroll_offset:peek() - saved) > 0.01 then
				scroll_offset:set(saved)
			end
		end
	end)
	ui.on_cleanup(function()
		if last_key ~= "" then
			SCROLL_OFFSETS[last_key] = scroll_offset:peek()
		end
	end)

	local function width(): number
		return content_width:get()
	end
	local function pad(): number
		return if width() < 1080 then 32 else 40
	end
	local function inner(): number
		return math.max(0, width() - pad() * 2)
	end
	local function block_gap(): number
		return if width() < 1080 then 48 else 64
	end

	local signature = ui.computed(function(): string
		local guide = guide_of(read)
		if type(guide) ~= "table" then
			return "none"
		end
		local workspace_key = if type(guide.workspace_key) == "string" then guide.workspace_key else ""
		return `{workspace_key}|{encode(guide.position)}`
	end)

	local function position_content(): Node
		local snapshot = read()
		local guide = if type(snapshot) == "table" then snapshot.guide else nil
		local position = if type(guide) == "table" then guide.position else nil
		if type(position) ~= "table" then
			return ui.column {}
		end
		local kind = position.type
		if kind == "overview" then
			return Overview.view {
				position = position,
				read = read,
				dispatch = dispatch,
				width = width,
				block_gap = block_gap,
			}
		elseif kind == "files" then
			return Files.view {
				position = position,
				read = read,
				dispatch = dispatch,
				block_gap = block_gap,
			}
		end
		return Stop.view {
			position = position,
			read = read,
			dispatch = dispatch,
			inner = inner,
			block_gap = block_gap,
		}
	end

	local content = ui.presence(signature, function(_key: string): Node
		return ui.column {
			w_full = true,
			items = "start",
			ui.column {
				id = "guide-content",
				w_full = true,
				items = "stretch",
				px = pad,
				py = pad,
				gap = block_gap,
				position_content(),
			},
		}
	end)

	-- The actions run under the rail too: their line crosses the whole panel.
	return ui.column {
		id = "guide-ready",
		opacity = arrival,
		y = function(): number
			return (1 - arrival:get()) * 24
		end,
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "stretch",
		gap = 0,
		bg = "$surface.base",
		on_resize = function(size: Size)
			area:set(math.floor(size.w + 0.5))
		end,
		ui.row {
			id = "guide-body",
			w_full = true,
			grow = 1,
			basis = 0,
			min_h = 0,
			items = "stretch",
			gap = 0,
			Rail.view(read, dispatch, function(): number
				return area:get()
			end),
			ui.column {
				id = "guide-main",
				w_full = true,
				grow = 1,
				shrink = 1,
				basis = 0,
				min_w = 0,
				min_h = 0,
				items = "stretch",
				gap = 0,
				bg = "$surface.base",
				ui.scroll {
					id = "guide-scroll",
					w_full = true,
					grow = 1,
					basis = 0,
					min_h = 0,
					scrollbar = false,
					offset = scroll_offset,
					on_resize = function(size: Size)
						local next_width = math.floor(size.w + 0.5)
						if next_width ~= content_width:peek() then
							content_width:set(next_width)
						end
					end,
					content,
				},
			},
		},
		Stop.actions(read, dispatch, Rail.inset, pad, function(): number
			local snapshot = read()
			return CodeComments.covered(if type(snapshot) == "table" then snapshot.code else nil)
		end),
	}
end)

local function loading_view(): Node
	return ui.column {
		id = "guide-loading",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "center",
		justify = "center",
		ui.text {
			"Cargando…",
			text_size = "$font.size.md",
			color = "$text.tertiary",
		},
	}
end

local function failed_view(read: () -> any, dispatch: Dispatch): Node
	local function requested(): boolean
		return RequestStatus.read(read) ~= nil and RequestStatus.can_request(read)
	end
	return ui.column {
		id = "guide-error",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "start",
		gap = "$space.4",
		px = "$reviu.space.9",
		pt = "$reviu.space.10",
		EmptyMotif { icon = "warning" },
		ui.text {
			"No se pudo cargar la guía",
			heading = 2,
			text_size = "$font.size.xl",
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
		ui.text {
			function(): string
				local guide = guide_of(read)
				local text = if type(guide) == "table" then guide.error else nil
				return if type(text) == "string" then text else ""
			end,
			literal = true,
			wrap = true,
			max_w = 520,
			text_size = "$font.size.md",
			color = "$text.secondary",
		},
		ui.row {
			items = "center",
			gap = "$space.3",
			Action {
				tone = "raised",
				id = "guide-retry",
				text = "Volver a cargar",
				on_click = function()
					dispatch("reload")
				end,
			},
			ui.show(function(): boolean
				return not requested() and RequestStatus.can_request(read)
			end, function(): Node
				return InlineAction("guide-request-another", "Pedir otra guía", function()
					RequestStatus.send(read, dispatch)
				end)
			end),
		},
		ui.show(requested, function(): Node
			return RequestStatus.view(read, dispatch, "page")
		end),
	}
end

local Guide = ui.component(function(props: Props): Node
	local read = props.read
	local dispatch = props.dispatch
	Comments.sync(read)
	return ui.column {
		id = "guide",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "stretch",
		gap = 0,
		bg = "$surface.base",
		ui.switch(function(): string
			local guide = guide_of(read)
			if type(guide) == "table" and type(guide.state) == "string" then
				return guide.state
			end
			return "loading"
		end, {
			loading = function(): Node
				return loading_view()
			end,
			failed = function(): Node
				return failed_view(read, dispatch)
			end,
			empty = function(): Node
				return EmptyState.view { read = read, dispatch = dispatch }
			end,
			ready = function(): Node
				return Ready { read = read, dispatch = dispatch }
			end,
		}),
		ImageOverlay.view(),
	}
end)

local function view(read: () -> any, dispatch: Dispatch): Node
	return Guide { read = read, dispatch = dispatch }
end

-- The guide's keys, heard at the app's root: with nothing focused keys go
-- there, so they answer from the moment the tab shows, as the bar advertises.
-- The comments drawer keeps them from reaching it.
local function shortcut(read: () -> any, dispatch: Dispatch, action: string): boolean
	local snapshot = read()
	if type(snapshot) ~= "table" or snapshot.route ~= "workspace" or snapshot.tab ~= "guide" or snapshot.palette ~= nil then
		return false
	end
	local guide = guide_of(read)
	if type(guide) ~= "table" or guide.state ~= "ready" then
		return false
	end
	dispatch(action)
	return true
end

local function on_key(read: () -> any, dispatch: Dispatch, e: KeyEvent): boolean
	local action = Shortcuts.resolve("guide", e)
	return action ~= nil and shortcut(read, dispatch, action)
end

return {
	view = view,
	on_key = on_key,
	shortcut = shortcut,
}
