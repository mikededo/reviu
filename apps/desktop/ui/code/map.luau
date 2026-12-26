--!strict

local Metrics = require("../ds/metrics")

export type Viewport = { first: number, last: number, overflowing: boolean }

type Bucket = { added: boolean, removed: boolean, seen: boolean, comment: boolean }

local W = ui.raw(12, "diff map lane width")
local MIN_PANE = 320
local data = ui.shared("diff.map", {} :: any)

local function runs(buckets: { Bucket }, h: number, flags: (Bucket) -> number, draw: (number, number, number) -> ())
	local cell = h / #buckets
	local start, kind = 1, 0
	for index = 1, #buckets + 1 do
		local bucket = buckets[index]
		local mask = if bucket then flags(bucket) else 0
		if mask == 0 then
			if kind ~= 0 then
				local height = math.min(h, math.max(2, (index - start) * cell))
				draw(kind, math.min((start - 1) * cell, h - height), height)
				kind = 0
			end
		else
			if kind == 0 then
				start = index
			end
			kind = bit32.bor(kind, mask)
		end
	end
end

local function draw_map(c: Canvas, w: number, h: number, buckets: { Bucket })
	runs(buckets, h, function(bucket): number
		return if bucket.seen then 1 else 0
	end, function(_, top, height)
		c:rect(0, top, w, height, "$hover", 0)
	end)
	local changes = w * 0.6
	runs(buckets, h, function(bucket): number
		return (if bucket.added then 1 else 0) + (if bucket.removed then 2 else 0)
	end, function(kind, top, height)
		local half = if kind == 3 then changes / 2 else 0
		if kind ~= 2 then
			c:rect(1, top, if kind == 3 then half else changes, height, "$reviu.add", 0)
		end
		if kind ~= 1 then
			c:rect(1 + half, top, changes - half, height, "$reviu.del", 0)
		end
	end)
	runs(buckets, h, function(bucket): number
		return if bucket.comment then 1 else 0
	end, function(_, top, height)
		c:rect(changes + 2, top, w - changes - 3, height, "$reviu.mine", 0)
	end)
end

local function view(
	key: string,
	width: () -> number,
	ready: () -> boolean,
	viewport: State<Viewport>,
	at_end: State<boolean>,
	seek: (number) -> (),
	wheel: (WheelEvent) -> boolean
): Node
	return ui.show(function(): boolean
		return width() >= MIN_PANE
	end, function(): Node
		return ui.column {
			id = "diff-map-lane",
			w = W,
			h_full = true,
			shrink = 0,
			pt = Metrics.panel_radius,
			pb = Metrics.panel_radius,
			aria_hidden = true,
			ui.show(function(): boolean
				return ready() and viewport:get().overflowing
			end, function(): Node
				local track = ui.ref()
				local pressed_y: number? = nil
				local scrubbed = false
				local function seek_to(e: PointerEvent)
					local height = track.height or 0
					if height > 0 then
						seek(math.clamp(e.local_y / height, 0, 1))
					end
				end
				ui.effect(function()
					if not ui.window.active:get() then
						pressed_y = nil
					end
				end)
				local marker = ui.computed(function(): { y: number, h: number }
					local height = track.height or 0
					local map = data:get()
					local span = viewport:get()
					if height <= 0 or map.key ~= key or map.rows == 0 or span.last == 0 then
						return { y = 0, h = 0 }
					end
					local h = math.min(height, math.max(2, (span.last - span.first + 1) / map.rows * height))
					local y = if at_end:get() then height - h else (span.first - 1) / map.rows * height
					return { y = math.min(y, height - h), h = h }
				end)
				return ui.div {
					id = "diff-map",
					ref = track,
					w_full = true,
					grow = 1,
					basis = 0,
					min_h = 0,
					focusable = false,
					selectable = false,
					cursor = "pointer",
					bg = "$reviu.surface",
					relative = true,
					overflow = "hidden",
					on_press = function(e: PointerEvent)
						pressed_y = e.y
						scrubbed = false
					end,
					on_pointer_move = function(e: PointerEvent)
						local start = pressed_y
						if start and (scrubbed or math.abs(e.y - start) >= 2) then
							scrubbed = true
							seek_to(e)
						end
					end,
					on_release = function(e: PointerEvent)
						if pressed_y ~= nil then
							pressed_y = nil
							seek_to(e)
						end
					end,
					on_wheel = wheel,
					ui.canvas {
						id = "diff-map-marks",
						absolute = true,
						left = 0,
						right = 0,
						top = 0,
						bottom = 0,
						pointer_events = "none",
						draw = function(c: Canvas, w: number, h: number)
							local map = data:get()
							if map.key == key and #map.buckets > 0 then
								draw_map(c, w, h, map.buckets)
							end
						end,
					},
					ui.div {
						id = "diff-map-visible",
						absolute = true,
						left = 0,
						right = 0,
						pointer_events = "none",
						rounded = ui.raw(3, "visible range thumb radius"),
						bg = "$reviu.scroll",
						y = function(): number return marker:get().y end,
						h = function(): number return marker:get().h end,
					},
				}
			end),
		}
	end)
end

return { view = view }
