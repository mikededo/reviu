--!strict
-- Standard zgx tokens carry the roles they share with Zeron; the rest live under `reviu`.

export type Mode = "dark" | "light"

local DARK = "reviu-dark"
local LIGHT = "reviu-light"
local GUTTER = 36
local SIGN = 16

local LIGHT_TOKENS: { [string]: any } = {
	["reviu.window"] = "#f6f8fa",
	["reviu.sidebar"] = "#f6f8fa",
	["reviu.surface"] = "#ffffff",
	["reviu.raised"] = "#ffffff",
	["reviu.inset"] = "#f6f8fa",
	["reviu.menu"] = "#fefefe",
	["reviu.hunk"] = "#8250df12",
	["reviu.hover"] = "#1f23280d",
	["reviu.active"] = "#1f232814",
	["reviu.selected"] = "#1f232812",
	["reviu.line"] = "#1f232824",
	["reviu.line.strong"] = "#1f23282e",
	["reviu.text.primary"] = "#1f2328",
	["reviu.text.secondary"] = "#656d76",
	["reviu.text.tertiary"] = "#6e7781",
	["reviu.text.disabled"] = "#1f232847",
	["reviu.scroll"] = "#1f232842",
	["reviu.accent"] = "#8250df",
	["reviu.accent.hover"] = "#7646cc",
	["reviu.accent.strong"] = "#6639ba",
	["reviu.accent.ink"] = "#8250df",
	["reviu.accent.soft"] = "#8250df1a",
	["reviu.accent.line"] = "#8250df42",
	["reviu.accent.on"] = "#ffffff",
	["reviu.primary.bg"] = "#1f2328",
	["reviu.primary.hover"] = "#1a1e22",
	["reviu.primary.text"] = "#ffffff",
	["reviu.selection"] = "#8250df3d",
	-- The window in the background: the same selection, quieter. Unset, macOS
	-- would paint its own near-opaque grey over the code.
	["reviu.selection.inactive"] = "#8250df1f",
	["reviu.ring"] = "#8250df99",
	["reviu.match"] = "#8250df33",
	["reviu.add"] = "#1a7f37",
	["reviu.add.bg"] = "#1a7f3712",
	["reviu.add.gut"] = "#1a7f371a",
	["reviu.add.line"] = "#1a7f3742",
	["reviu.del"] = "#cf222e",
	["reviu.del.bg"] = "#cf222e12",
	["reviu.del.gut"] = "#cf222e1a",
	["reviu.del.line"] = "#cf222e42",
	["reviu.warn"] = "#1f2328",
	["reviu.warn.bg"] = "#1f232814",
	["reviu.warn.line"] = "#1f23282e",
	["reviu.guide"] = "#9a6700",
	["reviu.guide.text"] = "#9a6700",
	["reviu.guide.bg"] = "#9a67000d",
	["reviu.guide.line"] = "#9a670042",
	["reviu.mine"] = "#0969da",
	["reviu.mine.text"] = "#0969da",
	["reviu.mine.bg"] = "#0969da1a",
	["reviu.mine.line"] = "#0969da42",
	["reviu.mine.on"] = "#ffffff",
	["reviu.syntax.text"] = "#1f2328",
	["reviu.syntax.keyword"] = "#cf222e",
	["reviu.syntax.string"] = "#0a3069",
	["reviu.syntax.type"] = "#953800",
	["reviu.syntax.function"] = "#8250df",
	["reviu.syntax.number"] = "#0550ae",
	["reviu.syntax.comment"] = "#6e7781",
	["reviu.syntax.tag"] = "#116329",
	["reviu.syntax.attribute"] = "#953800",
	["reviu.syntax.property"] = "#116329",
	["reviu.hue.blue"] = "#0969da",
	["reviu.hue.cyan"] = "#1b7c83",
	["reviu.hue.yellow"] = "#9a6700",
	["reviu.hue.violet"] = "#8250df",
	["reviu.hue.red"] = "#cf222e",
	["reviu.hue.green"] = "#1a7f37",
	["reviu.hue.orange"] = "#953800",
	["reviu.hue.gray"] = "#6e7781",
	["reviu.shadow.dialog"] = "0 24 64 0 #00000029",
	-- Pulled in by the negative spread and dropped by as much: the bottom falls as far as a
	-- plain shadow's, but the top reaches only about 20 pt above a panel. A popup's window
	-- spans its shadow and AppKit keeps it under the menu bar, so a taller reach pushed a
	-- popover under the header off its button.
	["reviu.shadow.menu"] = "0 36 48 -18 #0000001c",
	["reviu.scrim"] = "#0000002e",
}

local function theme_tokens(overrides: { [string]: any }?): { [string]: any }
	local tokens: { [string]: any } = {
		["background"] = "{reviu.window}",
		["surface.sunken"] = "{reviu.inset}",
		["surface.base"] = "{reviu.surface}",
		["surface.raised"] = "{reviu.raised}",
		["surface.overlay"] = "{reviu.menu}",
		["text.primary"] = "{reviu.text.primary}",
		["text.secondary"] = "{reviu.text.secondary}",
		["text.tertiary"] = "{reviu.text.tertiary}",
		["text.disabled"] = "{reviu.text.disabled}",
		["border"] = "{reviu.line}",
		["border.subtle"] = "{reviu.line}",
		["border.strong"] = "{reviu.line.strong}",
		["accent"] = "{reviu.accent}",
		["accent.hover"] = "{reviu.accent.hover}",
		["accent.text"] = "{reviu.accent.on}",
		["danger"] = "{reviu.del}",
		["warning"] = "{reviu.warn}",
		["success"] = "{reviu.add}",
		["info"] = "{reviu.accent}",
		["selection"] = "{reviu.selection}",
		["selection.inactive"] = "{reviu.selection.inactive}",
		["selection.item"] = "{reviu.selected}",
		["focus.ring"] = "{reviu.ring}",
		["hover"] = "{reviu.hover}",
		["pressed"] = "{reviu.active}",
		["scrollbar.thumb"] = "{reviu.scroll}",
		["scrollbar.thumb.active"] = "{reviu.scroll}",
		["scrollbar.track"] = "#00000000",
		["backdrop"] = "#00000000",
		["font.sans"] = "Inter Variable",
		["font.mono"] = "JetBrainsMono Nerd Font Mono",
		["font.size.xs"] = "{reviu.font.size.10}",
		["font.size.sm"] = "{reviu.font.size.11}",
		["font.size.md"] = "{reviu.font.size.13}",
		["font.size.lg"] = "{reviu.font.size.14}",
		["font.size.xl"] = "{reviu.font.size.15}",
		["font.size.xxl"] = "{reviu.font.size.20}",
		["font.line.xs"] = 14,
		["font.line.sm"] = 15.4,
		["font.line.md"] = "{reviu.font.line.ui}",
		["font.line.lg"] = 19.6,
		["font.line.xl"] = 21,
		["font.line.xxl"] = 28,
		["font.weight.light"] = 300,
		["font.weight.regular"] = 400,
		["font.weight.medium"] = 500,
		["font.weight.semibold"] = 600,
		["radius.sm"] = 3,
		["radius.md"] = 5,
		["radius.lg"] = 7,
		["radius.xl"] = 10,
		["radius.full"] = 999,
		["space.1"] = "{reviu.space.1}",
		["space.2"] = "{reviu.space.2}",
		["space.3"] = "{reviu.space.3}",
		["space.4"] = "{reviu.space.4}",
		["space.5"] = "{reviu.space.5}",
		["space.6"] = "{reviu.space.6}",
		["space.7"] = "{reviu.space.7}",
		["space.8"] = "{reviu.space.8}",
		["control.height"] = "{reviu.size.control}",
		["shadow.md"] = "{reviu.shadow.menu}",
		["shadow.lg"] = "{reviu.shadow.dialog}",
		["motion.duration.fast"] = 120,
		["motion.duration.dialog"] = 100,
		["motion.ease.dialog"] = "cubicBezier(0.25, 0.1, 0.25, 1)",
		["motion.duration.normal"] = 180,
		["motion.ease.standard"] = "out(3)",
		["motion.ease.enter"] = "out(3)",
		["motion.ease.exit"] = "out(3)",
		-- A fold moves a whole viewport of code: slower than a state change,
		-- and eased at both ends so the travel can be followed.
		["motion.duration.fold"] = 240,
		["motion.ease.fold"] = "inOut(2)",
	}
	if overrides then
		for name, value in overrides do
			tokens[name] = value
		end
	end
	return tokens
end

local DARK_REVIU: { [string]: any } = {
	["window"] = "#0e0e10",
	["sidebar"] = "#19191b",
	["surface"] = "#161617",
	["raised"] = "#1c1c1e",
	["inset"] = "#0b0b0c",
	["menu"] = "#1c1c1f",
	["tooltip.bg"] = "#09090b",
	["tooltip.text"] = "#f4f4f5",
	["hunk"] = "#9277b014",
	["hover"] = "#ffffff0d",
	["active"] = "#ffffff17",
	["selected"] = "#ebebeb24",
	["line"] = "#ffffff12",
	["line.strong"] = "#ffffff2e",
	["text.primary"] = "#ededef",
	["text.secondary"] = "#ededef99",
	["text.tertiary"] = "#ededef80",
	["text.disabled"] = "#ededef47",
	["scroll"] = "#ededef42",
	["accent"] = "#9277b0",
	["accent.hover"] = "#9e85bb",
	["accent.strong"] = "#83699f",
	["accent.ink"] = "#c6bbfe",
	["accent.soft"] = "#9277b033",
	["accent.line"] = "#9277b066",
	["accent.on"] = "#ffffff",
	["primary.bg"] = "#ececee",
	["primary.hover"] = "#ffffff",
	["primary.text"] = "#0b0b0c",
	["selection"] = "#9277b059",
	["selection.inactive"] = "#9277b02e",
	["ring"] = "#9277b099",
	["match"] = "#9277b057",
	["add"] = "#5dc496",
	["add.bg"] = "#5dc4961a",
	["add.gut"] = "#5dc49624",
	["add.line"] = "#5dc4964d",
	["del"] = "#f9837b",
	["del.bg"] = "#f9837b1a",
	["del.gut"] = "#f9837b26",
	["del.line"] = "#f9837b52",
	["warn"] = "#ededef",
	["warn.bg"] = "#ffffff17",
	["warn.line"] = "#ffffff2e",
	["guide"] = "#e9a64b",
	["guide.text"] = "#f5c283",
	["guide.bg"] = "#e9a64b12",
	["guide.line"] = "#e9a64b4d",
	["mine"] = "#60a5fa",
	["mine.text"] = "#a3c8fe",
	["mine.bg"] = "#74acfe24",
	["mine.line"] = "#74acfe4d",
	["mine.on"] = "#0b0b0c",
	["syntax.text"] = "#ededefe6",
	["syntax.keyword"] = "#c6bbfe",
	["syntax.string"] = "#9edaa5",
	["syntax.type"] = "#f5c283",
	["syntax.function"] = "#a3c8fe",
	["syntax.number"] = "#ffb58f",
	["syntax.comment"] = "#ededef75",
	["syntax.tag"] = "#ffada6",
	["syntax.attribute"] = "#e6d288",
	["syntax.property"] = "#ffced3",
	["hue.blue"] = "#74acfe",
	["hue.cyan"] = "#51bfce",
	["hue.yellow"] = "#d7bd54",
	["hue.violet"] = "#ad98fe",
	["hue.red"] = "#f9837b",
	["hue.green"] = "#73c580",
	["hue.orange"] = "#f4925e",
	["hue.gray"] = "#aaaab0",
	["shadow.dialog"] = "0 24 64 0 #00000080",
	-- Pulled in by the negative spread and dropped by as much: the bottom falls as far as a
	-- plain shadow's, but the top reaches only about 20 pt above a panel. A popup's window
	-- spans its shadow and AppKit keeps it under the menu bar, so a taller reach pushed a
	-- popover under the header off its button.
	["shadow.menu"] = "0 42 56 -22 #00000052",
	["scrim"] = "#00000059",
	["font.size.10"] = 10,
	["font.size.11"] = 11,
	["font.size.12"] = 12,
	["font.size.13"] = 13,
	["font.size.14"] = 14,
	["font.size.15"] = 15,
	["font.size.20"] = 20,
	["font.line.ui"] = 18.2,
	["font.line.doc"] = 21.87,
	["font.line.code"] = 19,
	["space.1"] = 2,
	["space.2"] = 4,
	["space.3"] = 6,
	["space.4"] = 8,
	["space.compact"] = 10,
	["space.5"] = 12,
	["space.6"] = 16,
	["space.7"] = 20,
	["space.8"] = 24,
	["space.9"] = 32,
	["space.10"] = 48,
	["size.sidebar"] = 288,
	["size.sidebarCompact"] = 232,
	["size.filesCompact"] = 264,
	["size.files"] = 320,
	["size.panel"] = 448,
	["size.gutter"] = GUTTER,
	["size.sign"] = SIGN,
	["size.unifiedGutter"] = GUTTER * 2 + SIGN,
	["size.contentInset"] = 14,
	["size.row"] = 26,
	["size.sidebarRow"] = 30,
	["size.control"] = 28,
	["size.bar"] = 36,
}

local function check_mode(mode: string, caller: string): Mode
	if mode == "dark" or mode == "light" then
		return mode :: Mode
	end
	error(`{caller}: expected "dark" or "light", got "{mode}"`)
end

local function resolve_defaults(raw: { [string]: any }): { [string]: any }
	local out: { [string]: any } = {}
	local resolving: { [string]: boolean } = {}
	local function resolve(name: string): any
		if out[name] ~= nil then
			return out[name]
		end
		local value = raw[name]
		if value == nil then
			return nil
		end
		if resolving[name] then
			return value
		end
		resolving[name] = true
		if type(value) == "string" then
			local ref = string.match(value, "^{([^}]+)}$")
			if ref ~= nil then
				local target = resolve(ref)
				if target == nil then
					error(`theme.default: token "{name}" refers to unknown token "{ref}"`)
				end
				value = target
			end
		end
		resolving[name] = nil
		out[name] = value
		return value
	end
	for name in raw do
		resolve(name)
	end
	return out
end

local function blend(ink: string, ground: string): string
	local alpha = (tonumber(string.sub(ink, 8, 9), 16) or 255) / 255
	local function channel(offset: number): number
		local top = assert(tonumber(string.sub(ink, offset, offset + 1), 16))
		local under = assert(tonumber(string.sub(ground, offset, offset + 1), 16))
		return math.round(top * alpha + under * (1 - alpha))
	end
	return string.format("#%02x%02x%02x", channel(2), channel(4), channel(6))
end

-- The connector must read as one opaque stroke, so a translucent sidebar is
-- first laid over the window background it actually sits on.
local function stack_connector(border: string, sidebar: string, background: string): string
	return blend(border, blend(sidebar, background))
end

local function defaults_for_mode(mode: Mode): { [string]: any }
	local raw = theme_tokens(if mode == "light" then LIGHT_TOKENS else nil)
	for key, value in DARK_REVIU do
		local name = "reviu." .. key
		if raw[name] == nil then
			raw[name] = value
		end
	end
	local resolved = resolve_defaults(raw)
	resolved["reviu.stack.connector"] = stack_connector(
		resolved["border.strong"],
		resolved["reviu.sidebar"],
		resolved["background"]
	)
	return resolved
end

local DEFAULT_TOKENS: { [string]: { [string]: any } } = {
	dark = defaults_for_mode("dark"),
	light = defaults_for_mode("light"),
}

local function included_name(mode: Mode): string
	return if mode == "dark" then DARK else LIGHT
end

local function number_text(token: string, text: string): number
	local number = tonumber(text)
	if number == nil then
		error(`theme.register_custom: token "{token}" expects a number, got "{tostring(text)}"`)
	end
	return number
end

ui.theme.tokens {
	font = {
		weight = {
			light = 300,
		},
	},
	reviu = DARK_REVIU,
	guide = {
		["font.size.lead"] = 17,
		["font.size.title"] = 32,
		["font.line.body"] = 24,
		["font.line.heading"] = 25,
		["font.line.lead"] = 26.35,
		["font.line.title"] = 36.8,
		["motion.sheet.step"] = 2600,
		["motion.sheet.glide"] = 720,
		["motion.sheet.enter"] = 420,
		["motion.status.enter"] = 320,
	},
}

local function register_mode(mode: Mode)
	local tokens = theme_tokens(if mode == "light" then LIGHT_TOKENS else nil)
	tokens["reviu.stack.connector"] = DEFAULT_TOKENS[mode]["reviu.stack.connector"]
	ui.theme.register {
		name = included_name(mode),
		type = mode,
		extends = "zgx-" .. mode,
		tokens = tokens,
	}
end

register_mode("dark")
register_mode("light")

return {
	for_mode = function(mode: Mode): string
		return included_name(check_mode(mode, "theme.for_mode"))
	end,
	default = function(mode: Mode, name: string): any
		local tokens = DEFAULT_TOKENS[check_mode(mode, "theme.default")]
		local value = tokens[name]
		if value == nil then
			error(`theme.default: unknown token "{name}"`)
		end
		return value
	end,
	register_custom = function(key: string, mode: Mode, overrides: { [string]: string }?): string
		local checked = check_mode(mode, "theme.register_custom")
		local base = DEFAULT_TOKENS[checked]
		local tokens: { [string]: any } = {}
		local gutter: number = base["reviu.size.gutter"] :: number
		local sign: number = base["reviu.size.sign"] :: number
		if overrides ~= nil then
			for name, text in overrides do
				local defaultValue = base[name]
				if defaultValue == nil then
					error(`theme.register_custom: unknown token "{name}"`)
				end
				if
					name == "reviu.size.gutter"
					or name == "reviu.size.sign"
					or name == "reviu.size.unifiedGutter"
				then
					local number = number_text(name, text)
					if name == "reviu.size.gutter" then
						gutter = number
					elseif name == "reviu.size.sign" then
						sign = number
					end
					tokens[name] = number
				elseif type(defaultValue) == "number" then
					tokens[name] = number_text(name, text)
				else
					if type(text) ~= "string" then
						error(`theme.register_custom: token "{name}" expects text`)
					end
					tokens[name] = text
				end
			end
		end
		tokens["reviu.size.gutter"] = gutter
		tokens["reviu.size.sign"] = sign
		tokens["reviu.size.unifiedGutter"] = gutter * 2 + sign
		tokens["reviu.stack.connector"] = stack_connector(
			tokens["border.strong"] or tokens["reviu.line.strong"] or base["border.strong"],
			tokens["reviu.sidebar"] or base["reviu.sidebar"],
			tokens["background"] or tokens["reviu.window"] or base["background"]
		)
		local name = "reviu-custom-" .. key
		ui.theme.register {
			name = name,
			type = checked,
			extends = included_name(checked),
			tokens = tokens,
		}
		return name
	end,
}
