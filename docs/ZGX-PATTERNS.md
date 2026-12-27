# zgx traps at `c968d019`

These native behaviours can escape headless geometry tests. Recheck them when upgrading zgx.

- **Scrolling after hover.** A text colour change with the same semantics, structure and box is paint-only. With an assistive client attached, the incremental accessibility tree does not re-read paint-only changes: a later incremental update can fail its debug consistency assertion, and release builds can expose stale colour until a structural change. Keep a label’s colour stable on hover, whether it is set directly, inherited from a hovered ancestor or read from hover state. Show hover in the surrounding fill.
- **Click-through overlays.** A fully transparent node is left out of hit testing. A scrim that should intercept clicks needs nonzero alpha, even if it should look invisible. See [dialog.luau](../apps/desktop/ui/ds/dialog.luau).
- **A click handler joins the focus group.** A plain node with `on_click` takes focus, so inside a `radiogroup` or a toolbar the arrows stop on it. Give a pointer-only target `focusable = false`. See the theme name in [appearance.luau](../apps/desktop/ui/screens/settings/appearance.luau).
- **A press near a scroll edge is no click.** Focusing a control scrolls it into view. A press on a small button within about 24 pt of the viewport's edge focuses it, the page scrolls and the release lands elsewhere. When a control appears where the reader will click next, focus it as it mounts, as the delete question in [appearance.luau](../apps/desktop/ui/screens/settings/appearance.luau) does.
- **Popovers that are not opaque.** On macOS a popover opens in a window of its own, and when its own panel has a transparent or translucent `bg`, zgx fills the panel’s whole box with AppKit’s popover material, light or dark as the system is. A clear wrapper around the visible panel shows as a slab behind it. Give `ui.popover` the opaque fill and move it by its anchor, as [update_details.luau](../apps/desktop/ui/screens/update_details.luau) does. Neither the headless tree nor an offscreen snapshot shows it.
- **Perspective far from the window’s corner.** A node tilted with `perspective` loses its partial repaints once it lies far enough from the window’s top-left corner: the damaged rectangle is painted as bare background, and later the whole node goes missing. The guide’s waiting sheet, with `perspective = 1100`, repainted like a full repaint in windows of 1280×720 and 1800×1000 pt, differed on one frame at 2200×1200 and on every step at 2560×1410, so the usual 1100 pt test window never shows it. Tilt with `rotate_x` and `rotate_y` alone; see [empty.luau](../apps/desktop/ui/guide/empty.luau).
- **Truncated rich text.** `ui.rich` measures `truncate` text wrapped, whatever its `wrap`, so its box is as wide as its first line: a hyphenated name is cut at its first hyphen with room to spare. Use `ui.text` for names that truncate. The headless shaper does not show it. See [tree.luau](../apps/desktop/ui/code/tree.luau).
- **Rounded box with `border_sides`.** While a box with `rounded` and `border_sides` is on screen, `ui.svg` icons in the window can be painted at about twice their size, although their layout box is right. It happens with one side and with all four. Give such a box `border` or none. The headless tree does not show it; look at a picture.
- **A timer belongs to the effect that starts it.** When the effect runs again, its `ui.after` is cancelled, so an effect that reads a height during a motion never sees its timer fire. Start it once from an effect that then stops reading, or act in the effect itself. See [name_peek.luau](../apps/desktop/ui/code/name_peek.luau).
- **`z` compares siblings only.** `ui.presence` adds a node of its own, so a high `z` on what it shows does not lift it over the presence's siblings: the diff's pinned header covered the file opened from a name. Put the presence inside a box that carries the `z`, as [names.luau](../apps/desktop/ui/code/names.luau) does with `names-layers`.
- **Wrapped lines measured without fonts.** The headless shaper wraps by characters, not words, so a wrapped row's height and the column under a point differ from the window's. A test about them must install the real shaper with `GpuRenderer::install_text`, as the [name tests](../apps/desktop/src/host/tests/names.rs) do; it skips without a GPU adapter.
- **Inset theme tokens are ignored.** `right`, `left`, `top` and `bottom` silently discard a theme token; use a number, as [rows.luau](../apps/desktop/ui/code/rows.luau) does for the move label.
- **Reading geometry while a reply is pending.** `TestApp::bounds` lays out the view before it runs ready executor tasks (`lay_out` in [zgx-script/src/testing.rs](https://github.com/zeronsh/zgx/blob/c968d019a086c375b345ebcec71b0d2d85b5cc93/crates/zgx-script/src/testing.rs#L650-L661)). If a task replaces a node through `ui.presence`, that read can return 0×0 or stale bounds. Wait for the reply before measuring, as the [file viewer wrap test](../apps/desktop/src/host/tests/files.rs) does for syntax. Here the first read of `b` returns 0×0 and the next returns 80×20:

  ```rust
  let mut app = TestApp::inline(r#"
      local key = ui.shared("key", "a")
      return ui.row { ui.presence(key, function(k)
          return ui.div { id = k, w = 80, h = 20 }
      end) }
  "#);
  assert_eq!(app.bounds("a").width, 80.);
  let key = app.host.shared("key", "a");
  app.executor.borrow_mut().spawn(async move { key.set("b".into()); });
  assert_eq!(app.bounds("b"), app.bounds("b"));
  ```
