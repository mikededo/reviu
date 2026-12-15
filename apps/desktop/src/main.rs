use zgx::{compose::prelude::*, text_layout::FontFamily};
use zgx_desktop::{Application, WindowOptions};

const ROW_HEIGHT: f32 = 20.;
const ROW_COUNT: usize = 20_000;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    Application::new()
        .window(WindowOptions {
            title: "Reviu".into(),
            width: 1100.,
            height: 720.,
            min_size: Some((760., 500.)),
            ..Default::default()
        })
        .run(|cx| {
            let offset = cx.ui.signal(0.);
            let sidebar = column()
                .w(240.)
                .shrink_0()
                .h_full()
                .p(12.)
                .gap(6.)
                .bg(rgb(0x161b22))
                .text_color(rgb(0xe6edf3))
                .text_size(13.)
                .child(text("Reviu").font_bold())
                .child(text("Workspace: spike"))
                .child(text("Files"))
                .child(text("Guide"))
                .child(text("Review"));

            let list = virtual_list(
                offset,
                ROW_HEIGHT,
                4,
                || ROW_COUNT,
                |index| index,
                |_, key, _| {
                    row()
                        .px(12.)
                        .h(ROW_HEIGHT)
                        .items_center()
                        .bg(rgb(if key % 2 == 0 { 0x0d1117 } else { 0x111820 }))
                        .child(
                            text(format!(
                                "{key:05}  fn line_{key}() -> usize {{ {key} }} // monospace row"
                            ))
                            .font_family(FontFamily::Monospace)
                            .text_size(13.)
                            .text_color(rgb(0xc9d1d9)),
                        )
                },
            )
            .w_full()
            .h_full()
            .min_w(0.)
            .grow()
            .scrollbar(true)
            .keyboard_navigation(true);

            cx.render(
                row()
                    .w_full()
                    .h_full()
                    .items_stretch()
                    .bg(rgb(0x0d1117))
                    .child(sidebar)
                    .child(list),
            );
        })
}
