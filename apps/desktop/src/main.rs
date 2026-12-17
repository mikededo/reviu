#[cfg(debug_assertions)]
use std::path::Path;
use std::sync::Arc;
#[cfg(debug_assertions)]
use std::time::Duration;

use reviu_core::app::state::Ports;
use reviu_core::ports::{GuideStore, ReviewStore, SettingsStore, Threads};
use reviu_store::FsStore;
use reviu_t3::T3Threads;
use zgx::theme::Appearance;
use zgx_desktop::{Application, Titlebar, WindowOptions};
use zgx_script::ScriptHost;

mod host;
mod model;
mod performance;
mod project;
mod repository;
mod syntax;

use host::install;

#[cfg(any(test, not(debug_assertions)))]
static UI: zgx_script::Bundle = zgx_script::include_bundle!("reviu");

#[cfg(debug_assertions)]
fn entry() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/app.luau")
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cwd = std::env::current_dir()?;
    let store = Arc::new(FsStore::default_location()?);
    let ports = Ports {
        vcs: repository::vcs(&cwd),
        reviews: store.clone() as Arc<dyn ReviewStore>,
        guides: store.clone() as Arc<dyn GuideStore>,
        threads: Arc::new(T3Threads::new()) as Arc<dyn Threads>,
        settings: store as Arc<dyn SettingsStore>,
    };

    Application::new()
        .window(WindowOptions {
            title: "Reviu".into(),
            width: 1100.,
            height: 720.,
            min_size: Some((760., 500.)),
            decorations: cfg!(target_os = "macos"),
            titlebar: Titlebar::Inset,
            ..Default::default()
        })
        .run(move |cx| {
            #[cfg(debug_assertions)]
            let host = ScriptHost::new(&cx.ui.runtime, entry());
            #[cfg(not(debug_assertions))]
            let host = ScriptHost::bundled(&cx.ui.runtime, &UI, "app.luau");
            host.window_chrome(
                cx.window_info.titlebar_area.clone(),
                cx.window_info.controls.clone(),
            );
            host.window_size(cx.viewport.clone());
            let themes = cx.ui.theme().clone();
            let desktop = install(&host, ports, cwd, move || {
                matches!(themes.system_appearance(), Appearance::Dark)
            });
            project::install(&host, cx.dialogs.clone(), desktop.clone());
            let closing = desktop.clone();
            cx.on_close_requested(move || closing.prepare_to_close());
            let shutdown = desktop.clone();
            cx.on_closed(move || shutdown.shutdown());
            cx.tasks.spawn(desktop.clone().run());
            let sampling = desktop.clone();
            let runtime = cx.ui.runtime.clone();
            cx.tasks.spawn(async move {
                sampling.performance.sample(runtime).await;
            });
            cx.tasks.spawn(desktop.clone().watch_project());
            desktop.start();
            let _ = host.reload();
            #[cfg(debug_assertions)]
            cx.tasks.spawn(host.watch(Duration::from_millis(250)));
            let view = desktop.performance.observe_input(host.view());
            cx.render(view);
        })
}
