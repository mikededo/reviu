# Why Home keeps a second copy of its backdrop

Reviu draws the glow and fading diff in one fixed canvas. On the pinned zgx
renderer, the radial gradients require a raster: an image made of pixels.
zgx uploads that image as a GPU texture and keeps the original pixels on the
CPU so a pan can reuse the overlapping area. The Home canvas never pans.
Scrolling moves only the cards. The pinned API has no static-canvas switch.

## How much could be released?

The canvas fills the panel, not the window. At an 1100 × 720 point window
with the sidebar open, a headless `mount_shell_at` measurement on Reviu
`9611d0ae` gave `home-backdrop` bounds of 858 × 678 points. At 2×, one
RGBA8 buffer takes 1716 × 1356 × 4 bytes, about **8.9 MiB**. Since then the
canvas keeps the folded panel's width whether the sidebar is open or not
(1044 points at that window, about 22% more pixels), so that folding the
sidebar does not rasterize it again on every frame. This is a
calculation, not measured savings. zgx reduces the scale for rasters over
32 MiB.

Removing the entire backdrop in a diagnostic build reduced the lowest
observed footprint by about 28 MiB. That also removed the texture and
drawing work. It does not show that releasing the CPU copy would save
28 MiB. The premultiplied upload buffer is temporary.

## Where to fix it

In zgx, test releasing the pixels of a static canvas after upload. Preserve
the texture and rasterize again on texture loss or the first pan. A first
pan could cost more, so check interactive canvases too. Compare Home pixels
at both scales and themes, including after resize, and measure live pixel
storage separately from the cache budget. The budget counts uploaded entries
even when their CPU pixels are gone.

## Source trace

- `apps/desktop/ui/screens/home.luau`: `draw_glow`, `draw_diff`, `home-backdrop`.
- zgx `c968d019`, under `crates/zgx-gpu/src/`: the radial canvas falls back
  from quads to `get_panned` (`lib.rs:13517–13564,24469–24590`).
  `canvas.rs:1449–1466,1611–1658` stores the image with `Some(panned)`.
- `canvas_texture` calls `uploaded` (`lib.rs:18292–18312`), which drops pixels
  only for a non-panned entry (`canvas.rs:965–973`). The existing upload
  test uses `get`, not `get_panned` (`canvas.rs:3707–3712`).
  See `canvas.rs:754–770` for the size limit and `lib.rs:18813–18843` for upload.
