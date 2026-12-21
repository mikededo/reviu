--!strict
-- Dates and terms in order: a horizontal line, or a vertical one when the
-- slots would crowd or there are more than five events.

local Common = require("./common")

type Event = {
	start: string,
	["end"]: string?,
	label: string,
	note: string?,
	tone: string?,
}
type Visual = { type: string, events: { Event } }
type Props = { visual: Visual, width: () -> number }

type Box = {
	text: string,
	kind: string,
	event: number,
	part: string?,
	x: number,
	y: number,
	w: number,
	h: number,
	align: string,
	color: string,
}

type SlotBox = {
	text: string,
	event: number?,
	part: string?,
	x: number,
	y: number,
	w: number,
	h: number,
	align: string,
	color: string,
}
type Slot = { x: number, w: number, dates: { SlotBox }, label: SlotBox, note: SlotBox? }
type Row = {
	event: Event,
	event_index: number,
	date_text: string,
	date_h: number,
	label_h: number,
	note_h: number,
	has_note: boolean,
	row_h: number,
}
type HorizontalMark = { range: boolean, x: number, w: number, ring_x: number }
type VerticalMark = { range: boolean, bar_y: number, bar_h: number, ring_y: number }
type Dimensions = { W: number, H: number, texts: { Box }, line_y: number, marker_x: number }
type Horizontal = Dimensions & { mode: "horizontal", marks: { HorizontalMark } }
type Vertical = Dimensions & { mode: "vertical", marks: { VerticalMark } }
type Geo = Horizontal | Vertical

local SLOT_GAP = 16
local DATES_AIR = 8
local TRACK_H = 16
local DATE_GAP = 8
local AFTER_TRACK = 8
local RING_R = 5
local NOTE_GAP = 3
local ROW_PAD_Y = 8
local ROW_GAP = 12
local MARKER_W = 20
local MAX_SLOTS = 5

local function ref_height(ref: Ref?, fallback: number): number
	if ref == nil then
		return fallback
	end
	local h = ref.height
	if h ~= nil and h > 0 then
		return h :: number
	end
	return fallback
end

local function has_end(event: Event): boolean
	return event["end"] ~= nil and event["end"] ~= ""
end

-- The width at which every slot holds its dates and words unbroken.
local function min_width(visual: Visual): number
	local m = Common.metrics()
	local slot = 0
	for _, event in visual.events do
		local function date_width(text: string): number
			return math.ceil(Common.measure(text, m.size12, m.mono, m.weight_light, m.line12).w)
		end
		local dates = date_width(event.start)
		if has_end(event) then
			dates = math.max(dates, date_width(event["end"] :: string)) * 2 + DATES_AIR
		end
		slot = math.max(slot, dates, Common.word_width(event.label, m.size13, m.sans, m.weight_medium))
	end
	local n = #visual.events
	return n * slot + math.max(0, n - 1) * SLOT_GAP + Common.INSET_W
end

local function horizontal(
	events: { Event },
	W: number,
	m: Common.Metrics,
	date_refs: { Ref },
	end_refs: { [number]: Ref },
	label_refs: { Ref },
	note_refs: { Ref }
): Horizontal
	local n = #events
	local slotW = math.max(1, (W - SLOT_GAP * math.max(0, n - 1)) / n)
	local half = math.max(1, (slotW - DATES_AIR) / 2)
	local slots: { Slot } = {}
	local date_area = 0
	for i, event in events do
		local x = (i - 1) * (slotW + SLOT_GAP)
		local dates: { SlotBox } = {}
		if event["end"] ~= nil and event["end"] ~= "" then
			local start_box: SlotBox = {
				text = event.start,
				part = "start",
				x = x,
				y = 0,
				w = half,
				h = ref_height(date_refs[i], m.line12),
				align = "start",
				color = "$text.primary",
			}
			local end_box: SlotBox = {
				text = event["end"] :: string,
				part = "end",
				x = x + slotW - half,
				y = 0,
				w = half,
				h = ref_height(end_refs[i], m.line12),
				align = "end",
				color = "$text.primary",
			}
			table.insert(dates, start_box)
			table.insert(dates, end_box)
			date_area = math.max(date_area, start_box.h, end_box.h)
		else
			local h = ref_height(date_refs[i], m.line12)
			table.insert(dates, {
				text = event.start,
				part = "start",
				x = x,
				y = 0,
				w = slotW,
				h = h,
				align = "start",
				color = "$text.primary",
			})
			date_area = math.max(date_area, h)
		end
		local label_h = ref_height(label_refs[i], m.line13)
		local tone = Common.tone_ink(event.tone)
		local has_note = event.note ~= nil and event.note ~= ""
		local note_h = if has_note then ref_height(note_refs[i], m.line12) else 0
		table.insert(slots, {
			x = x,
			w = slotW,
			dates = dates,
			label = {
				text = event.label,
				event = i,
				x = x,
				y = 0,
				w = slotW,
				h = label_h,
				align = "start",
				color = if not has_note and tone ~= nil then tone else "$text.primary",
			},
			note = if has_note
				then {
					text = event.note :: string,
					event = i,
					x = x,
					y = 0,
					w = slotW,
					h = note_h,
					align = "start",
					color = tone or "$text.tertiary",
				}
				else nil,
		})
	end
	local line_y = date_area + DATE_GAP + TRACK_H / 2
	local label_top = date_area + DATE_GAP + TRACK_H + AFTER_TRACK
	local texts: { Box } = {}
	local marks: { HorizontalMark } = {}
	local H = 0
	for index, slot in slots do
		local event = events[index]
		for _, date_box in slot.dates do
			table.insert(texts, {
				text = date_box.text,
				kind = "date",
				event = index,
				part = date_box.part,
				x = date_box.x,
				y = 0,
				w = date_box.w,
				h = date_box.h,
				align = date_box.align,
				color = date_box.color,
			})
		end
		local label = slot.label
		table.insert(texts, {
			text = label.text,
			kind = "label",
			event = index,
			x = label.x,
			y = label_top,
			w = label.w,
			h = label.h,
			align = label.align,
			color = label.color,
		})
		local bottom = label_top + label.h
		if slot.note ~= nil then
			local note = slot.note
			table.insert(texts, {
				text = note.text,
				kind = "note",
				event = index,
				x = note.x,
				y = label_top + label.h + NOTE_GAP,
				w = note.w,
				h = note.h,
				align = note.align,
				color = note.color,
			})
			bottom = label_top + label.h + NOTE_GAP + note.h
		end
		H = math.max(H, bottom)
		local range = event["end"] ~= nil and event["end"] ~= ""
		table.insert(marks, {
			range = range,
			x = slot.x,
			w = slot.w,
			ring_x = slot.x + RING_R + 1,
		})
	end
	return {
		mode = "horizontal",
		W = W,
		H = H,
		texts = texts,
		line_y = line_y,
		marks = marks,
		marker_x = 0,
	}
end

local function vertical(
	events: { Event },
	W: number,
	m: Common.Metrics,
	date_refs: { Ref },
	label_refs: { Ref },
	note_refs: { Ref }
): Vertical
	local n = #events
	local date_w = math.min(132, math.max(56, W * 0.28))
	date_w = math.min(date_w, math.max(32, W * 0.45))
	local gap = 12
	local text_w = math.max(1, W - date_w - MARKER_W - 2 * gap)
	local text_x = date_w + gap + MARKER_W + gap
	local marker_x = date_w + gap + MARKER_W / 2
	local rows: { Row } = {}
	for i, event in events do
		local range = event["end"] ~= nil and event["end"] ~= ""
		local date_text = if range then event.start .. "\n" .. (event["end"] :: string) else event.start
		local date_h = ref_height(date_refs[i], m.line12 * (if range then 2 else 1))
		local label_h = ref_height(label_refs[i], m.line13)
		local has_note = event.note ~= nil and event.note ~= ""
		local note_h = if has_note then ref_height(note_refs[i], m.line12) else 0
		local content_h = math.max(date_h, label_h + (if has_note then NOTE_GAP + note_h else 0))
		local row_h = math.max(18, content_h) + 2 * ROW_PAD_Y
		table.insert(rows, {
			event = event,
			event_index = i,
			date_text = date_text,
			date_h = date_h,
			label_h = label_h,
			note_h = note_h,
			has_note = has_note,
			row_h = row_h,
		})
	end
	local texts: { Box } = {}
	local marks: { VerticalMark } = {}
	local y = 0
	for index, row in rows do
		local event = row.event
		local tone = Common.tone_ink(event.tone)
		table.insert(texts, {
			text = row.date_text,
			kind = "date",
			event = row.event_index,
			part = "start",
			x = 0,
			y = y + ROW_PAD_Y,
			w = date_w,
			h = row.date_h,
			align = "right",
			color = "$text.secondary",
		})
		table.insert(texts, {
			text = event.label,
			kind = "label",
			event = row.event_index,
			x = text_x,
			y = y + ROW_PAD_Y,
			w = text_w,
			h = row.label_h,
			align = "start",
			color = if not row.has_note and tone ~= nil then tone else "$text.primary",
		})
		if row.has_note then
			table.insert(texts, {
				text = event.note :: string,
				kind = "note",
				event = row.event_index,
				x = text_x,
				y = y + ROW_PAD_Y + row.label_h + NOTE_GAP,
				w = text_w,
				h = row.note_h,
				align = "start",
				color = tone or "$text.tertiary",
			})
		end
		local range = event["end"] ~= nil and event["end"] ~= ""
		table.insert(marks, {
			range = range,
			bar_y = y + 2,
			bar_h = math.max(8, row.row_h - 4),
			ring_y = y + ROW_PAD_Y + m.line13 / 2,
		})
		y += row.row_h + if index < n then ROW_GAP else 0
	end
	return {
		mode = "vertical",
		W = W,
		H = math.max(1, y),
		texts = texts,
		line_y = 0,
		marks = marks,
		marker_x = marker_x,
	}
end

local Timeline = ui.component(function(props: Props): Node
	local events = props.visual.events
	local date_refs: { Ref } = {}
	local end_refs: { [number]: Ref } = {}
	local label_refs: { Ref } = {}
	local note_refs: { Ref } = {}
	for i, event in events do
		date_refs[i] = ui.ref()
		label_refs[i] = ui.ref()
		note_refs[i] = ui.ref()
		if event["end"] ~= nil and event["end"] ~= "" then
			end_refs[i] = ui.ref()
		end
	end

	local geo = ui.computed(function(): Geo
		local parent_w = props.width()
		local W = math.max(1, parent_w - Common.INSET_W)
		local m = Common.metrics()
		if #events > MAX_SLOTS or parent_w < min_width(props.visual) then
			return vertical(events, W, m, date_refs, label_refs, note_refs)
		end
		return horizontal(events, W, m, date_refs, end_refs, label_refs, note_refs)
	end)

	local function ref_for(box: Box): Ref?
		if box.kind == "date" then
			if box.part == "end" then
				return end_refs[box.event]
			end
			return date_refs[box.event]
		elseif box.kind == "label" then
			return label_refs[box.event]
		end
		return note_refs[box.event]
	end

	local function box_node(box: Box, get_box: () -> Box): Node
		local mono = box.kind == "date"
		local size_token = if box.kind == "label" then "$font.size.md" else "$reviu.font.size.12"
		local line_height = if box.kind == "label" then "$font.line.md" else Common.LINE_12
		local weight = if box.kind == "label"
			then "$font.weight.medium"
			elseif box.kind == "date" then "$font.weight.light" else "$font.weight.regular"
		local text_props: { [any]: any } = {
			box.text,
			ref = ref_for(box),
			literal = true,
			absolute = true,
			left = function(): number
				return get_box().x
			end,
			top = function(): number
				return get_box().y
			end,
			w = function(): number
				return get_box().w
			end,
			wrap = true,
			align = box.align,
			font = if mono then "$font.mono" else "$font.sans",
			text_size = size_token,
			weight = weight,
			line_height = line_height,
			color = box.color,
		}
		return ui.text(text_props)
	end

	local function render_branch(expected_mode: string): Node
		local cards: { Node } = {}
		for index, box in geo:get().texts do
			local box_index = index
			table.insert(cards, box_node(box, function(): Box
				return geo:get().texts[box_index]
			end))
		end
		return ui.div {
			w_full = true,
			relative = true,
			h = function(): number
				return geo:get().H
			end,
			ui.canvas {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				pointer_events = "none",
				draw = function(c: Canvas, _w: number, _h: number)
					local g = geo:get()
					if g.mode ~= expected_mode then
						return
					end
					if g.mode == "horizontal" then
						c:line(0, g.line_y, g.W, g.line_y, "$border.strong", 1)
						for _, mark in g.marks do
							if mark.range then
								c:rect(mark.x, g.line_y - 7, mark.w, 14, "$text.primary", 3)
							else
								c:circle(mark.ring_x, g.line_y, RING_R, "$surface.sunken")
								c:stroke(
									ui.path():ellipse(
										mark.ring_x - RING_R,
										g.line_y - RING_R,
										RING_R * 2,
										RING_R * 2
									),
									"$text.tertiary",
									1.5
								)
							end
						end
					else
						c:line(g.marker_x, 0, g.marker_x, g.H, "$border.strong", 1)
						for _, mark in g.marks do
							if mark.range then
								c:rect(
									g.marker_x - 7,
									mark.bar_y,
									14,
									mark.bar_h,
									"$text.primary",
									3
								)
							else
								c:circle(g.marker_x, mark.ring_y, RING_R, "$surface.sunken")
								c:stroke(
									ui.path():ellipse(
										g.marker_x - RING_R,
										mark.ring_y - RING_R,
										RING_R * 2,
										RING_R * 2
									),
									"$text.tertiary",
									1.5
								)
							end
						end
					end
				end,
			},
			table.unpack(cards),
		}
	end

	return ui.column {
		w_full = true,
		p = Common.INSET_PAD,
		bg = "$surface.sunken",
		rounded = Common.INSET_RADIUS,
		gap = 0,
		ui.switch(function(): string
			return geo:get().mode
		end, {
			horizontal = function(): Node
				return render_branch("horizontal")
			end,
			vertical = function(): Node
				return render_branch("vertical")
			end,
		}),
	}
end)

return {
	view = function(visual: Visual, width: () -> number): Node
		return Timeline { visual = visual, width = width }
	end,
}
