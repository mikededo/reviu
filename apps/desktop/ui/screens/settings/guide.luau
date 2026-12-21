--!strict
-- Guías settings: how long finished guides are kept and the reviewer's rules
-- for writing them, both general and for the open repository.

require("../../ds/theme")
local Action = require("../../ds/action")
local Segmented = require("../../ds/segmented")
local Layout = require("./layout")
local Model = require("./model")

export type Props = {
	read: () -> any,
	dispatch: (string, any?) -> (),
}

local SAVE_DELAY = 600
local MIN_LINES = 6
local MAX_LINES = 14
local FIELD_PAD_X = 8
local FIELD_PAD_Y = 6
local FIELD_BORDER = 1
local FALLBACK_WIDTH = 560

local DAYS: { Segmented.Option } = {
	{ label = "Nunca", value = "0" },
	{ label = "7 días", value = "7" },
	{ label = "14 días", value = "14" },
	{ label = "30 días", value = "30" },
	{ label = "90 días", value = "90" },
}

type RuleFieldProps = {
	id: string,
	label: string,
	placeholder: string?,
	value: () -> string,
	enabled: () -> boolean,
	error: (() -> string?)?,
	retry_label: (() -> string?)?,
	on_input: (string) -> (),
	on_flush: () -> (),
}

local function line_height(): number
	return (ui.theme.get("font.line.md") :: number?) or 18.2
end

local RuleField = ui.component(function(props: RuleFieldProps): Node
	local ref = ui.ref()
	local content_h = ui.use_state(MIN_LINES * line_height())
	local timer: (() -> ())? = nil
	local published_width: number? = nil

	local function cancel_timer()
		if timer ~= nil then
			local stop = timer
			timer = nil
			stop()
		end
	end
	ui.on_cleanup(cancel_timer)

	local function publish(metrics: any)
		published_width = metrics.width
		local height = math.clamp(
			metrics.wrapped_height,
			MIN_LINES * line_height(),
			MAX_LINES * line_height()
		)
		content_h:set(height)
	end

	local shape = ui.computed(function(): any
		props.value()
		local el = ref:get()
		local outer = ref.width or FALLBACK_WIDTH
		local width = outer - 2 * FIELD_PAD_X - 2 * FIELD_BORDER
		if not el or width <= 0 then
			return nil
		end
		local ok, metrics = pcall(function()
			return el:text_metrics(width)
		end)
		if not ok or type(metrics) ~= "table" then
			return nil
		end
		return metrics
	end)
	ui.effect(function()
		local metrics = shape:get()
		if not metrics then
			return
		end
		if published_width == metrics.width then
			publish(metrics)
			return
		end
		ui.after(0, function()
			local el = ref:get()
			local outer = ref.width or FALLBACK_WIDTH
			local width = outer - 2 * FIELD_PAD_X - 2 * FIELD_BORDER
			if not el or width <= 0 then
				return
			end
			local ok, again = pcall(function()
				return el:text_metrics(width)
			end)
			if ok and type(again) == "table" and again.revision == metrics.revision then
				publish(again)
			end
		end)
	end)

	local function flush()
		cancel_timer()
		props.on_flush()
	end
	local function error_text(): string?
		if props.error == nil then
			return nil
		end
		return props.error()
	end
	local function retry_label(): string?
		return if props.retry_label then props.retry_label() else nil
	end
	local fields: { [any]: any } = {
		id = props.id,
		ref = ref,
		value = function(): string
			return props.value()
		end,
		on_change = function(text: string)
			props.on_input(text)
			cancel_timer()
			timer = ui.after(SAVE_DELAY, function()
				timer = nil
				props.on_flush()
			end)
		end,
		on_blur = flush,
		label = props.label,
		placeholder = props.placeholder,
		placeholder_color = "$text.tertiary",
		wrap = true,
		w_full = true,
		h = function(): number
			return content_h:get() + 2 * FIELD_PAD_Y + 2 * FIELD_BORDER
		end,
		px = "$space.4",
		py = "$space.3",
		bg = "$surface.sunken",
		border = FIELD_BORDER,
		border_color = "$border.subtle",
		rounded = "$radius.md",
		color = "$text.primary",
		font = "$font.sans",
		text_size = "$font.size.md",
		line_height = "$font.line.md",
		disabled = function(): boolean
			return not props.enabled()
		end,
		focus = { outline = 2, outline_offset = 1, outline_color = "$focus.ring" },
	}
	return ui.column {
		w_full = true,
		gap = "$space.3",
		items = "stretch",
		ui.textarea(fields),
		ui.show(function(): boolean
			return error_text() ~= nil
		end, ui.text {
			id = props.id .. "-error",
			error_text,
			wrap = true,
			w_full = true,
			text_size = "$font.size.sm",
			color = "$danger",
		}),
		ui.show(function(): boolean
			return retry_label() ~= nil
		end, Action {
			id = props.id .. "-retry",
			text = function(): string
				return retry_label() or ""
			end,
			tone = "inline",
			color = "$danger",
			on_click = flush,
		}),
	}
end)

local function label(text: string | (() -> string)): Node
	local props: { [any]: any } = {
		literal = type(text) == "string",
		grow = 1,
		shrink = 1,
		min_w = 0,
		truncate = true,
		text_size = "$font.size.md",
		color = "$text.primary",
	}
	table.insert(props, text)
	return ui.text(props)
end

local function block(
	id: string,
	title: string | (() -> string),
	field_props: RuleFieldProps
): Node
	return ui.column {
		id = id,
		w_full = true,
		px = "$space.5",
		py = "$space.4",
		gap = "$space.3",
		items = "stretch",
		label(title),
		RuleField(field_props),
	}
end

local function days_of(read: () -> any): number
	local value = Model.snapshot(read).guide_days
	if type(value) == "number" and value >= 0 then
		return math.floor(value)
	end
	return 14
end

local function days_value(read: () -> any): string
	local days = days_of(read)
	for _, option in DAYS do
		if tonumber(option.value) == days then
			return option.value
		end
	end
	return ""
end

local function general_of(read: () -> any): string
	local value = Model.snapshot(read).guide_rules
	return if type(value) == "string" then value else ""
end

local function repo_of(read: () -> any): any
	local value = Model.snapshot(read).repo_guide_rules
	return if type(value) == "table" then value else nil
end

local function repo_text_of(read: () -> any): string
	local repo = repo_of(read)
	local text = if repo then repo.text else nil
	return if type(text) == "string" then text else ""
end

local function repo_error_of(read: () -> any): string?
	local repo = repo_of(read)
	local error_text = if repo then repo.error else nil
	if type(error_text) == "string" and error_text ~= "" then
		return `No se pudieron cargar las reglas: {error_text}`
	end
	return nil
end

local Guide = ui.component(function(props: Props): Node
	local function repo_label(): string
		local repo = repo_of(props.read)
		local name = if repo then repo.name else nil
		return if type(name) == "string" then `Solo en {name}` else ""
	end
	return ui.column {
		id = "settings-guide",
		w_full = true,
		gap = "$space.7",
		items = "stretch",
		ui.column {
			w_full = true,
			gap = "$space.2",
			items = "stretch",
			Layout.section("Conservación", Layout.rows {
				Layout.row("Borrar guías terminadas", Segmented.view {
					id = "settings-guide-days",
					label = "Borrar guías terminadas",
					value = function(): string
						return days_value(props.read)
					end,
					options = DAYS,
					on_change = function(value: string)
						local days = tonumber(value)
						if days ~= nil then
							props.dispatch("set_guide_days", math.floor(days))
						end
					end,
				}),
			}),
			ui.text {
				id = "settings-guide-days-help",
				"Los días cuentan desde que marcas la tarea como revisada.",
				literal = true,
				pl = Layout.LABEL_INSET,
				pr = Layout.LABEL_INSET,
				text_size = "$font.size.sm",
				color = "$text.tertiary",
			},
		},
		Layout.section(
			"Reglas",
			Layout.card {
				block("settings-guide-rules-block", "En todos los repositorios", {
					id = "settings-guide-rules",
					label = "En todos los repositorios",
					placeholder = "Por ejemplo: empieza por lo que nota quien usa la app.",
					value = function(): string
						return general_of(props.read)
					end,
					enabled = function(): boolean
						return true
					end,
					on_input = function(text: string)
						props.dispatch("set_guide_rules", text)
					end,
					on_flush = function()
						props.dispatch("save_guide_rules")
					end,
				}),
				ui.show(function(): boolean
					return repo_of(props.read) ~= nil
				end, function(): Node
					return ui.column {
						w_full = true,
						gap = 0,
						items = "stretch",
						Layout.rule(),
						block("settings-guide-repo-rules-block", repo_label, {
							id = "settings-guide-repo-rules",
							label = repo_label(),
							placeholder = "Por ejemplo: cita siempre la norma fiscal.",
							value = function(): string
								return repo_text_of(props.read)
							end,
							enabled = function(): boolean
								local repo = repo_of(props.read)
								return repo ~= nil and repo.disabled ~= true
							end,
							error = function(): string?
								return repo_error_of(props.read)
							end,
							retry_label = function(): string?
								local repo = repo_of(props.read)
								local label = if repo then repo.retry_label else nil
								return if type(label) == "string" then label else nil
							end,
							on_input = function(text: string)
								props.dispatch("set_repo_guide_rules", text)
							end,
							on_flush = function()
								props.dispatch("save_repo_guide_rules")
							end,
						}),
					}
				end),
			}
		),
	}
end)

return { Guide = Guide }
