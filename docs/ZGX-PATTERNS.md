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

## Not found and pitfalls

- **Sticky rows in Rust `virtual_list`**: not found. Searched `sticky` in `.refs/zgx/crates/zgx/src/compose.rs` and `compose_variable.rs` (none); only `.sticky_top` for vertical `scroll` views (`.refs/zgx/crates/zgx/src/style.rs:1748`, `.refs/zgx/docs/layout.md:63`) and Luau `ui.list` sticky rows (`.refs/zgx/CHANGELOG.md:1542`) exist. Compute the header from the offset signal instead.
- **Rust `computed`/`memo`/`derived` helper**: not found in `reactive.rs` or `compose.rs`; only `Signal`, `text_signal`, `reactive_style` and effects. (`ui.computed` is a Luau scripting API, not Rust.)
- **List-handle getter for first visible row or scroll offset**: not found; `NodeHandle::scroll_extent` is `#[doc(hidden)]` (`.refs/zgx/crates/zgx/src/compose.rs:12630-12633`). Keep the offset `Signal<f32>` you pass in, or use `VariableHeights::row_at`.
- **Perf numbers for 14 000 or 200 000 rows**: not found; docs report 100 000-row scenes (`.refs/zgx/docs/benchmarking.md:23,76,78`), and tests cover 200 000 (`.refs/zgx/crates/zgx/tests/find_in_page.rs:136`) and 1 000 000 rows bounded (`.refs/zgx/crates/zgx/src/virtual_list.rs:71`).
- **`on_scroll` callback on `virtual_list`**: not found; only `.on_start`, `.on_end`, `.on_at_end` (`.refs/zgx/crates/zgx/src/compose.rs:1315-1341`) and the offset signal.
- **Syntax highlighting/tokenizer API**: not found; use `rich_text` spans with colours.
- **Documented headless Rust run for `Application::run`**: not found. Headless examples use `Ui::new` + `prepare_frame` (`.refs/zgx/docs/composition.md:440-454`); `TestApp` is `zgx-script`/Luau (seen in Zeron tests). We checked the spike by launching `target/debug/reviu`.
- **Pitfall from deliverable A**: no `[patch.crates-io]` block was needed. With plain git deps pinned by `rev` (`apps/desktop/Cargo.toml:17-19`), cold `cargo build -p reviu-desktop` took **52.31 s real** on Rust 1.100.0 / macOS arm64; `./check.sh` passed after `Cargo.lock` was updated. `.refs/zgx/docs/getting-started.md:28` says the base git build works as-is and the patches are optional platform fixes.
- **Pitfall**: `./check.sh` runs clippy/tests with `--locked` (`check.sh:7-8`), so after any manifest change run an unlocked `cargo build`/`cargo test` once or `--locked` fails. Cargo also warns `unused dependency` for `reviu-core` and `zgx-components` in the throwaway spike because it references neither (`apps/desktop/Cargo.toml:16,19`); harmless, but do not add unused deps to the real app.
- **Pitfall**: `ViewHandle::find` returns `Option<NodeId>`, not a `NodeHandle` (`.refs/zgx/crates/zgx/src/compose.rs:12676-12677`); use `.on_mount(|handle| ...)` to keep a `NodeHandle` for `scroll_to_row`.
- **Rust tween/spring/easing API**: not found. Searched `tween`, `spring`, `animate`, `ease` in `.refs/zgx/crates/zgx/src`; `ui.tween`/`ui.spring`/`anime` are Luau-only (`.refs/zgx/docs/reference/anime.md:1-12`), and Rust only has the motion tokens (`.refs/zgx/docs/styling.md:419`) plus `FrameClock` (`.refs/zgx/docs/application.md:203-219`).
- **`.selected(..)` style variant**: not found in `style.rs` or `compose.rs`; use `reactive_style`/`reactive_interaction` with `selection.item` (`.refs/zgx/docs/styling.md:278-290,413`).
- **Rust `View::on_key` method**: not found; only the Luau `on_key` property (`.refs/zgx/docs/reference/events.md:15,55`). Rust uses `.on_event` + `InputEvent::KeyDown` or `Keymap`/`on_action` (`.refs/zgx/crates/zgx/src/compose.rs:1972-1977`, `.refs/zgx/docs/actions.md:1-28`).
- **Icon font / Phosphor package**: not found. Searched `icon font`, `phosphor`, `IconFont` and `icon` across `.refs/zgx/crates/zgx/src` and `.refs/zeron`; zgx icons are SVG (`SvgData`, `svg`, `.refs/zgx/crates/zgx/src/svg.rs:25-88`, `.refs/zgx/crates/zgx/src/compose.rs:4097-4112`), and Zeron ships its own SVG strings/files (`.refs/zeron/apps/zgx/ui/ds/icon.luau:143-176`, `.refs/zeron/apps/zgx/ui/ds/icon_svgs.luau:1`).
- **zgx theme file for GitHub Light**: not found; only `zeron-dark.json` and `zeron-light.json` exist under `.refs/zeron/apps/zgx/ui/ds/themes`. GitHub Light exists as a palette seed in `.refs/zeron/crates/theme/src/builtins.rs:560-595` and is converted at runtime by `.refs/zeron/apps/zgx/ui/ds/palettes.luau:173-350`; the table above resolves those values.
- **`read_pixels` or built-in headless PNG export**: not found under that name. `.refs/zgx/crates/zgx-gpu` exposes `GpuRenderer::readback()` (used at `.refs/zeron/apps/zgx/src/audit_shots.rs:160`), and PNG encoding needs the `png` crate (`.refs/zeron/apps/zgx/Cargo.toml:28`); `Ui::snapshot` needs a host-installed snapshotter (`.refs/zgx/crates/zgx/src/widgets.rs:5550-5586`), which `TestApp` does not provide (`.refs/zgx/docs/agents/inspect.md:96`).
- **Headless view renderer in Zeron's `appshots`**: not found. Searched `TestApp|GpuRenderer|readback|png|screenshot|capture` in `.refs/zeron/apps/zgx/src/appshots/*.rs`; it is the product's screen-capture decode/trim/stage code (`.refs/zeron/apps/zgx/src/appshots/mod.rs:109-179`). The offscreen test renderer is `.refs/zeron/apps/zgx/src/audit_shots.rs:78-193`.
- **Headless `Application::run` / built-in offscreen screenshot command**: still not found; use `Ui::new` + `GpuRenderer` + `readback` as above.
