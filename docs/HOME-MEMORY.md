# What Home's backdrop holds in memory

Home's backdrop used to be one canvas of radial gradients. On the pinned zgx
renderer a gradient needs a raster: zgx drew it on the CPU, uploaded it as a
texture and kept the CPU pixels as well, about 8.9 MiB at an 1100 × 720
point window at 2× and up to the 32 MiB raster cap on larger windows. Every
window resize drew it again.

The canvas now draws the diff in solid shapes, which zgx draws as GPU quads,
and a layer shader (`BACKDROP` in `home.luau`) adds the glow and the fade as
the layer composites. Nothing rasterizes on the CPU and no CPU copy is kept.
The cost is the layer's GPU texture, about the size of the canvas:
11.4 MiB at 1100 × 720 at 2×, 48.6 MiB at 2400 × 1350 at 2× (measured with
`GpuRenderer::debug_cache_stats` in a headless probe). Layers share a budget
of four window-sized textures, at least 64 MiB; past it zgx paints a layer
coarser instead of failing (`.refs/zgx/crates/zgx-gpu/src/lib.rs:3303-3307,9253-9255`).

## Source trace

- `apps/desktop/ui/screens/home.luau`: `BACKDROP`, `draw_diff`, `home-backdrop`.
- zgx `c968d019`, `crates/zgx-gpu/src/lib.rs`: a canvas of solid shapes is
  drawn as quads (`canvas_quads`, `13515-13560,24401-24590`); a layer is
  painted with `paint_layer` (`10809`).
