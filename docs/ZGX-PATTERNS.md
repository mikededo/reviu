# ZGX patterns for Reviu

Facts below are taken from the pinned zgx source in `.refs/zgx` (rev `c968d019a086c375b345ebcec71b0d2d85b5cc93`, `apps/desktop/Cargo.toml:17-19`) and the Zeron reference in `.refs/zeron`. Paths are relative to this repo. All snippets are copied verbatim from the cited source.

## 1. App bootstrap and window

Start with `Application::new().window(WindowOptions { .. }).run(|cx| { cx.render(view); })`. `run` opens the first window, builds its content and returns when the app quits (`.refs/zgx/crates/zgx-desktop/src/application.rs:1328-1330`); `WindowContext::render` mounts the view tree and supplies the window's scoped task runner (`.refs/zgx/crates/zgx-desktop/src/application.rs:1088-1093`, `.refs/zgx/docs/composition.md:36`).

`.refs/zgx/docs/getting-started.md:48-62`:
```rust
use zgx::compose::prelude::*;
use zgx_desktop::{Application, WindowOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    Application::new()
        .window(WindowOptions {
            title: "Hello".into(),
            width: 480.,
            height: 320.,
            ..Default::default()
        })
        .run(|cx| {
            cx.render(column().p(24.).gap(12.).child(text("Hello, zgx")));
        })
}
```

`WindowOptions` fields are `title` (`.refs/zgx/crates/zgx-desktop/src/application.rs:58`), logical client `width`/`height` (`.refs/zgx/crates/zgx-desktop/src/application.rs:60-62`), `min_size`/`max_size` (`.refs/zgx/crates/zgx-desktop/src/application.rs:72,78`), `decorations` (`.refs/zgx/crates/zgx-desktop/src/application.rs:68`), `titlebar` (`.refs/zgx/crates/zgx-desktop/src/application.rs:88`), `frame_autosave` (`.refs/zgx/crates/zgx-desktop/src/application.rs:108`) and `traffic_lights` (`.refs/zgx/crates/zgx-desktop/src/application.rs:149`). Defaults are 960×720, resizable, decorated, `Titlebar::Standard` (`.refs/zgx/crates/zgx-desktop/src/application.rs:162-177`). `Titlebar` is `Standard` (platform bar), `Inset` (transparent, content under it, traffic lights inset in a 40-point strip) or `Hidden` (`.refs/zgx/crates/zgx-desktop/src/window_chrome.rs:9-33`). On macOS Zeron uses `Titlebar::Inset`, glass and `decorations: cfg!(target_os = "macos")` (`.refs/zeron/apps/zgx/src/main.rs:1018-1029`), with `min_size` and `frame_autosave` on the main window (`.refs/zeron/apps/zgx/src/main.rs:1038-1044`).

`.refs/zeron/apps/zgx/src/main.rs:1018-1029`:
```rust
fn zeron_window(width: f64, height: f64) -> WindowOptions {
    WindowOptions {
        title: "Zeron".into(),
        width,
        height,
        decorations: cfg!(target_os = "macos"),
        titlebar: Titlebar::Inset,
        glass: Some(zeron_glass()),
        caption_height: Some(38.),
        ..Default::default()
    }
}
```

For a custom macOS toolbar height, `traffic_lights` is the close button's top-left in content points from the window's top-left; `None` centres the lights in a 40-point strip (`.refs/zgx/docs/window-controls.md:59`, `.refs/zgx/crates/zgx-desktop/src/application.rs:140-149`). Mark the strip under the lights with `.window_drag()` and read `window_info.titlebar_area`/`controls` to avoid the buttons (`.refs/zgx/docs/window-controls.md:29,31,33,52-53`).

`.refs/zgx/docs/window-controls.md:62-68`:
```rust
use zgx_desktop::{Titlebar, WindowOptions};
let options = WindowOptions {
    titlebar: Titlebar::Inset,
    // A 52-point toolbar: the lights 19 points down, 18 in.
    traffic_lights: Some((18., 19.)),
    ..Default::default()
};
```

## 2. State and background work

A `Signal<T>` holds a value; clones share it, reading in an effect subscribes, `set`/`update`/`mutate` notify (`.refs/zgx/crates/zgx/src/reactive.rs:1257-1259,1377-1426`). Create one with `cx.ui.signal(initial)` in the window builder (`.refs/zgx/docs/getting-started.md:163`) or `cx.state(initial)` inside a component (`.refs/zgx/crates/zgx/src/compose.rs:192-196`). `text_signal` follows the signals its closure reads (`.refs/zgx/docs/getting-started.md:67`, `.refs/zgx/crates/zgx/src/compose.rs:3978`). For derived values no Rust `computed`/`memo` constructor was found; derive inside `text_signal`/`reactive_style` closures (`.refs/zgx/crates/zgx/src/compose.rs:2473-2475`) or in an effect that writes another signal (`.refs/zgx/crates/zgx/src/reactive.rs:595,647-650`).

`.refs/zgx/docs/getting-started.md:73-86`:
```rust
fn counter() -> View {
    component(|cx| {
        let count = cx.state(0);
        let shown = count.clone();
        row()
            .p(24.)
            .gap(12.)
            .items_center()
            .child(button().child(text("Add")).on_click(move || {
                count.set(count.get() + 1);
            }))
            .child(text_signal(move || format!("Clicked {} times", shown.get())))
    })
}
```

State that must survive unmounting belongs in a longer-lived service keyed by model identity (`.refs/zgx/docs/composition.md:76`). Provide it with `provide`/`provide_with` (`.refs/zgx/crates/zgx/src/compose.rs:4420-4430`) around the tree and read it in components with `cx.service::<T>()` (`.refs/zgx/crates/zgx/src/compose.rs:201-210`); the native example does this in `cx.render(provide_with(...))` (`.refs/zgx/crates/zgx-desktop/examples/components.rs:147-153`). Signals made in the `.run` closure can be cloned into views and other windows (`.refs/zgx/docs/getting-started.md:153,163-165`).

`.refs/zgx/crates/zgx-desktop/examples/components.rs:147-153`:
```rust
            cx.render(provide_with(
                |cx| Model {
                    items: List::new(&cx.runtime(), 4),
                    title: cx.state("stable".to_owned()),
                },
                app(),
            ));
```

Blocking port calls go on `zgx::background::BackgroundPool::new(workers, capacity)`, which bounds the queue and returns a `BackgroundTask` future (`.refs/zgx/crates/zgx/src/background.rs:199-202,248-253`); a panic becomes `TaskError::Panicked` (`.refs/zgx/crates/zgx/src/background.rs:70-76`). Await it in `cx.tasks.spawn(async move { ... })` (`.refs/zgx/docs/application.md:199,223`) and write signals there. Keep the pool in an application service (`.refs/zgx/crates/zgx/src/background.rs:3`, `.refs/zgx/docs/application.md:235`). For a long-lived producer thread `zgx::task::latest()` gives a cloneable `LatestSender` and an awaitable `LatestReceiver` that coalesce to the latest value (`.refs/zgx/crates/zgx/src/task.rs:276-288,338-341`).

`.refs/zgx/docs/application.md:226-235`:
```rust
let pool = zgx::background::BackgroundPool::new(2, 16)?;
let job = pool.spawn(move || std::fs::read(path))?;
cx.tasks.spawn(async move {
    match job.await {
        Ok(Ok(bytes)) => status.set(format!("Loaded {} bytes", bytes.len())),
        Ok(Err(error)) => status.set(error.to_string()),
        Err(error) => status.set(error.to_string()),
    }
});
// Keep the pool in an application service while its queued work is needed.
```

## 3. Layout basics

`row()`, `column()` and `div()` are flex containers (`.refs/zgx/crates/zgx/src/compose.rs:3054-3071`). Children stretch across the container and shrink by default (`.refs/zgx/docs/layout.md:5,15`); `.items_start()`/`.items_center()` change cross-axis alignment (`.refs/zgx/docs/layout.md:5`). Hold a fixed sidebar with `.w(240.).shrink_0()` (`.refs/zgx/docs/layout.md:15`, `.refs/zgx/crates/zgx/src/style.rs:2202,3774`); let the content pane take the remainder with `.grow()` (`.refs/zgx/crates/zgx/src/style.rs:3769`) plus `.min_w(0.)` where it may shrink below its content (`.refs/zgx/docs/layout.md:17`). For a scroll pane that grows from zero use `.grow().flex_basis(0.)` rather than a content-sized basis (`.refs/zgx/docs/layout.md:19`). Padding, gaps and colours: `.p`, `.px` (`.refs/zgx/crates/zgx/src/style.rs:3245,3264`), `.gap` (`.refs/zgx/crates/zgx/src/style.rs:2330`), `.bg` (`.refs/zgx/crates/zgx/src/style.rs:2745`), `.text_color` (`.refs/zgx/crates/zgx/src/style.rs:2754`), `.font_family` (`.refs/zgx/crates/zgx/src/style.rs:2795`).

`.refs/zgx/docs/layout.md:7-13`:
```rust
use zgx::compose::prelude::*;
// The button spans the column; the chip keeps its own width.
let stretched = column().w(240.).child(button().child(text("Save"))).child(div().w(60.).h(20.));
// Each child as wide as it is.
let hugging = column().items_start().child(button().child(text("Save")));
```

`scroll(offset)` is a vertical viewport for ordinary retained children (`.refs/zgx/crates/zgx/src/compose.rs:4152-4158`); pad/size it like any view, put a `column` inside for gaps, and call `.scrollbar(true)` for an interactive overlay (`.refs/zgx/crates/zgx/src/compose.rs:1258`, `.refs/zgx/docs/composition.md:686-702`). Unsized it is as tall as its content, so give it a size, `grow` or a stretching parent to make it scroll (`.refs/zgx/docs/composition.md:696-698`). Do not use `scroll` for 20 000 rows: it keeps every child mounted offscreen (`.refs/zgx/docs/composition.md:725-726`).

`.refs/zgx/docs/composition.md:688-694`:
```rust
use zgx::{compose::prelude::*, widgets::Ui};
let mut ui = Ui::new(500., 400.);
let offset = ui.signal(0.0_f32);
ui.mount(scroll(offset).w(320.).h(240.).p(12.)
    .child(column().gap(8.).children((0..20).map(|n| text(format!("Row {n}"))))));
```

## 4. Virtual lists

Use `virtual_list(offset, row_height, overscan, count, key, build)` for fixed-height rows; it mounts only the visible range plus overscan and evaluates keys only for those rows (`.refs/zgx/crates/zgx/src/compose.rs:6384-6396`, `.refs/zgx/docs/composition.md:433-437`). The `offset: Signal<f32>` is a bidirectional logical-pixel scroll position, clamped automatically (`.refs/zgx/docs/composition.md:455`, `.refs/zgx/crates/zgx/src/compose.rs:6388-6389`). Row builders get `(Signal<usize>, key, &mut Context)` and can return any `View`; offscreen rows are unmounted and lose local state (`.refs/zgx/crates/zgx/src/compose.rs:6384-6390`, `.refs/zgx/docs/composition.md:458-462`).

`.refs/zgx/docs/getting-started.md:101-125`:
```rust
use zgx::compose::prelude::*;
use zgx_desktop::{Application, WindowOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    Application::new()
        .window(WindowOptions::default())
        .run(|cx| {
            let offset = cx.ui.signal(0.);
            cx.render(
                virtual_list(
                    offset,
                    32.,
                    4,
                    || 10_000,
                    |index| index,
                    |_, index, _| row().px(12.).items_center().child(text(format!("Row {index}"))),
                )
                .w_full()
                .h_full()
                .keyboard_navigation(true),
            );
        })
}
```

For varying heights use `variable_virtual_list` with application-supplied heights, or `measured_virtual_list` with a shared `VariableHeights` cache that measures mounted rows and keeps estimates offscreen (`.refs/zgx/crates/zgx/src/compose_variable.rs:150-185`, `.refs/zgx/docs/composition.md:467-553`). Heights are positional; reorder the cache with the data and use a separate cache per independently sized list (`.refs/zgx/docs/composition.md:496-497,550-553`). Measured mode applies a 1px floor and scans the cache once in O(n) on mount (`.refs/zgx/docs/composition.md:555-558`).

`.refs/zgx/docs/composition.md:521-534`:
```rust
use zgx::{compose::prelude::*, widgets::Ui};
let mut ui = Ui::new(640., 480.);
let heights = VariableHeights::new(&ui.runtime, 100_000, 72.);
let message = ui.signal("A streamed message".to_owned());
let read = message.clone();
ui.mount(measured_virtual_list(
    ui.signal(0.), heights.clone(), 2, |index| index,
    move |_, key, _cx| {
        let read = read.clone();
        column().w_full().p(8.).gap(4.)
            .child(text(format!("Message {key}")))
            .child(text_signal(move || read.get()).w_full().text_wrap(true))
    },
).size(640., 480()).scrollbar(true).keyboard_navigation(true));
```

Scrolling to a row is `NodeHandle::scroll_to_row(index, align)` with `RowAlign::{Start,Center,End,Nearest}` (`.refs/zgx/crates/zgx/src/compose.rs:12544-12548,5060-5073`). `NodeHandle` comes from `View::on_mount` (`.refs/zgx/crates/zgx/src/compose.rs:2380,12129-12132`); `ViewHandle::find` returns a `NodeId`, not a `NodeHandle` (`.refs/zgx/crates/zgx/src/compose.rs:12676-12677`). For a fixed-height list you can instead write the app-owned offset directly, e.g. `o.set(h.row_offset(1000) + 8.)` (`.refs/zgx/crates/zgx-desktop/examples/measured_virtual_list.rs:86`).

```rust
pub fn scroll_to_row(&self, index: usize, align: RowAlign) -> bool {
```
`.refs/zgx/crates/zgx/src/compose.rs:12548`

Reading the top row: the list does not expose a first-visible-row getter. The offset signal is readable and reactive; for fixed rows `VirtualList::visible_range` computes the first row as `((f64::from(offset) / f64::from(self.row_height)).floor() as usize).min(self.count)` (`.refs/zgx/crates/zgx/src/virtual_list.rs:42-52`, with `row_offset` at `.refs/zgx/crates/zgx/src/virtual_list.rs:57-63`). For variable/measured lists use `VariableHeights::row_at(offset)`, `row_offset`, `row_height` and `content_height` (`.refs/zgx/crates/zgx/src/compose_variable.rs:103-122`, `.refs/zgx/docs/composition.md:499-501`). `NodeHandle::scroll_extent()` returns `(offset, range)` but is `#[doc(hidden)]` (`.refs/zgx/crates/zgx/src/compose.rs:12630-12636`). A sticky header can be built as a separate row outside/above the list whose `text_signal` reads the offset and computes the file from the first visible row (`.refs/zgx/docs/getting-started.md:67`); `.sticky_top(n)` itself works only inside a vertical `scroll` view (`.refs/zgx/crates/zgx/src/style.rs:1745-1752`, `.refs/zgx/docs/layout.md:63`), not the Rust virtual-list constructors.

Cost: fixed-height lists use constant metadata space; variable heights use about 20 bytes per row plus capacity and reactive handles; point updates and lookup are O(log n) and geometry iteration is O(log n + mounted rows) (`.refs/zgx/docs/composition.md:506-512`). `.refs/zgx/docs/getting-started.md:99` says ten thousand rows cost what twenty do. Benchmarks and scenes cover 100 000-row lists (`.refs/zgx/docs/benchmarking.md:23,25,76,78`); the range unit test covers 1 000 000 rows with a bounded mounted range (`.refs/zgx/crates/zgx/src/virtual_list.rs:70-78`); a test uses 200 000 rows with `row_text` (`.refs/zgx/crates/zgx/tests/find_in_page.rs:132-145`). No measured figures for 14 000 or 200 000 rows specifically were found. A window keeps up to four extra viewports of rows ahead (at most 256 rows and 8 000 nodes) and frees them after 30 s idle (`.refs/zgx/CHANGELOG.md:780`).

Selection across rows: put `.selectable(true)` on the view containing the rows; one selection spans text nodes and list rows, and in a virtual list it outlives recycled rows (`.refs/zgx/docs/composition.md:84-110,155-165`). Add `.row_text(|index| Some(text))` to let copy/select-all read unmounted rows; without it only mounted rows copy (`.refs/zgx/crates/zgx/src/compose.rs:2883-2890`, `.refs/zgx/docs/composition.md:161-165`).

`.refs/zgx/docs/composition.md:88-100`:
```rust
use zgx::{compose::prelude::*, widgets::Ui};
let mut ui = Ui::new(640., 480.);
ui.mount(column().w(600.).gap(12.).selectable(true).children([
    text("Heading").text_size(24.),
    rich_text().w_full().text_wrap(true)
        .child(text_span("One selection spans "))
        .child(text_span("every text node").font_bold())
        .child(text_span(" in document order."))
        .into(),
    text("Kept out of selections").selectable(false),
]));
ui.prepare_frame();
```

Multiple colours in one row: build the line with `rich_text()` and `text_span(..).text_color(..)`; spans shape in one paragraph, and `rich_text_signal` replaces spans reactively (`.refs/zgx/docs/rich-text.md:16-21`, `.refs/zgx/crates/zgx/src/compose_rich.rs:401-405,498-509`). There is no syntax tokenizer in zgx; split each line into spans yourself. Row background: `.bg(rgb(..))` on the row (`.refs/zgx/crates/zgx/src/style.rs:2745`); the measured-list example alternates row backgrounds with `.bg(rgb(if key % 2 == 0 { 0x203040 } else { 0x304050 }))` (`.refs/zgx/crates/zgx-desktop/examples/measured_virtual_list.rs:43-44`). Monospace text: `.font_family(FontFamily::Monospace)` (`.refs/zgx/crates/zgx/src/text_layout.rs:7-14`, `.refs/zgx/docs/styling.md:327`, `.refs/zgx/crates/zgx-desktop/examples/large_document.rs:53`).

`.refs/zgx/docs/rich-text.md:6-14`:
```rust
use zgx::compose::prelude::*;
use zgx::scene::Color;
let paragraph = rich_text().w(320.).text_wrap(true).text_size(18.)
    .child(text_span("Hello "))
    .child(text_span("world").font_bold().text_color(Color(80, 190, 255, 255)))
    .child(text_span(" — العربية").italic(true));
let view = column().child(paragraph);
```

## 5. Components and composition

A reusable view is a plain function returning `View`; wrap it in `component(|cx| ...)` only when it needs local state, a service or owned tasks (`.refs/zgx/docs/composition.md:7-38`). Inputs come as function arguments, caller children through `Slot`/`cx.slot(...)`, and longer-lived state through `provide`/`provide_with` + `cx.service::<T>()` (`.refs/zgx/docs/composition.md:38,55-66`, `.refs/zgx/crates/zgx-desktop/examples/components.rs:15-37,147-153`). Read signals only inside `text_signal`/`reactive_style` so a state write updates the mounted node instead of rebuilding the screen (`.refs/zgx/docs/composition.md:72-80`).

`.refs/zgx/crates/zgx-desktop/examples/components.rs:19-37`:
```rust
fn count() -> View {
    component(|cx| {
        let model = cx.service::<Model>();
        text_signal(move || model.items.len().to_string()).id("count")
    })
}
fn title() -> View {
    component(|cx| {
        let model = cx.service::<Model>();
        text_signal(move || model.title.get())
    })
}
```

`Slot` is the caller-child input (`fn dialog(body: Slot) -> View` uses `.child(body)`; `.refs/zgx/crates/zgx-desktop/examples/components.rs:31-37`). Zeron keeps policy and state out of view modules: `ui/screens/shell/fit_policy.luau` is "the policy alone (no state)" (`.refs/zeron/apps/zgx/ui/screens/shell/fit_policy.luau:1-12`) while `fit.luau` holds persisted state and requires `route`/`view` (`.refs/zeron/apps/zgx/ui/screens/shell/fit.luau:3-12`); `ui/screens/themes/state.luau` wraps host calls and computed state (`.refs/zeron/apps/zgx/ui/screens/themes/state.luau:1-16,25-36`) while `page.luau` builds the elements (`.refs/zeron/apps/zgx/ui/screens/themes/page.luau:1-8`). Rust host modules register actions and shared state on `ScriptHost`, e.g. `files::install` and `themes::install` (`.refs/zeron/apps/zgx/src/files.rs:60-62`, `.refs/zeron/apps/zgx/src/themes.rs:60-68`).

For Reviu: a view function takes the app service or its signals, renders through `text_signal`/`reactive_style`, and forwards intent in `on_click`/`on_event` closures to operations owned elsewhere; it performs no IO or business decision itself. `control(label: View) -> View` shows the shared-control pattern (`.refs/zgx/crates/zgx-desktop/examples/components.rs:38-53`), and `.on_click`/`on_event` callbacks are the events to forward (`.refs/zgx/crates/zgx-desktop/examples/components.rs:60-77`, `.refs/zgx/crates/zgx/src/compose.rs:1944,1972`).

## 6. Styling details

Corner radius: `.rounded(10.)` (or a token such as `tok::RADIUS_LG`) rounds every corner; `.rounded_corners(Corners { .. })` sets each corner and replaces `rounded` (`.refs/zgx/crates/zgx/src/style.rs:2435-2443,2867-2872`, `.refs/zgx/crates/zgx/src/decoration.rs:9-31`). `.border_1()` is a 1-point border, `.border_color(..)` sets its colour (`.refs/zgx/crates/zgx/src/style.rs:2882-2886,3765-3767`). For a border on some sides only, `.border_edges(Insets { left, right, top, bottom })` replaces `border` (`.refs/zgx/crates/zgx/src/style.rs:2459-2465`, `.refs/zgx/crates/zgx/src/scene.rs:1672-1690`). Box model is border-box; borders paint inside the allocation (`.refs/zgx/docs/styling.md:37`, `.refs/zgx/docs/paint-styles.md:9-13`).

**Do not give a box corners of its own at zgx c968d019**: no per-corner radius (`rounded_tl`, `rounded_tr`, `rounded_br`, `rounded_bl`, `corners`, `.rounded_corners`), and no `rounded` box with `border_sides` (compose counts its inner corners as its own). Once one is registered, a later style update on any box calls `set_corner_radii(id, false)`, whose `sync_cold` clears the `COLD` bit `set_drawing` set, and every `ui.svg` after it draws at its intrinsic size instead of its box's (`.refs/zgx/crates/zgx/src/scene.rs:6890, 9060-9074, 10196-10224, 10968-10984, 17431`). To show one rounded corner, give the box one radius and one border width all round and clip it so only that corner and its two sides show, as the sidebar's `elbow` does; a host test asserts `!scene.has_corner_radii()`.

`.refs/zgx/crates/zgx-desktop/examples/paint_styles.rs:27-32`:
```rust
.border_edges(Insets {
    left: 10.,
    right: 2.,
    top: 4.,
    bottom: 6.,
})
```

Shadows: `.shadow(BoxShadow { color, offset, blur_radius, spread })`, or `.shadows(vec![..])` for several; `.shadow_none()` clears them (`.refs/zgx/crates/zgx/src/style.rs:2602,3778-3789`, `.refs/zgx/crates/zgx/src/scene.rs:1364-1374`). Shadows add no layout, contribute damage and retained-layer extents, and at most 32 paint per panel (`.refs/zgx/docs/styling.md:33`, `.refs/zgx/docs/paint-styles.md:17-19`).

`.refs/zgx/crates/zgx-desktop/examples/effects.rs:84`:
```rust
.shadow(BoxShadow {color:Color(0,0,0,130), offset:Transform{x:0.,y:12.}, blur_radius:16., spread:0.}))
```

Opacity: `.opacity(0.45)` multiplies opacity for the view and its subtree, grouping overlaps as CSS `opacity` does (`.refs/zgx/crates/zgx/src/style.rs:2887-2893`, `.refs/zgx/docs/styling.md:307`). States resolve base → `reactive_style` → `hover` → `active` → `focus` → `disabled`, with later sparse patches winning only on the fields they set; disabled excludes the other states (`.refs/zgx/docs/styling.md:253-255`). `.hover(|s| ..)`, `.active(|s| ..)`, `.focus(|s| ..)`, `.disabled_style(|s| ..)` are style closures; hover holds over the view or any descendant (`.refs/zgx/crates/zgx/src/compose.rs:2034-2051`, `.refs/zgx/docs/styling.md:259`). There is no `.selected(..)` style variant; drive selection from state with `reactive_style` and the theme's `selection.item`/`hover`/`pressed` tokens (`.refs/zgx/docs/styling.md:278-290,413`).

`.refs/zgx/docs/styling.md:22-25`:
```rust
.bg(rgb(0x2854a0))
.hover(|s| s.bg(rgb(0x3266bd)))
.active(|s| s.bg(rgb(0x1d407e)))
.focus(|s| s.stroke(1., rgb(0x9abfff), StrokeAlign::Inside))
```

Cursor: `.cursor(Cursor::Grab)` works on any view, inherits through visual ancestors and overrides the host's automatic cursor (`.refs/zgx/crates/zgx/src/style.rs:2739-2742`, `.refs/zgx/docs/paint-styles.md:28-33`); `Cursor` lists `Default`, `Pointer`, `Text`, `Grab`, `Grabbing`, `NotAllowed`, `ColResize`, `EwResize`, `ZoomIn`, etc. (`.refs/zgx/crates/zgx/src/cursor.rs:3-56`).

Truncation: `.truncate()` clamps to one line with `TextOverflow::Ellipsis`; `.line_clamp(n)` and `.text_overflow(TextOverflow::Ellipsis)` cover multi-line (`.refs/zgx/crates/zgx/src/style.rs:2773-2782`, `.refs/zgx/docs/rich-text.md:57-62`). Add `.min_w(0.)` on the label inside a shrinking row, and `min_w(0.)` on a box wrapping it (`.refs/zgx/docs/layout.md:17,25-26`).

`.refs/zgx/docs/layout.md:25-26`:
```rust
// A fixed icon holds; a truncated title shrinks past its text.
let truncated = row().w(200.).child(div().w(24.).shrink_0()).child(text("A long title").truncate().min_w(0.));
```

Motion: Rust views have no declarative tween/spring API; drive a signal from the window's frame clock (`cx.frames()` / `FrameClock::next`, `max_rate(hz)`) and read it in `reactive_style` or `text_signal` (`.refs/zgx/docs/application.md:203-219`). `translate`, `scale`, `rotate`, `opacity` and colour changes invalidate paint/compositor only, not layout (`.refs/zgx/docs/styling.md:290`). The theme carries `motion.duration.{fast,normal,slow}` (ms) and `motion.ease.{standard,enter,exit}` (`.refs/zgx/docs/styling.md:419`, `.refs/zgx/crates/zgx/src/theme/tokens.rs:281-291`); `ui.tween`/`ui.spring`/`anime` are Luau-only (`.refs/zgx/docs/reference/anime.md:1-12`).

`.refs/zgx/docs/application.md:206-216`:
```rust
let frames = cx.frames();
let angle = cx.state(0.0_f32);
let set = angle.clone();
cx.tasks().spawn(async move {
    let start = frames.next().await.time;
    loop {
        // A decorative spinner does not need every refresh of a 120 Hz display.
        let frame = frames.next().max_rate(30.).await;
        set.set((frame.time - start).as_secs_f32() * 3.);
    }
});
```

Avoid layout shift: a transparent border still takes its width, so recolour it rather than toggling width; paint-only rings use `.border_over(true)`, `.outline(..)` or `.stroke(..)` and take no room (`.refs/zgx/docs/styling.md:37`). Reserve space with explicit sizes/`shrink_0()` and `min_w(0.)`; an `.absolute()` child takes no flex space and paints in its parent (`.refs/zgx/docs/styling.md:343-354`). Colour/opacity/transform changes do not relayout (`.refs/zgx/docs/styling.md:290`).

## 7. Theming

zgx themes are data (JSON files or Rust values) and switch live: a style names a token (`tok::BACKGROUND` or `token("app.card")`), and a node subscribes only to tokens it shows, so applying a theme restyles affected nodes without layout unless a metric changed (`.refs/zgx/docs/styling.md:378-382,533-547`). `Ui::theme()` / `Themes::of(&runtime)` holds `register`, `load`, `set`, `set_default`, `current`, `declare` and `follow_system(Some((dark, light)))` (`.refs/zgx/docs/styling.md:475-485`, `.refs/zgx/crates/zgx/src/theme/scope.rs:760-848,1012`). `theme_scope(ThemeOverride::new().theme(LIGHT), view)` applies a theme or token overrides to a subtree (`.refs/zgx/docs/styling.md:513-531`).

`.refs/zgx/docs/styling.md:385-401`:
```rust
use zgx::compose::prelude::*;
use zgx::theme::{LIGHT, tok, token};
use zgx::widgets::Ui;

let mut ui = Ui::new(400., 300.);
// An app's own token, declared with a default written in standard tokens.
ui.theme().declare(token("app.card"), tok::SURFACE_RAISED);
ui.mount(
    column()
        .bg(tok::BACKGROUND)
        .p(tok::SPACE_4)
        .gap(tok::SPACE_2)
        .child(text("Settings").text_size(tok::FONT_SIZE_XL))
        .child(text("Changes save as you go").text_color(tok::TEXT_SECONDARY))
        .child(div().h(80.).bg(token("app.card")).rounded(tok::RADIUS_LG).shadow(tok::SHADOW_MD)),
);
ui.theme().set(LIGHT).unwrap(); // what uses changed tokens restyles, nothing else
```

Zeron has two layers. `zeron-theme` defines built-in and imported `ThemeVariant`s (`colors: ThemeColors`, `accent`, `syntax`, `terminal`; `.refs/zeron/crates/theme/src/lib.rs:426-478`): `builtin_registry` lists the families (`.refs/zeron/crates/theme/src/builtins.rs:11-72`), seeds become resolved variants in `variant()` (`.refs/zeron/crates/theme/src/builtins.rs:97-166`), and `catalog::Palette::of` projects a variant to the 9 palette fields + syntax/ANSI (`.refs/zeron/crates/theme/src/catalog.rs:55-73`). The Rust host publishes the catalogue to scripts through `themes.rs` actions (`themes.import/remove/rename/choose`; `.refs/zeron/apps/zgx/src/themes.rs:60-100`). The Luau UI loads Zeron's own theme files with `ui.theme.load("ds/themes/zeron-dark.json")` / `zeron-light.json`, registers selected palettes as zgx themes with `ui.theme.register { name, type, extends, tokens = palettes.tokens(p) }`, and follows the system with `ui.theme.follow_system(palettes.scheme)` (`.refs/zeron/apps/zgx/ui/ds/tokens.luau:415-426`, `.refs/zeron/apps/zgx/ui/ds/palettes.luau:368-402`). Views name tokens (`bg = "$zeron.window"`) or apply a window scope via `theme = function() return ds.look.window_theme() end` (`.refs/zeron/apps/zgx/ui/screens/shell/init.luau:349-351`).

Switching at runtime: in Rust `ui.theme().set(name)` applies a registered theme and stops following the system; `set_default(name)` applies only if nothing was chosen; `follow_system(Some((dark, light)))` follows the desktop host's light/dark changes (`None` stops) (`.refs/zgx/crates/zgx/src/theme/scope.rs:798-848`). Zeron's Luau does the same: system mode calls `follow_system { dark, light }`, fixed mode calls `follow_system(false)` then `ui.theme.current:set(name)` (`.refs/zeron/apps/zgx/ui/screens/onboarding/actions.luau:224-233`; also `.refs/zeron/apps/zgx/ui/screens/themes/state.luau:120-142`).

### Zeron Dark colours (window source: `ui/ds/themes/zeron-dark.json`)

Values are copied verbatim from the theme file (which `extends` `zgx-dark`; expressions are evaluated by zgx when applied). `zeron-theme` also stores a separate `zeron_dark()` palette seed (`#060606` background etc.) for the theme catalogue (`.refs/zeron/crates/theme/src/builtins.rs:236-268`, `.refs/zeron/crates/theme/src/catalog.rs:55-73`); the window's default dark theme is this file.

| Token | Value | Source |
| --- | --- | --- |
| background | `#0b0b0dcc` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:14` |
| glass.tint | `#0d0d0dcc` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:18` |
| surface.sunken | `#000000c2` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:25` |
| surface.base | `#ffffff08` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:26` |
| surface.raised | `#ffffff0f` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:27` |
| surface.overlay | `#1b1b1ee0` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:29` |
| text.primary | `#ededef` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:32` |
| text.secondary | `alpha({text.primary}, 0.6)` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:35` |
| text.tertiary | `alpha({text.primary}, 0.42)` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:36` |
| text.disabled | `alpha({text.primary}, 0.28)` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:37` |
| border | `#ffffff12` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:39` |
| border.subtle | `#ffffff0a` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:40` |
| border.strong | `#ffffff2e` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:41` |
| accent | `#9277b0` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:45` |
| accent.hover | `#9e85bb` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:46` |
| accent.text | `#ffffff` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:47` |
| danger | `#f87171` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:48` |
| warning | `#facc15` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:49` |
| success | `#34d399` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:50` |
| info | `#60a5fa` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:51` |
| hover | `#ffffff0d` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:53` |
| pressed | `#ffffff17` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:54` |
| selection.item | `#ffffff1a` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:55` |
| focus.ring | `alpha({accent}, 0.6)` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:81` |
| scrollbar.track | `#00000000` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:60` |
| scrollbar.thumb | `alpha({text.primary}, 0.26)` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:61` |
| scrollbar.thumb.active | `alpha({text.primary}, 0.44)` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:62` |

### GitHub Light colours (palette `github_light()` in `zeron-theme`, converted by `palettes.luau`)

Zeron has no zgx theme file for GitHub Light; it stores the palette in `.refs/zeron/crates/theme/src/builtins.rs:560-594` (also mirrored in `.refs/zeron/apps/zgx/ui/themes_fixture_data.luau:5`) and `M.tokens` derives the zgx tokens (`.refs/zeron/apps/zgx/ui/ds/palettes.luau:173-350`). The table below is the `M.tokens` resolution for that palette (the `ensure` pass leaves these values unchanged); "Value" is the literal hex the app receives and "Source" is the rule line. `scrollbar.*` is inherited from `extends = "zeron-light"` (`.refs/zeron/apps/zgx/ui/ds/palettes.luau:399`, `.refs/zeron/apps/zgx/ui/ds/themes/zeron-light.json:56-59`).

| Token | Value | Source |
| --- | --- | --- |
| background | `#ffffffb8` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:222` |
| glass.tint | `#ffffffb8` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:223` |
| surface.sunken | `#1f23280d` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:225` |
| surface.base | `#ffffff66` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:226` |
| surface.raised | `#ffffffc7` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:227` |
| surface.overlay | `#ffffffe6` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:228` |
| text.primary | `#1f2328` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:229` |
| text.secondary | `#656d76` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:230` |
| text.tertiary | `#818b98` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:231` |
| text.disabled | `#1f232847` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:232` |
| border | `#1f232824` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:233` |
| border.subtle | `#1f232817` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:234` |
| border.strong | `#1f23282e` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:235` |
| accent | `#0969da` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:241` |
| accent.hover | `#085fc4` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:242` |
| accent.text | `#ffffff` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:243` |
| danger | `#cf222e` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:248` |
| warning | `#9a6700` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:249` |
| success | `#1a7f37` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:250` |
| info | `#0969da` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:251` |
| hover | `#1f23280d` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:236` |
| pressed | `#1f232814` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:237` |
| selection.item | `#1f232812` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:238` |
| focus.ring | `#0969da99` | `.refs/zeron/apps/zgx/ui/ds/palettes.luau:247` |
| scrollbar.track | `#00000000` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-light.json:57` |
| scrollbar.thumb | `#1f232842` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-light.json:58` |
| scrollbar.thumb.active | `#1f232870` | `.refs/zeron/apps/zgx/ui/ds/themes/zeron-light.json:59` |

GitHub Light also sets `selection = alpha({accent}, 0.24)` (`.refs/zeron/apps/zgx/ui/ds/palettes.luau:246`); Zeron Dark inherits `selection` from `zgx-dark` (`.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:11`).

## 8. Fonts and icons

Use an installed family by name with `.font_family("Inter Variable")` / `FontFamily::from("Inter Variable")` (`FontFamily::Named`); names the platform lacks fall back to its font (`.refs/zgx/crates/zgx/src/text_layout.rs:5-22`, `.refs/zgx/docs/styling.md:327`). Zeron enumerates installed families with `fontdb` and lists them for the picker (`.refs/zeron/apps/zgx/src/fonts.rs:40-68`), then exposes the chosen family by writing the `font.sans` / `font.mono` theme tokens (`.refs/zeron/apps/zgx/ui/ds/look.luau:84-101`, applied at `.refs/zeron/apps/zgx/ui/screens/shell/init.luau:349-351`). Zeron's default token values are `font.sans = "Geist"`, `font.mono = "Geist Mono"`, sizes 11/12/13/15/20/28 and lines 14/16/18/20/26/34 (`.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:87-92`); the standard token names are in `.refs/zgx/docs/styling.md:416` and `tok::FONT_SANS`/`tok::FONT_MONO` in `.refs/zgx/crates/zgx/src/theme/tokens.rs:210-225`.

Bundle a font by constructing `FontData::new(bytes)` and registering it on the application before windows open with `.font(font)` (`.refs/zgx/docs/rich-text.md:45-56`). A variable font with a `wght` axis serves every weight from one file; weight clamps to 1–1000 and weight/family inherit (`.refs/zgx/docs/styling.md:327`). Zeron registers its bundled Geist/Geist Mono/Instrument Serif files this way (`.refs/zeron/apps/zgx/src/main.rs:274-277,1607-1621`).

`.refs/zgx/docs/rich-text.md:48-55`:
```rust
# use zgx_desktop::{Application, FontData};
# fn example(bytes: std::sync::Arc<[u8]>) -> Result<(), Box<dyn std::error::Error>> {
let font = FontData::new(bytes)?;
let app = Application::new().font(font);
# Ok(())
# }
```

Text weight and size use `.font_weight(700)` (or `.font_bold()`), `.text_size(13.)`, `.line_height(..)`, `.italic(true)`; typography inherits through children and components (`.refs/zgx/docs/styling.md:54,327`).

Icons are SVG views, not an icon font. `svg(label, Arc<SvgData>)` defaults to a 24-point square and accepts `.size(..)`, `.text_color(..)` and `.svg_tint(color)` (`.refs/zgx/crates/zgx/src/compose.rs:4097-4112,1191-1199`). `SvgData::new(bytes)` holds SVG source (up to 4 MiB) and `.current_color()` makes the icon take its view's text colour (`currentColor`), including hover and theme changes; `.tinted(color)` fixes one colour (`.refs/zgx/crates/zgx/src/svg.rs:25-88`). Zeron's icon component draws `ui.svg { src = "assets/icons/ui/{name}.svg" (or an inline string), tint = "currentColor", color = props.color }` (`.refs/zeron/apps/zgx/ui/ds/icon.luau:143-176`) and its file icons read `assets/icons/files/{set}/{icon}.svg` (`.refs/zeron/apps/zgx/ui/ds/file_icons.luau:44-57`). To add Phosphor icons, include each `.svg` as `SvgData::new(include_bytes!(..))` and wrap it with `.current_color()`; the view's inherited `.text_color(tok::TEXT_SECONDARY)` or an explicit `.svg_tint(color)` then sets its colour.

`.refs/zgx/crates/zgx/tests/svg.rs:146-160`:
```rust
let named = Arc::new(
    SvgData::new(&br##"<svg viewBox="0 0 4 4"><rect width="4" height="4" fill="#fde68a"/><path d="M1 2h2" stroke="currentColor"/></svg>"##[..])
        .unwrap()
        .current_color(),
);
```

The test row then sets `.text_color(rgb(0x2563eb))` around `svg("Named", named)` and asserts the `currentColor` stroke resolves to that colour while fixed SVG colours stay (`.refs/zgx/crates/zgx/tests/svg.rs:143-175`).

## 9. Component library

Tabs: `zgx_components::tabs(label, Signal<Vec<Tab>>, Signal<String>, TabsOptions, panel)` with `Tab::new(id, label).closable()`; `TabsMore` adds kept panels and drag groups (`.refs/zgx/crates/zgx-components/src/tabs.rs:34-48,203-230`).

`.refs/zgx/crates/zgx-components/src/tabs.rs:209-215`:
```rust
pub fn tabs(
    label: impl Into<String>,
    items: Signal<Vec<Tab>>,
    selected: Signal<String>,
    options: TabsOptions,
    panel: impl FnMut(String, &mut Context) -> View + 'static,
) -> View {
```

Tree: `tree(label, |parent: Option<&str>| TreeChildren, open: Signal<Vec<String>>, selected: Signal<Option<String>>, activate)` with `TreeItem::parent/leaf`; children come from the callback when a parent opens, and rows are virtual (`.refs/zgx/crates/zgx-components/src/tree.rs:29-70,368-379`).

`.refs/zgx/crates/zgx-components/tests/tree.rs:53-59`:
```rust
let view = ui.mount(column().id("root").w(300.).h(400.).child(tree(
    "Files",
    children,
    open.clone(),
    selected.clone(),
    move |id| log.borrow_mut().push(id.to_owned()),
)));
```

Command palette: `command_palette(open: Signal<bool>, commands: || -> Vec<PaletteCommand>, run: |id: &str|)`; it filters fuzzily, highlights the best match, and closes before `run` (`.refs/zgx/crates/zgx-components/src/palette.rs:100-107`).

`.refs/zgx/crates/zgx-components/src/palette.rs:103-107`:
```rust
pub fn command_palette(
    open: Signal<bool>,
    commands: impl Fn() -> Vec<PaletteCommand> + 'static,
    run: impl Fn(&str) + 'static,
) -> View {
```

A call fills commands as `PaletteCommand::new("open", "Open File…").detail("File").shortcut("⌘O")` and passes `|id| ..` as `run` (`.refs/zgx/crates/zgx-components/examples/catalog.rs:179-192`).

Toast: put one `toast_host()` in the window and call `Toaster::of(&runtime).show(Toast::new(..).kind(ToastKind::Success).action(..))`; at most 4 show, an error stays until dismissed (`.refs/zgx/crates/zgx-components/src/toast.rs:98-163`, `.refs/zgx/docs/reference/overlays.md:222`, `.refs/zgx/crates/zgx-components/examples/catalog.rs:442`).

`.refs/zgx/docs/reference/overlays.md:222`:
```
In Rust (`zgx-components`), `Toaster::of(&runtime).show(Toast::new("Saved").kind(ToastKind::Success))`, with one `toast_host()` in the window.
```

Context menu on right click: `.context_menu(|event| vec![menu_item("Rename").on_click(..)])` opens at the pointer on secondary click (control-click on macOS); `.context_menu_below(true)` opens under the view, and selecting an item closes the menu before its `on_click` (`.refs/zgx/crates/zgx/src/compose_context_menu.rs:55-62,108-113`, `.refs/zgx/crates/zgx/src/compose.rs:4261-4265`).

`.refs/zgx/crates/zgx-components/examples/catalog.rs:241-247`:
```rust
.tooltip("Right-click, Shift+F10 or the Menu key")
.context_menu(|_| {
    vec![
        menu_item("Rename").shortcut("↩"),
        menu_item("Duplicate").shortcut("⌘D"),
    ]
})
```

Resizable split/sidebar: `split(size: Signal<f32>, SplitOptions, first, second)` puts a draggable, focusable divider between two panes; the divider writes `size` and writing `size` moves it; `SplitOptions { vertical, second, min, max, min_rest, label }` sets orientation, which pane is sized and its bounds (`.refs/zgx/crates/zgx/src/compose_split.rs:18-64`).

`.refs/zgx/crates/zgx/src/compose_split.rs:64`:
```rust
pub fn split(size: Signal<f32>, options: SplitOptions, first: View, second: View) -> View {
```

Text input: `text_input(label, Signal<String>)` is bound bidirectionally; `.placeholder(..)` adds placeholder text without changing size, and `.select_on_focus(true)` selects all on focus (`.refs/zgx/crates/zgx/src/compose.rs:4383-4386`, `.refs/zgx/docs/styling.md:263-275`).

`.refs/zgx/crates/zgx/src/compose.rs:4383-4386`:
```rust
pub fn text_input(label: impl Into<String>, value: Signal<String>) -> View {
    editor_view(label.into(), value.into(), false)
}
```

Use `.placeholder("Search")` for placeholder text (no size change) and `.select_on_focus(true)` to select all on focus (`.refs/zgx/docs/styling.md:263-275`).

Tooltip: `.tooltip("Copy link")` (or `Tooltip::from(view).interactive(true)`) shows after 300 ms rest, closes on leave/press/key, and takes the theme's overlay look (`.refs/zgx/crates/zgx/src/compose_tooltip.rs:22-33,81-95`, `.refs/zgx/docs/composition.md:850-863`).

A disabled node takes the pointer and hovers nothing, its parents included (`hit_target_in`, `.refs/zgx/crates/zgx/src/input.rs:3305`), so neither its own tooltip nor a parent's opens. In Luau, give the disabled button `pointer_events = "none"` and put the tooltip on a wrapper (`apps/desktop/ui/guide/empty.luau`).

Luau `on_visible` runs after the frame paints (`.refs/zgx/crates/zgx-script/src/native/areas/events.rs:966`), and `ui.after(0)` can run before the next layout or after its paint. To correct geometry without a visible jump, follow a size (`ref.height`): it changes between layout and paint. That notice is one layout pass, not settled geometry: a measured list applies its row heights afterwards, so repeat until a pass matches the one before in rows, positions and heights, with a cap. `diff.luau` bumps a hidden box for this. `TestApp::frame` and every `TestApp` read run those timers, which hides the bad frame: call `app.settle()` and `app.ui.prepare_frame()` and read `app.handle` and the scene (`click_to_first_paint` in `apps/desktop/src/host/tests.rs`).

`.refs/zgx/crates/zgx-components/examples/catalog.rs:106-108`:
```rust
button()
    .child(text("Save"))
    .tooltip("Save the document (⌘S)"),
```

Checkbox: `checkbox(label, Signal<bool>)` toggles on click, Space/Enter and accessibility activation; it owns its indicator and label, accepts `.mixed(signal)`, `.disabled_when(..)` and `.on_click(..)` (`.refs/zgx/crates/zgx/src/compose.rs:4346-4354`, `.refs/zgx/docs/composition.md:581-589`).

`.refs/zgx/crates/zgx-components/examples/catalog.rs:105`:
```rust
checkbox("Notify me", notify),
```

Button: `button().child(..).on_click(..)`; hover/active/focus/disabled are sparse style closures and keyboard activation works once focused (`.refs/zgx/crates/zgx/src/compose.rs:1944-1948,4266-4270`, `.refs/zgx/docs/styling.md:20-28`).

`.refs/zgx/docs/styling.md:20-28`:
```rust
.child(button()
    .px(14.).py(8.)
    .bg(rgb(0x2854a0))
    .hover(|s| s.bg(rgb(0x3266bd)))
    .active(|s| s.bg(rgb(0x1d407e)))
    .focus(|s| s.stroke(1., rgb(0x9abfff), StrokeAlign::Inside))
    .disabled_style(|s| s.opacity(0.45))
    .child(text("Connect"))
    .on_click(|| println!("connect")));
```

Zeron's desktop UI is Luau and ships its own design-system components (`ui/ds/tabs.luau`, `checkbox.luau`, `command_palette.luau`, `context_menu.luau`, `file_tree.luau`, `text_field.luau`, `toast.luau`, `tooltip.luau`, `button.luau`; exported in `.refs/zeron/apps/zgx/ui/ds/init.luau:78-95`); Reviu's Rust UI should use the `zgx::compose` / `zgx-components` versions above.

## 10. Keyboard and focus

Typed actions: attach bindings with `.keymap(Keymap::new().bind(KeyBinding::new(strokes, Action::new(MyAction))...))` and handle them with `.on_action(|action: &MyAction, cx| { ..; cx.prevent_default(); cx.stop_propagation(); })`; bindings resolve along the focused component's ancestor path before editor mutation and ordinary key handling (`.refs/zgx/docs/actions.md:1-28`, `.refs/zgx/crates/zgx/src/compose.rs:1977-1999`).

`.refs/zgx/docs/actions.md:11-27` (imports from `zgx::actions`, `zgx::compose::prelude::*`, `zgx::input`, `.refs/zgx/docs/actions.md:5-10`):
```rust
struct Save;
let bindings = Keymap::new().bind(
    KeyBinding::new(
        [Keystroke::new(Key::Function(5), Modifiers::default())],
        Action::new(Save),
    ).unwrap().when_predicate(
        ContextPredicate::parse("Editor && mode == insert && !Terminal").unwrap()
    )
);
let view = column().keymap(bindings)
    .on_action(|_: &Save, cx| {
        // Save the application's document here.
        cx.prevent_default();
        cx.stop_propagation();
    })
    .child(button().child("Document").keymap(
        Keymap::new().key_context(KeyContext::new().flag("Editor").attribute("mode", "insert"))
    ));
```

Key handlers on a view: there is no Rust `on_key` method; use `.on_event(|cx| ...)` and match `cx.event` for `InputEvent::KeyDown { key, modifiers, repeat }`, checking `cx.phase` and calling `prevent_default`/`stop_propagation` (`.refs/zgx/crates/zgx/src/compose.rs:1969-1975`, `.refs/zgx/crates/zgx/src/input.rs:288-295`). `.on_document_event` hears keys with nothing focused but only observes (`.refs/zgx/docs/composition.md:1092-1097`, `.refs/zgx/crates/zgx/src/compose.rs:2361`).

`.refs/zgx/docs/composition.md:1071-1084`:
```rust
use zgx::{compose::prelude::*, input::{EventPhase, InputEvent, Key}, widgets::Ui};
let ui = Ui::new(400., 300.);
let value = ui.signal(0);
let counter = value.clone();
let control = div().focusable(true).on_event(move |event| {
    if event.phase == EventPhase::Target
        && matches!(event.event, InputEvent::KeyDown { key: Key::ArrowRight, .. })
    {
        counter.update(|value| *value += 1);
        event.prevent_default();
    }
});
```

Focus: a passive view takes focus with `.focusable(true)`; controls and editors take it themselves (`.refs/zgx/crates/zgx/src/compose.rs:2027-2032`, `.refs/zgx/docs/composition.md:1117-1122`). Style the focus ring with `.focus(|s| ...)` (use `.stroke(..)`/`.border_over(true)` so it takes no layout), or rely on controls' default inset accent ring from `focus.ring` (`.refs/zgx/crates/zgx/src/compose.rs:2043-2047`, `.refs/zgx/docs/styling.md:37,433-436`). Focus is cleared when a focused subtree becomes disabled, and Escape/shift-Tab behaviour is covered by `.refs/zgx/docs/composition.md:1014-1034`.

Keeping bare-key shortcuts off while a text field has focus: give editors a key context (`.keymap(Keymap::new().context("editor"))`) and bind app shortcuts with a negated predicate, e.g. `ContextPredicate::parse("!editor")`; negation excludes a match anywhere in the focused ancestor path, so the editor keeps its typing (`.refs/zgx/docs/actions.md:39`, `.refs/zgx/crates/zgx/tests/actions.rs:23-55`). `NodeHandle::editing()` reports whether an editor holds keyboard focus if a handler needs a direct check (`.refs/zgx/crates/zgx/src/compose.rs:12229-12236`). Zeron's Luau equivalent tests `e.editing` in `on_key` (`.refs/zgx/docs/reference/events.md:55`, `.refs/zeron/apps/zgx/ui/screens/shell/init.luau:374`).

## 11. Testing and screenshots

Headless UI tests use `Ui::new(width, height)`, `ui.signal(..)`, `ui.mount(view)` and `ui.prepare_frame()`; no window is opened (`.refs/zgx/docs/composition.md:686-694`). Assertions read the retained scene and semantics: `ui.scene.borrow().bounds(node_id)`, `view.find("id")`, `ui.input.focus(...)`, `ui.semantics.borrow().get(node)`, focus state, and dispatched input via `ui.dispatch(InputEvent::..)` (`.refs/zgx/crates/zgx/tests/composition_split.rs:9-53`, `.refs/zgx/crates/zgx/tests/snapshot.rs:8-35`). `Ui::try_prepare_frame` returns `LayoutFeedbackError` instead of panicking when a size-dependent constructor oscillates (`.refs/zgx/docs/composition.md:565-580`).

Zeron's `*_tests.rs` use `zgx_script::testing::TestApp` with a fixture Luau script, then drive it (`app.frames(n)`, `app.click(target)`, `app.find`, `app.bounds`, `app.keys`) and assert on bounds/state (`.refs/zeron/apps/zgx/src/shell_tests.rs:12-18`, `.refs/zeron/apps/zgx/src/focus_tests.rs:1-27`, `.refs/zeron/apps/zgx/src/shortcut_tests.rs:134-179`). Two files to copy from: `.refs/zeron/apps/zgx/src/shell_tests.rs` (layout/title-bar bounds) and `.refs/zeron/apps/zgx/src/focus_tests.rs` (focus return/focus-ring checks).

`.refs/zeron/apps/zgx/src/split_tests.rs:189-210`:
```rust
#[test]
fn a_click_focuses_a_pane_and_its_close_takes_it_out() {
    let mut app = mount(&scratch("focus"));
    open(&mut app, "Fix the build");
    let alone = app.bounds("shell-page");
    split_right(&mut app, "Tidy the tests");
    let right = app.bounds("shell-page");
    let button = PointerButton::Primary;
    let (x, y) = (alone.x + 60., alone.y + 8.);
    pointer(&mut app, InputEvent::PointerMove { x, y });
    pointer(&mut app, InputEvent::PointerDown { x, y, button });
    pointer(&mut app, InputEvent::PointerUp { x, y, button });
    app.ui.input.forget_clicks();
    app.frames(20);
    let left = app.bounds("shell-page");
    assert!(near(left.x, alone.x) && near(left.width, right.width), "{left:?}");
    assert!(app.host.run_command("shell.close"));
    app.frames(30);
    assert_eq!(panes(&mut app), 0);
    let after = app.bounds("shell-page");
    assert!(near(after.x, alone.x) && near(after.width, alone.width), "{after:?} {alone:?}");
}
```

PNG without a visible window: yes, through `zgx_gpu::GpuRenderer` offscreen: create it at `(width * scale, height * scale)`, `set_scale_factor(scale)`, install the app's fonts and scene text, run `ui.prepare_frame()` + `scene.flush()`, `gpu.render(&scene, &damage_or_rects)`, then `gpu.readback()` returns RGBA bytes; encode them with the `png` crate (`.refs/zeron/apps/zgx/src/audit_shots.rs:78-102,155-192`). Zeron's `audit_shots.rs` does exactly this in an ignored test over a headless `TestApp` and crops to a target's bounds (`.refs/zeron/apps/zgx/src/audit_shots.rs:172-193,199-217`); the app already depends on `png = "0.18"` (`.refs/zeron/apps/zgx/Cargo.toml:28`) and also saves RGBA through `surfaces::save_png` (`.refs/zeron/apps/zgx/src/plugins/surfaces.rs:147-160`). `Ui::snapshot`/`NodeHandle::snapshot` is a different path: it needs a host-installed `on_snapshot` callback and returns none in `TestApp` or outside a macOS window (`.refs/zgx/crates/zgx/src/widgets.rs:5550-5586`, `.refs/zgx/docs/agents/inspect.md:96`). Zeron's `src/appshots/` is the product's screen-capture staging/PNG decode/trim code, not a headless view renderer (`.refs/zeron/apps/zgx/src/appshots/mod.rs:109-179`).

`.refs/zeron/apps/zgx/src/audit_shots.rs:158-160,188-192`:
```rust
let all = [zgx::scene::Rect { x: 0., y: 0., width: w, height: h }];
gpu.render(&app.ui.scene.borrow(), &all).map_err(|e| format!("render: {e:?}"))?;
let mut rgba = gpu.readback().map_err(|e| format!("readback: {e:?}"))?;
```
```rust
let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), cw, ch);
encoder.set_color(png::ColorType::Rgba);
encoder.set_depth(png::BitDepth::Eight);
let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
writer.write_image_data(&cropped).map_err(|e| e.to_string())?;
```

## 12. Syntax highlighting

`zeron-syntax` is a tree-sitter highlighter: call `highlight(HighlightRequest { source, path, fence_tag })` -> `Result<HighlightedDocument, HighlightError>`; `HighlightedDocument { language, lines: Vec<Vec<HighlightSpan>> }` stores per-line spans, each `HighlightSpan { range: Range<usize>, kind: HighlightKind }` relative to its line; `language_for_path` / `language_for_alias` detect a language, and `highlight_with_limits` takes `HighlightLimits` (default 1 MiB source, 200k spans) and an optional cancellation flag (`.refs/zeron/crates/syntax/src/lib.rs:5-20,113-152,291-361,810,850`).

`.refs/zeron/crates/syntax/tests/quality.rs:5-12`:
```rust
fn document(source: &str, path: &str) -> HighlightedDocument {
    highlight(HighlightRequest {
        source,
        path: Some(path),
        fence_tag: None,
    })
    .unwrap()
}
```

Languages: `LanguageId` covers Rust, JavaScript, Jsx, TypeScript, Tsx, Python, Go, Json, Jsonc, Bash, Toml, Markdown, Html, Css, Yaml, C, Cpp, CSharp, Java, Kotlin, Swift, Ruby, Php, Sql, Lua, Luau, Dockerfile, Nix and Make (29 variants; `.refs/zeron/crates/syntax/src/lib.rs:23-54`), with Markdown/HTML/Dockerfile injection queries (`.refs/zeron/crates/syntax/src/lib.rs:363-375`). Dependencies: `thiserror`, `tree-sitter = 0.26.11`, `tree-sitter-highlight = 0.26.11`, and 26 pinned grammar crates (`.refs/zeron/crates/syntax/Cargo.toml:8-37`). Licence: MIT, workspace licence `MIT` with Zeron's `LICENSE` naming `Copyright (c) 2026 Wing` (`.refs/zeron/Cargo.toml:42`, `.refs/zeron/LICENSE:1-3`).

Turning the output into coloured spans: for each line, walk `span.range`, fill gaps with the default text colour, and map `span.kind` to a colour. Zeron's Rust receiver does exactly this (`syntax_color` maps each `HighlightKind` to a `ColorRole`, gaps to `CodeText`; `.refs/zeron/crates/mobile/src/layout/markdown.rs:549-605`), while Zeron's desktop Luau UI maps the same kind names to theme tokens `zeron.syntax.<kind>` (`.refs/zeron/apps/zgx/ui/ds/syntax/lex.luau:5-34`) and builds runs (`.refs/zeron/apps/zgx/ui/ds/git.luau:362-406`), then emits a `ui.rich` paragraph of `ui.span { text, color }` (`.refs/zeron/apps/zgx/ui/ds/git.luau:449-469`). In zgx Rust, emit the same segments with `rich_text()` + `text_span(..).text_color(..)` (`.refs/zgx/docs/rich-text.md:6-20`). Theme tokens for syntax in Zeron Dark are under `zeron.syntax.*` (`.refs/zeron/apps/zgx/ui/ds/themes/zeron-dark.json:125-136`).

## 13. Luau UI with a Rust host

The spike in `apps/desktop` implements the bridge described here: `apps/desktop/src/main.rs` is the Rust host, `apps/desktop/ui/app.luau` only draws, and `apps/desktop/src/main.rs:102-120` tests it headlessly. `apps/desktop/Cargo.toml:15-18` pins `zgx`, `zgx-desktop` and `zgx-script` to the same rev.

### 1. How a Rust binary hosts a Luau UI

Add `zgx-script` at the same git `rev` as the other zgx crates; its default features include `components`, `svg`, `png`, `jpeg`, `gif`, `webp` and `cjk-thai-words` (`.refs/zgx/crates/zgx-script/Cargo.toml:16-17`), and `inspect` is opt-in (`.refs/zgx/crates/zgx-script/Cargo.toml:77-81`). Create `ScriptHost::new(&cx.ui.runtime, path)`, register actions/shared state on it, call `host.reload()`, spawn `host.watch(Duration::from_millis(250))` on `cx.tasks` in debug builds, and render `host.view()` (`.refs/zgx/crates/zgx-script/examples/hot_reload.rs:26-46`, `.refs/zeron/apps/zgx/src/main.rs:809-813`, `apps/desktop/src/main.rs:87-92`). Scripts live in `ui/` beside the host (`apps/desktop/ui/app.luau`, strict `.luaurc`; Zeron's layout in `.refs/zeron/apps/zgx/README.md:111-125`, resolved by `ui_dir()`/`fallback_ui_dir()` at `.refs/zeron/apps/zgx/src/main.rs:1071-1110`). A release build compiles scripts to bytecode in a `build.rs` with `zgx_script::build::bundle("ui", "app")`, includes them with `include_bundle!("app")` and starts from `ScriptHost::bundled` (`.refs/zgx/docs/scripting.md:497-511`, `.refs/zgx/crates/zgx-script/src/bundle.rs:1-16`, `.refs/zgx/crates/zgx-desktop/examples/terminal.rs:289-290`). Zeron's host does not use `ScriptHost::bundled`; it ships the `ui/` folder as resources and locates it with `bundled_ui()` (`.refs/zeron/apps/zgx/src/main.rs:1290-1315`); its own "Not yet" list names release bundling as not done (`.refs/zeron/apps/zgx/ui/demos/files_snapshot.luau:6853`).

`.refs/zgx/crates/zgx-script/examples/hot_reload.rs:39-46`:
```rust
            // A failed first load shows its error; fixing the file recovers.
            let _ = host.reload();
            let watch = host.watch(Duration::from_millis(250));
            cx.tasks.spawn(async move {
                let _publish = publish;
                watch.await
            });
            cx.render(host.view());
```

`.refs/zgx/docs/scripting.md:500-506`:
```rust
// build.rs (zgx-script as a build-dependency)
fn main() {
    zgx_script::build::bundle("ui", "app").unwrap();
}
// the app
static UI: zgx_script::Bundle = zgx_script::include_bundle!("app");
let host = ScriptHost::bundled(&cx.ui.runtime, &UI, "app.luau");
```

### 2. Rust to Luau: shared values and lists

`ScriptHost::shared(key, initial)` returns a `Shared` signal; `Shared::set` publishes a whole value and reconciles equal parts (tables with an `id` field match by id, others by position), so a rebuilt model only notifies the parts that changed (`.refs/zgx/docs/reference/state.md:60-72`, `.refs/zgx/crates/zgx-script/src/value.rs:3238-3249`). Scripts read it with `ui.shared(key, initial)` as a read-only `State<T>`; a text template `"{key}"` or a function `state:get()` follows writes without rebuilding the script (`.refs/zgx/docs/reference/state.md:61-64,72-78`, `.refs/zgx/docs/reference/text.md:29-34`). For one list entry without republishing the list, Rust uses `Shared::upsert`, `Shared::upsert_at` or `Shared::remove_rows` by a string row key (`.refs/zgx/crates/zgx-script/src/value.rs:3250-3274`); from Luau, `state:set_key(path, value)` copies only the changed path and shares the rest (`.refs/zgx/docs/reference/state.md:89,101`). Zeron publishes shared state from `src/themes.rs` (`themes.rs:33-42,61-63`), `src/chat.rs` (`chat.rs:913-920,3726-3727`), `src/sessions.rs` (`sessions.rs:601,885-893`), and its scripts read it in `ui/screens/chat/shared.luau:19-27`; Zeron did not call `Shared::upsert` (its rebuilds rely on `set`'s reconciliation).

`.refs/zgx/crates/zgx-script/src/value.rs:3244-3261`:
```rust
impl Shared {
    /// Sets the value, keeping the current one's parts where they are
    /// equal; whether anything changed.
    pub fn set(&self, value: Value) -> bool {
        set_reconciled(&self.0, value)
    }
    /// `rows` written into the list it holds by their `key` field (a
    /// string), one pass over the list: a row whose key the list has
    /// replaces the first row of that key where it is (its equal parts
    /// kept), the others are added at the end in the order given, and of
    /// two rows given with one key the last is written. What a model
    /// diffed elsewhere publishes: only the rows that changed. Whether
    /// anything changed. Holding nothing (`nil`) yet, it becomes a list of
    /// them; an error, writing nothing, if it holds something else or a row
    /// has no string at `key`.
    pub fn upsert(&self, key: &str, rows: Vec<Value>) -> Result<bool, String> {
        upsert_rows(&self.0, key, rows)
    }
```

`.refs/zeron/apps/zgx/src/chat.rs:917-920`:
```rust
        session: host.shared("chat.session", Value::Nil),
        messages: host.shared("chat.messages", Value::List(Rc::from([]))),
        subagents: host.shared("chat.subagents", Value::List(Rc::from([]))),
        draft: host.shared("chat.draft", draft_value("", "")),
```

### 3. Luau to Rust: host calls

Synchronous, value-returning calls use `ScriptHost::function(name, |arg| Value)` and `ui.call_sync(name, arg)`; they run on the UI thread and return plain data, so they are for quick reads of host-owned data (`.refs/zgx/crates/zgx-script/src/lib.rs:3315-3333`, `.refs/zgx/crates/zgx-script/types/zgx.d.luau:25547`, `.refs/zgx/docs/benchmarking.md:245-250`). Fire-and-forget calls use `ScriptHost::action(name, |arg| ...)` with `ui.action(name, arg)` bound to a handler or `ui.invoke(name, arg)` from any function (`.refs/zgx/crates/zgx-script/src/lib.rs:3280-3295`, `.refs/zgx/docs/reference/state.md:103-114`). Calls that return a result later use `ScriptHost::async_action(name, |arg| async { Ok(value) })` and `ui.call(name, arg)`; the promise is read with `p:after(on_value, on_error)`, tracked `p.done`/`p.value`/`p.error`, or `p:await()` inside `ui.task` (`.refs/zgx/crates/zgx-script/src/lib.rs:3358-3381`, `.refs/zgx/docs/reference/state.md:115-144`). Zeron uses all three: `host.function("chat.reply_blocks", ...)` called by `ui.call_sync("chat.reply_blocks", id)` (`src/chat.rs:391-393`, `ui/ds/transcript.luau:669-676`), `host.async_action("themes.import", ...)` (`src/themes.rs:69-78`), and `ui.call("account.sign_in", kind):after(...)` (`ui/account/auth.luau:32-40`).

`apps/desktop/ui/app.luau:5,32,52,77`:
```luau
local ROW_COUNT = ui.call_sync("rows.count") :: number
...
		on_click = ui.action("workspace.select", props.name),
...
	ui.call("slow.echo", "ping"):after(function(value: unknown)
...
	local line = ui.call_sync("rows.text", i) :: string
```

`apps/desktop/src/main.rs:29-36,44-54,57-70`:
```rust
    host.function("rows.count", move |_| Value::Num(count as f64));
    {
        let rows = rows.clone();
        host.function("rows.text", move |arg| {
            let index = arg.as_f64().map_or(0, |n| n.max(1.) as usize - 1);
            rows.get(index)
                .map_or(Value::Nil, |text| Value::from(text.as_str()))
        });
    }
...
        host.action("workspace.select", move |arg| {
            let Value::Str(name) = arg else {
                return;
            };
            if !WORKSPACES.iter().any(|known| *known == name.as_ref()) {
                return;
            }
            workspace.set(Value::from(name.as_ref()));
            let next = counter.with_untracked(|value| value.as_f64().unwrap_or(0.)) + 1.;
            counter.set(Value::Num(next));
        });
...
    host.async_action("slow.echo", move |arg| async move {
        let label = match arg {
            Value::Str(text) => text.to_string(),
            Value::Num(number) => number.to_string(),
            _ => "?".to_string(),
        };
        let answer = off_thread(move || {
            std::thread::sleep(Duration::from_millis(300));
            format!("{label} done")
        })
        .await
        .unwrap_or_else(|| "stopped".to_string());
        Ok(Value::from(answer.as_str()))
    });
```

### 4. A Rust background-thread result reaching the script

`ScriptHost::async_action`'s future runs on the window's tasks (main thread, so it need not be `Send`), and its docs say to hand blocking work to a thread and await its answer with `zgx::task::latest` (`.refs/zgx/crates/zgx-script/src/lib.rs:3358-3363`). The helper spawns `std::thread`, sends the result into `zgx::task::latest::<T>()`, awaits `recv()`, and the async action resolves with that `Value`; the script's `ui.call(...)` promise then settles through `:after`/`:await()` (`.refs/zeron/apps/zgx/src/themes.rs:15-21,69-78`, `.refs/zeron/apps/zgx/src/chat.rs:4697-4705`, `.refs/zeron/apps/zgx/src/auth.rs:938-946`). Our host and script do the same (`apps/desktop/src/main.rs:10-16,57-70`, `apps/desktop/ui/app.luau:51-55`); `apps/desktop/src/main.rs:104-119` waits for `"slow: ping done"`, proving the 300 ms sleep ran off the UI thread. Convert `Value` arguments to owned `String` before moving them into the thread: `Value` holds `Rc`s and is not `Send` (`apps/desktop/src/main.rs:58-65`).

`.refs/zeron/apps/zgx/src/themes.rs:15-21`:
```rust
async fn off_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tell, mut heard) = zgx::task::latest::<T>();
    std::thread::spawn(move || {
        tell.send(work());
    });
    heard.recv().await
}
```

### 5. `ui.list`: rows, keys, sticky, scrolling, selection, colours

Give `ui.list` `count` and `row` (or `data` + `key`); `heights` supplies each row's height and is required for `sticky`; `measured = true` measures wrapped rows as they mount, with `height` as the estimate and optional `estimate` for the offscreen scrollbar (`.refs/zgx/docs/reference/scrolling.md:37-65`, `.refs/zgx/crates/zgx-script/src/node.rs:7260-7290`). `key` keeps a row with its item across inserts/removals (not with `sticky`) (`.refs/zgx/docs/reference/scrolling.md:40`). `sticky` takes 1-based row indices that pin to the top, each pushed up by the next; it is built as an overlay row over the virtualized list by `sticky_in_charge`/`sticky_list` (`.refs/zgx/docs/reference/scrolling.md:47-48`, `.refs/zgx/crates/zgx-script/src/lower.rs:10245-10301`). A row is scrolled into view through a `ref` element: `el:scroll_to_row(i, { align = "start" | "center" | "end" | "nearest" })` (`.refs/zgx/docs/reference/scrolling.md:94-115`). Reading the top: `el:scroll_info()` returns `{ offset, range, at_start, at_end }`; no direct first-visible-row getter was found, so compute it from `offset` and your `heights` (`.refs/zgx/docs/reference/scrolling.md:92`). Text selection across rows: put `selectable = true` on the list/ancestor; selection survives recycled rows, `row_text` supplies plain text for copy/select-all over unmounted rows, and `on_copy` receives `{ text, html, leaves, rows }` (`.refs/zgx/docs/reference/text.md:253-259`, `.refs/zgx/docs/reference/scrolling.md:19,306`). A row with several text colours is `ui.rich` with `ui.span { "text", color = ... }` (`.refs/zgx/docs/reference/text.md:56-75`, `.refs/zeron/apps/zgx/ui/ds/git.luau:465-468`). Our `apps/desktop/ui/app.luau:10-17,57-89,126-138` builds 20 000 rows with `heights`, `sticky`, fixed `ROW_HEIGHT`, and a hover tween; Zeron's `ds/git_changes.luau:377-389,698-714` computes sticky file rows and feeds them to its list.

`apps/desktop/ui/app.luau:57-89`:
```luau
local function row(i: number): Node
	local hovered = ui.use_state(false)
	local header = (i - 1) % HEADER_EVERY == 0
	local base = if header then "#1f2937" else "#0d1117"
	local hot = if header then "#2d3b4f" else "#1c2430"
	local background = ui.tween(hovered, { from = base, to = hot, duration = 120 })
	if header then
		local n = math.floor((i - 1) / HEADER_EVERY) + 1
		return ui.row {
			w_full = true,
			h = ROW_HEIGHT,
			px = 12,
			items = "center",
			bg = background,
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
			ui.text { `file {n}`, font = "mono", text_size = 13, weight = 700, color = "#e6edf3" },
		}
	end
	local line = ui.call_sync("rows.text", i) :: string
	return ui.row {
		w_full = true,
		h = ROW_HEIGHT,
		px = 12,
		items = "center",
		bg = background,
		on_hover = function(inside: boolean)
			hovered:set(inside)
		end,
		ui.text { id = `row-{i}`, line, literal = true, font = "mono", text_size = 13, color = "#c9d1d9" },
	}
end
```

`.refs/zeron/apps/zgx/ui/ds/git.luau:465-468`:
```lua
	for k, r in runs_of do
		base[k] = ui.span { r.text, color = r.color, literal = true }
	end
	return ui.rich(base)
```

### 6. Animation: tween, spring, anime

`ui.tween(state, opts)` and `ui.spring(state, opts)` are declarative bindings that ease any property in Rust as the state changes, with `duration` in ms (tween default 250), `ease` (default `"out(3)"`), and optional `from`/`to`; `ui.loop(opts)` cycles; `anime.animate(targets, params)` handles keyframes/timelines/animations with `duration`, `ease`, `delay`, `stagger` and callbacks, and runs in the Rust engine (`.refs/zgx/docs/reference/anime.md:1-22,129-136,138-174`). For an element that appears/leaves, `ui.presence(value, build, { enter, exit, mode, initial, layout })` plays anime.js enter/exit parameters, and `ui.each(..., { animate, enter, exit, initial })` does the same for rows (`.refs/zgx/docs/scripting.md:170,343-366`). Zeron wraps tween/spring for reduced motion in `ui/ds/motion.luau:47-53`, uses `ui.tween(..., { duration = 120 })` and `motion.spring` in `ui/ds/checkbox.luau:48-53`, and `anime.animate` in `ui/ds/file_viewer.luau:215`.

`.refs/zgx/docs/reference/anime.md:147-153`:
```lua
anime.animate(".row", {
	opacity = { 0, 1 },
	x = { -12, 0 },
	delay = anime.stagger(60),
	duration = 400,
	ease = "outQuint",
})
```

`.refs/zgx/docs/reference/anime.md:165-170`:
```lua
	ui.div {
		h = 40,
		rounded = 8,
		bg = ui.tween(open, { from = "#232e40", to = "#5b8def", duration = 300 }),
		x = ui.spring(open, { from = 0, to = 24 }),
	},
```

`.refs/zeron/apps/zgx/ui/ds/checkbox.luau:48-53`:
```lua
			opacity = ui.tween(ui.computed(function(): number
				return if on() and not mixed() then 1 else 0
			end), { duration = 120 }),
			scale = motion.spring(ui.computed(function(): number
				return if on() and not mixed() then 1 else 0.5
			end), { stiffness = 520, damping = 26 }),
```

### 7. Design tokens and themes in Luau

Declare app tokens with `ui.theme.tokens { app = { card = "{surface.raised}" } }` in terms of standard tokens; elements use token strings like `bg = "$surface.raised"`, which Rust interns and follows across theme switches without calling the script (`.refs/zgx/docs/scripting.md:515-540,548-551`). Themes come from JSON (`ui.theme.load("brand.json")`), Luau (`ui.theme.register`), or a typed path table (`ui.tokens`); switch with `ui.theme.set(name)` / `ui.theme.current:set(name)` / `ui.theme.default(name)`, and follow the system with `ui.theme.follow_system({ dark = ..., light = ... })` (`ui.theme.follow_system(false)` stops) (`.refs/zgx/docs/scripting.md:538-550`). `ui.variants { base, variants, compound, defaults }` is the shadcn-style recipe (axes are names, states or functions); `ui.theme.strict("warn" | "error" | "off")` enables the design lint, which reports hard-coded colours/spacing/radii/type/shadows with the nearest token and accepts deliberate exceptions through `ui.raw(value, "why")` (`.refs/zgx/docs/reference/design.md:14-25,72-95`). Worked example: Zeron's `ui/ds/button.luau:1-61,88-100` defines and applies a `ui.variants` recipe; `ui/ds/tokens.luau:3-15,415-426` declares `zeron.*` tokens, loads `zeron-dark.json`/`zeron-light.json` and calls `ui.theme.follow_system`; `ui/app.luau:6` turns on `ui.theme.strict("warn")`; theme switching in `ui/screens/onboarding/actions.luau:224-233` calls `follow_system` or `ui.theme.current:set`.

`.refs/zeron/apps/zgx/ui/ds/button.luau:1-10`:
```lua
local recipe = ui.variants {
	base = {
		items = "center",
		justify = "center",
		gap = "$space.2",
		font = "$font.sans",
		weight = "$font.weight.medium",
		cursor = "pointer",
		disabled = { opacity = 0.4 },
	},
```

`.refs/zeron/apps/zgx/ui/ds/button.luau:88-100`:
```lua
return function(props: Props): Node
	local p = table.clone(props) :: any
	p.variants = recipe { tone = props.tone, size = props.size, shape = props.shape, icon = props.icon }
	p.tone, p.size, p.shape, p.icon, p.busy, p.tooltip_side = nil, nil, nil, nil, nil, nil
	if props.tooltip ~= nil then
		p.tooltip = Tooltip.of(props.tooltip)
	end
	if p.tooltip and (props :: any).tooltip_side ~= nil and p.tooltip_placement == nil then
		p.tooltip_placement = icon_button.placement((props :: any).tooltip_side)
	end
	local given = props.busy
	if given == nil then
		return ui.button(p)
	end
```

`.refs/zeron/apps/zgx/ui/ds/tokens.luau:415-426`:
```lua
	ui.theme.load("ds/themes/zeron-dark.json")
	ui.theme.load("ds/themes/zeron-light.json")
	local palettes = require("@self/palettes")
	local ok, own = pcall(require, "@app/theme")
	if ok then
		ui.effect(function()
			palettes.wear(palettes.slots(own))
		end)
	else
		palettes.wear(nil)
	end
	ui.theme.follow_system(palettes.scheme)
```

### 8. Keyboard shortcuts and focus in Luau

Declare app-level shortcuts as `ui.command { id, title, menu, key, run, reserved }`; each becomes a menu item and shortcut (menu shortcuts work wherever focus is, except a focused page/terminal until `reserved = true`), keys can be states/functions, and `ui.shortcut_owner(key)` reports conflicts (`.refs/zgx/docs/scripting.md:242`). Inside a node, `on_key` receives `{ key, code, shift, ctrl, alt, meta, cmd, repeat, editing }`; return `true` to consume it, and check `e.editing` so a bare single-letter shortcut yields while a text field has focus (`.refs/zgx/docs/reference/events.md:55,315`). Keys go to the focused node and its ancestors, or to the app root when nothing is focused; `on_focus`/`on_blur` observe focus, plain nodes take focus with `focusable = true`, and `el:focus()`/`el:blur()` (through a `ref`) move it (`.refs/zgx/docs/reference/events.md:57,228-236,315`). Zeron declares its shell shortcuts with `ui.command` (`ui/screens/shell/init.luau:239-255`), handles root shortcuts in `on_key` and guards bare `"i"` with `not (e.editing or ...)` (`ui/screens/shell/init.luau:365-381`).

`.refs/zeron/apps/zgx/ui/screens/shell/init.luau:239-252`:
```lua
			ui.command {
				id = k.id,
				title = keys.title(k),
				menu = k.menu,
				key = keys.key(k.id),
				reserved = k.reserved,
				run = function()
					local sidebar: any = boundary.load("@app/screens/shell/sidebar")
					if sidebar and sidebar.key_pressed then
						sidebar.key_pressed(jump)
					end
					run()
				end,
			}
```

`.refs/zeron/apps/zgx/ui/screens/shell/init.luau:374-381`:
```lua
			if e.key == "i" and not (e.editing or e.shift or e.cmd or e.alt or e.ctrl or e.meta or e["repeat"]) then
				local name = route.current:peek().name
				if name == "session" or name == "home" then
					local shared: any = boundary.load("@app/screens/chat/shared")
					if shared and shared.focus then
						shared.focus:add(1)
						return true
					end
```

### 9. Tooling

- `zgx lint <file-or-dir>...` (also `--rules`, `--format json`): reads source only, needs no `luau-lsp`, prints `file:line:col: warning[rule]: ...`, exits 1 on findings (`scripting.md:82-90,131`, `.refs/zgx/crates/zgx-script/src/bin/zgx.rs:698-770`). Install the CLI from the pinned checkout with `cargo install --path crates/zgx-script --bin zgx` or run it with `cargo run -p zgx-script --bin zgx --` (`.refs/zgx/docs/scripting.md:63-68`, `.refs/zgx/AGENTS.md:23`); Zeron installs from git with `--features inspect` for devtools (`.refs/zeron/apps/zgx/README.md:265-268`).
- `zgx check <file-or-dir>...`: runs `luau-lsp analyze` with zgx's bundled definitions, strict mode/new solver, and exits 3 when `luau-lsp` is missing; `luau-lsp` must be on `PATH` or set via `LUAU_LSP` (`.refs/zgx/docs/scripting.md:63-80`, `.refs/zgx/crates/zgx-script/src/check.rs:26-30,100-107`). It also supports `--nonstrict` (`.refs/zgx/crates/zgx-script/src/bin/zgx.rs:640-681`).
- `zgx test [<app-dir>] [<filter>]`: runs `*.test.luau` files headless, each in its own VM, and exits 1 on failure; test files get `test`, `mount`, `expect`, and an app object with `click`, `type`, `key`, `frames`, `wait`, `state`, `error` and the rest (`.refs/zgx/docs/scripting.md:439-470`, `.refs/zgx/crates/zgx-script/src/bin/zgx.rs:248-283`). Zeron tests its Luau UI in `ui/tests/*.test.luau`, mounting fixtures with `mount()` and driving them with `app:resize`, `app:frames`, `app:click`, `app:tree` and `expect` (`.refs/zeron/apps/zgx/ui/tests/shell_in_place.test.luau:38-60`, `.refs/zeron/apps/zgx/ui/tests/shell_keyboard.test.luau:1-27`); its CI runs `zgx test ui` (`.refs/zeron/scripts/ci/test-zgx.sh:21-32`). Zeron's Rust host tests use `zgx_script::testing::TestApp` (`.refs/zeron/apps/zgx/src/shell_tests.rs:12-18`).
- `zgx inspect <command>`: needs a running app serving devtools (`zgx-run --inspect ...`, or a host that sets `ZGX_INSPECT_SOCKET=1` and calls `zgx_script::inspect::prepare()`/`serve`, with the CLI built with `--features inspect`); commands include `list`, `tree`, `node`, `state`, `errors`, `frames`, `snapshot`, `click`, `type`, `key`, `scroll`, `wait` (`.refs/zgx/docs/agents/inspect.md:1-13,35-55,128-145`, `.refs/zeron/apps/zgx/README.md:263-266`, `.refs/zeron/apps/zgx/src/main.rs:814-816,836-845`).

`.refs/zgx/docs/scripting.md:63-68`:
```sh
cargo install --path crates/zgx-script --bin zgx   # or: cargo run -p zgx-script --bin zgx --
zgx check app.luau          # a file
zgx check examples/notes    # every .luau file under a directory
```

`.refs/zeron/scripts/ci/test-zgx.sh:24-26`:
```sh
    cd "$root/apps/zgx"
    status=0
    "$zgx" test ui 2>&1 | tee "$log" | grep -vE '^warning: Luau was built with its asserts' || status=$?
```

### 10. Zeron design-system files closest to Reviu

- File tree: `.refs/zeron/apps/zgx/ui/ds/file_tree.luau` — virtualized project tree, file icons, status marks, context menus, drag/drop and sticky overlay (`.refs/zeron/apps/zgx/ui/ds/file_tree.luau:2415-2432`).
- File icons: `.refs/zeron/apps/zgx/ui/ds/file_icons.luau` — name/extension/folder to SVG icon lookup, with `.refs/zeron/apps/zgx/ui/ds/file_icons_map.luau:1`.
- Changed files: `.refs/zeron/apps/zgx/ui/ds/git_changes.luau` — changed-file/diff row model, additions/deletions, fold/filter/search and sticky file headers (`:370-395,698-714`).
- Code or diff view: `.refs/zeron/apps/zgx/ui/ds/git.luau` — diff line runs, syntax colour spans and comments; `.refs/zeron/apps/zgx/ui/ds/code_view.luau` — line/wrap/fold/window model; `.refs/zeron/apps/zgx/ui/ds/file_viewer.luau` — file viewer and modes.
- Command palette: `.refs/zeron/apps/zgx/ui/ds/command_palette.luau` — command/session picker with sections, icons, shortcuts and keyboard handling.
- Context menu: `.refs/zeron/apps/zgx/ui/ds/context_menu.luau` — right-click/submenu/confirm entries; item rendering in `.refs/zeron/apps/zgx/ui/ds/menu.luau`.
- Tabs: `.refs/zeron/apps/zgx/ui/ds/tabs.luau` — underline/pill tab component with spring selection and counts, plus `tab_strip.luau`.
- Tooltip: `.refs/zeron/apps/zgx/ui/ds/tooltip.luau` wraps literal text with a maximum width. Reviu passes a styled node to `tooltip` and keeps the accessible description on the control. Set `tooltip_delay` there in milliseconds, as in `command_palette.luau:1280`. The delay applies to the first hover. zgx handles moving between controls.
- File rows follow `.refs/zeron/apps/zgx/ui/ds/list_row.luau:34` for full-width square highlights.
- Restoring the diff follows `hold_on` in `.refs/zeron/apps/zgx/ui/ds/transcript.luau:1668`. Measure the row relative to the list and correct the offset by the difference. Use `on_resize` and `on_wheel` as in `file_tree.luau:2812,2492` to remeasure on resize and yield to user input.
- Toast: `.refs/zeron/apps/zgx/ui/ds/toast.luau` — toast stack with tones, durations, actions and keyboard/stacking behaviour.
- Button: `.refs/zeron/apps/zgx/ui/ds/button.luau` — `ui.variants` tone/size/shape/icon recipe with busy state and tooltip.
- Checkbox: `.refs/zeron/apps/zgx/ui/ds/checkbox.luau` — 16-point checkbox with mixed state, tween/spring animation and label/description.
- Sidebar: `.refs/zeron/apps/zgx/ui/ds/sidebar.luau` — grouped session/project sidebar, virtualized lists, menus, drag/drop, rail and title bar.
- Empty state: `.refs/zeron/apps/zgx/ui/ds/empty_state.luau` — icon/art, title, body, primary/secondary actions.
- Comment: `.refs/zeron/apps/zgx/ui/ds/comment.luau` — comment card/thread, actions, inline reply composer and selection menu.

## Not found and pitfalls

- **Pitfall: a canvas with a gradient rasterizes on the CPU at every new size.** A canvas draws as GPU quads only when every command is a solid fill of a box or circle, or a solid undashed stroke of a box, a circle or a line along an axis; one gradient, or its own `opacity` below 1, sends the whole canvas to the CPU rasterizer (`.refs/zgx/crates/zgx-gpu/src/lib.rs:13515-13560,24401-24590`). zgx keeps that raster only while the commands, size and scale stay equal, so a canvas drawn to its box rasterizes again on every frame of a window resize (Home's backdrop took 57 ms a frame at 1x and 250 ms at 2x). Draw solid shapes and get gradients from a `layer_shader` on the canvas (`.refs/zgx/docs/reference/media.md:171-173`), as Home's `BACKDROP` does. Two costs come with it: until the shader compiles, its layer composites as painted, without the shader (`.refs/zgx/crates/zgx-gpu/src/lib.rs:11376-11380`; uncached, about 200 ms on an M-series Mac, which Home covers by fading its backdrop in on its first mount of a run), and frames that show a layer shader go through wgpu instead of the direct Metal path (`.refs/zgx/crates/zgx-gpu/src/lib.rs:14785-14790`). A layer composites its own `opacity`, so fading the canvas that carries the shader keeps its quads. To test it, read `canvas_rasterizations` and `layer_repaints` from `GpuRenderer::render`: `canvas_quads` leaves out what a layer draws (`.refs/zgx/crates/zgx-gpu/src/lib.rs:3281-3297,9701-9720`).
- **Sticky rows in Rust `virtual_list`**: not found. Searched `sticky` in `.refs/zgx/crates/zgx/src/compose.rs` and `compose_variable.rs` (none); only `.sticky_top` for vertical `scroll` views (`.refs/zgx/crates/zgx/src/style.rs:1748`, `.refs/zgx/docs/layout.md:63`) and Luau `ui.list` sticky rows (`.refs/zgx/CHANGELOG.md:1542`) exist. Compute the header from the offset signal instead.
- **Rust `computed`/`memo`/`derived` helper**: not found in `reactive.rs` or `compose.rs`; only `Signal`, `text_signal`, `reactive_style` and effects. (`ui.computed` is a Luau scripting API, not Rust.)
- **List-handle getter for first visible row or scroll offset**: not found; `NodeHandle::scroll_extent` is `#[doc(hidden)]` (`.refs/zgx/crates/zgx/src/compose.rs:12630-12633`). Keep the offset `Signal<f32>` you pass in, or use `VariableHeights::row_at`.
- **Perf numbers for 14 000 or 200 000 rows**: not found; docs report 100 000-row scenes (`.refs/zgx/docs/benchmarking.md:23,76,78`), and tests cover 200 000 (`.refs/zgx/crates/zgx/tests/find_in_page.rs:136`) and 1 000 000 rows bounded (`.refs/zgx/crates/zgx/src/virtual_list.rs:71`).
- **`on_scroll` callback on `virtual_list`**: not found; only `.on_start`, `.on_end`, `.on_at_end` (`.refs/zgx/crates/zgx/src/compose.rs:1315-1341`) and the offset signal.
- **Syntax highlighting/tokenizer API**: not found; use `rich_text` spans with colours.
- **Documented headless Rust run for `Application::run`**: not found. Headless examples use `Ui::new` + `prepare_frame` (`.refs/zgx/docs/composition.md:440-454`); `TestApp` is `zgx-script`/Luau (seen in Zeron tests). We checked the spike by launching `target/debug/reviu`.
- **Pitfall from deliverable A**: no `[patch.crates-io]` block was needed. With plain git deps pinned by `rev` (`apps/desktop/Cargo.toml:15-18`), cold `cargo build -p reviu-desktop` took **52.31 s real** on Rust 1.100.0 / macOS arm64; `./check.sh` passed after `Cargo.lock` was updated. Adding `zgx-script` later took 38.83 s cold and 2.54 s incremental on the same machine. `.refs/zgx/docs/getting-started.md:28` says the base git build works as-is and the patches are optional platform fixes.
- **Pitfall**: `./check.sh` runs clippy/tests with `--locked` (`check.sh:7-8`), so after any manifest change run an unlocked `cargo build`/`cargo test` once or `--locked` fails. The Luau bridge spike removed the unused `reviu-core` and `zgx-components` dependencies from `apps/desktop/Cargo.toml`; `zgx`, `zgx-desktop` and `zgx-script` are the only ones left.
- **Pitfall**: `ViewHandle::find` returns `Option<NodeId>`, not a `NodeHandle` (`.refs/zgx/crates/zgx/src/compose.rs:12676-12677`); use `.on_mount(|handle| ...)` to keep a `NodeHandle` for `scroll_to_row`.
- **Rust tween/spring/easing API**: not found. Searched `tween`, `spring`, `animate`, `ease` in `.refs/zgx/crates/zgx/src`; `ui.tween`/`ui.spring`/`anime` are Luau-only (`.refs/zgx/docs/reference/anime.md:1-12`), and Rust only has the motion tokens (`.refs/zgx/docs/styling.md:419`) plus `FrameClock` (`.refs/zgx/docs/application.md:203-219`).
- **`.selected(..)` style variant**: not found in `style.rs` or `compose.rs`; use `reactive_style`/`reactive_interaction` with `selection.item` (`.refs/zgx/docs/styling.md:278-290,413`).
- **Rust `View::on_key` method**: not found; only the Luau `on_key` property (`.refs/zgx/docs/reference/events.md:15,55`). Rust uses `.on_event` + `InputEvent::KeyDown` or `Keymap`/`on_action` (`.refs/zgx/crates/zgx/src/compose.rs:1972-1977`, `.refs/zgx/docs/actions.md:1-28`).
- **Icon font / Phosphor package**: not found. Searched `icon font`, `phosphor`, `IconFont` and `icon` across `.refs/zgx/crates/zgx/src` and `.refs/zeron`; zgx icons are SVG (`SvgData`, `svg`, `.refs/zgx/crates/zgx/src/svg.rs:25-88`, `.refs/zgx/crates/zgx/src/compose.rs:4097-4112`), and Zeron ships its own SVG strings/files (`.refs/zeron/apps/zgx/ui/ds/icon.luau:143-176`, `.refs/zeron/apps/zgx/ui/ds/icon_svgs.luau:1`).
- **zgx theme file for GitHub Light**: not found; only `zeron-dark.json` and `zeron-light.json` exist under `.refs/zeron/apps/zgx/ui/ds/themes`. GitHub Light exists as a palette seed in `.refs/zeron/crates/theme/src/builtins.rs:560-595` and is converted at runtime by `.refs/zeron/apps/zgx/ui/ds/palettes.luau:173-350`; the table above resolves those values.
- **`read_pixels` or built-in headless PNG export**: not found under that name. `.refs/zgx/crates/zgx-gpu` exposes `GpuRenderer::readback()` (used at `.refs/zeron/apps/zgx/src/audit_shots.rs:160`), and PNG encoding needs the `png` crate (`.refs/zeron/apps/zgx/Cargo.toml:28`); `Ui::snapshot` needs a host-installed snapshotter (`.refs/zgx/crates/zgx/src/widgets.rs:5550-5586`), which `TestApp` does not provide (`.refs/zgx/docs/agents/inspect.md:96`).
- **Headless view renderer in Zeron's `appshots`**: not found. Searched `TestApp|GpuRenderer|readback|png|screenshot|capture` in `.refs/zeron/apps/zgx/src/appshots/*.rs`; it is the product's screen-capture decode/trim/stage code (`.refs/zeron/apps/zgx/src/appshots/mod.rs:109-179`). The offscreen test renderer is `.refs/zeron/apps/zgx/src/audit_shots.rs:78-193`.
- **Headless `Application::run` / built-in offscreen screenshot command**: still not found; use `Ui::new` + `GpuRenderer` + `readback` as above.
- **Zeron compiling scripts into its binary (`ScriptHost::bundled`)**: not found in Zeron's host; searched `include_bundle|ScriptHost::bundled|build::bundle` in `.refs/zeron` (only the "Not yet" note at `.refs/zeron/apps/zgx/ui/demos/files_snapshot.luau:6853`). Zeron ships the `ui/` folder as resources and locates it with `bundled_ui()` (`.refs/zeron/apps/zgx/src/main.rs:1290-1315`). For a single-binary release use `zgx_script::build::bundle` + `include_bundle!` + `ScriptHost::bundled` (`.refs/zgx/docs/scripting.md:497-511`).
- **Direct "row at the top" getter for Luau `ui.list`**: not found; `el:scroll_info()` returns `{ offset, range, at_start, at_end }` (`.refs/zgx/docs/reference/scrolling.md:92`), and with `heights` you can compute the top row from `offset`. `ui.list` `sticky` requires `heights` (`ui.list sticky needs heights`, `.refs/zgx/crates/zgx-script/src/node.rs:7260-7262`); `count` plus `heights` is accepted, but `heights` is the row count (`.refs/zgx/crates/zgx-script/src/node.rs:7287-7290`, `.refs/zgx/crates/zgx-script/src/lower.rs:9766-9781`).
- **Trap from A (`zgx-script` values across threads)**: `Value` is not `Send` (it holds `Rc`-backed strings/lists); convert arguments to owned `String` before moving a closure to `std::thread::spawn` for `zgx::task::latest` (`.refs/zeron/apps/zgx/src/themes.rs:15-21`, `apps/desktop/src/main.rs:57-70`). `Value::from(String)` is not implemented; use `Value::from(text.as_str())` or `Value::Str(text.into())` (`.refs/zgx/crates/zgx-script/src/value.rs:941-957`).
- **Trap from A (`ui.use_state` ownership)**: `ui.use_state` is only valid inside a component, an `each` row or a `list` row (`.refs/zgx/docs/reference/state.md:64`); the five sidebar rows use `ui.component` (`apps/desktop/ui/app.luau:19-35`), while list rows call it directly (`apps/desktop/ui/app.luau:58`). The list `sticky` row is built as an overlay in addition to the row in the list (verified in the headless tree: list rows plus a separate `file 1` sticky node); keep the row builder stable so both copies match.
- **Tooling hit in A**: built `zgx` from the pinned checkout with `CARGO_PROFILE_DEV_DEBUG=0 cargo install --path crates/zgx-script --bin zgx --root /path/to/reviu/.refs/tools --debug --locked` in `.refs/zgx` (51.87 s real; binary `.refs/tools/bin/zgx`). `zgx lint apps/desktop/ui` printed `0 errors, 0 warnings in 1 file`; `zgx check apps/desktop/ui` exited 3 because `luau-lsp` is not installed (message in `.refs/zgx/crates/zgx-script/src/check.rs:26-30`). `zgx inspect` was not verified for the spike host: `apps/desktop` does not enable `inspect` or call `zgx_script::inspect::prepare()`/`serve`.
