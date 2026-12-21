use std::io;
use std::os::unix::{fs::PermissionsExt, process::CommandExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

fn app_bundle(executable: &Path) -> Option<&Path> {
    if !executable.is_absolute()
        || executable.file_name()? != "reviu"
        || executable
            .components()
            .any(|part| part == Component::ParentDir)
    {
        return None;
    }
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.ends_with("MacOS")
        && contents.ends_with("Contents")
        && bundle.extension().is_some_and(|ext| ext == "app"))
    .then_some(bundle)
}

pub(crate) fn installed_bundle(executable: &Path) -> Option<PathBuf> {
    app_bundle(executable)?;
    let executable = executable.canonicalize().ok()?;
    let bundle = app_bundle(&executable)?;
    let metadata = executable.metadata().ok()?;
    (metadata.is_file()
        && metadata.permissions().mode() & 0o111 != 0
        && bundle.join("Contents/Info.plist").is_file())
    .then(|| bundle.to_path_buf())
}

pub(crate) fn relaunch_after_exit(bundle: &Path) -> io::Result<()> {
    let mut helper = Command::new("/bin/sh");
    helper.args([
        "-c",
        "while kill -0 \"$1\" 2>/dev/null; do /bin/sleep 0.1; done; shift; exec \"$@\"",
        "reviu-relaunch",
        &std::process::id().to_string(),
    ]);
    helper
        .arg("/usr/bin/open")
        .arg(bundle)
        .env_remove("T3CODE_THREAD_ID")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relaunch_targets_the_bundle_not_the_binary_only_inside_its_macos_directory() {
        assert_eq!(
            app_bundle(Path::new(
                "/Applications/Reviu Test.app/Contents/MacOS/reviu"
            )),
            Some(Path::new("/Applications/Reviu Test.app"))
        );
        for path in [
            "/bin/reviu",
            "/tmp/Test.app/bin/reviu",
            "/tmp/Test/Contents/MacOS/reviu",
            "Reviu.app/Contents/MacOS/reviu",
            "/tmp/Reviu.app/Contents/MacOS/other",
            "/tmp/../Reviu.app/Contents/MacOS/reviu",
        ] {
            assert_eq!(app_bundle(Path::new(path)), None);
        }
    }
}
