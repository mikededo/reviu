--!strict
-- Faint diagonal lines for the side of a comparison that has no code.

require("./theme")

-- The period divides the height of the box, so the lines run on through stacked rows.
-- `params[1].x` is where the box starts in its row: neighbours share the lines too.
local LINES = ui.shader([[
fn fill(input: FillInput) -> vec4<f32> {
	let period = input.size.y / max(1.0, round(input.size.y / 6.4));
	let along = (input.p.x + input.params[1].x + input.p.y) / period;
	let distance = abs(fract(along) - 0.5) * period * 0.70710678;
	let soft = 0.5 / max(input.scale, 1.0);
	let line = 1.0 - smoothstep(0.45 - soft, 0.45 + soft, distance);
	let color = input.params[0];
	return vec4<f32>(color.rgb, color.a * line);
}]])

local M = {}

-- `props` with the lines behind them.
function M.fill(props: { [any]: any }, offset: number?): { [any]: any }
	props.bg = "$reviu.hover"
	props.bg_shader = LINES
	props.shader_params = { "$reviu.line", { offset or 0, 0, 0, 0 } }
	return props
end

return M
