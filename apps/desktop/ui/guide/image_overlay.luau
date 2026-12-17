--!strict
-- Full-size view of a guide image, opened by a figure and closed with Escape,
-- the backdrop or a click on the picture.

local Dialog = require("../ds/dialog")
require("../ds/theme")

type Item = { label: string, file: string }

local current = ui.state("guide.image_overlay", nil :: any)

local function open(items: { Item }, index: number)
	local item = items[index]
	if item ~= nil then
		current:set({ label = item.label or "", file = item.file or "" })
	end
end

local function close()
	if current:peek() ~= nil then
		current:set(nil)
	end
end

local function fitted(file: string, max_w: number, max_h: number): { w: number, h: number }
	local width, height = ui.image_size(file)
	if type(width) == "number" and type(height) == "number" and width > 0 and height > 0 then
		local scale = math.min(max_w / width, max_h / height, 1)
		return { w = width * scale, h = height * scale }
	end
	return { w = max_w, h = max_h }
end

local function body(opacity: () -> number, scale: () -> number): Node
	local image = current:get()
	local file = if type(image) == "table" then tostring(image.file or "") else ""
	local label = if type(image) == "table" then tostring(image.label or "") else ""
	local window = ui.window.size:get()
	local max_w = math.max(120, window.width * 0.96)
	local max_h = math.max(120, window.height * 0.96)
	local box = fitted(file, max_w, max_h)
	return ui.column {
		id = "guide-image-overlay",
		items = "center",
		justify = "center",
		opacity = opacity,
		scale = scale,
		origin = { 0.5, 0.5 },
		ui.div {
			on_click = close,
			cursor = "pointer",
			items = "center",
			justify = "center",
			w = box.w,
			h = box.h,
			rounded = ui.raw(8, "overlay image radius"),
			overflow = "hidden",
			ui.image {
				id = "guide-image-overlay-image",
				src = file,
				w = box.w,
				h = box.h,
				fit = "contain",
				label = label,
			},
		},
	}
end

local function view(): Node
	return Dialog {
		id = "guide-image-overlay-modal",
		label = "Imagen ampliada",
		open = function(): boolean
			return current:get() ~= nil
		end,
		replaced = function(): boolean
			return false
		end,
		close = close,
		on_key = function(_): boolean
			return false
		end,
		body = body,
	}
end

return {
	open = open,
	close = close,
	view = view,
}
