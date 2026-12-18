//! Wakes the background pass when the open workspace changes on disk.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

pub(super) struct WorkspaceWatch {
    path: PathBuf,
    // Held so the watch stays registered.
    #[allow(dead_code)]
    watcher: RecommendedWatcher,
}

impl WorkspaceWatch {
    pub(super) fn start(path: PathBuf, touched: Arc<AtomicBool>) -> Option<Self> {
        let mut watcher =
            notify::recommended_watcher(move |event: Result<Event, notify::Error>| {
                let Ok(event) = event else {
                    return;
                };
                if event.paths.iter().any(|path| ignored(path.as_path())) {
                    return;
                }
                touched.store(true, Ordering::Relaxed);
            })
            .ok()?;
        watcher.watch(&path, RecursiveMode::Recursive).ok()?;
        Some(Self { path, watcher })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

fn ignored(path: &Path) -> bool {
    path.components().any(|component| {
        matches!(
            component,
            Component::Normal(name) if name == ".jj" || name == ".git"
        )
    })
}
