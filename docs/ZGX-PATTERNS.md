# zgx traps at `c968d019`

These native behaviours can escape headless geometry tests. Recheck them when upgrading zgx.

- **Scrolling after hover.** Changing a label’s colour on hover has desynchronised the incremental accessibility tree and caused a panic on scroll. In the sidebar’s *Buscar…* row, keep the label colour stable and change the surrounding fill.
- **Click-through overlays.** A fully transparent node is left out of hit testing. A scrim that should intercept clicks needs nonzero alpha, even if it should look invisible. See [dialog.luau](../apps/desktop/ui/ds/dialog.luau).
