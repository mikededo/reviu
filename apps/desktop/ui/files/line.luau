--!strict
local Rows = require("../code/rows")

local syntax_version = ui.shared("app.syntax.version", 0)

local function view(index: number, prefix: string, payload: any, fetch: () -> any, across: any, marked: boolean?): Node
	local text = tostring(payload.text or "")
	local spans = payload.spans
	local built_version = syntax_version:peek()
	return ui.presence(function(): string
		if spans == nil and syntax_version:get() ~= built_version then
			local next_payload = fetch()
			text = tostring(next_payload.text or "")
			spans = next_payload.spans
		end
		return if spans == nil then "pending" elseif type(spans) == "table" and #spans > 0 then "colored" else "plain"
	end, function(mode: string): Node
		return ui.row {
			w_full = true,
			min_h = Rows.LINE_H,
			items = "stretch",
			bg = if marked then "$reviu.accent.soft" else nil,
			ui.text {
				tostring(index),
				id = `{prefix}-line-number-{index}`,
				w = Rows.GUTTER_W,
				shrink = 0,
				align = "right",
				y = 1,
				pr = if index >= 10000 then "$space.1" else "$space.3",
				font = "$font.mono",
				weight = "$font.weight.light",
				text_size = "$font.size.sm",
				line_height = Rows.LINE_H,
				tabular = true,
				selectable = false,
				color = if marked then "$reviu.accent" else "$text.disabled",
			},
			Rows.render_code(text, if mode == "colored" then spans else nil, "$reviu.space.5", across),
		}
	end)
end

return { view = view }
