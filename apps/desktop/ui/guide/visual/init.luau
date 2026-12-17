--!strict
-- Picks the figure kind for a published guide visual.

local Flow = require("@self/flow")
local Timeline = require("@self/timeline")
local Tables = require("@self/tables")
local Table = require("@self/table")
local Images = require("@self/images")

export type Props = {
	visual: any,
	width: () -> number,
	on_open_image: (number) -> (),
}

local function figure(props: Props): Node
	local visual = props.visual
	local kind = if type(visual) == "table" then visual.type else nil
	if kind == "flow" then
		return Flow.view(visual, props.width)
	elseif kind == "timeline" then
		return Timeline.view(visual, props.width)
	elseif kind == "tables" then
		return Tables.view(visual, props.width)
	elseif kind == "table" then
		return Table.view(visual, props.width)
	elseif kind == "images" then
		return Images.view(visual, props.width, props.on_open_image)
	end
	return ui.column {}
end

local function view(props: Props): Node
	return ui.column { id = "guide-visual", w_full = true, shrink = 0, items = "stretch", figure(props) }
end

return {
	view = view,
}
