--!strict
-- Archivos tab composition: checkout tree beside the open-file strip and viewer.

local Tree = require("./tree")
local Strip = require("./strip")
local Viewer = require("./viewer")
local Shortcuts = require("../shortcuts")

export type Dispatch = (kind: string, value: unknown) -> ()

local EMPTY: any = { key = "", state = "loading", error = nil, filter = "", count = 0, rows = {}, tabs = {}, file = nil }

local Pane = ui.component(function(props: { read: () -> any, dispatch: Dispatch, leading: (() -> Node)? }): Node
	local read_model = props.read
	local dispatch = props.dispatch
	local leading = props.leading

	local function read_files(): any
		local model = read_model()
		if type(model) ~= "table" then
			return EMPTY
		end
		local files = model.files
		return if type(files) == "table" then files else EMPTY
	end

	local function wrap(): boolean
		local model = read_model()
		local code = if type(model) == "table" then model.code else nil
		return code == nil or code.wrap ~= false
	end

	return ui.row {
		id = "files-pane",
		on_key = function(e: KeyEvent): boolean
			local action = Shortcuts.resolve("files", e)
			return action ~= nil and Shortcuts.perform("files", action)
		end,
		w_full = true,
		h_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		items = "stretch",
		gap = 0,
		bg = "$surface.base",
		Tree.view(read_files, dispatch, leading),
		ui.column {
			id = "files-main",
			grow = 1,
			shrink = 1,
			basis = 0,
			min_w = 0,
			min_h = 0,
			h_full = true,
			gap = 0,
			Strip.view(read_files, dispatch),
			Viewer.view(read_files, wrap, dispatch),
		},
	}
end)

local M = {}

function M.view(read: () -> any, dispatch: Dispatch, leading: (() -> Node)?): Node
	return Pane { read = read, dispatch = dispatch, leading = leading }
end

return M
