//! Driven adapter for Reviu's JSON state and TOML project config.

mod config;

pub use config::FileConfigStore;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::env;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use reviu_core::domain::fnv1a_64;
use reviu_core::domain::guide::{GUIDE_SCHEMA, Guide, GuideDraft, GuideImage, Visual};
use reviu_core::domain::review::{FeedbackAnswer, WorkspaceReview};
use reviu_core::domain::settings::Settings;
use reviu_core::domain::workspace::{CommitId, Repo};
use reviu_core::ports::{AnswerStore, GuideStore, PortError, ReviewStore, SettingsStore};
use serde_json::{Value, json};
use tempfile::NamedTempFile;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const MAX_KEY_PREFIX_LEN: usize = 64;
const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
const FINISHED_MARKER: &str = "finished-at";
const GONE_MARKER: &str = "gone-at";

type Clock = Arc<dyn Fn() -> OffsetDateTime + Send + Sync>;

#[derive(Clone)]
struct CachedReview {
    modified: Option<SystemTime>,
    len: u64,
    review: WorkspaceReview,
}

#[derive(Clone)]
pub struct FsStore {
    base: PathBuf,
    config: FileConfigStore,
    clock: Clock,
    reviews: Arc<Mutex<HashMap<PathBuf, CachedReview>>>,
}

impl FsStore {
    pub fn new(base: PathBuf) -> Self {
        Self::with_clock(base, OffsetDateTime::now_utc)
    }

    pub fn with_config(mut self, config: FileConfigStore) -> Self {
        self.config = config;
        self
    }

    pub fn with_clock(
        base: PathBuf,
        clock: impl Fn() -> OffsetDateTime + Send + Sync + 'static,
    ) -> Self {
        Self {
            config: FileConfigStore::new(base.join("config.toml")),
            base,
            clock: Arc::new(clock),
            reviews: Arc::new(Mutex::new(HashMap::new())),
        }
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

    fn repo_dir(&self, repo: &Repo) -> PathBuf {
        self.base.join("repos").join(repo_dir_name(repo))
    }

    fn handoffs_path(&self, root: &Path) -> PathBuf {
        let name = root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        self.base
            .join("repos")
            .join(key_name(name, &path_bytes(root)))
            .join("handoffs.json")
    }

    pub fn save_handoff(
        &self,
        root: &Path,
        checkout: &Path,
        thread: &str,
        launched_at_ms: Option<u64>,
    ) -> Result<bool, PortError> {
        let path = self.handoffs_path(root);
        let mut handoffs = match read_handoffs(&path) {
            Ok(handoffs) => handoffs,
            Err(PortError::InvalidData(_)) => {
                set_aside(&path, (self.clock)().unix_timestamp_nanos())?;
                BTreeMap::new()
            }
            Err(error) => return Err(error),
        };
        if handoffs
            .get(checkout)
            .is_some_and(|entry| entry.launched_at_ms > launched_at_ms)
        {
            return Ok(false);
        }
        handoffs.insert(
            checkout.to_path_buf(),
            StoredHandoff {
                thread: thread.to_string(),
                launched_at_ms,
            },
        );
        let entries: BTreeMap<_, _> = handoffs
            .into_iter()
            .map(|(checkout, entry)| (checkout, entry.into_json()))
            .collect();
        let json = serde_json::to_string_pretty(&entries)
            .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))?;
        write_atomic(&path, &json)?;
        Ok(true)
    }

    fn workspace_dir(&self, repo: &Repo, workspace: &str) -> PathBuf {
        self.repo_dir(repo).join(workspace_dir_name(workspace))
    }

    fn review_path(&self, repo: &Repo, workspace: &str) -> PathBuf {
        self.workspace_dir(repo, workspace).join("review.json")
    }

    fn guide_dir(&self, repo: &Repo, workspace: &str) -> PathBuf {
        self.workspace_dir(repo, workspace).join("guide")
    }

    fn guide_path(&self, repo: &Repo, workspace: &str) -> PathBuf {
        self.guide_dir(repo, workspace).join("guide.json")
    }

    fn images_dir_path(&self, repo: &Repo, workspace: &str) -> PathBuf {
        self.guide_dir(repo, workspace).join("images")
    }

    /// Beside the guide's folder: expiry looks at what is inside it.
    fn plan_path(&self, repo: &Repo, workspace: &str) -> PathBuf {
        self.workspace_dir(repo, workspace).join("guide-plan.json")
    }

    fn answers_path(&self, repo: &Repo, workspace: &str) -> PathBuf {
        self.workspace_dir(repo, workspace)
            .join("feedback-answers.json")
    }

    fn rules_path(&self, repo: &Repo) -> PathBuf {
        self.repo_dir(repo).join("rules.md")
    }
}

struct StoredHandoff {
    thread: String,
    launched_at_ms: Option<u64>,
}

impl StoredHandoff {
    fn from_json(entry: Value) -> Option<Self> {
        if let Value::String(thread) = entry {
            return Some(Self {
                thread,
                launched_at_ms: None,
            });
        }
        Some(Self {
            thread: entry.get("thread")?.as_str()?.to_owned(),
            launched_at_ms: match entry.get("launched_at_ms") {
                None | Some(Value::Null) => None,
                Some(stamp) => Some(stamp.as_u64()?),
            },
        })
    }

    fn into_json(self) -> Value {
        json!({ "thread": self.thread, "launched_at_ms": self.launched_at_ms })
    }
}

fn read_handoffs(path: &Path) -> Result<BTreeMap<PathBuf, StoredHandoff>, PortError> {
    let content = match fs::read(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(PortError::Io(error)),
    };
    let entries: BTreeMap<PathBuf, Value> = serde_json::from_slice(&content)
        .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))?;
    entries
        .into_iter()
        .map(|(checkout, value)| {
            StoredHandoff::from_json(value)
                .map(|entry| (checkout, entry))
                .ok_or_else(|| {
                    PortError::InvalidData(format!("{}: invalid handoff", path.display()))
                })
        })
        .collect()
}

/// Keeps a malformed file under the first free `<name>.corrupt-<stamp>[-n]`
/// name. A hard link fails on an existing name, where a rename would
/// replace an earlier backup made in the same instant.
fn set_aside(path: &Path, stamp: i128) -> Result<(), PortError> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    for attempt in 0.. {
        let suffix = if attempt == 0 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        let backup = path.with_file_name(format!("{name}.corrupt-{stamp}{suffix}"));
        match fs::hard_link(path, &backup) {
            Ok(()) => break,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(PortError::Io(error)),
        }
    }
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(PortError::Io(error)),
        _ => Ok(()),
    }
}

impl ReviewStore for FsStore {
    fn handoff_thread(&self, repo: &Repo, checkout: &Path) -> Result<Option<String>, PortError> {
        let checkout = match fs::canonicalize(checkout) {
            Ok(path) => path,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(PortError::Io(error)),
        };
        match read_handoffs(&self.handoffs_path(&repo.root)) {
            Ok(mut handoffs) => Ok(handoffs.remove(&checkout).map(|entry| entry.thread)),
            Err(PortError::InvalidData(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn load(&self, repo: &Repo, workspace: &str) -> Result<WorkspaceReview, PortError> {
        let path = self.review_path(repo, workspace);
        let meta = match fs::metadata(&path) {
            Ok(meta) => Some(meta),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(PortError::Io(error)),
        };
        let Some(meta) = meta else {
            return Ok(WorkspaceReview::default());
        };
        let stamp = (meta.modified().ok(), meta.len());
        let mut cache = self
            .reviews
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(hit) = cache.get(&path)
            && hit.modified == stamp.0
            && hit.len == stamp.1
        {
            return Ok(hit.review.clone());
        }
        let content = fs::read_to_string(&path).map_err(PortError::Io)?;
        let review: WorkspaceReview = serde_json::from_str(&content)
            .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))?;
        cache.insert(
            path,
            CachedReview {
                modified: stamp.0,
                len: stamp.1,
                review: review.clone(),
            },
        );
        Ok(review)
    }

    fn save(
        &self,
        repo: &Repo,
        workspace: &str,
        review: &WorkspaceReview,
    ) -> Result<(), PortError> {
        ReviewStore::load(self, repo, workspace)?;
        let path = self.review_path(repo, workspace);
        let json = serde_json::to_string_pretty(review)
            .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))?;
        self.reviews
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&path);
        write_atomic(&path, &json)
    }
}

// Keep unknown state fields for Settings' strict decoder to reject. Only
// superseded preferences may be ignored, even when their old types are gone.
fn remove_preferences(state: &mut serde_json::Value) {
    if let Some(fields) = state.as_object_mut() {
        for key in [
            "theme",
            "layout",
            "compact_headers",
            "hide_empty",
            "hide_generated",
            "hide_lockfiles",
            "files",
            "set_apart",
            "simplified_tests",
            "test_body",
            "strip_test_indent",
            "guide_rules",
            "guide_days",
            "wrap_code",
            "markdown_view",
            "large_diff_lines",
        ] {
            fields.remove(key);
        }
    }
}

impl SettingsStore for FsStore {
    fn load(&self) -> Result<Settings, PortError> {
        let path = self.settings_path();
        let preferences = self.config.load_preferences()?;
        let state: Settings = match fs::read_to_string(&path) {
            Ok(content) => serde_json::from_str(&content)
                .and_then(|mut value| {
                    if preferences.is_some() {
                        remove_preferences(&mut value);
                    }
                    serde_json::from_value(value)
                })
                .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))?,
            Err(error) if error.kind() == ErrorKind::NotFound => Settings::default(),
            Err(error) => {
                return Err(PortError::InvalidData(format!(
                    "{}: {error}",
                    path.display()
                )));
            }
        };
        let Some(preferences) = preferences else {
            return Ok(state);
        };
        Ok(Settings {
            themes: state.themes,
            dark_theme: state.dark_theme,
            light_theme: state.light_theme,
            guide_rail_open: state.guide_rail_open,
            comments_panel_width: state.comments_panel_width,
            projects: state.projects,
            ..preferences
        })
    }

    fn save(&self, settings: &Settings) -> Result<(), PortError> {
        self.config.save_preferences(settings)?;
        let path = self.settings_path();
        let invalid = |error| PortError::InvalidData(format!("{}: {error}", path.display()));
        let mut state = serde_json::to_value(settings).map_err(invalid)?;
        remove_preferences(&mut state);
        let json = serde_json::to_string_pretty(&state).map_err(invalid)?;
        write_atomic(&path, &json)
    }

    fn guide_rules(&self, repo: &Repo) -> Result<String, PortError> {
        let path = self.rules_path(repo);
        match fs::read_to_string(&path) {
            Ok(content) => Ok(content),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
            Err(error) => Err(PortError::InvalidData(format!(
                "{}: {error}",
                path.display()
            ))),
        }
    }

    fn save_guide_rules(&self, repo: &Repo, rules: &str) -> Result<(), PortError> {
        write_atomic(&self.rules_path(repo), rules)
    }
}

impl AnswerStore for FsStore {
    fn load(
        &self,
        repo: &Repo,
        workspace: &str,
    ) -> Result<BTreeMap<String, FeedbackAnswer>, PortError> {
        read_answers(&self.answers_path(repo, workspace))
    }

    fn reply(
        &self,
        repo: &Repo,
        workspace: &str,
        id: &str,
        answer: &FeedbackAnswer,
    ) -> Result<(), PortError> {
        let dir = self.workspace_dir(repo, workspace);
        let _lock = lock_answers(&dir)?;
        let review = ReviewStore::load(self, repo, workspace)?;
        let live: BTreeSet<String> = review
            .sent_comments
            .iter()
            .map(|sent| sent.id.clone())
            .collect();
        if !live.contains(id) {
            return Err(PortError::UnknownSentComment);
        }
        let path = self.answers_path(repo, workspace);
        let mut answers = read_answers(&path)?;
        answers.retain(|saved, _| live.contains(saved));
        answers.insert(id.to_string(), answer.clone());
        let json = serde_json::to_string_pretty(&answers)
            .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))?;
        write_atomic(&path, &json)
    }
}

fn read_answers(path: &Path) -> Result<BTreeMap<String, FeedbackAnswer>, PortError> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeMap::new()),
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

fn lock_answers(workspace_dir: &Path) -> Result<File, PortError> {
    fs::create_dir_all(workspace_dir)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(workspace_dir.join("feedback-answers.lock"))?;
    file.lock()?;
    Ok(file)
}

impl GuideStore for FsStore {
    fn load(&self, repo: &Repo, workspace: &str) -> Result<Option<Guide>, PortError> {
        let path = self.guide_path(repo, workspace);
        let content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(PortError::InvalidData(format!(
                    "{}: {error}",
                    path.display()
                )));
            }
        };
        let guide: Guide = serde_json::from_str(&content)
            .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))?;
        if guide.schema != GUIDE_SCHEMA {
            return Err(PortError::InvalidData(format!(
                "{}: unsupported guide schema {}, expected {GUIDE_SCHEMA}",
                path.display(),
                guide.schema
            )));
        }
        if guide.source.workspace != workspace {
            return Err(PortError::InvalidData(format!(
                "{}: guide belongs to workspace {:?}, not {:?}",
                path.display(),
                guide.source.workspace,
                workspace
            )));
        }
        Ok(Some(guide))
    }

    fn save(&self, repo: &Repo, workspace: &str, guide: &Guide) -> Result<(), PortError> {
        let path = self.guide_path(repo, workspace);
        if guide.schema != GUIDE_SCHEMA {
            return Err(PortError::InvalidData(format!(
                "{}: unsupported guide schema {}, expected {GUIDE_SCHEMA}",
                path.display(),
                guide.schema
            )));
        }
        let _lock = lock_guide(&self.workspace_dir(repo, workspace))?;
        let mut stored = guide.clone();
        let images_dir = self.images_dir_path(repo, workspace);
        let mut referenced = BTreeSet::new();
        visit_images(&mut stored.guide, &mut |image| {
            let source = Path::new(&image.file);
            if source.file_name() == Some(source.as_os_str()) {
                validate_guide_image(&images_dir.join(source))?;
                referenced.insert(image.file.clone());
                return Ok(());
            }
            let (extension, bytes) = read_guide_image(source)?;
            let name = format!("{:016x}.{extension}", fnv1a_64(&bytes));
            keep_image(&images_dir.join(&name), &bytes)?;
            image.file = name.clone();
            referenced.insert(name);
            Ok(())
        })?;
        let json = serde_json::to_string_pretty(&stored)
            .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))?;
        // A new guide gets its whole life, even when the work was already finished.
        remove_marker(&self.guide_dir(repo, workspace).join(FINISHED_MARKER))?;
        write_atomic(&path, &json)?;
        let _ = remove_unreferenced_images(&images_dir, &referenced);
        let _ = remove_marker(&self.plan_path(repo, workspace));
        Ok(())
    }

    fn plan(&self, repo: &Repo, workspace: &str) -> Result<Vec<String>, PortError> {
        let path = self.plan_path(repo, workspace);
        match fs::read_to_string(&path) {
            Ok(content) => serde_json::from_str(&content)
                .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display()))),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(PortError::Io(error)),
        }
    }

    fn save_plan(&self, repo: &Repo, workspace: &str, stops: &[String]) -> Result<(), PortError> {
        let path = self.plan_path(repo, workspace);
        if stops.is_empty() {
            return remove_marker(&path);
        }
        let json = serde_json::to_string_pretty(stops)
            .map_err(|error| PortError::InvalidData(format!("{}: {error}", path.display())))?;
        write_atomic(&path, &json)
    }

    fn images_dir(&self, repo: &Repo, workspace: &str) -> PathBuf {
        self.images_dir_path(repo, workspace)
    }

    fn settle(
        &self,
        repo: &Repo,
        workspace: &str,
        reviewed_head: Option<&CommitId>,
        days: u32,
        verify_finished: &dyn Fn(&CommitId) -> Result<bool, PortError>,
    ) -> Result<bool, PortError> {
        let dir = self.guide_dir(repo, workspace);
        if !dir.is_dir() {
            return Ok(false);
        }
        let _lock = lock_guide(&self.workspace_dir(repo, workspace))?;
        let marker = dir.join(FINISHED_MARKER);
        let Some(head) = reviewed_head else {
            remove_marker(&marker)?;
            return Ok(false);
        };
        if !dir.join("guide.json").is_file() {
            return Ok(false);
        }
        if !countdown_due(&marker, head.as_str(), days, (self.clock)())? {
            return Ok(false);
        }
        if GuideStore::load(self, repo, workspace)?.is_none() {
            return Ok(false);
        }
        if !verify_finished(head)? {
            remove_marker(&marker)?;
            return Ok(false);
        }
        expire_guide_dir(&dir)
    }

    fn settle_gone(
        &self,
        repo: &Repo,
        live: &[String],
        days: u32,
        verify_live: &dyn Fn() -> Result<Vec<String>, PortError>,
    ) -> Result<(), PortError> {
        let repo_dir = self.repo_dir(repo);
        let entries = match fs::read_dir(&repo_dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(PortError::Io(error)),
        };
        let live_dirs: BTreeSet<String> =
            live.iter().map(|name| workspace_dir_name(name)).collect();
        let now = (self.clock)();
        for entry in entries {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let workspace_dir = entry.path();
            let dir = workspace_dir.join("guide");
            if !dir.is_dir() {
                continue;
            }
            let _lock = lock_guide(&workspace_dir)?;
            let marker = dir.join(GONE_MARKER);
            let key = entry.file_name();
            if live_dirs.contains(key.to_string_lossy().as_ref()) {
                remove_marker(&marker)?;
            } else if dir.join("guide.json").is_file() && countdown_due(&marker, "", days, now)? {
                if verify_live()?
                    .iter()
                    .any(|name| key == workspace_dir_name(name).as_str())
                {
                    remove_marker(&marker)?;
                } else {
                    expire_guide_dir(&dir)?;
                }
            }
        }
        Ok(())
    }
}

fn lock_guide(workspace_dir: &Path) -> Result<File, PortError> {
    fs::create_dir_all(workspace_dir)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(workspace_dir.join("guide.lock"))?;
    file.lock()?;
    Ok(file)
}

pub fn validate_guide_image(path: &Path) -> Result<(), PortError> {
    read_guide_image(path).map(|_| ())
}

fn read_guide_image(path: &Path) -> Result<(String, Vec<u8>), PortError> {
    let invalid = |message: &str| PortError::InvalidData(format!("{}: {message}", path.display()));
    let metadata = fs::symlink_metadata(path).map_err(|error| invalid(&error.to_string()))?;
    if !metadata.is_file() {
        return Err(invalid("not a regular file"));
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|ext| matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif"))
        .ok_or_else(|| invalid("image must be png, jpg or gif"))?;
    if metadata.len() > MAX_IMAGE_BYTES {
        return Err(invalid(&format!(
            "image exceeds the {MAX_IMAGE_BYTES} byte limit"
        )));
    }
    let file = File::open(path).map_err(|error| invalid(&error.to_string()))?;
    let bytes = read_image_bytes(file).map_err(|error| invalid(&error.to_string()))?;
    Ok((extension, bytes))
}

fn read_image_bytes(reader: impl Read) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(std::io::Error::other(format!(
            "image exceeds the {MAX_IMAGE_BYTES} byte limit"
        )));
    }
    Ok(bytes)
}

fn keep_image(path: &Path, bytes: &[u8]) -> Result<(), PortError> {
    match fs::symlink_metadata(path) {
        Ok(_) => {
            if read_guide_image(path)?.1 != bytes {
                return Err(PortError::InvalidData(format!(
                    "{}: conflicting image content",
                    path.display()
                )));
            }
            Ok(())
        }
        Err(error) if error.kind() == ErrorKind::NotFound => write_atomic_bytes(path, bytes),
        Err(error) => Err(error.into()),
    }
}

fn visit_images(
    draft: &mut GuideDraft,
    visit: &mut dyn FnMut(&mut GuideImage) -> Result<(), PortError>,
) -> Result<(), PortError> {
    for stop in &mut draft.stops {
        if let Some(visual) = &mut stop.visual {
            visit_visual_images(visual, visit)?;
        }
        if let Some(context) = &mut stop.context
            && let Some(visual) = &mut context.visual
        {
            visit_visual_images(visual, visit)?;
        }
    }
    Ok(())
}

fn visit_visual_images(
    visual: &mut Visual,
    visit: &mut dyn FnMut(&mut GuideImage) -> Result<(), PortError>,
) -> Result<(), PortError> {
    let Visual::Images(images) = visual else {
        return Ok(());
    };
    for image in &mut images.items {
        visit(image)?;
    }
    Ok(())
}

fn remove_unreferenced_images(
    images_dir: &Path,
    referenced: &BTreeSet<String>,
) -> Result<(), PortError> {
    let entries = match fs::read_dir(images_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(PortError::Io(error)),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if referenced.contains(&name) || !entry.file_type()?.is_file() {
            continue;
        }
        match fs::remove_file(entry.path()) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(PortError::Io(error)),
        }
    }
    Ok(())
}

fn countdown_due(
    marker: &Path,
    identity: &str,
    days: u32,
    now: OffsetDateTime,
) -> Result<bool, PortError> {
    let content = match fs::read_to_string(marker) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    if let Some((date, saved_identity)) = content.split_once('\n')
        && saved_identity == identity
        && let Ok(start) = OffsetDateTime::parse(date, &Rfc3339)
    {
        return Ok(days != 0 && now - start >= time::Duration::days(i64::from(days)));
    }
    let date = now
        .format(&Rfc3339)
        .map_err(|error| PortError::InvalidData(error.to_string()))?;
    write_atomic(marker, &format!("{date}\n{identity}"))?;
    Ok(false)
}

fn remove_marker(marker: &Path) -> Result<(), PortError> {
    match fs::remove_file(marker) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn expire_guide_dir(dir: &Path) -> Result<bool, PortError> {
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(PortError::Io(error)),
    }
}

/// Where Reviu keeps data it can rebuild, such as rendered diffs: out of
/// backups and free for the system to purge.
pub fn default_cache_location() -> Result<PathBuf, PortError> {
    default_cache_from(
        env::var_os("HOME"),
        env::var_os("XDG_CACHE_HOME"),
        cfg!(target_os = "macos"),
    )
}

fn default_cache_from(
    home: Option<OsString>,
    xdg: Option<OsString>,
    macos: bool,
) -> Result<PathBuf, PortError> {
    let home = home.filter(|value| !value.is_empty());
    let xdg = xdg.filter(|value| !value.is_empty());
    let base = if macos {
        let home = home.ok_or_else(|| {
            PortError::InvalidData("HOME is not set; cannot locate the cache directory".into())
        })?;
        PathBuf::from(home)
            .join("Library")
            .join("Caches")
            .join("reviu")
    } else if let Some(xdg) = xdg {
        PathBuf::from(xdg).join("reviu")
    } else {
        let home = home.ok_or_else(|| {
            PortError::InvalidData(
                "neither XDG_CACHE_HOME nor HOME is set; cannot locate the cache directory".into(),
            )
        })?;
        PathBuf::from(home).join(".cache").join("reviu")
    };
    if !base.is_absolute() {
        return Err(PortError::InvalidData(format!(
            "default cache directory is not absolute: {}",
            base.display()
        )));
    }
    Ok(base)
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

fn write_atomic(path: &Path, text: &str) -> Result<(), PortError> {
    write_atomic_bytes(path, text.as_bytes())
}

fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), PortError> {
    let parent = path
        .parent()
        .ok_or_else(|| PortError::InvalidData(format!("{}: path has no parent", path.display())))?;
    fs::create_dir_all(parent)?;
    let mut temp = NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path)
        .map_err(|error| PortError::Io(error.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_read_consumes_at_most_the_limit_plus_one() {
        let input = vec![0; MAX_IMAGE_BYTES as usize + 64];
        let mut reader = std::io::Cursor::new(input);
        assert!(read_image_bytes(&mut reader).is_err());
        assert_eq!(reader.position(), MAX_IMAGE_BYTES + 1);
    }

    #[test]
    fn default_cache_directory_follows_the_platform_and_rejects_relative_paths() {
        assert_eq!(
            default_cache_from(Some(OsString::from("/home/me")), None, true).unwrap(),
            PathBuf::from("/home/me/Library/Caches/reviu")
        );
        assert_eq!(
            default_cache_from(
                Some(OsString::from("/home/me")),
                Some(OsString::from("/cache")),
                false
            )
            .unwrap(),
            PathBuf::from("/cache/reviu")
        );
        assert_eq!(
            default_cache_from(Some(OsString::from("/home/me")), None, false).unwrap(),
            PathBuf::from("/home/me/.cache/reviu")
        );
        assert!(matches!(
            default_cache_from(Some(OsString::from(".")), None, true),
            Err(PortError::InvalidData(_))
        ));
        assert!(matches!(
            default_cache_from(None, Some(OsString::from("relative")), false),
            Err(PortError::InvalidData(_))
        ));
        assert!(matches!(
            default_cache_from(None, None, true),
            Err(PortError::InvalidData(_))
        ));
    }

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
