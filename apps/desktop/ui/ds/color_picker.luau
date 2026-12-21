--!strict
-- Colour field: a swatch and its hex value in one box. The swatch opens the
-- saturation/value area with hue and alpha sliders. Local colour previews at once; the drag coalesces dispatches to
-- at most one per frame and always sends the last value.

require("./theme")
local Color = require("./color")
local Button = require("./button")

export type Props = {
	id: string,
	label: string,
	value: () -> string,
	on_change: (string) -> (),
	hex_w: number?,
}

local SWATCH = 18
local THUMB = 12
local TRACK = 10
local SV_H = 144
local PICKER_W = 232

-- The thumbs sit on arbitrary colours, so they keep a white ring in every theme.
local RING_LIGHT = Color.white(1)
local RING_DARK = Color.black(1)

local function clamped_read(read: () -> string): string
	local ok, value = pcall(read)
	if ok and type(value) == "string" and Color.parse(value) ~= nil then
		return value
	end
	return Color.white(1)
end

return ui.component(function(props: Props): Node
	local initial = clamped_read(props.value)
	local initial_color = Color.parse(initial) :: Color.Rgba
	local initial_hue = Color.rgb_to_hsv(initial_color.r, initial_color.g, initial_color.b, 0)
	local local_hex = ui.use_state(initial)
	local hue_state = ui.use_state(initial_hue)
	local invalid = ui.use_state(false)
	local focused = ui.use_state("")
	local open = ui.use_state(false)
	local alive = true
	ui.on_cleanup(function()
		alive = false
	end)

	local sv_ref = ui.ref()
	local hue_ref = ui.ref()
	local alpha_ref = ui.ref()

	local sv_active = false
	local hue_active = false
	local alpha_active = false
	local pending_hex: string? = nil
	local timer_stop: (() -> ())? = nil

	local function cancel_timer()
		if timer_stop ~= nil then
			local stop = timer_stop
			timer_stop = nil
			stop()
		end
	end

	local function flush_pending()
		local value = pending_hex
		pending_hex = nil
		cancel_timer()
		if value ~= nil and alive then
			props.on_change(value)
		end
	end

	local function schedule_emit(hex: string)
		pending_hex = hex
		if timer_stop ~= nil then
			return
		end
		timer_stop = ui.after(0, function()
			timer_stop = nil
			flush_pending()
		end)
	end

	local function emit_now(hex: string)
		pending_hex = nil
		cancel_timer()
		if alive then
			props.on_change(hex)
		end
	end

	local function set_preview(next_hex: string, immediate: boolean)
		local current = local_hex:peek()
		if Color.same(next_hex, current) then
			return
		end
		local_hex:set(next_hex)
		if immediate then
			emit_now(next_hex)
		else
			schedule_emit(next_hex)
		end
	end

	-- Losing the window cancels a press without a release, and so does closing.
	ui.effect(function()
		if not ui.window.active:get() or not open:get() then
			sv_active = false
			hue_active = false
			alpha_active = false
		end
	end)

	ui.effect(function()
		local incoming = props.value()
		local current = local_hex:peek()
		if Color.same(incoming, current) then
			return
		end
		local parsed = Color.parse(incoming)
		if parsed == nil then
			return
		end
		local previous_hue = hue_state:peek()
		local hue, saturation, value = Color.rgb_to_hsv(parsed.r, parsed.g, parsed.b, previous_hue)
		if saturation > 0 and value > 0 then
			hue_state:set(hue)
		end
		local_hex:set(incoming)
	end)

	local function hsv_tracked(): (number, number, number)
		local c = Color.parse(local_hex:get()) or { r = 1, g = 1, b = 1, a = 1 }
		local hue, saturation, value = Color.rgb_to_hsv(c.r, c.g, c.b, hue_state:get())
		return hue, saturation, value
	end

	local function parsed_peek(): Color.Rgba
		return Color.parse(local_hex:peek()) or { r = 1, g = 1, b = 1, a = 1 }
	end

	local function apply_hue(value: number, immediate: boolean)
		local hue = math.clamp(value, 0, 360)
		hue_state:set(hue)
		local c = parsed_peek()
		local _, saturation, level = Color.rgb_to_hsv(c.r, c.g, c.b, hue)
		set_preview(Color.from_hsv(hue, saturation, level, c.a), immediate)
	end

	local function apply_alpha(value: number, immediate: boolean)
		local c = parsed_peek()
		local hue, saturation, level = Color.rgb_to_hsv(c.r, c.g, c.b, hue_state:peek())
		set_preview(Color.from_hsv(hue, saturation, level, math.clamp(value, 0, 1)), immediate)
	end

	local function apply_sv(saturation: number, level: number, immediate: boolean)
		local c = parsed_peek()
		local hue = hue_state:peek()
		set_preview(
			Color.from_hsv(hue, math.clamp(saturation, 0, 1), math.clamp(level, 0, 1), c.a),
			immediate
		)
	end

	local function from_sv_point(x: number, y: number)
		local width = math.max(sv_ref.width or PICKER_W - 22, 1)
		local height = math.max(sv_ref.height or SV_H, 1)
		apply_sv(math.clamp(x / width, 0, 1), math.clamp(1 - y / height, 0, 1), false)
	end

	local function from_hue_point(x: number)
		local width = math.max(hue_ref.width or PICKER_W - 22, 1)
		apply_hue(math.clamp(x / width, 0, 1) * 360, false)
	end

	local function from_alpha_point(x: number)
		local width = math.max(alpha_ref.width or PICKER_W - 22, 1)
		apply_alpha(math.clamp(x / width, 0, 1), false)
	end

	local function hex_props(id: string): InputProps
		return {
			id = id,
			label = "Color hexadecimal",
			value = function(): string
				return local_hex:get()
			end,
			on_change = function(text: string)
				local normalized = Color.normalize(text)
				local parsed = if normalized ~= nil then Color.parse(normalized) else nil
				if parsed == nil then
					invalid:set(true)
					return
				end
				invalid:set(false)
				local hue, saturation, level = Color.rgb_to_hsv(parsed.r, parsed.g, parsed.b, hue_state:peek())
				if saturation > 0 and level > 0 then
					hue_state:set(hue)
				end
				local next_hex = Color.normalize(text) :: string
				local current = local_hex:peek()
				if not Color.same(next_hex, current) then
					local_hex:set(next_hex)
					emit_now(next_hex)
				end
			end,
			on_focus = function()
				focused:set(id)
			end,
			on_blur = function()
				if focused:peek() == id then
					focused:set("")
				end
				invalid:set(false)
			end,
			py = 0,
			bg = "transparent",
			border = 0,
			color = "$text.primary",
			font = "$font.mono",
			text_size = "$font.size.sm",
			placeholder = "#rrggbb",
			placeholder_color = "$text.tertiary",
			error = function(): string?
				if invalid:get() then
					return "Color no válido"
				end
				return nil
			end,
			focus = { outline = 0 },
		}
	end
	local function box_border(id: string): () -> string
		return function(): string
			if focused:get() ~= id then
				return "$border"
			end
			return if invalid:get() then "$danger" else "$accent"
		end
	end

	local swatch = Button {
		id = props.id .. "-swatch",
		label = props.label,
		tooltip = "Elegir color",
		description = function(): string
			return `Color: {local_hex:get()}`
		end,
		w = SWATCH,
		h = SWATCH,
		p = 0,
		gap = 0,
		shrink = 0,
		rounded = "$radius.sm",
		border = 1,
		border_color = function(): string
			return if open:get() then "$text.tertiary" else "$border.strong"
		end,
		bg = function(): string
			return local_hex:get()
		end,
		cursor = "pointer",
		expanded = function(): boolean
			return open:get()
		end,
		hover = { border_color = "$text.tertiary" },
		active = { opacity = 0.85 },
		focus = { outline = 2, outline_offset = 1, outline_color = "$focus.ring" },
		on_click = function()
			open:set(not open:peek())
		end,
	}

	local function slider_track(
		id: string,
		ref: Ref,
		track_bg: any,
		thumb_bg: any,
		thumb_x: () -> number
	): Node
		local track_style: { [any]: any } = {
			absolute = true,
			left = 0,
			right = 0,
			top = (20 - TRACK) / 2,
			h = TRACK,
			rounded = "$radius.full",
			overflow = "hidden",
			pointer_events = "none",
		}
		if type(track_bg) == "table" then
			track_style.gradient = track_bg
		else
			track_style.bg = track_bg
		end
		return ui.row {
			ref = ref,
			relative = true,
			w_full = true,
			h = 20,
			items = "center",
			ui.div(track_style),
			ui.div {
				absolute = true,
				left = 0,
				top = 4,
				w = THUMB,
				h = THUMB,
				rounded = "$radius.full",
				bg = thumb_bg,
				border = 1,
				border_color = RING_LIGHT,
				outline = 1,
				outline_color = RING_DARK,
				outline_offset = 0,
				x = thumb_x,
				pointer_events = "none",
				aria_hidden = true,
			},
		}
	end

	local function build_picker(): Node
		local hex_field = hex_props(props.id .. "-picker-hex")
		hex_field.w = 120
		local hex_input = ui.input(hex_field)
		local sv = ui.div {
			id = props.id .. "-sv",
			ref = sv_ref,
			w_full = true,
			h = SV_H,
			relative = true,
			rounded = "$radius.md",
			overflow = "hidden",
			cursor = "crosshair",
			role = "slider",
			label = "Saturación y valor",
			value = function(): number
				local _, saturation, _ = hsv_tracked()
				return saturation * 100
			end,
			min = 0,
			max = 100,
			step = 1,
			value_text = function(): string
				local _, saturation, value = hsv_tracked()
				return `Saturación {math.floor(saturation * 100 + 0.5)}%, valor {math.floor(value * 100 + 0.5)}%`
			end,
			on_change = function(percent: number)
				local _, _, value = Color.rgb_to_hsv(
					parsed_peek().r,
					parsed_peek().g,
					parsed_peek().b,
					hue_state:peek()
				)
				apply_sv(percent / 100, value, true)
			end,
			focusable = true,
			focus = { outline = 2, outline_offset = 1, outline_color = "$focus.ring" },
			on_press = function(e: PointerEvent)
				sv_active = true
				from_sv_point(e.local_x, e.local_y)
			end,
			on_pointer_move = function(e: PointerEvent)
				if sv_active then
					from_sv_point(e.local_x, e.local_y)
				end
			end,
			on_release = function()
				if sv_active then
					sv_active = false
					flush_pending()
				end
			end,
			on_key = function(e: KeyEvent): boolean
				local step = if e.shift then 0.1 else 0.01
				local c = parsed_peek()
				local _, saturation, value = Color.rgb_to_hsv(c.r, c.g, c.b, hue_state:peek())
				if e.key == "ArrowLeft" then
					apply_sv(saturation - step, value, true)
				elseif e.key == "ArrowRight" then
					apply_sv(saturation + step, value, true)
				elseif e.key == "ArrowUp" then
					apply_sv(saturation, value + step, true)
				elseif e.key == "ArrowDown" then
					apply_sv(saturation, value - step, true)
				elseif e.key == "PageUp" then
					apply_sv(saturation, value + 0.1, true)
				elseif e.key == "PageDown" then
					apply_sv(saturation, value - 0.1, true)
				else
					return false
				end
				return true
			end,
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				pointer_events = "none",
				bg = function(): string
					return Color.hue_color(hue_state:get())
				end,
			},
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				pointer_events = "none",
				gradient = { angle = 90, stops = { Color.white(1), Color.white(0) } },
			},
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				pointer_events = "none",
				gradient = { angle = 180, stops = { Color.black(0), Color.black(1) } },
			},
			ui.div {
				absolute = true,
				left = 0,
				top = 0,
				w = THUMB,
				h = THUMB,
				rounded = "$radius.full",
				bg = function(): string
					return local_hex:get()
				end,
				border = 1,
				border_color = RING_LIGHT,
				outline = 1,
				outline_color = RING_DARK,
				outline_offset = 0,
				pointer_events = "none",
				aria_hidden = true,
				x = function(): number
					local width = math.max(sv_ref.width or PICKER_W - 22, 1)
					local _, saturation = hsv_tracked()
					return saturation * width - THUMB / 2
				end,
				y = function(): number
					local height = math.max(sv_ref.height or SV_H, 1)
					local _, _, value = hsv_tracked()
					return (1 - value) * height - THUMB / 2
				end,
			},
		}

		local hue_slider = ui.div {
			id = props.id .. "-hue",
			role = "slider",
			label = "Tono",
			relative = true,
			w_full = true,
			h = 20,
			value = function(): number
				return hue_state:get()
			end,
			min = 0,
			max = 360,
			step = 1,
			keyboard = true,
			focusable = true,
			cursor = "pointer",
			rounded = "$radius.md",
			value_text = function(): string
				return `Tono {math.floor(hue_state:get() + 0.5)}°`
			end,
			on_change = function(value: number)
				apply_hue(value, true)
			end,
			focus = { outline = 2, outline_offset = 1, outline_color = "$focus.ring" },
			on_press = function(e: PointerEvent)
				hue_active = true
				from_hue_point(e.local_x)
			end,
			on_pointer_move = function(e: PointerEvent)
				if hue_active then
					from_hue_point(e.local_x)
				end
			end,
			on_release = function()
				if hue_active then
					hue_active = false
					flush_pending()
				end
			end,
			slider_track(props.id .. "-hue-track", hue_ref, {
				angle = 90,
				stops = {
					Color.hue_color(0),
					Color.hue_color(60),
					Color.hue_color(120),
					Color.hue_color(180),
					Color.hue_color(240),
					Color.hue_color(300),
					Color.hue_color(360),
				},
			}, function()
				return Color.hue_color(hue_state:get())
			end, function(): number
				local width = math.max(hue_ref.width or PICKER_W - 22, 1)
				return math.clamp(hue_state:get() / 360, 0, 1) * math.max(width - THUMB, 0)
			end),
		}

		local alpha_track = ui.row {
			ref = alpha_ref,
			relative = true,
			w_full = true,
			h = 20,
			items = "center",
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = (20 - TRACK) / 2,
				h = TRACK,
				rounded = "$radius.full",
				bg = "$surface.sunken",
				overflow = "hidden",
				pointer_events = "none",
				ui.div {
					w_full = true,
					h_full = true,
					bg = function(): string
						local hue, saturation, value = hsv_tracked()
						return Color.from_hsv(hue, saturation, value, 1)
					end,
					mask_gradient = { angle = 90, stops = { Color.black(0), Color.black(1) } },
				},
			},
			ui.div {
				absolute = true,
				left = 0,
				top = 4,
				w = THUMB,
				h = THUMB,
				rounded = "$radius.full",
				bg = "$surface.raised",
				border = 1,
				border_color = RING_LIGHT,
				outline = 1,
				outline_color = RING_DARK,
				outline_offset = 0,
				pointer_events = "none",
				aria_hidden = true,
				x = function(): number
					local width = math.max(alpha_ref.width or PICKER_W - 22, 1)
					local c = Color.parse(local_hex:get())
					local alpha = if c then c.a else 1
					return math.clamp(alpha, 0, 1) * math.max(width - THUMB, 0)
				end,
			},
		}
		local alpha_slider = ui.div {
			id = props.id .. "-alpha",
			role = "slider",
			label = "Alfa",
			relative = true,
			w_full = true,
			h = 20,
			value = function(): number
				local c = Color.parse(local_hex:get())
				return (if c then c.a else 1) * 100
			end,
			min = 0,
			max = 100,
			step = 1,
			keyboard = true,
			focusable = true,
			cursor = "pointer",
			rounded = "$radius.md",
			value_text = function(): string
				local c = Color.parse(local_hex:get())
				local alpha = if c then c.a else 1
				return `Alfa {math.floor(alpha * 100 + 0.5)}%`
			end,
			on_change = function(value: number)
				apply_alpha(value / 100, true)
			end,
			focus = { outline = 2, outline_offset = 1, outline_color = "$focus.ring" },
			on_press = function(e: PointerEvent)
				alpha_active = true
				from_alpha_point(e.local_x)
			end,
			on_pointer_move = function(e: PointerEvent)
				if alpha_active then
					from_alpha_point(e.local_x)
				end
			end,
			on_release = function()
				if alpha_active then
					alpha_active = false
					flush_pending()
				end
			end,
			alpha_track,
		}

		return ui.column {
			id = props.id .. "-picker",
			w = PICKER_W,
			p = "$reviu.space.compact",
			gap = "$space.3",
			items = "stretch",
			bg = "$surface.overlay",
			border = 1,
			border_color = "$border.strong",
			rounded = "$radius.xl",
			shadow = "$shadow.md",
			sv,
			hue_slider,
			alpha_slider,
			ui.row {
				w_full = true,
				h = 26,
				px = "$space.3",
				items = "center",
				justify = "between",
				rounded = "$radius.md",
				border = 1,
				border_color = box_border(props.id .. "-picker-hex"),
				bg = "$surface.sunken",
				hex_input,
				ui.text {
					function(): string
						local c = Color.parse(local_hex:get())
						return `{math.floor((if c then c.a else 1) * 100 + 0.5)} %`
					end,
					shrink = 0,
					tabular = true,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				},
			},
		}
	end

	local popover = ui.popover {
		open = open,
		anchor = swatch,
		label = `Elegir {props.label}`,
		placement = { side = "bottom", align = "end", offset = 6 },
		w = PICKER_W,
		p = 0,
		gap = 0,
		bg = "transparent",
		border = 0,
		rounded = "$radius.lg",
		build = build_picker,
	}

	local field = hex_props(props.id .. "-hex")
	field.w = props.hex_w or 84
	return ui.row {
		h = 28,
		shrink = 0,
		pl = "$space.2",
		gap = "$space.3",
		items = "center",
		rounded = "$radius.md",
		border = 1,
		border_color = box_border(props.id .. "-hex"),
		bg = "$surface.sunken",
		popover,
		ui.input(field),
	}
end)
