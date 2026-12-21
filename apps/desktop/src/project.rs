use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::{Rc, Weak};

use reviu_core::app::state::CheckoutOutcome;
use reviu_core::ports::{Launcher, PortError};
use zgx_desktop::{FileDialogOptions, FileDialogs};
use zgx_script::{ScriptHost, Value};

use crate::host::{Desktop, UNSAVED_FEEDBACK, UNSAVED_GUIDE_RULES};
use crate::instance::{Request, Target};

const OPEN_PROJECT: &str = "project.open";
const SWITCH_PROJECT: &str = "project.switch";
const DIALOG_TITLE: &str = "Abrir proyecto…";
const NOT_A_REPOSITORY: &str = "La carpeta elegida no es un repositorio";
const NO_LONGER_A_REPOSITORY: &str = "La carpeta del proyecto ya no es un repositorio";
const DIALOG_FAILED: &str = "No se pudo abrir el selector de carpetas";
const OPEN_FAILED: &str = "No se pudo abrir el proyecto";

pub(crate) struct MacLauncher;

impl Launcher for MacLauncher {
    fn open_with(&self, app: &str, path: &Path) -> Result<(), PortError> {
        let output = Command::new("open").arg("-a").arg(app).arg(path).output()?;
        if output.status.success() {
            Ok(())
        } else {
            Err(PortError::CommandFailed {
                command: "open".to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            })
        }
    }
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemoryConfig(std::sync::Mutex<reviu_core::domain::config::Config>);

#[cfg(test)]
impl MemoryConfig {
    pub(crate) fn with_projects(projects: Vec<PathBuf>) -> Self {
        Self(std::sync::Mutex::new(reviu_core::domain::config::Config {
            projects,
            has_projects_key: true,
            ..Default::default()
        }))
    }
}

#[cfg(test)]
impl reviu_core::ports::ConfigStore for MemoryConfig {
    fn load(&self) -> Result<reviu_core::domain::config::Config, PortError> {
        Ok(self.0.lock().expect("config lock").clone())
    }

    fn discover(&self, _roots: &[PathBuf]) -> Result<Vec<PathBuf>, PortError> {
        Ok(Vec::new())
    }

    fn add_project(&self, path: &Path) -> Result<(), PortError> {
        let mut config = self.0.lock().expect("config lock");
        if !config.projects.iter().any(|project| project == path) {
            config.projects.push(path.to_path_buf());
            config.has_projects_key = true;
        }
        Ok(())
    }

    fn remove_project(&self, path: &Path) -> Result<(), PortError> {
        self.0
            .lock()
            .expect("config lock")
            .projects
            .retain(|project| project != path);
        Ok(())
    }

    fn seed_projects(&self, paths: &[PathBuf]) -> Result<bool, PortError> {
        let mut config = self.0.lock().expect("config lock");
        if config.has_projects_key {
            return Ok(false);
        }
        config.projects = paths.to_vec();
        config.has_projects_key = true;
        Ok(true)
    }
}

pub(crate) fn install(host: &ScriptHost, dialogs: FileDialogs, desktop: &Rc<Desktop>) {
    // The desktop keeps the host: the host must not keep the desktop.
    let desktop = Rc::downgrade(desktop);
    install_open(host, dialogs, desktop.clone());
    install_switch(host, desktop);
}

fn install_open(host: &ScriptHost, dialogs: FileDialogs, desktop: Weak<Desktop>) {
    host.async_action(OPEN_PROJECT, move |_arg| {
        let dialogs = dialogs.clone();
        let desktop = desktop.clone();
        async move {
            let Some(_guard) = desktop
                .upgrade()
                .and_then(|desktop| desktop.begin_interactive_open())
            else {
                return Ok(Value::Bool(false));
            };
            let chosen = dialogs
                .open_folder(FileDialogOptions::new(DIALOG_TITLE))
                .await
                .map_err(|_| DIALOG_FAILED.to_string())?;
            let Some(path) = chosen else {
                return Ok(Value::Bool(false));
            };
            let Some(desktop) = desktop.upgrade() else {
                return Ok(Value::Bool(false));
            };
            let result = desktop.switch_picked_project(path);
            drop(desktop);
            switch_result(result, NOT_A_REPOSITORY).await
        }
    });
}

pub(crate) fn install_switch(host: &ScriptHost, desktop: Weak<Desktop>) {
    host.async_action(SWITCH_PROJECT, move |arg| {
        let desktop = desktop.clone();
        async move {
            let Value::Str(root) = arg else {
                return Err(OPEN_FAILED.to_string());
            };
            let Some(desktop) = desktop.upgrade() else {
                return Ok(Value::Bool(false));
            };
            let Some(_guard) = desktop.begin_interactive_open() else {
                return Ok(Value::Bool(false));
            };
            let result = desktop.switch_project(PathBuf::from(root.as_ref()));
            drop(desktop);
            switch_result(result, NO_LONGER_A_REPOSITORY).await
        }
    });
}

async fn switch_result(
    mut result: zgx::task::LatestReceiver<Result<bool, String>>,
    not_a_repository: &str,
) -> Result<Value, String> {
    let outcome = result.recv().await;
    match outcome {
        Some(Ok(switched)) => Ok(Value::Bool(switched)),
        Some(Err(error)) if error == crate::host::UNSAVED_FEEDBACK => {
            Err("Guarda los cambios de la revisión antes de cambiar de proyecto".to_string())
        }
        Some(Err(error)) if error == UNSAVED_GUIDE_RULES => {
            Err("Guarda las reglas de la guía antes de cambiar de proyecto".into())
        }
        Some(Err(error)) if error.starts_with("not a repository") => {
            Err(not_a_repository.to_string())
        }
        _ => Err(OPEN_FAILED.to_string()),
    }
}

pub(crate) async fn open_requested(desktop: &Desktop, request: Request) -> Result<String, String> {
    let guard = desktop
        .begin_interactive_open()
        .ok_or("another project switch is in progress")?;
    let previous_root = desktop.live_project_root();
    let mut switched = desktop.switch_picked_project(request.path.clone());
    match (switched.recv().await, request.target) {
        (Some(Ok(_)), Target::Workspace(tab)) => {
            let fresh_parents = desktop.live_project_root() != previous_root;
            let mut opened = desktop.open_checkout(request.path.clone(), tab, fresh_parents);
            drop(guard);
            describe(opened.recv().await, &request.path)
        }
        (Some(Ok(_)), Target::Project) => Ok(String::new()),
        (Some(Err(error)), Target::Project) if error.starts_with("not a repository") => {
            Ok(String::new())
        }
        (Some(Err(error)), _) if error == UNSAVED_FEEDBACK => Err(
            "Reviu has review changes it could not save; the reader must resolve them in the window first"
                .to_string(),
        ),
        (Some(Err(error)), _) if error == UNSAVED_GUIDE_RULES => Err(
            "Reviu could not save the guide rules; the reader must resolve them in the window first".into(),
        ),
        (Some(Err(error)), _) => Err(error),
        (None, _) => Err("the project switch was interrupted".to_string()),
    }
}

fn describe(outcome: Option<CheckoutOutcome>, path: &Path) -> Result<String, String> {
    match outcome {
        Some(CheckoutOutcome::Opened { workspace }) => Ok(format!("opened workspace {workspace}")),
        Some(CheckoutOutcome::NotFound { root, listed }) => {
            let listed: Vec<String> = listed
                .iter()
                .map(|(name, path)| format!("{name} ({})", path.display()))
                .collect();
            Err(format!(
                "no workspace of the repository at {} holds {}; Reviu lists: {}",
                root.display(),
                path.display(),
                listed.join(", ")
            ))
        }
        Some(CheckoutOutcome::Cancelled) => Err(
            "cancelled before the workspace opened: the reader navigated in Reviu, or a newer request replaced this one"
                .to_string(),
        ),
        Some(CheckoutOutcome::ListingFailed(error)) => {
            Err(format!("Reviu could not list the workspaces: {error}"))
        }
        None => Err("Reviu stopped before the workspace opened".to_string()),
    }
}

pub(crate) struct OpeningGuard(Rc<Cell<bool>>);

impl OpeningGuard {
    pub(crate) fn acquire(opening: Rc<Cell<bool>>) -> Option<Self> {
        if opening.replace(true) {
            None
        } else {
            Some(Self(opening))
        }
    }
}

impl Drop for OpeningGuard {
    fn drop(&mut self) {
        self.0.set(false);
    }
}
