# zgx patterns for Reviu

How Reviu uses zgx, and the traps of the pinned revision. zgx is pinned in `apps/desktop/Cargo.toml` to the revision cloned in `.refs/zgx` (`c968d019`). Its docs are in `.refs/zgx/docs` (start with `scripting.md` and `reference/`), its Luau types in `.refs/zgx/crates/zgx-script/types/zgx.d.luau`, and Zeron, the reference app, in `.refs/zeron/apps/zgx`. `.refs` is git-ignored: search it with `rg --no-ignore`. Never guess an API; copy the closest existing pattern and say which file it came from.

## Shape

- **Rust host, Luau views.** `apps/desktop/src` is the host: it owns `reviu-core`, the ports and the workers. `apps/desktop/ui` holds the views: `app.luau` is the entry, `screens/` the top-level surfaces, `code/`, `files/` and `guide/` the panes, `ds/` the design system ([ADR 0005](adr/0005-luau-views-on-zgx.md)).
- **Debug loads from disk, release bundles.** A debug build reads `ui/` with `ScriptHost::new` and hot-reloads it every 250 ms. A release build compiles it in (`build.rs` → `include_bundle!` → `ScriptHost::bundled`), so an installed app never mixes a new view with an old host.

## Rust to Luau

- **One model.** The host publishes the whole view model on one shared key, `app.model` (`host.shared` in Rust, `ui.shared` in Luau). `Shared::set` reconciles equal parts (tables with an `id` match by id, others by position), so give list entries an `id` and only what changed notifies.
- **Hot paths get their own key.** What changes on every frame or scroll (diff rows, the restore target, syntax and blame versions) has its own shared key, so it never rebuilds the model.
- **Rows on demand.** Large lists are not published. The view asks for row `i` with a synchronous host function (`host.function` / `ui.call_sync`), which reads host-owned data and never does IO.

## Luau to Rust

- **One dispatch.** User actions go through `ui.invoke("app.dispatch", { kind, value })`; the host turns each into a core `Msg`. A view never decides what an action means.
- **Background work.** Blocking work runs on a `std::thread` and comes back through `zgx::task::latest`. `zgx_script::Value` is not `Send`: convert to owned Rust values before moving them to a thread.

## Views

- **Components.** `ui.use_state` is valid only inside `ui.component`, a `ui.each` row or a `ui.list` row.
- **Lists.** `ui.list` with `count`, `row` and `heights`; `measured = true` for wrapped rows. `sticky` needs `heights` and builds the pinned row as a separate overlay copy, so keep the row builder deterministic; `key` does not combine with `sticky`. There is no "top row" getter: compute it from `el:scroll_info().offset` and the heights.
- **Tokens.** Styles use token strings (`bg = "$surface.raised"`), which follow theme switches without running the script. Arithmetic reads `ds/metrics.luau`. A literal needs `ui.raw(value, "why")`. Read tokens reactively; never capture one when a module loads.
- **Motion.** `ui.tween` and `ui.spring` for property changes, `ui.presence` for enter and exit, `anime` for keyframes. Durations and eases come from the motion tokens, and every motion checks reduced motion.
- **Colour fades.** `anime` mixes colours as straight RGBA, so a solid fill fading into a translucent one passes through bright, nearly opaque frames. `ui.tween` mixes premultiplied colours, but fixes its timing when it is built and has no reduced-motion check, and a tween whose state moves every frame restarts and never advances. `ds/button` runs a progress state with `anime` and mixes the fill premultiplied with `ds/hover`'s `blend`.
- **Wrapped controls lose focus.** A component that returns its control inside `ui.show` or `ui.presence` builds a new one each time its props change, and the focus stays on the old one. Return one plain element and let its properties follow state, as `ds/button` does.
- **Before paint.** `on_visible` callbacks and `ui.after(0)` run after the frame is painted, and an effect that follows a scroll offset runs before the list lays out that scroll, when elements still stand where the last layout put them. To place something against the rows of this frame, bump the height of a followed box and act in the effect that reads it, reading the rows' refs rather than what `on_visible` last said, as `code/diff.luau` does for the pinned header's push and a restored row. Keep that pass to what it paints: a row change moves the offset before the host publishes its restore, and a top row saved from that layout cancels the restore.
- **Keys.** App shortcuts are `ui.command { id, key, run }`, which also puts them in the menu. A node's `on_key` returns `true` to consume a key and yields single-letter keys when `e.editing` is set.
- **Tooltips.** Pass `tooltip_delay = Tooltip.delay` (`ds/tooltip.luau`); zgx handles moving between neighbours.

## Tests

- **Headless host tests** (`apps/desktop/src/host/tests*`) mount either the real bundled shell (`ScriptHost::bundled(runtime, &crate::UI, "app.luau")`) or a small inline fixture (`ScriptHost::inline`) inside `zgx_script::testing::TestApp`, with fake ports. They drive frames, clicks and keys and assert on scene bounds, state and text. `TestApp` reads run the timers layout made due, which hides what a window painted first: to check that frame, dispatch the input, `settle`, `ui.prepare_frame()` and read the scene directly (`click_to_first_paint`, `painted_diff`). Geometry rules from `DESIGN.md` are checked here.
- **Lint** with `zgx lint apps/desktop/ui`; `zgx check` needs `luau-lsp` on `PATH`.
- **Offscreen native runs.** For what headless tests cannot show (rasterised pixels, motion frames), run a temporary debug build with the `inspect` feature of `zgx-script`, `ZGX_INSPECT_SOCKET=1` and `ZGX_OFFSCREEN=1`, and drive it with `zgx inspect` (`.refs/zgx/docs/agents/inspect.md`). The window never takes focus. Delete the build and the devtools files afterwards. Reviu's host does not call `zgx_script::inspect::serve` yet, so no socket opens until it does; give such a run its own `HOME`, or it forwards to the running Reviu (one instance per data folder).

## Zeron files closest to Reviu

Under `.refs/zeron/apps/zgx/ui/ds/`: `file_tree.luau` (virtualised tree, sticky overlay, resize and wheel handling), `git_changes.luau` and `git.luau` (diff rows and sticky file headers), `code_view.luau`, `command_palette.luau`, `context_menu.luau` and `menu.luau`, `tabs.luau`, `tooltip.luau`, `list_row.luau` (full-width square highlights), `transcript.luau` (`hold_on`, keeping a row in place while content changes), `toast.luau`, `button.luau`, `checkbox.luau`, `sidebar.luau`, `empty_state.luau`, `comment.luau` and `dropdown.luau`.

## Traps at `c968d019`

- **No corners of its own.** Never give a box a per-corner radius (`rounded_tl`, `rounded_tr`, `rounded_br`, `rounded_bl`, `corners`) or a `rounded` box `border_sides`. Once one exists, a later style update clears the scene's cold bit and every later `ui.svg` draws at its intrinsic size (`.refs/zgx/crates/zgx/src/scene.rs`: `set_corner_radii`, `sync_cold`). For one rounded corner, give a box one radius and one border all round and clip it so only that corner shows, as the sidebar's `elbow` does; a host test asserts `!scene.has_corner_radii()`.
- **A gradient rasterizes on the CPU.** A canvas draws as GPU quads only when every command is a solid fill of a box or circle, or a solid undashed stroke of a box, a circle or an axis-aligned line; one gradient, or the canvas's own `opacity` below 1, sends the whole canvas to the CPU rasterizer, which draws again at every new size, so a canvas sized to its box rasterizes on every frame of a window resize (`.refs/zgx/crates/zgx-gpu/src/lib.rs:13515-13560,24401-24590`). Draw solid shapes and add gradients with a `layer_shader` (`.refs/zgx/docs/reference/media.md:171-173`), as Home's `BACKDROP` does. Until the shader compiles (about 200 ms uncached), its layer composites without it (`lib.rs:11376-11380`), which is why Home fades its backdrop in on its first mount of a run; frames with a layer shader go through wgpu instead of the direct Metal path (`lib.rs:14785-14790`). A layer composites its own `opacity`, so fading the canvas that carries the shader keeps its quads. Tests read `canvas_rasterizations` and `layer_repaints` from `GpuRenderer::render`; `canvas_quads` leaves out what a layer draws.
- **Radius clamps.** zgx clamps a radius to half the shorter side of its box.
- **Label colour in the accessibility tree.** Recolouring a label on hover desyncs the incremental accessibility tree and panics on scroll. The search row keeps *Buscar…* at a fixed colour for this reason.
- **Paint order.** `on_visible` arrives after the frame paints and `ui.after(0)` has no fixed order with it: a position correction made there shows one frame out of place. Place rows before the layout paints.
- **Hit testing.** Fully transparent nodes are excluded from hit testing; a scrim that must catch clicks needs a non-zero alpha.
- **Built-in segmented control** fixes its inner buttons at a 5 pt radius; `ds/segmented.luau` draws its own.
- **A popup's shadow moves it near the menu bar.** On macOS a popup shows in a child window that spans its ink, the shadow included, and AppKit keeps a child window's top under the menu bar: in a window maximised under it, a shadow reaching above the screen pushes the whole popup down by as much. Keep a popup's ink below the screen's top (`Scene::popup_bounds` with `Ui::set_popup_screens` checks it headless; the stack popover's test does). zgx could override `constrainFrameRect:toScreen:` on its panel instead.
- **`--locked`.** `./check.sh` runs Clippy and tests with `--locked`: after a manifest change, run an unlocked `cargo build` once.
