use std::path::{Path, PathBuf};
use std::sync::Arc;

use reviu_core::domain::config::Config;
use reviu_core::ports::{ConfigStore, Launcher, PortError, Vcs, VcsFor};

pub struct NoConfig;

impl ConfigStore for NoConfig {
    fn load(&self) -> Result<Config, PortError> {
        Ok(Config::default())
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

    fn seed_projects(&self, _paths: &[PathBuf]) -> Result<bool, PortError> {
        Ok(true)
    }
}

pub struct NoLauncher;

impl Launcher for NoLauncher {
    fn open_with(&self, _app: &str, _path: &Path) -> Result<(), PortError> {
        Err(PortError::InvalidData("launch is unavailable".into()))
    }
}

pub struct SameVcs(pub Arc<dyn Vcs>);

impl VcsFor for SameVcs {
    fn vcs(&self, _path: &Path) -> Arc<dyn Vcs> {
        self.0.clone()
    }
}
