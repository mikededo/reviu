use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchApp {
    Editor,
    Terminal,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    pub projects: Vec<PathBuf>,
    pub roots: Vec<PathBuf>,
    pub editor: Option<String>,
    pub terminal: Option<String>,
    pub has_projects_key: bool,
}

impl Config {
    pub fn app(&self, app: LaunchApp) -> Option<&str> {
        match app {
            LaunchApp::Editor => self.editor.as_deref(),
            LaunchApp::Terminal => self.terminal.as_deref(),
        }
    }
}
