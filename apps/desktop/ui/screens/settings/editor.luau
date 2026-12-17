--!strict
-- Theme editor: the chosen token group, or every group the search matches.

require("../../ds/theme")
local Layout = require("./layout")
local Model = require("./model")
local TokenRow = require("./token_row")

export type Props = {
	read: () -> any,
	dispatch: (string, any?) -> (),
	group: () -> string,
}

local ROW_H = TokenRow.HEIGHT

local GroupSection = ui.component(function(props: {
	group_id: string,
	group_title: string,
	read: () -> any,
	dispatch: (string, any?) -> (),
}): Node
	local tokens = ui.computed(function(): { any }
		local draft = Model.draft(props.read)
		if draft == nil or type(draft.groups) ~= "table" then
			return {}
		end
		for _, group in draft.groups do
			if type(group) == "table" and group.id == props.group_id and type(group.tokens) == "table" then
				return group.tokens
			end
		end
		return {}
	end)
	local function heights(): { number }
		local list = tokens:get()
		local out = {}
		for i = 1, #list do
			out[i] = ROW_H + (if i > 1 then 1 else 0)
		end
		return out
	end
	local list = ui.list {
		id = `settings-group-{props.group_id}`,
		w_full = true,
		data = tokens,
		key = function(item: any): string
			return if type(item) == "table" and type(item.name) == "string" then item.name else ""
		end,
		heights = heights,
		virtualize = "ancestor",
		overscan = 4,
		scrollbar = false,
		row = function(item: any, index: any, _now: any): Node
			local name = if type(item) == "table" and type(item.name) == "string" then item.name else ""
			local token_id = Model.token_id(name)
			local children: { [any]: any } = {
				w_full = true,
				gap = 0,
				items = "stretch",
			}
			table.insert(children, ui.show(function(): boolean
				return index:get() > 1
			end, function(): Node
				return Layout.rule()
			end))
			table.insert(children, TokenRow.view {
				read = props.read,
				dispatch = props.dispatch,
				id = token_id,
				name = name,
				label = if type(item) == "table" and type(item.label) == "string" then item.label else name,
				kind = if type(item) == "table" and type(item.kind) == "string" then item.kind else "font",
				min = if type(item) == "table" and type(item.min) == "number" then item.min else nil,
				max = if type(item) == "table" and type(item.max) == "number" then item.max else nil,
				step = if type(item) == "table" and type(item.step) == "number" then item.step else nil,
				choices = if type(item) == "table" and type(item.choices) == "table" then item.choices else nil,
			})
			return ui.column(children)
		end,
	}
	return ui.column {
		id = `settings-section-{props.group_id}`,
		w_full = true,
		items = "stretch",
		Layout.section(props.group_title, Layout.card { list }),
	}
end)

local Editor = ui.component(function(props: Props): Node
	local groups = ui.computed(function(): { any }
		local draft = Model.draft(props.read)
		local all = if draft then draft.groups or {} else {}
		if draft == nil or draft.filter ~= "" then
			return all
		end
		for _, group in all do
			if group.id == props.group() then
				return { group }
			end
		end
		return {}
	end)
	return ui.column {
		id = "settings-editor",
		w_full = true,
		gap = "$space.6",
		items = "stretch",
		-- The third parameter keeps a section mounted while its tokens change.
		ui.each(groups, function(group: any, _index: any, _now: any): Node
			return GroupSection {
				group_id = group.id,
				group_title = group.title,
				read = props.read,
				dispatch = props.dispatch,
			}
		end, {
			key = function(group: any): string
				return group.id
			end,
			w_full = true,
			gap = "$space.6",
			items = "stretch",
		}),
		ui.show(function(): boolean
			return #groups:get() == 0
		end, ui.row {
			w_full = true,
			h = 96,
			items = "center",
			justify = "center",
			ui.text {
				"Sin resultados",
				literal = true,
				text_size = "$font.size.md",
				color = "$text.tertiary",
			},
		}),
	}
end)

return { Editor = Editor }
