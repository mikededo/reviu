--!strict
local Button = require("../ds/button")
local Dialog = require("../ds/dialog")
local Icon = require("../ds/icon")
local IconAction = require("../ds/icon_action")
local Markdown = require("../markdown/document")

local WIDTH = 900
local HEIGHT = 600
local MARGIN = 32
local STACK_BELOW = 760
local FACTS_W = 272
local INDENT = 28
local LINE = 40
local FOCUS: Styles = { outline = 2, outline_offset = -2, outline_color = "$focus.ring" }

local function row_button(props: { [any]: any }): Node
	props.row = true
	props.w_full = true
	props.h = "$reviu.size.row"
	props.pl = props.pl or "$space.4"
	props.pr = "$space.4"
	props.py = 0
	props.gap = "$space.3"
	props.items = "center"
	props.justify = "start"
	props.shrink = 0
	props.rounded = "$radius.md"
	props.bg = "transparent"
	props.hover = { bg = "$hover" }
	props.active = { bg = "$pressed" }
	props.focus = FOCUS
	props.cursor = "pointer"
	return Button(props)
end

local function view(model: any, dispatch: (string, any?) -> (), replaced: () -> boolean): Node
	local fold_open = ui.state("pull_request.fold_open", false)
	local function snapshot(): any
		local value = model:get()
		return if value ~= nil then value.pull_request else nil
	end
	local function published(): any
		local section = snapshot()
		return if section ~= nil then section.dialog else nil
	end
	-- Closing clears the model at once; the closing animation still shows the last one.
	local last = ui.state("pull_request.last", nil :: any)
	ui.effect(function()
		local current = published()
		if current ~= nil then
			last:set(current)
		end
	end)
	local reading = ui.state("pull_request.reading", 0)
	local reading_ref = ui.ref()
	local function read_on(key: string): boolean
		local view = reading_ref:get()
		local info = if view ~= nil then view:scroll_info() else nil
		if view == nil or info == nil then
			return false
		end
		local page = (view.height or 0) * 0.9
		local target = if key == "ArrowDown" then info.offset + LINE
			elseif key == "ArrowUp" then info.offset - LINE
			elseif key == "PageDown" then info.offset + page
			elseif key == "PageUp" then info.offset - page
			elseif key == "Home" then 0
			elseif key == "End" then info.range
			else nil
		if target == nil then
			return false
		end
		reading:set(math.clamp(target, 0, info.range))
		return true
	end
	local function data(): any
		return published() or last:get()
	end
	local function open(): boolean
		return published() ~= nil
	end
	local function close()
		dispatch("close_pull_request")
	end
	local function open_link(arg: any)
		ui.call("pull_request.open", arg)
	end
	local function width(): number
		return math.min(WIDTH, ui.window.size:get().width - MARGIN)
	end
	local function height(): number
		return math.min(HEIGHT, ui.window.size:get().height - MARGIN)
	end
	local function stacked(): boolean
		return width() < STACK_BELOW
	end

	local function open_button(): Node
		return Button {
			id = "pr-open-github",
			label = function(): string
				local d = data()
				return if d ~= nil then d.open_label else ""
			end,
			h = "$control.height",
			px = "$reviu.space.compact",
			py = 0,
			gap = "$space.3",
			shrink = 0,
			items = "center",
			justify = "center",
			rounded = "$radius.full",
			bg = "transparent",
			color = "$text.secondary",
			cursor = "pointer",
			hover = { bg = "$hover" },
			active = { bg = "$pressed" },
			focus = FOCUS,
			on_click = function()
				open_link({ kind = "pull_request" })
			end,
			Icon.view("arrow-square-out", 14, "$text.secondary"),
			ui.text {
				function(): string
					local d = data()
					return if d ~= nil then d.open_label else ""
				end,
				literal = true,
				text_size = "$reviu.font.size.12",
				weight = "$font.weight.medium",
				color = "$text.secondary",
			},
		}
	end

	local function header(): Node
		return ui.row {
			id = "pr-header",
			w_full = true,
			shrink = 0,
			items = "start",
			gap = "$space.4",
			pl = "$space.7",
			pr = "$space.4",
			pt = "$space.5",
			pb = "$space.5",
			border_sides = { 0, 0, 1, 0 },
			border_color = "$border",
			ui.column {
				grow = 1,
				basis = 0,
				min_w = 0,
				gap = "$space.2",
				ui.row {
					w_full = true,
					pt = "$space.2",
					items = "start",
					gap = "$space.3",
					ui.text {
						id = "pr-title",
						function(): string
							local d = data()
							return if d ~= nil then d.title else ""
						end,
						min_w = 0,
						wrap = true,
						text_size = "$font.size.xl",
						line_height = "$font.line.xl",
						weight = "$font.weight.semibold",
						color = "$text.primary",
					},
					ui.text {
						id = "pr-number",
						function(): string
							local d = data()
							return if d ~= nil then d.number else ""
						end,
						shrink = 0,
						font = "$font.mono",
						weight = "$font.weight.light",
						text_size = "$font.size.md",
						line_height = "$font.line.xl",
						color = "$text.tertiary",
					},
				},
				ui.row {
					id = "pr-meta",
					flex_wrap = true,
					items = "center",
					gap = "$space.4",
					ui.row {
						items = "center",
						gap = "$space.2",
						ui.show(function(): boolean
							local d = data()
							return d ~= nil and d.merged == true
						end, function(): Node
							return Icon.view("git-merge", 14, "$success")
						end, function(): Node
							return Icon.view("git-pull-request", 14, "$text.secondary")
						end),
						ui.text {
							id = "pr-state",
							function(): string
								local d = data()
								return if d ~= nil then d.state_label else ""
							end,
							text_size = "$font.size.md",
							color = function(): string
								local d = data()
								return if d ~= nil and d.merged == true then "$success" else "$text.secondary"
							end,
						},
					},
					ui.text {
						id = "pr-byline",
						function(): string
							local d = data()
							return if d ~= nil then d.byline else ""
						end,
						literal = true,
						text_size = "$font.size.md",
						color = "$text.secondary",
					},
					ui.row {
						items = "center",
						gap = "$space.2",
						ui.text {
							id = "pr-additions",
							function(): string
								local d = data()
								return if d ~= nil then `+{d.additions}` else ""
							end,
							font = "$font.mono",
							weight = "$font.weight.light",
							text_size = "$reviu.font.size.12",
							color = "$reviu.add",
						},
						ui.text {
							id = "pr-deletions",
							function(): string
								local d = data()
								return if d ~= nil then `−{d.deletions}` else ""
							end,
							font = "$font.mono",
							weight = "$font.weight.light",
							text_size = "$reviu.font.size.12",
							color = "$reviu.del",
						},
					},
					ui.show(function(): boolean
						local d = data()
						return d ~= nil and d.distance ~= nil
					end, function(): Node
						return ui.text {
							id = "pr-distance",
							function(): string
								local d = data()
								return if d ~= nil and d.distance ~= nil then d.distance else ""
							end,
							literal = true,
							text_size = "$font.size.md",
							color = "$text.secondary",
						}
					end),
					ui.show(function(): boolean
						local d = data()
						return d ~= nil and d.not_updated ~= nil
					end, function(): Node
						return ui.text {
							id = "pr-not-updated",
							function(): string
								local d = data()
								return if d ~= nil and d.not_updated ~= nil then d.not_updated else ""
							end,
							literal = true,
							text_size = "$font.size.md",
							color = "$text.tertiary",
						}
					end),
				},
			},
			ui.row {
				shrink = 0,
				items = "center",
				gap = "$space.2",
				ui.show(function(): boolean
					local d = data()
					return d ~= nil and d.url ~= nil
				end, open_button),
				IconAction {
					id = "pr-close",
					label = "Cerrar",
					tooltip = "Cerrar",
					icon = Icon.view("x", 14),
					on_click = close,
				},
			},
		}
	end

	local function description(): Node
		return ui.presence(function(): string?
			local d = data()
			if d == nil or d.body == nil then
				return nil
			end
			local prefix = if d.body.formatted then "f:" else "t:"
			return prefix .. d.body.text
		end, function(key: string): Node
			local d = data()
			if d == nil or d.body == nil then
				return ui.div {}
			end
			if d.body.formatted then
				return Markdown.view {
					id = "pr-description",
					text = d.body.text,
					variant = "document",
				}
			end
			return ui.text {
				id = "pr-description",
				d.body.text,
				literal = true,
				wrap = true,
				w_full = true,
				selectable = true,
				text_size = "$font.size.md",
				line_height = "$font.line.md",
				color = if d.body.blank then "$text.tertiary" else "$text.primary",
			}
		end)
	end

	local function check_row(row: any, indent: boolean): Node
		local tone = if row.state == "failed" then "$danger"
			elseif row.state == "passed" then "$success"
			else "$text.secondary"
		local icon = if row.state == "failed" then Icon.view("x-circle", 14, tone)
			elseif row.state == "running" then Icon.view("circle-dashed", 14, tone)
			else Icon.view("check-circle", 14, tone)
		local function children(): { Node }
			local out: { Node } = {
				icon,
				ui.text {
					row.name,
					literal = true,
					aria_hidden = true,
					grow = 1,
					min_w = 0,
					truncate = true,
					text_size = "$font.size.md",
					color = "$text.primary",
				},
			}
			if row.note ~= nil and row.note ~= "" then
				table.insert(out, ui.text {
					row.note,
					literal = true,
					aria_hidden = true,
					shrink = 0,
					text_size = "$font.size.md",
					color = "$text.secondary",
				})
			end
			return out
		end
		if row.url ~= nil then
			local props: { [any]: any } = {
				id = `pr-check-{row.index}`,
				label = row.accessible,
				pl = if indent then INDENT else "$space.4",
				on_click = function()
					open_link({ kind = "check", index = row.index })
				end,
			}
			for _, child in children() do
				table.insert(props, child)
			end
			return row_button(props)
		end
		return ui.row {
			id = `pr-check-{row.index}`,
			-- One element for VoiceOver, which passes over a labelled group.
			role = "img",
			label = row.accessible :: string,
			w_full = true,
			h = "$reviu.size.row",
			pl = if indent then INDENT else "$space.4",
			pr = "$space.4",
			gap = "$space.3",
			items = "center",
			table.unpack(children()),
		}
	end

	local function checks_section(): Node
		return ui.column {
			id = "pr-checks",
			w_full = true,
			gap = "$space.2",
			ui.row {
				w_full = true,
				justify = "between",
				items = "center",
				px = "$space.4",
				ui.text {
					id = "pr-checks-title",
					function(): string
						local d = data()
						return if d ~= nil and d.checks ~= nil then d.checks.title else ""
					end,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				},
				ui.text {
					id = "pr-checks-count",
					function(): string
						local d = data()
						return if d ~= nil and d.checks ~= nil then d.checks.count else ""
					end,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				},
			},
			ui.each(ui.computed(function(): { any }
				local d = data()
				return if d ~= nil and d.checks ~= nil then d.checks.open else {}
			end), function(row: any): Node
				return check_row(row, false)
			end),
			ui.show(function(): boolean
				local d = data()
				return d ~= nil and d.checks ~= nil and d.checks.passed_label ~= nil
			end, function(): Node
				return ui.column {
					w_full = true,
					gap = "$space.2",
					row_button {
						id = "pr-checks-fold",
						label = function(): string
							local d = data()
							return if d ~= nil and d.checks ~= nil and d.checks.passed_label ~= nil then d.checks.passed_label else ""
						end,
						expanded = function(): boolean
							return fold_open:get()
						end,
						on_click = function()
							fold_open:set(not fold_open:peek())
						end,
						Icon.view("check-circle", 14, "$success"),
						ui.text {
							function(): string
								local d = data()
								return if d ~= nil and d.checks ~= nil and d.checks.passed_label ~= nil then d.checks.passed_label else ""
							end,
							literal = true,
							grow = 1,
							min_w = 0,
							truncate = true,
							text_size = "$font.size.md",
							color = "$text.primary",
						},
						ui.show(function(): boolean
							return fold_open:get()
						end, function(): Node
							return Icon.view("caret-down", 12, "$text.tertiary")
						end, function(): Node
							return Icon.view("caret-right", 12, "$text.tertiary")
						end),
					},
					ui.show(function(): boolean
						return fold_open:get()
					end, function(): Node
						return ui.column {
							w_full = true,
							gap = "$space.2",
							ui.each(ui.computed(function(): { any }
								local d = data()
								return if d ~= nil and d.checks ~= nil then d.checks.passed else {}
							end), function(row: any): Node
								return check_row(row, true)
							end),
						}
					end),
				}
			end),
		}
	end

	local function reviews_section(): Node
		return ui.column {
			id = "pr-reviews",
			w_full = true,
			gap = "$space.2",
			ui.text {
				id = "pr-reviews-title",
				function(): string
					local d = data()
					return if d ~= nil and d.reviews ~= nil then d.reviews.title else ""
				end,
				px = "$space.4",
				text_size = "$font.size.sm",
				color = "$text.tertiary",
			},
			ui.each(ui.computed(function(): { any }
				local d = data()
				return if d ~= nil and d.reviews ~= nil then d.reviews.rows else {}
			end), function(row: any): Node
				return ui.row {
					w_full = true,
					h = "$reviu.size.row",
					px = "$space.4",
					gap = "$space.4",
					items = "center",
					ui.text {
						row.who,
						literal = true,
						grow = 1,
						min_w = 0,
						truncate = true,
						text_size = "$font.size.md",
						color = "$text.primary",
					},
					ui.text {
						row.verdict,
						literal = true,
						shrink = 0,
						text_size = "$font.size.md",
						color = if row.pending then "$text.tertiary" else "$text.secondary",
					},
				}
			end),
		}
	end

	local function issues_section(): Node
		return ui.column {
			id = "pr-issues",
			w_full = true,
			gap = "$space.2",
			ui.text {
				id = "pr-issues-title",
				function(): string
					local d = data()
					return if d ~= nil and d.issues ~= nil then d.issues.title else ""
				end,
				px = "$space.4",
				text_size = "$font.size.sm",
				color = "$text.tertiary",
			},
			ui.each(ui.computed(function(): { any }
				local d = data()
				if d == nil or d.issues == nil then
					return {}
				end
				return d.issues.rows
			end), function(row: any): Node
				local function children(): { Node }
					return {
						ui.text {
							row.number,
							literal = true,
							font = "$font.mono",
							weight = "$font.weight.light",
							text_size = "$reviu.font.size.12",
							color = "$text.secondary",
						},
					}
				end
				if row.url ~= nil then
					local props: { [any]: any } = {
						id = `pr-issue-{row.index}`,
						label = row.number,
						on_click = function()
							open_link({ kind = "issue", index = row.index })
						end,
					}
					for _, child in children() do
						table.insert(props, child)
					end
					return row_button(props)
				end
				return ui.row {
					id = `pr-issue-{row.index}`,
					w_full = true,
					h = "$reviu.size.row",
					px = "$space.4",
					gap = "$space.3",
					items = "center",
					table.unpack(children()),
				}
			end),
		}
	end

	local function destination_section(): Node
		return ui.column {
			id = "pr-destination",
			w_full = true,
			gap = "$space.2",
			ui.text {
				id = "pr-destination-title",
				function(): string
					local d = data()
					return if d ~= nil then d.destination_title else ""
				end,
				px = "$space.4",
				text_size = "$font.size.sm",
				color = "$text.tertiary",
			},
			ui.row {
				w_full = true,
				min_h = "$reviu.size.row",
				px = "$space.4",
				items = "center",
				ui.text {
					id = "pr-destination-value",
					function(): string
						local d = data()
						return if d ~= nil then d.destination else ""
					end,
					literal = true,
					wrap = true,
					min_w = 0,
					grow = 1,
					font = "$font.mono",
					weight = "$font.weight.light",
					text_size = "$reviu.font.size.12",
					color = "$text.primary",
				},
			},
		}
	end

	local function facts(): Node
		return ui.column {
			id = "pr-facts",
			w_full = true,
			gap = "$space.6",
			items = "stretch",
			ui.show(function(): boolean
				local d = data()
				return d ~= nil and d.checks ~= nil
			end, checks_section),
			ui.show(function(): boolean
				local d = data()
				return d ~= nil and d.reviews ~= nil
			end, reviews_section),
			ui.show(function(): boolean
				local d = data()
				return d ~= nil and d.issues ~= nil
			end, issues_section),
			destination_section(),
		}
	end

	local function content(): Node
		return ui.show(stacked, function(): Node
			return ui.scroll {
				id = "pr-dialog-scroll",
				offset = reading,
				ref = reading_ref,
				w_full = true,
				grow = 1,
				basis = 0,
				min_h = 0,
				scrollbar = false,
				ui.column {
					w_full = true,
					pl = "$space.7",
					pr = "$space.8",
					pt = "$space.6",
					pb = "$space.7",
					gap = "$space.5",
					description(),
				},
				ui.column {
					w_full = true,
					px = "$space.5",
					pt = "$space.6",
					pb = "$space.7",
					border_sides = { 1, 0, 0, 0 },
					border_color = "$border",
					facts(),
				},
			}
		end, function(): Node
			return ui.row {
				id = "pr-dialog-columns",
				w_full = true,
				grow = 1,
				basis = 0,
				min_h = 0,
				items = "stretch",
				gap = 0,
				ui.column {
					id = "pr-description-column",
					grow = 1,
					basis = 0,
					min_w = 0,
					min_h = 0,
					ui.scroll {
						id = "pr-description-scroll",
						offset = reading,
						ref = reading_ref,
						w_full = true,
						grow = 1,
						basis = 0,
						min_h = 0,
						scrollbar = false,
						ui.column {
							w_full = true,
							pl = "$space.7",
							pr = "$space.8",
							pt = "$space.6",
							pb = "$space.8",
							gap = "$space.5",
							description(),
						},
					},
				},
				ui.column {
					id = "pr-facts-column",
					w = FACTS_W,
					shrink = 0,
					min_h = 0,
					border_sides = { 0, 0, 0, 1 },
					border_color = "$border",
					ui.scroll {
						id = "pr-facts-scroll",
						w_full = true,
						grow = 1,
						basis = 0,
						min_h = 0,
						scrollbar = false,
						ui.column {
							w_full = true,
							px = "$space.5",
							pt = "$space.6",
							pb = "$space.7",
							facts(),
						},
					},
				},
			}
		end)
	end

	local function body(opacity: () -> number, scale: () -> number): Node
		return ui.column {
			id = "pr-dialog-panel",
			w = width,
			h = height,
			p = 0,
			gap = 0,
			items = "stretch",
			bg = "$surface.overlay",
			border = 1,
			border_color = "$border.strong",
			rounded = ui.raw(12, "same radius as Settings"),
			shadow = "$shadow.lg",
			overflow = "hidden",
			opacity = opacity,
			scale = scale,
			origin = { 0.5, 0.5 },
			header(),
			content(),
		}
	end

	return Dialog {
		id = "pull-request-dialog",
		label = "PR",
		open = open,
		replaced = replaced,
		close = close,
		after_close = function()
			last:set(nil)
			reading:set(0)
			fold_open:set(false)
		end,
		on_key = function(e: KeyEvent): boolean
			if e.cmd and not e.shift and not e.alt and string.lower(e.key) == "k" then
				if not e["repeat"] then
					dispatch("palette_open")
				end
				return true
			end
			return not (e.cmd or e.ctrl or e.alt or e.shift) and read_on(e.key)
		end,
		body = body,
	}
end

return { view = view }
