use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
#[cfg(debug_assertions)]
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

use reviu_core::app::state::{Msg, Ports};
use reviu_core::ports::{
    AnswerStore, GuideStore, PullRequests, ReviewStore, SettingsStore, Threads,
};
use reviu_github::GitHubPullRequests;
use reviu_store::{FileConfigStore, FsStore};
use reviu_t3::T3Threads;
use zgx::theme::Appearance;
use zgx_desktop::{Application, Titlebar, WindowOptions};
use zgx_script::ScriptHost;

use cli::OpenInvocation;
use instance::{Claim, Incoming, Request, Target};

mod cli;
mod host;
mod instance;
#[cfg(target_os = "macos")]
mod login_path;
mod model;
mod project;
mod repository;
mod syntax;
mod update;

use host::install;

#[cfg(any(test, not(debug_assertions)))]
static UI: zgx_script::Bundle = zgx_script::include_bundle!("reviu");

#[cfg(debug_assertions)]
fn entry() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/app.luau")
}

fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let args: Vec<OsString> = std::env::args_os().collect();
    if args.get(1).is_some_and(|arg| arg == "__build-update") {
        update::build_update()?;
        return Ok(ExitCode::SUCCESS);
    }
    if args.get(1).is_some_and(|arg| arg == "installed") {
        let store = FsStore::default_location()?;
        let outcome = match args.get(2).and_then(|build| build.to_str()) {
            Some(build) if args.len() == 3 => instance::notify_installed(
                store.base(),
                build,
                &std::env::current_exe()?,
                update::installed_revision(),
            ),
            _ => Err("usage: reviu installed BUILD_ID".into()),
        };
        return Ok(report(outcome));
    }
    let launched_at_ms = u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX);
    #[cfg(target_os = "macos")]
    login_path::adopt();
    let cwd = std::env::current_dir()?;
    let vcs_dir = cli::workspace_directory(&args, &cwd);
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    let config = FileConfigStore::new(PathBuf::from(home).join(".reviu/config.toml"));
    let store = Arc::new(FsStore::default_location()?.with_config(config.clone()));
    let data_dir = store.base().to_path_buf();
    let patch_cache = reviu_store::default_cache_location()?.join("patches");
    let ports = Ports {
        vcs: repository::vcs(&vcs_dir, Some(&patch_cache)),
        reviews: store.clone() as Arc<dyn ReviewStore>,
        guides: store.clone() as Arc<dyn GuideStore>,
        answers: store.clone() as Arc<dyn AnswerStore>,
        threads: Arc::new(T3Threads::new()) as Arc<dyn Threads>,
        settings: store.clone() as Arc<dyn SettingsStore>,
        config: Arc::new(config),
        launcher: Arc::new(project::MacLauncher),
        vcs_for: Arc::new(repository::PathVcs::with_patch_cache(patch_cache)),
        pull_requests: Arc::new(GitHubPullRequests::new()) as Arc<dyn PullRequests>,
    };

    let thread = reviu_t3::current_thread();
    if args.get(1).is_some_and(|arg| arg == "guide") {
        let mut out = std::io::stdout();
        let mut err = std::io::stderr();
        return Ok(cli::run(args, &ports, &cwd, thread, &mut out, &mut err));
    }
    if args.get(1).is_some_and(|arg| arg == "feedback") {
        let mut input = std::io::stdin();
        let mut out = std::io::stdout();
        let mut err = std::io::stderr();
        return Ok(cli::run_with_input(
            args, &ports, &cwd, thread, &mut input, &mut out, &mut err,
        ));
    }
    if args.get(1).is_some_and(|arg| arg == "open") {
        return Ok(open(&args[2..], &cwd, &data_dir, thread, launched_at_ms));
    }

    let (_lock, listener) = match instance::claim(&data_dir) {
        Ok(Claim::Primary { lock, listener }) => {
            if let Err(error) = &listener {
                eprintln!("reviu: other launches cannot reach this window: {error}");
            }
            (Some(lock), listener.ok())
        }
        Ok(Claim::Running) => {
            let request = launch_request(cwd, Target::Project, thread, launched_at_ms);
            return Ok(report(instance::forward(&data_dir, &request, false)));
        }
        Err(error) => {
            eprintln!("reviu: other launches cannot reach this window: {error}");
            (None, None)
        }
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
            let desktop = install(&host, &cx.ui.runtime, ports, cwd, move || {
                matches!(themes.system_appearance(), Appearance::Dark)
            });
            desktop.attach_name_scene(&cx.ui.scene);
            host::install_selection(&host, &cx.ui);
            project::install(&host, cx.dialogs.clone(), &desktop);
            let window = cx.window.clone();
            desktop.on_request_close(move || window.request_close());
            let closing = desktop.clone();
            cx.on_close_requested(move || closing.close_requested());
            let activation = update::Stamp::embedded().map(|stamp| {
                desktop.resume_update_build();
                desktop.check_for_updates(stamp, update::FOCUS_CHECK_INTERVAL);
                let active = cx.ui.observe_window_active();
                let desktop = Rc::downgrade(&desktop);
                cx.ui.runtime.effect(move || {
                    if active.get()
                        && let Some(desktop) = desktop.upgrade()
                    {
                        desktop.check_for_updates(stamp, update::FOCUS_CHECK_INTERVAL);
                    }
                })
            });
            let shutdown = desktop.clone();
            cx.on_closed(move || {
                drop(activation);
                shutdown.shutdown();
                if let Some(bundle) = shutdown.restart_bundle()
                    && let Err(error) = update::relaunch_after_exit(
                        &bundle,
                        shutdown.reopen_after_restart().as_ref(),
                    )
                {
                    eprintln!("reviu: cannot restart Reviu: {error}");
                }
            });
            cx.tasks.spawn(desktop.clone().run());
            cx.tasks.spawn(desktop.clone().watch_project());
            cx.tasks.spawn(desktop.clone().watch_guide());
            if let Some(listener) = listener {
                let (sender, mut receiver) = zgx::task::latest::<Incoming>();
                let (installed, installs) = zgx::task::latest();
                let updating = desktop.clone();
                cx.tasks
                    .spawn(async move { updating.receive_installs(installs).await });
                let recorded = desktop.handoff_reporter();
                instance::serve(
                    listener,
                    sender,
                    installed,
                    move |checkout, thread, launched_at_ms| match store.save_handoff(
                        &checkout.repo_root,
                        &checkout.checkout_path,
                        thread,
                        launched_at_ms,
                    ) {
                        Ok(true) => recorded(Ok(checkout.repo_root.clone())),
                        Ok(false) => {}
                        Err(error) => recorded(Err(error)),
                    },
                );
                let opening = desktop.clone();
                let window = cx.window.clone();
                cx.tasks.spawn(async move {
                    while let Some(incoming) = receiver.recv().await {
                        window.set_minimized(false);
                        window.request_focus();
                        let outcome = project::open_requested(&opening, incoming.request).await;
                        let _ = incoming.reply.send(outcome);
                    }
                });
            }
            if let Ok(executable) = std::env::current_exe() {
                desktop.apply(Msg::SetGuideCommand(cli::guide_command(
                    &executable,
                    std::env::var_os("PATH").as_deref(),
                )));
            }
            desktop.start();
            let _ = host.reload();
            #[cfg(debug_assertions)]
            cx.tasks.spawn(host.watch(Duration::from_millis(250)));
            let view = cx.render(host.view());
            desktop.attach_find_scene(view, &cx.ui.scene);
        })?;
    Ok(ExitCode::SUCCESS)
}

fn open(
    args: &[OsString],
    cwd: &Path,
    data_dir: &Path,
    thread: Option<String>,
    launched_at_ms: u64,
) -> ExitCode {
    let (workspace, tab) = match cli::parse_open(args, cwd) {
        OpenInvocation::Open { workspace, tab } => (workspace, tab),
        OpenInvocation::Help => {
            cli::print_open_usage(&mut std::io::stdout());
            return ExitCode::SUCCESS;
        }
        OpenInvocation::Usage => {
            cli::print_open_usage(&mut std::io::stderr());
            return ExitCode::from(2);
        }
    };
    let started = !instance::running(data_dir);
    if started && let Err(error) = start_window(&workspace) {
        eprintln!("reviu: cannot start Reviu: {error}");
        return ExitCode::FAILURE;
    }
    let request = launch_request(workspace, Target::Workspace(tab), thread, launched_at_ms);
    report(instance::forward(data_dir, &request, started))
}

fn launch_request(
    path: PathBuf,
    target: Target,
    thread: Option<String>,
    launched_at_ms: u64,
) -> Request {
    let checkout = thread
        .as_ref()
        .and_then(|_| repository::checkout_location(&path).ok());
    Request {
        path,
        target,
        launched_at_ms: thread.as_ref().map(|_| launched_at_ms),
        thread,
        checkout,
    }
}

// The window outlives the command, which agents run and wait for, so it runs
// detached in its own process group.
fn start_window(cwd: &Path) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    Command::new(std::env::current_exe()?)
        .current_dir(cwd)
        .env_remove("T3CODE_THREAD_ID")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
}

fn report(outcome: Result<String, String>) -> ExitCode {
    match outcome {
        Ok(message) => {
            if !message.is_empty() {
                println!("reviu: {message}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("reviu: {error}");
            ExitCode::FAILURE
        }
    }
}
