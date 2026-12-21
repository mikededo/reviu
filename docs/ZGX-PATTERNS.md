# zgx traps at `c968d019`

These native behaviours can escape headless geometry tests. Recheck them when upgrading zgx.

- **Scrolling after hover.** Changing a label’s colour on hover has desynchronised the incremental accessibility tree and caused a panic on scroll. In the sidebar’s *Buscar…* row, keep the label colour stable and change the surrounding fill.
- **Click-through overlays.** A fully transparent node is left out of hit testing. A scrim that should intercept clicks needs nonzero alpha, even if it should look invisible. See [dialog.luau](../apps/desktop/ui/ds/dialog.luau).
- **Perspective far from the window’s corner.** A node tilted with `perspective` loses its partial repaints once it lies far enough from the window’s top-left corner: the damaged rectangle is painted as bare background, and later the whole node goes missing. The guide’s waiting sheet, with `perspective = 1100`, repainted like a full repaint in windows of 1280×720 and 1800×1000 pt, differed on one frame at 2200×1200 and on every step at 2560×1410, so the usual 1100 pt test window never shows it. Tilt with `rotate_x` and `rotate_y` alone; see [empty.luau](../apps/desktop/ui/guide/empty.luau).
