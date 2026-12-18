use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::{Rc, Weak};

use reviu_core::ports::{Launcher, PortError};
use zgx_desktop::{FileDialogOptions, FileDialogs};
use zgx_script::{ScriptHost, Value};

use crate::host::Desktop;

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
pub(crate) struct NoConfig;

#[cfg(test)]
impl reviu_core::ports::ConfigStore for NoConfig {
    fn load(&self) -> Result<reviu_core::domain::config::Config, PortError> {
        Ok(reviu_core::domain::config::Config::default())
    }

    fn discover(&self, _roots: &[PathBuf]) -> Result<Vec<PathBuf>, PortError> {
        Ok(Vec::new())
    }

    fn add_project(&self, _path: &Path) -> Result<(), PortError> {
        Ok(())
    }

    fn remove_project(&self, _path: &Path) -> Result<(), PortError> {
        Ok(())
    }
}

pub(crate) fn install(host: &ScriptHost, dialogs: FileDialogs, desktop: &Rc<Desktop>) {
    // The desktop keeps the host: the host must not keep the desktop.
    let desktop = Rc::downgrade(desktop);
    // One switch at a time, whether it started from the picker or the list.
    let opening = Rc::new(Cell::new(false));
    install_open(host, dialogs, desktop.clone(), opening.clone());
    install_switch(host, desktop, opening);
}

fn install_open(
    host: &ScriptHost,
    dialogs: FileDialogs,
    desktop: Weak<Desktop>,
    opening: Rc<Cell<bool>>,
) {
    host.async_action(OPEN_PROJECT, move |_arg| {
        let dialogs = dialogs.clone();
        let opening = opening.clone();
        let desktop = desktop.clone();
        async move {
            if opening.replace(true) {
                return Ok(Value::Bool(false));
            }
            let _guard = OpeningGuard(opening);
            let chosen = dialogs
                .open_folder(FileDialogOptions::new(DIALOG_TITLE))
                .await
                .map_err(|_| DIALOG_FAILED.to_string())?;
            let Some(path) = chosen else {
                return Ok(Value::Bool(false));
            };
            switch(&desktop, path, NOT_A_REPOSITORY).await
        }
    });
}

pub(crate) fn install_switch(host: &ScriptHost, desktop: Weak<Desktop>, opening: Rc<Cell<bool>>) {
    host.async_action(SWITCH_PROJECT, move |arg| {
        let opening = opening.clone();
        let desktop = desktop.clone();
        async move {
            let Value::Str(root) = arg else {
                return Err(OPEN_FAILED.to_string());
            };
            if opening.replace(true) {
                return Ok(Value::Bool(false));
            }
            let _guard = OpeningGuard(opening);
            switch(
                &desktop,
                PathBuf::from(root.as_ref()),
                NO_LONGER_A_REPOSITORY,
            )
            .await
        }
    });
}

async fn switch(
    desktop: &Weak<Desktop>,
    path: PathBuf,
    not_a_repository: &str,
) -> Result<Value, String> {
    let Some(desktop) = desktop.upgrade() else {
        return Ok(Value::Bool(false));
    };
    let mut result = desktop.switch_project(path);
    let outcome = result.recv().await;
    match outcome {
        Some(Ok(switched)) => Ok(Value::Bool(switched)),
        Some(Err(error)) if error == crate::host::UNSAVED_FEEDBACK => {
            Err("Guarda los cambios de la revisión antes de cambiar de proyecto".to_string())
        }
        Some(Err(error)) if error.starts_with("not a repository") => {
            Err(not_a_repository.to_string())
        }
        _ => Err(OPEN_FAILED.to_string()),
    }
}

struct OpeningGuard(Rc<Cell<bool>>);

impl Drop for OpeningGuard {
    fn drop(&mut self) {
        self.0.set(false);
    }
}
