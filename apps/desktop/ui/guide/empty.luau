--!strict
-- A workspace without a guide: the guide page itself, tilted away and fading
-- into the panel, above the title and the request action.

local Pill = require("../ds/pill")
local RequestStatus = require("./request_status")
require("../ds/theme")

type Dispatch = (string, any?) -> ()

export type Props = {
	read: () -> any,
	dispatch: Dispatch,
}

type Section = { title: string, answers: string }

local SECTIONS: { Section } = {
	{ title = "Todo el cambio", answers = "Qué mejora y para quién" },
	{ title = "Antes y ahora", answers = "Qué cambia al usarlo" },
	{ title = "El código", answers = "Las líneas que lo hacen" },
	{ title = "Decisiones", answers = "Qué se eligió y por qué" },
	{ title = "Preguntas", answers = "Lo que el agente no sabe" },
	{ title = "Pruebas", answers = "Qué queda comprobado" },
	{ title = "Otros archivos", answers = "Lo que no necesita explicación" },
}
local LIT = 3

local ART_W = 680
local ART_H = 300
local SHEET_W = 560
local ROW_H = 66
local SHEET_PAD = 10
local LIT_Y = SHEET_PAD + ROW_H * (LIT - 0.5)
local LIT_X = 0.4

local M = {}

-- The reader was watching the guide being written: its arrival deserves an entrance.
local awaited = ""

local function guide_of(read: () -> any): any
	local snapshot = read()
	return if type(snapshot) == "table" then snapshot.guide else nil
end

function M.take_awaited(read: () -> any): boolean
	local guide = guide_of(read)
	local was = type(guide) == "table" and awaited ~= "" and awaited == guide.workspace_key
	awaited = ""
	return was
end

local function waiting(read: () -> any): boolean
	local request = RequestStatus.read(read)
	return type(request) == "table" and (request.state == "sending" or request.state == "waiting")
end

local function planned(read: () -> any): { string }
	local request = RequestStatus.read(read)
	local stops = if type(request) == "table" then request.stops else nil
	return if type(stops) == "table" then stops else {}
end

local function section_row(section: Section, index: number, lit: () -> boolean, glide_ms: number): Node
	return ui.row {
		w_full = true,
		h = ROW_H,
		shrink = 0,
		items = "center",
		gap = "$space.5",
		px = "$space.8",
		opacity = ui.tween(
			ui.computed(function(): number
				return if lit() then 1 else 0.5
			end),
			{ duration = glide_ms, ease = "inOut(3)" }
		),
		ui.text {
			tostring(index),
			w = "$space.7",
			shrink = 0,
			text_size = "$font.size.md",
			line_height = "$guide.font.line.body",
			mb = if section.answers ~= "" then "$space.7" else 0,
			color = "$text.tertiary",
		},
		ui.column {
			gap = 0,
			grow = 1,
			basis = 0,
			min_w = 0,
			ui.text {
				section.title,
				literal = true,
				truncate = true,
				text_size = "$guide.font.size.lead",
				line_height = "$guide.font.line.body",
				weight = "$font.weight.semibold",
				color = function(): string
					return if lit() then "$text.primary" else "$text.tertiary"
				end,
			},
			if section.answers ~= ""
				then ui.text {
					section.answers,
					literal = true,
					text_size = "$font.size.lg",
					line_height = "$font.line.lg",
					color = function(): string
						return if lit() then "$text.secondary" else "$text.tertiary"
					end,
				}
				else nil,
		},
	}
end

-- The rows pass under a still band, so the tilted plane never has to move.
local Sheet = ui.component(function(props: { sections: { Section }, read: () -> any }): Node
	local sections = props.sections
	local read = props.read
	local lit = ui.use_state(if #sections < LIT then 1 else LIT)
	local glide_ms = ui.theme.get("guide.motion.sheet.glide") :: number
	local step = 1

	local stepping = ui.computed(function(): boolean
		return waiting(read) and not ui.prefers.reduced_motion:get() and #sections > 1
	end)
	ui.effect(function()
		if not stepping:get() then
			return
		end
		local stop = ui.every(ui.theme.get("guide.motion.sheet.step") :: number, function()
			local at = lit:peek()
			if at + step > #sections or at + step < 1 then
				step = -step
			end
			lit:set(at + step)
		end)
		ui.on_cleanup(stop)
	end)

	local rows: { Node } = {}
	for index, section in sections do
		table.insert(
			rows,
			section_row(section, index, function(): boolean
				return lit:get() == index
			end, glide_ms)
		)
	end
	local height = ROW_H * #sections + SHEET_PAD * 2
	local offset = ui.computed(function(): number
		return (LIT - lit:get()) * ROW_H
	end)
	return ui.div {
		absolute = true,
		left = 0,
		top = 0,
		w = SHEET_W,
		h = height,
		ui.column {
			absolute = true,
			left = 0,
			top = 0,
			w = SHEET_W,
			h = height,
			py = SHEET_PAD,
			gap = 0,
			y = ui.tween(offset, { duration = glide_ms, ease = "inOut(3)" }),
			border = 1,
			border_color = "$border.strong",
			rounded = "$radius.xl",
			bg = "$surface.raised",
			table.unpack(rows),
		},
		ui.div {
			absolute = true,
			left = 1,
			top = SHEET_PAD + ROW_H * (LIT - 1),
			w = SHEET_W - 2,
			h = ROW_H,
			bg = "$hover",
		},
	}
end)

local function art(read: () -> any): Node
	return ui.div {
		id = "guide-art",
		relative = true,
		w = ART_W,
		max_w = "100%",
		h = ART_H,
		shrink = 0,
		overflow = "hidden",
		fade_sides = { 120, 260, 130, 200 },
		pointer_events = "none",
		selectable = false,
		aria_hidden = true,
		ui.div {
			absolute = true,
			left = "50%",
			ml = -SHEET_W * LIT_X,
			top = ART_H / 2 - LIT_Y,
			w = SHEET_W,
			h = LIT_Y * 2,
			origin = { LIT_X, 0.5 },
			rotate = -30,
			rotate_x = 48,
			rotate_y = 22,
			ui.presence(function(): string
				return table.concat(planned(read), "\n")
			end, function(titles: string): Node
				local sections: { Section } = SECTIONS
				if titles ~= "" then
					sections = {}
					for _, title in string.split(titles, "\n") do
						table.insert(sections, { title = title, answers = "" })
					end
				end
				return Sheet { sections = sections, read = read }
			end, {
				enter = { opacity = { 0, 1 }, duration = ui.theme.get("guide.motion.sheet.enter") :: number, ease = "out(3)" },
				exit = { opacity = 0, duration = ui.theme.get("motion.duration.fold") :: number, ease = "out(3)" },
				initial = false,
			}),
		},
	}
end

-- What the thread says it is doing, one line at a time.
local function said(read: () -> any): Node
	local function text(): string?
		local request = RequestStatus.read(read)
		if type(request) == "table" and request.state == "waiting" and type(request.said) == "string" then
			return request.said
		end
		return nil
	end
	return ui.presence(text, function(line: string): Node
		return ui.text {
			id = "guide-said",
			line,
			literal = true,
			wrap = true,
			lines = 2,
			align = "center",
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			color = "$text.primary",
		}
	end, {
		enter = { opacity = { 0, 1 }, y = { 6, 0 }, duration = ui.theme.get("guide.motion.status.enter") :: number, ease = "out(3)" },
		exit = { opacity = 0, y = -6, duration = ui.theme.get("motion.duration.normal") :: number, ease = "out(3)" },
		mode = "wait",
		initial = false,
	})
end

local function heading(read: () -> any): string
	if not waiting(read) then
		return "Esta tarea no tiene guía"
	end
	local count = #planned(read)
	if count == 0 then
		return "Preparando la guía"
	end
	return if count == 1 then "Escribiendo 1 parada" else `Escribiendo {count} paradas`
end

function M.view(props: Props): Node
	local read = props.read
	ui.effect(function()
		local guide = guide_of(read)
		if type(guide) == "table" and guide.state == "empty" then
			awaited = if waiting(read) then tostring(guide.workspace_key or "") else ""
		end
	end)
	return ui.scroll {
		id = "guide-scroll",
		w_full = true,
		grow = 1,
		basis = 0,
		min_h = 0,
		scrollbar = false,
		ui.column {
			id = "guide-empty",
			w_full = true,
			min_h = "100%",
			items = "center",
			justify = "center",
			gap = 0,
			px = "$reviu.size.contentInset",
			pt = "$space.6",
			pb = "$reviu.space.10",
			art(read),
			ui.text {
				id = "guide-title",
				function(): string
					return heading(read)
				end,
				heading = 2,
				-- The sheet that shows the titles is only a drawing.
				description = function(): string
					return table.concat(planned(read), ". ")
				end,
				mt = "$reviu.space.9",
				mb = "$space.7",
				text_size = "$font.size.xl",
				line_height = "$font.line.xl",
				weight = "$font.weight.semibold",
				letter_spacing = -0.15,
				color = "$text.primary",
			},
			ui.column {
				-- The status and two lines of what the thread says: nothing moves as it talks.
				h = ui.raw(76, "guide request block height"),
				w = 520,
				max_w = "100%",
				shrink = 0,
				items = "center",
				gap = "$space.2",
				ui.switch(function(): string
					return if not RequestStatus.can_request(read) then "" elseif RequestStatus.read(read) == nil then "generate" else "request"
				end, {
					generate = function(): Node
						return Pill {
							id = "guide-generate",
							text = "Generar guía",
							on_click = function()
								RequestStatus.send(read, props.dispatch)
							end,
						}
					end,
					request = function(): Node
						return ui.column {
							w_full = true,
							items = "center",
							gap = "$space.3",
							RequestStatus.view(read, props.dispatch, "center"),
							-- Full width, so a line that leaves stays centred.
							ui.column {
								w_full = true,
								items = "stretch",
								said(read),
							},
						}
					end,
				}),
			},
		},
	}
end

return M
