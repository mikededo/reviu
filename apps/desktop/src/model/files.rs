use std::sync::Arc;

use reviu_core::app::repo_tree::{RepoFiles, RepoRow, RepoRowKind};
use reviu_core::app::state::{AppState, FileBrowser, Load, Route};
use reviu_core::domain::files::FileContent;
use reviu_core::domain::markdown::MarkdownPresentation;
use reviu_core::domain::workspace::RepoPath;
use zgx_script::Value;

#[derive(Clone)]
enum ListingInput {
    Loading,
    Ready(Arc<RepoFiles>),
    Failed(String),
}

#[derive(Clone)]
enum FileInput {
    None,
    Loading,
    Ready(Arc<FileContent>),
    Failed(String),
}

#[derive(Clone)]
struct Present {
    key: String,
    listing: ListingInput,
    filter: String,
    rows: Arc<Vec<RepoRow>>,
    tabs: Vec<RepoPath>,
    active: Option<RepoPath>,
    file: FileInput,
    markdown: MarkdownPresentation,
}

pub(crate) struct FilesInput {
    present: Option<Present>,
}

impl FilesInput {
    pub(crate) fn capture(state: &AppState) -> Self {
        let Some(browser) = state.file_browser() else {
            return Self { present: None };
        };
        Self {
            present: Some(Present {
                key: files_key(state).unwrap_or_default(),
                listing: listing_input(&browser.files),
                filter: browser.filter.clone(),
                rows: browser.rows.clone(),
                tabs: browser.tabs.iter().map(|tab| tab.path.clone()).collect(),
                active: browser.active.clone(),
                file: file_input(browser),
                markdown: markdown_presentation(state, browser),
            }),
        }
    }

    pub(crate) fn matches(&self, state: &AppState) -> bool {
        let Some(browser) = state.file_browser() else {
            return self.present.is_none();
        };
        let Some(stored) = &self.present else {
            return false;
        };
        let Some(key) = files_key(state) else {
            return false;
        };
        stored.key == key
            && stored.filter == browser.filter
            && Arc::ptr_eq(&stored.rows, &browser.rows)
            && listing_matches(&stored.listing, &browser.files)
            && tabs_match(&stored.tabs, browser)
            && stored.active == browser.active
            && file_matches(&stored.file, browser)
            && stored.markdown == markdown_presentation(state, browser)
    }
}

fn markdown_presentation(state: &AppState, browser: &FileBrowser) -> MarkdownPresentation {
    browser
        .active_file()
        .map_or_else(MarkdownPresentation::default, |tab| {
            tab.markdown(state.settings.markdown_view)
        })
}

fn files_key(state: &AppState) -> Option<String> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    let repo = state.repo.ready()?;
    let entry = state
        .workspaces
        .iter()
        .find(|entry| &entry.workspace.name == name)?;
    Some(super::workspace_location_key(&repo.root, &entry.workspace))
}

fn listing_input(files: &Load<Arc<RepoFiles>>) -> ListingInput {
    match files {
        Load::Idle | Load::Loading => ListingInput::Loading,
        Load::Ready(files) => ListingInput::Ready(files.clone()),
        Load::Failed(text) => ListingInput::Failed(text.clone()),
    }
}

fn listing_matches(stored: &ListingInput, files: &Load<Arc<RepoFiles>>) -> bool {
    match (stored, files) {
        (ListingInput::Loading, Load::Idle | Load::Loading) => true,
        (ListingInput::Ready(left), Load::Ready(right)) => Arc::ptr_eq(left, right),
        (ListingInput::Failed(left), Load::Failed(right)) => left == right,
        _ => false,
    }
}

fn tabs_match(stored: &[RepoPath], browser: &FileBrowser) -> bool {
    stored.len() == browser.tabs.len()
        && stored
            .iter()
            .zip(&browser.tabs)
            .all(|(path, tab)| path == &tab.path)
}

fn file_input(browser: &FileBrowser) -> FileInput {
    let Some(tab) = browser.active_file() else {
        return FileInput::None;
    };
    match &tab.content {
        Load::Idle | Load::Loading => FileInput::Loading,
        Load::Ready(content) => FileInput::Ready(content.clone()),
        Load::Failed(text) => FileInput::Failed(text.clone()),
    }
}

fn file_matches(stored: &FileInput, browser: &FileBrowser) -> bool {
    match (stored, browser.active_file()) {
        (FileInput::None, None) => true,
        (stored, Some(tab)) => match (stored, &tab.content) {
            (FileInput::Loading, Load::Idle | Load::Loading) => true,
            (FileInput::Ready(left), Load::Ready(right)) => Arc::ptr_eq(left, right),
            (FileInput::Failed(left), Load::Failed(right)) => left == right,
            _ => false,
        },
        _ => false,
    }
}

impl FilesInput {
    fn rows_of(&self, state: &AppState, value: &Value) -> Option<Value> {
        let browser = state.file_browser()?;
        let stored = self.present.as_ref()?;
        Arc::ptr_eq(&stored.rows, &browser.rows)
            .then(|| value.field("rows").cloned())
            .flatten()
    }
}

pub(crate) fn section(state: &AppState) -> Value {
    section_with(state, None)
}

pub(crate) fn section_reusing(state: &AppState, input: &FilesInput, value: &Value) -> Value {
    section_with(state, input.rows_of(state, value))
}

fn section_with(state: &AppState, rows: Option<Value>) -> Value {
    let Some(browser) = state.file_browser() else {
        return Value::Nil;
    };
    let key = files_key(state).unwrap_or_default();
    let (listing_state, listing_error) = match &browser.files {
        Load::Idle | Load::Loading => ("loading", None),
        Load::Ready(_) => ("ready", None),
        Load::Failed(text) => ("failed", Some(text.as_str())),
    };
    let rows = rows.unwrap_or_else(|| {
        Value::List(
            browser
                .rows
                .iter()
                .map(|row| {
                    let (dir, collapsed) = match row.kind {
                        RepoRowKind::Dir { collapsed } => (true, collapsed),
                        RepoRowKind::File => (false, false),
                    };
                    Value::record([
                        ("id", Value::from(row.path.as_str())),
                        ("depth", Value::Num(f64::from(row.depth))),
                        ("name", Value::from(row.name.as_str())),
                        ("folder", Value::from(row.folder.as_str())),
                        ("path", Value::from(row.path.as_str())),
                        ("dir", Value::Bool(dir)),
                        ("collapsed", Value::Bool(collapsed)),
                    ])
                })
                .collect::<Vec<Value>>()
                .into(),
        )
    });
    let tabs: Vec<Value> = browser
        .tab_views()
        .iter()
        .map(|tab| {
            Value::record([
                ("path", Value::from(tab.path.as_str())),
                ("name", Value::from(tab.name.as_str())),
                ("folder", Value::from(tab.folder.as_str())),
                ("active", Value::Bool(tab.active)),
            ])
        })
        .collect();
    let file = browser.active_file().map_or(Value::Nil, |tab| {
        let (file_state, error, bytes, lines, columns, version, presentation) = match &tab.content {
            Load::Idle | Load::Loading => (
                "loading",
                None,
                None,
                None,
                None,
                None,
                MarkdownPresentation::default(),
            ),
            Load::Failed(text) => (
                "failed",
                Some(text.as_str()),
                None,
                None,
                None,
                None,
                MarkdownPresentation::default(),
            ),
            Load::Ready(content) => match content.as_ref() {
                FileContent::Text(text) => {
                    let has_text = tab.has_text_pane();
                    let presentation = tab.markdown(state.settings.markdown_view);
                    (
                        if has_text { "text" } else { "empty_file" },
                        None,
                        None,
                        Some(text.line_count()),
                        Some(text.columns()),
                        Some(format!("{:x}", text.fingerprint())),
                        presentation,
                    )
                }
                FileContent::Binary => (
                    "binary",
                    None,
                    None,
                    None,
                    None,
                    None,
                    MarkdownPresentation::default(),
                ),
                FileContent::TooLarge { bytes } => (
                    "too_large",
                    None,
                    Some(*bytes),
                    None,
                    None,
                    None,
                    MarkdownPresentation::default(),
                ),
                FileContent::Missing => (
                    "missing",
                    None,
                    None,
                    None,
                    None,
                    None,
                    MarkdownPresentation::default(),
                ),
            },
        };
        Value::record([
            ("path", Value::from(tab.path.as_str())),
            ("state", Value::from(file_state)),
            ("error", super::optional_text(error)),
            (
                "bytes",
                bytes.map_or(Value::Nil, |bytes| Value::Num(bytes as f64)),
            ),
            ("lines", lines.map_or(Value::Nil, super::count)),
            ("columns", columns.map_or(Value::Nil, super::count)),
            ("version", super::optional_text(version.as_deref())),
            ("markdown", Value::Bool(presentation.available)),
            ("formatted", Value::Bool(presentation.formatted)),
        ])
    });
    Value::record([
        ("key", Value::from(key.as_str())),
        ("state", Value::from(listing_state)),
        ("error", super::optional_text(listing_error)),
        ("filter", Value::from(browser.filter.as_str())),
        ("count", super::count(browser.rows.len())),
        ("rows", rows),
        ("tabs", Value::List(tabs.into())),
        ("file", file),
    ])
}
