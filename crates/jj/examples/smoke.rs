use std::error::Error;
use std::path::PathBuf;

use reviu_core::ports::{Snapshot, Vcs};
use reviu_jj::JjCli;

fn main() -> Result<(), Box<dyn Error>> {
    let path: PathBuf = std::env::args_os()
        .nth(1)
        .ok_or("usage: smoke <path>")?
        .into();
    let cli = JjCli::new();
    let repo = cli.repo(&path)?;
    println!("repo: {repo:?}");
    let workspaces = cli.workspaces(&repo)?;
    for workspace in &workspaces {
        println!("workspace: {workspace:?}");
        let diff = cli.diff(&repo, workspace, Snapshot::Skip)?;
        println!("  files: {}", diff.files.len());
    }
    Ok(())
}
