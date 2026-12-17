--!strict
-- Screenshots of a visible change, one or two per row, kept in proportion.

type Item = { label: string, file: string }
type Visual = { type: string, items: { Item } }
type Props = {
	visual: Visual,
	width: () -> number,
	on_open_image: ((number) -> ())?,
}

local IMAGE_GAP = "$space.8"
local IMAGE_RADIUS = ui.raw(8, "image outline radius matches code and figure surfaces")

local Images = ui.component(function(props: Props): Node
	local items = props.visual.items
	local count = #items
	local function two_columns(): boolean
		return (count == 2 or count == 4) and props.width() > 900
	end

	local function message(): Node
		return ui.div {
			w_full = true,
			h_full = true,
			bg = "$surface.sunken",
			items = "center",
			justify = "center",
			px = "$space.5",
			ui.text {
				"No se pudo cargar la imagen",
				literal = true,
				wrap = true,
				align = "center",
				text_size = "$reviu.font.size.12",
				color = "$text.tertiary",
			},
		}
	end

	local function placeholder(label: string): Node
		return ui.div {
			label = `Imagen no disponible: {label}`,
			role = "img",
			w_full = true,
			aspect = 16 / 9,
			rounded = IMAGE_RADIUS,
			bg = "$surface.sunken",
			border = 1,
			border_color = "$border",
			overflow = "hidden",
			message(),
		}
	end

	local function column_width(): number
		if two_columns() then
			return math.max(1, (props.width() - 24) / 2)
		end
		return math.max(1, props.width())
	end

	local cards: { Node } = {}
	for index, item in items do
		local iw, ih = ui.image_size(item.file)
		local exists = iw ~= nil and ih ~= nil and iw > 0 and ih > 0
		local ratio = if exists then (iw :: number) / (ih :: number) else 16 / 9

		local function open(): ()
			if exists and props.on_open_image ~= nil then
				props.on_open_image(index)
			end
		end

		local card_media: Node
		if exists then
			local image_props: { [any]: any } = {
				src = item.file,
				-- Sized like its frame: while a large picture still decodes, an
				-- image without a size takes its own and shows only a corner.
				w = column_width,
				h = function(): number
					return column_width() / ratio
				end,
				fit = "cover",
				label = item.label,
				fallback = message(),
			}
			card_media = ui.button {
				label = `Ampliar captura: {item.label}`,
				w = function(): number
					return column_width()
				end,
				h = function(): number
					return column_width() / ratio
				end,
				p = 0,
				gap = 0,
				rounded = IMAGE_RADIUS,
				bg = "transparent",
				border = 1,
				border_color = "$border",
				overflow = "hidden",
				cursor = "pointer",
				focus = { outline = 2, outline_color = "$focus.ring", outline_offset = 1 },
				on_click = open,
				ui.image(image_props),
			}
		else
			card_media = placeholder(item.label)
		end

		table.insert(cards, ui.column {
			w_full = true,
			gap = "$space.4",
			shrink = 0,
			ui.text {
				item.label,
				literal = true,
				wrap = true,
				text_size = "$reviu.font.size.12",
				weight = "$font.weight.semibold",
				color = "$text.secondary",
			},
			card_media,
		})
	end

	return ui.div {
		w_full = true,
		grid = true,
		cols = function(): number
			return if two_columns() then 2 else 1
		end,
		gap_x = IMAGE_GAP,
		gap_y = IMAGE_GAP,
		items = "start",
		table.unpack(cards),
	}
end)

return {
	view = function(visual: Visual, width: () -> number, on_open_image: ((number) -> ())?): Node
		return Images { visual = visual, width = width, on_open_image = on_open_image }
	end,
}
