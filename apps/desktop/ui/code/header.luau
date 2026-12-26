--!strict
-- The continuous diff's file header (mockup .dtb): icon, path, counts and seen
-- toggle. The path itself folds and unfolds the file. Compact controls reveal file actions behind dots-three on
-- hover and keyboard focus.

local _theme = require("../ds/theme")
local Button = require("../ds/button")
local IconAction = require("../ds/icon_action")
local Seen = require("../ds/seen")
local Tooltip = require("../ds/tooltip")
local icon = require("../ds/icon")
local FileIcon = require("./file_icon")
local rv = require("./row_view")

type FileHeader = rv.FileHeader
type Dispatch = (string, any) -> ()

export type Env = {
	compact: () -> boolean,
	dispatch: Dispatch,
	comment_file: (string) -> (),
	comment_disabled: () -> boolean,
	-- A still copy drawn during motion: nothing in it takes focus.
	preview: boolean?,
	on_visible: ((boolean, any?) -> ())?,
	ref: any?,
}

local function fast_ms(): number
	return (ui.theme.get("motion.duration.fast") :: number?) or 120
end

local function standard_ease(): string
	return (ui.theme.get("motion.ease.standard") :: string?) or "out(3)"
end

local COMPACT_W = ui.raw(92, "room for collapse, comment, seen and the compact menu")
local COMPACT_MARKDOWN_W = ui.raw(118, "compact actions including formatted Markdown")

local function path_nodes(payload: FileHeader): { Node }
	local path = payload.path
	local slash = string.find(path, "/[^/]*$")
	local dir = if slash then string.sub(path, 1, slash) else ""
	local name = if slash then string.sub(path, slash + 1) else path
	local prefix: { Node } = {}
	if payload.old_path and payload.old_path ~= path then
		table.insert(prefix, ui.text {
			payload.old_path,
			literal = true,
			shrink = 1,
			min_w = 0,
			truncate = true,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$reviu.font.size.12",
			color = "$text.tertiary",
		})
		table.insert(prefix, ui.text {
			"→",
			shrink = 1,
			min_w = 0,
			truncate = true,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$reviu.font.size.12",
			color = "$text.tertiary",
		})
	end
	if dir ~= "" then
		table.insert(prefix, ui.text {
			dir,
			literal = true,
			shrink = 1,
			min_w = 0,
			truncate = true,
			font = "$font.mono",
			weight = "$font.weight.light",
			text_size = "$reviu.font.size.12",
			color = "$text.tertiary",
		})
	end
	table.insert(prefix, ui.text {
		name,
		literal = true,
		shrink = 0,
		max_w = "100%",
		truncate = true,
		font = "$font.mono",
		weight = "$font.weight.light",
		text_size = "$reviu.font.size.12",
		color = "$text.primary",
	})
	return prefix
end

local function counts(payload: FileHeader): Node
	local additions, deletions = payload.additions, payload.deletions
	local props: { [any]: any } = {
		font = "$font.mono",
		weight = "$font.weight.light",
		text_size = "$font.size.sm",
		tabular = true,
		color = "$text.tertiary",
		shrink = 0,
	}
	if additions > 0 then
		table.insert(props, ui.span { `+{payload.additions_text}`, literal = true, color = "$reviu.add" })
	end
	if additions > 0 and deletions > 0 then
		table.insert(props, ui.span { " ", literal = true })
	end
	if deletions > 0 then
		table.insert(props, ui.span { `−{payload.deletions_text}`, literal = true, color = "$reviu.del" })
	end
	if #props == 0 then
		return ui.text { "", font = "$font.mono", weight = "$font.weight.light", text_size = "$font.size.sm", shrink = 0 }
	end
	return ui.rich(props)
end

local function seen_button(
	payload: FileHeader,
	live: () -> FileHeader,
	dispatch: Dispatch,
	disabled: (() -> boolean)?,
	on_focus: (() -> ())?,
	on_blur: (() -> ())?
): Node
	return Seen {
		seen = function(): boolean
			return live().seen == true
		end,
		tooltip = function(): string
			return if live().seen then "Marcar como no visto" else "Marcar como visto"
		end,
		disabled = disabled,
		on_focus = on_focus,
		on_blur = on_blur,
		on_toggle = function()
			dispatch("toggle_seen", payload.file)
		end,
	}
end

local function file_collapse_button(
	payload: FileHeader,
	live: () -> FileHeader,
	dispatch: Dispatch
): Node
	local function collapse_label(): string
		return if live().collapsed then "Expandir archivo" else "Colapsar archivo"
	end
	return Button {
		w = 14,
		h = 14,
		p = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		bg = "transparent",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
		cursor = "pointer",
		selectable = false,
		label = collapse_label,
		tooltip = Tooltip.view(collapse_label),
		on_click = function()
			dispatch("toggle_collapsed", payload.file)
		end,
		FileIcon.view(payload.path, 14),
	}
end

local function static_file_icon(payload: FileHeader): Node
	return ui.row {
		w = 14,
		h = 14,
		shrink = 0,
		items = "center",
		justify = "center",
		FileIcon.view(payload.path, 14),
	}
end

local function compact_collapse_button(
	payload: FileHeader,
	live: () -> FileHeader,
	dispatch: Dispatch,
	on_focus: () -> (),
	on_blur: () -> ()
): Node
	local function collapse_label(): string
		return if live().collapsed then "Expandir archivo" else "Colapsar archivo"
	end
	return Button {
		w = 20,
		h = 20,
		p = 0,
		items = "center",
		justify = "center",
		shrink = 0,
		bg = "transparent",
		color = "$text.tertiary",
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed", color = "$text.primary" },
		focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
		cursor = "pointer",
		selectable = false,
		label = collapse_label,
		tooltip = Tooltip.view(collapse_label),
		on_focus = on_focus,
		on_blur = on_blur,
		on_click = function()
			dispatch("toggle_collapsed", payload.file)
		end,
		ui.show(function(): boolean
			return live().collapsed
		end, icon.view("chevR", 12), icon.view("chevD", 12)),
	}
end

local Header = ui.component(function(props: { payload: FileHeader, current: (() -> FileHeader)?, env: Env }): Node
	local payload = props.payload
	local current = props.current
	local function live(): FileHeader
		if current ~= nil then
			return current()
		end
		return payload
	end
	local env = props.env
	local dispatch = env.dispatch
	local function compact(): boolean
		return env.compact()
	end
	local hovered = ui.use_state(false)
	local focused = ui.use_state(false)
	local pinned = ui.use_state(false)
	local function focus_on()
		focused:set(true)
	end
	local function focus_off()
		focused:set(false)
	end

	local function format_button(): Node
		return IconAction {
			id = if env.preview then nil else `format-file-{payload.file}`,
			label = "Ver con formato",
			tooltip = "Ver con formato",
			size = 20,
			icon = icon.view("file-md", 13),
			on_focus = focus_on,
			on_blur = focus_off,
			on_click = function()
				dispatch("open_markdown_formatted", payload.path)
			end,
		}
	end
	local function comment_button(): Node
		return IconAction {
			label = "Comentar archivo",
			disabled = env.comment_disabled,
			tooltip = "Comentar archivo",
			size = 20,
			icon = icon.view("chat-circle", 13),
			on_focus = focus_on,
			on_blur = focus_off,
			on_click = function()
				env.comment_file(payload.path)
			end,
		}
	end
	local function compact_controls(): Node
		local reveal = ui.computed(function(): boolean
			return hovered:get() or focused:get() or pinned:get()
		end)
		local function actions_opacity(): number
			return if reveal:get() then 1 else 0
		end
		local function actions_slide(): number
			return if reveal:get() then 0 else 4
		end
		local actions_ref = ui.ref()
		local actions_animation: any = nil
		local shown = reveal:get()
		local function stop_actions()
			if actions_animation ~= nil then
				anime.utils.cleanInlineStyles(actions_animation)
				actions_animation:cancel()
				actions_animation = nil
			end
		end
		ui.effect(function()
			local reduced = ui.prefers.reduced_motion:get()
			local on = reveal:get()
			if reduced then
				stop_actions()
				shown = on
				return
			end
			if on == shown then
				return
			end
			local before = shown
			shown = on
			local el = actions_ref:get()
			if el == nil then
				return
			end
			stop_actions()
			local duration = fast_ms()
			local ease = standard_ease()
			local clip: any
			clip = anime.animate(el, {
				opacity = {
					from = if before then 1 else 0,
					to = if on then 1 else 0,
					duration = duration,
					ease = ease,
				},
				x = {
					from = if before then 0 else 4,
					to = if on then 0 else 4,
					duration = duration,
					ease = ease,
				},
				onComplete = function()
					if actions_animation == clip then
						anime.utils.cleanInlineStyles(clip)
						actions_animation = nil
					end
				end,
			})
			actions_animation = clip
		end)
		ui.on_cleanup(function()
			if actions_animation ~= nil then
				actions_animation:cancel()
				actions_animation = nil
			end
		end)
		return ui.row {
			shrink = 0,
			relative = true,
			items = "center",
			justify = "end",
			w = function(): number
				return if live().markdown == true then COMPACT_MARKDOWN_W else COMPACT_W
			end,
			ui.row {
				ref = actions_ref,
				absolute = true,
				right = ui.raw(24, "clear of the dots-three affordance"),
				top = 0,
				bottom = 0,
				items = "center",
				gap = "$space.3",
				opacity = actions_opacity,
				x = actions_slide,
				compact_collapse_button(payload, live, dispatch, focus_on, focus_off),
				ui.show(function(): boolean
					return live().markdown == true
				end, function(): Node
					return format_button()
				end),
				comment_button(),
				seen_button(payload, live, dispatch, env.comment_disabled, focus_on, focus_off),
			},
			Button {
				w = 20,
				h = 20,
				p = 0,
				items = "center",
				justify = "center",
				shrink = 0,
				bg = "transparent",
				color = "$text.tertiary",
				hover = { bg = "$hover", color = "$text.primary" },
				active = { bg = "$pressed", color = "$text.primary" },
				focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
				cursor = "pointer",
				selectable = false,
				label = "Acciones del archivo",
				tooltip = "Acciones del archivo",
				on_focus = focus_on,
				on_blur = focus_off,
				on_click = function()
					pinned:set(not pinned:peek())
				end,
				icon.view("dots-three", 16),
			},
		}
	end

	-- In the header rather than the body: a moving body is drawn as a still
	-- copy, and a button there would vanish while it slides.
	local function held_controls(): Node
		local look: { [any]: any } = {
			h = 22,
			px = "$space.4",
			py = 0,
			shrink = 0,
			items = "center",
			border = 1,
			border_color = "$border.strong",
			color = "$text.secondary",
			bg = "transparent",
			ui.text { "Mostrar", text_size = "$font.size.sm" },
		}
		local button: Node
		if env.preview then
			look.rounded = "$radius.full"
			button = ui.row(look)
		else
			look.id = `show-large-{payload.file}`
			look.label = "Mostrar el diff"
			look.hover = { bg = "$hover" }
			look.active = { bg = "$pressed" }
			look.focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" }
			look.cursor = "pointer"
			look.on_focus = focus_on
			look.on_blur = focus_off
			look.on_click = function()
				dispatch("show_large_file", payload.file)
			end
			button = Button(look)
		end
		return ui.row {
			shrink = 0,
			items = "center",
			gap = "$space.4",
			ui.show(function(): boolean
				return not compact()
			end, function(): Node
				return ui.text {
					id = if env.preview then nil else `held-large-{payload.file}`,
					"No se muestra por su tamaño",
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				}
			end),
			button,
		}
	end

	local title = if payload.old_path and payload.old_path ~= payload.path
		then `{payload.old_path} → {payload.path}`
		else payload.path
	local row_props: { [any]: any } = {
		w_full = true,
		min_h = "$reviu.size.bar",
		pl = "$reviu.size.contentInset",
		pr = "$space.5",
		py = "$space.3",
		items = "center",
		gap = "$space.3",
		bg = "$reviu.window",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$reviu.line",
		ref = env.ref,
		on_visible = env.on_visible,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
	}
	table.insert(row_props, ui.show(function(): boolean
		return compact()
	end, function(): Node
		return static_file_icon(payload)
	end, function(): Node
		return file_collapse_button(payload, live, dispatch)
	end))
	-- Give the metadata only the space remaining after both action groups.
	local metadata: { [any]: any } = {
		grow = 1,
		basis = 0,
		min_w = 0,
		overflow = "hidden",
		items = "center",
		gap = "$space.4",
		-- The whole path is the fold target: a reader reaches for the name,
		-- not the small icon, and the underline says it is clickable.
		Button {
			shrink = 1,
			min_w = 0,
			p = 0,
			gap = 0,
			items = "center",
			bg = "transparent",
			rounded = 0,
			cursor = "pointer",
			selectable = false,
			hover = { underline = true },
			focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" },
			-- Announced as a disclosure named by the path; the icon button
			-- beside it keeps the "Colapsar archivo" name.
			label = title,
			expanded = function(): boolean
				return not live().collapsed
			end,
			on_click = function()
				dispatch("toggle_collapsed", payload.file)
			end,
			path_nodes(payload),
		},
		counts(payload),
	}
	table.insert(metadata, ui.show(function(): boolean
		return live().seen_label ~= nil
	end, function(): Node
		return ui.text {
			id = if env.preview then nil else `seen-label-{payload.file}`,
			function(): string
				return live().seen_label or ""
			end,
			literal = true,
			shrink = 0,
			font = "$font.sans",
			text_size = "$font.size.sm",
			color = "$text.secondary",
		}
	end))
	table.insert(metadata, ui.show(function(): boolean
		return live().seen_toggle ~= nil
	end, function(): Node
		local function toggle_label(): string
			return live().seen_toggle or ""
		end
		local look: { [any]: any } = {
			id = if env.preview then nil else `seen-toggle-{payload.file}`,
			h = 20,
			px = "$space.3",
			py = 0,
			shrink = 0,
			items = "center",
			border = 1,
			border_color = "$border.strong",
			color = "$text.secondary",
			bg = "transparent",
			rounded = "$radius.full",
			label = toggle_label,
			tooltip = Tooltip.view(toggle_label),
			ui.text { toggle_label, text_size = "$font.size.sm" },
		}
		if env.preview then
			return ui.row(look)
		end
		look.hover = { bg = "$hover" }
		look.active = { bg = "$pressed" }
		look.focus = { outline = 2, outline_offset = 0, outline_color = "$focus.ring" }
		look.cursor = "pointer"
		look.on_focus = focus_on
		look.on_blur = focus_off
		look.on_click = function()
			dispatch("toggle_seen_view", payload.file)
		end
		return Button(look)
	end))
	table.insert(row_props, ui.row(metadata))
	table.insert(row_props, ui.show(function(): boolean
		return live().held == true
	end, held_controls))
	table.insert(row_props, ui.show(function(): boolean
		return compact()
	end, function(): Node
		return compact_controls()
	end, function(): Node
		return ui.row {
			shrink = 0,
			items = "center",
			gap = "$space.3",
			ui.show(function(): boolean
				return live().markdown == true
			end, function(): Node
				return format_button()
			end),
			comment_button(),
			seen_button(payload, live, dispatch, env.comment_disabled),
		}
	end))
	return ui.row(row_props)
end)

local function view(payload: FileHeader, env: Env, current: (() -> FileHeader)?): Node
	return Header { payload = payload, current = current, env = env }
end

return {
	view = view,
}
