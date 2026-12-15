//! Driven adapter: JSON files behind the `ReviewStore`, `GuideStore` and `SettingsStore` ports.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use reviu_core::domain::fnv1a_64;
use reviu_core::domain::guide::Guide;
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::settings::Settings;
use reviu_core::domain::workspace::{CommitId, Repo};
use reviu_core::ports::{GuideStore, PortError, ReviewStore, SettingsStore};
use tempfile::NamedTempFile;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const MAX_KEY_PREFIX_LEN: usize = 64;

#[derive(Debug, Clone)]
pub struct FsStore {
    base: PathBuf,
}

impl FsStore {
    pub fn new(base: PathBuf) -> Self {
        Self { base }
    }

    pub fn default_location() -> Result<Self, PortError> {
        let base = default_base_from(
            env::var_os("HOME"),
            env::var_os("XDG_DATA_HOME"),
            cfg!(target_os = "macos"),
        )?;
        Ok(Self::new(base))
    }

    pub fn base(&self) -> &Path {
        &self.base
    }

    fn settings_path(&self) -> PathBuf {
        self.base.join("settings.json")
    }

    fn workspace_dir(&self, repo: &Repo, workspace: &str) -> PathBuf {
        let repo_dir = repo_dir_name(repo);
        self.base
            .join("repos")
            .join(repo_dir)
            .join(workspace_dir_name(workspace))
    }

    fn review_path(&self, repo: &Repo, workspace: &str) -> PathBuf {
        self.workspace_dir(repo, workspace).join("review.json")
    }

    fn guides_dir(&self, repo: &Repo, workspace: &str) -> PathBuf {
        self.workspace_dir(repo, workspace).join("guides")
    }
}

impl ReviewStore for FsStore {
    fn load(&self, repo: &Repo, workspace: &str) -> Result<WorkspaceReview, PortError> {
        let path = self.review_path(repo, workspace);
        let content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(WorkspaceReview::default());
            }
            Err(error) => return Err(PortError::Io(error)),
        };
        serde_json::from_str(&content)
            .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))
    }

    fn save(
        &self,
        repo: &Repo,
        workspace: &str,
        review: &WorkspaceReview,
    ) -> Result<(), PortError> {
        let path = self.review_path(repo, workspace);
        let json = serde_json::to_string_pretty(review)
            .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))?;
        write_atomic(&path, &json)
    }
}

impl SettingsStore for FsStore {
    fn load(&self) -> Result<Settings, PortError> {
        let path = self.settings_path();
        let content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Settings::default()),
            Err(error) => {
                return Err(PortError::InvalidData(format!(
                    "{}: {error}",
                    path.display()
                )));
            }
        };
        serde_json::from_str(&content)
            .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))
    }

    fn save(&self, settings: &Settings) -> Result<(), PortError> {
        let path = self.settings_path();
        let json = serde_json::to_string_pretty(settings)
            .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))?;
        write_atomic(&path, &json)
    }
}

impl GuideStore for FsStore {
    fn latest(&self, repo: &Repo, workspace: &str) -> Result<Option<Guide>, PortError> {
        let dir = self.guides_dir(repo, workspace);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(PortError::Io(error)),
        };
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            if !entry.file_type()?.is_file() {
                continue;
            }
            paths.push(path);
        }
        paths.sort();

        let mut newest: Option<(OffsetDateTime, Guide)> = None;
        let mut first_bad: Option<PathBuf> = None;
        for path in paths {
            let Some((generated_at, guide)) = read_guide_candidate(&path, workspace) else {
                if first_bad.is_none() {
                    first_bad = Some(path);
                }
                continue;
            };
            let is_newer = newest
                .as_ref()
                .is_none_or(|(current, _)| generated_at > *current);
            if is_newer {
                newest = Some((generated_at, guide));
            }
        }
        match (newest, first_bad) {
            (Some((_, guide)), _) => Ok(Some(guide)),
            (None, Some(path)) => Err(PortError::InvalidData(format!(
                "{}: invalid guide JSON",
                path.display()
            ))),
            (None, None) => Ok(None),
        }
    }

    fn path_for(
        &self,
        repo: &Repo,
        workspace: &str,
        head: &CommitId,
    ) -> Result<PathBuf, PortError> {
        if !is_full_commit_id(head.as_str()) {
            return Err(PortError::InvalidData(format!(
                "not a full hex commit id: {}",
                head.as_str()
            )));
        }
        Ok(self
            .guides_dir(repo, workspace)
            .join(format!("{}.json", head.as_str())))
    }
}

fn default_base_from(
    home: Option<OsString>,
    xdg: Option<OsString>,
    macos: bool,
) -> Result<PathBuf, PortError> {
    let home = home.filter(|value| !value.is_empty());
    let xdg = xdg.filter(|value| !value.is_empty());
    let base = if macos {
        let home = home.ok_or_else(|| {
            PortError::InvalidData("HOME is not set; cannot locate the data directory".into())
        })?;
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("reviu")
    } else if let Some(xdg) = xdg {
        PathBuf::from(xdg).join("reviu")
    } else {
        let home = home.ok_or_else(|| {
            PortError::InvalidData(
                "neither XDG_DATA_HOME nor HOME is set; cannot locate the data directory".into(),
            )
        })?;
        PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("reviu")
    };
    if base.as_os_str().is_empty() || !base.is_absolute() {
        return Err(PortError::InvalidData(format!(
            "default data directory is not absolute: {}",
            base.display()
        )));
    }
    Ok(base)
}

fn read_guide_candidate(path: &Path, workspace: &str) -> Option<(OffsetDateTime, Guide)> {
    let file_stem = path.file_stem().and_then(|stem| stem.to_str())?;
    if !is_full_commit_id(file_stem) {
        return None;
    }
    let content = fs::read_to_string(path).ok()?;
    let guide = Guide::from_json(&content).ok()?;
    if guide.workspace != workspace {
        return None;
    }
    if file_stem != guide.source.head.as_str() {
        return None;
    }
    if !guide.validate(None).is_empty() {
        return None;
    }
    let generated_at = OffsetDateTime::parse(&guide.source.generated_at, &Rfc3339).ok()?;
    Some((generated_at, guide))
}

fn is_full_commit_id(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn repo_dir_name(repo: &Repo) -> String {
    key_name(&repo.name, &path_bytes(&repo.root))
}

fn workspace_dir_name(workspace: &str) -> String {
    key_name(workspace, workspace.as_bytes())
}

fn key_name(name: &str, identity: &[u8]) -> String {
    let hash = fnv1a_64(identity);
    format!("{}-{hash:016x}", safe_prefix(name))
}

fn safe_prefix(name: &str) -> String {
    let mut prefix = String::with_capacity(MAX_KEY_PREFIX_LEN);
    if name.is_empty() || name.starts_with('.') {
        prefix.push('_');
    }
    for character in name.chars() {
        if prefix.len() == MAX_KEY_PREFIX_LEN {
            break;
        }
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
            prefix.push(character);
        } else {
            prefix.push('_');
        }
    }
    if prefix.is_empty() {
        prefix.push('_');
    }
    prefix
}

fn path_bytes(path: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        path.as_os_str().to_string_lossy().into_owned().into_bytes()
    }
}

fn write_atomic(path: &Path, json: &str) -> Result<(), PortError> {
    let parent = path
        .parent()
        .ok_or_else(|| PortError::InvalidData(format!("{}: path has no parent", path.display())))?;
    fs::create_dir_all(parent)?;
    let mut temp = NamedTempFile::new_in(parent)?;
    temp.write_all(json.as_bytes())?;
    temp.persist(path)
        .map_err(|error| PortError::Io(error.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_data_directory_rejects_relative_and_empty_paths() {
        assert!(matches!(
            default_base_from(Some(OsString::from(".")), None, true),
            Err(PortError::InvalidData(_))
        ));
        assert!(matches!(
            default_base_from(Some(OsString::from("")), None, true),
            Err(PortError::InvalidData(_))
        ));
        assert!(matches!(
            default_base_from(
                Some(OsString::from("/home/me")),
                Some(OsString::from("relative")),
                false
            ),
            Err(PortError::InvalidData(_))
        ));
        assert!(matches!(
            default_base_from(None, Some(OsString::from("")), false),
            Err(PortError::InvalidData(_))
        ));
        assert_eq!(
            default_base_from(Some(OsString::from("/home/me")), None, true).unwrap(),
            PathBuf::from("/home/me/Library/Application Support/reviu")
        );
        assert_eq!(
            default_base_from(None, Some(OsString::from("/data")), false).unwrap(),
            PathBuf::from("/data/reviu")
        );
    }
}
