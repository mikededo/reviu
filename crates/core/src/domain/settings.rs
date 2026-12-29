use serde::{Deserialize, Deserializer, Serialize};

use crate::domain::markdown::MarkdownView;
use crate::domain::theme::{Appearance, CustomTheme, ThemeId};
use crate::domain::workspace::Repo;

pub struct PaneWidths {
    pub min: u32,
    pub max: u32,
    pub compact: u32,
    pub regular: u32,
}

impl PaneWidths {
    pub const SIDEBAR: Self = Self {
        min: 180,
        max: 480,
        compact: 232,
        regular: 288,
    };
    pub const FILES: Self = Self {
        min: 212,
        max: 560,
        compact: 264,
        regular: 320,
    };

    pub fn preference(&self, width: Option<u32>) -> Option<u32> {
        width.map(|width| width.clamp(self.min, self.max))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DiffLayout {
    #[default]
    Unified,
    Split,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TestBody {
    #[default]
    Changes,
    Full,
}

impl TestBody {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "changes" => Some(Self::Changes),
            "full" => Some(Self::Full),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Changes => "changes",
            Self::Full => "full",
        }
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Generated,
    Lockfile,
    Vendored,
    AgentConfig,
    Test,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileRule {
    Show,
    Fold,
    Apart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FileRules {
    #[serde(deserialize_with = "hidden")]
    pub generated: bool,
    #[serde(deserialize_with = "hidden")]
    pub lockfiles: bool,
    #[serde(deserialize_with = "hidden")]
    pub vendored: bool,
    #[serde(deserialize_with = "hidden")]
    pub agent_config: bool,
    #[serde(deserialize_with = "hidden")]
    pub tests: bool,
}

fn hidden<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Visibility {
        Hidden(bool),
        Legacy(FileRule),
    }
    Ok(match Visibility::deserialize(deserializer)? {
        Visibility::Hidden(hidden) => hidden,
        Visibility::Legacy(rule) => rule == FileRule::Apart,
    })
}

impl Default for FileRules {
    fn default() -> Self {
        Self {
            generated: true,
            lockfiles: true,
            vendored: true,
            agent_config: false,
            tests: false,
        }
    }
}

impl FileRules {
    pub fn hidden(&self, kind: FileKind) -> bool {
        match kind {
            FileKind::Generated => self.generated,
            FileKind::Lockfile => self.lockfiles,
            FileKind::Vendored => self.vendored,
            FileKind::AgentConfig => self.agent_config,
            FileKind::Test => self.tests,
        }
    }

    pub fn set(&mut self, kind: FileKind, hidden: bool) {
        match kind {
            FileKind::Generated => self.generated = hidden,
            FileKind::Lockfile => self.lockfiles = hidden,
            FileKind::Vendored => self.vendored = hidden,
            FileKind::AgentConfig => self.agent_config = hidden,
            FileKind::Test => self.tests = hidden,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Settings {
    pub theme: ThemeChoice,
    pub layout: DiffLayout,
    pub compact_headers: bool,
    pub hide_empty: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub themes: Vec<CustomTheme>,
    /// `None` is the base theme and is written as `null`: a file without
    /// the key wears the default theme, which is never written.
    #[serde(skip_serializing_if = "is_default_dark")]
    pub dark_theme: Option<ThemeId>,
    #[serde(skip_serializing_if = "is_default_light")]
    pub light_theme: Option<ThemeId>,
    pub files: FileRules,
    pub set_apart: bool,
    pub simplified_tests: bool,
    #[serde(skip_serializing_if = "TestBody::is_default")]
    pub test_body: TestBody,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub strip_test_indent: bool,
    pub guide_rules: String,
    pub guide_days: u32,
    // Written only when they differ from the default: an older Reviu refuses settings it
    // does not know.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub guide_rail_open: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments_panel_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidebar_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files_width: Option<u32>,
    #[serde(skip_serializing_if = "is_true")]
    pub wrap_code: bool,
    #[serde(skip_serializing_if = "MarkdownView::is_default")]
    pub markdown_view: MarkdownView,
    /// Above this many changed lines a file waits behind a note until asked
    /// for; 0 shows every file.
    #[serde(skip_serializing_if = "is_default_large_diff_lines")]
    pub large_diff_lines: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<Repo>,
}

pub const DEFAULT_LARGE_DIFF_LINES: u32 = 5_000;

fn is_default_large_diff_lines(lines: &u32) -> bool {
    *lines == DEFAULT_LARGE_DIFF_LINES
}

fn is_default_dark(theme: &Option<ThemeId>) -> bool {
    theme.as_ref() == Some(&Appearance::Dark.default_theme())
}

fn is_default_light(theme: &Option<ThemeId>) -> bool {
    theme.as_ref() == Some(&Appearance::Light.default_theme())
}

fn is_true(value: &bool) -> bool {
    *value
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            layout: DiffLayout::Unified,
            compact_headers: false,
            hide_empty: false,
            themes: Vec::new(),
            dark_theme: Some(Appearance::Dark.default_theme()),
            light_theme: Some(Appearance::Light.default_theme()),
            files: FileRules::default(),
            set_apart: true,
            simplified_tests: true,
            test_body: TestBody::default(),
            strip_test_indent: false,
            guide_rules: String::new(),
            guide_days: 14,
            guide_rail_open: false,
            comments_panel_width: None,
            sidebar_width: None,
            files_width: None,
            wrap_code: true,
            markdown_view: MarkdownView::default(),
            large_diff_lines: DEFAULT_LARGE_DIFF_LINES,
            projects: Vec::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SettingsJson {
    theme: ThemeChoice,
    layout: DiffLayout,
    compact_headers: bool,
    hide_generated: Option<bool>,
    hide_lockfiles: Option<bool>,
    hide_empty: bool,
    themes: Vec<CustomTheme>,
    dark_theme: Option<ThemeId>,
    light_theme: Option<ThemeId>,
    files: Option<FileRules>,
    set_apart: bool,
    simplified_tests: bool,
    test_body: TestBody,
    strip_test_indent: bool,
    guide_rules: String,
    guide_days: u32,
    guide_rail_open: bool,
    comments_panel_width: Option<u32>,
    sidebar_width: Option<u32>,
    files_width: Option<u32>,
    wrap_code: bool,
    markdown_view: MarkdownView,
    large_diff_lines: u32,
    projects: Vec<Repo>,
}

impl Default for SettingsJson {
    fn default() -> Self {
        let defaults = Settings::default();
        Self {
            theme: defaults.theme,
            layout: defaults.layout,
            compact_headers: defaults.compact_headers,
            hide_generated: None,
            hide_lockfiles: None,
            set_apart: defaults.set_apart,
            simplified_tests: defaults.simplified_tests,
            test_body: defaults.test_body,
            strip_test_indent: defaults.strip_test_indent,
            hide_empty: defaults.hide_empty,
            themes: defaults.themes,
            dark_theme: defaults.dark_theme,
            light_theme: defaults.light_theme,
            files: None,
            guide_rules: defaults.guide_rules,
            guide_days: defaults.guide_days,
            guide_rail_open: defaults.guide_rail_open,
            comments_panel_width: defaults.comments_panel_width,
            sidebar_width: defaults.sidebar_width,
            files_width: defaults.files_width,
            wrap_code: defaults.wrap_code,
            markdown_view: defaults.markdown_view,
            large_diff_lines: defaults.large_diff_lines,
            projects: defaults.projects,
        }
    }
}

impl<'de> Deserialize<'de> for Settings {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let json = SettingsJson::deserialize(deserializer)?;
        let mut settings = Settings {
            theme: json.theme,
            layout: json.layout,
            compact_headers: json.compact_headers,
            hide_empty: json.hide_empty,
            themes: json.themes,
            dark_theme: json.dark_theme,
            light_theme: json.light_theme,
            files: json.files.unwrap_or_default(),
            set_apart: json.set_apart,
            simplified_tests: json.simplified_tests,
            test_body: json.test_body,
            strip_test_indent: json.strip_test_indent,
            guide_rules: json.guide_rules,
            guide_days: json.guide_days.min(365),
            guide_rail_open: json.guide_rail_open,
            comments_panel_width: json.comments_panel_width,
            sidebar_width: PaneWidths::SIDEBAR.preference(json.sidebar_width),
            files_width: PaneWidths::FILES.preference(json.files_width),
            wrap_code: json.wrap_code,
            markdown_view: json.markdown_view,
            large_diff_lines: json.large_diff_lines,
            projects: json.projects,
        };
        if json.files.is_none() {
            if let Some(hidden) = json.hide_generated {
                settings.files.generated = hidden;
            }
            if let Some(hidden) = json.hide_lockfiles {
                settings.files.lockfiles = hidden;
            }
        }
        Ok(settings)
    }
}

const LOCKFILE_PATTERNS: &[&str] = &[
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
    "deno.lock",
    "Cargo.lock",
    "Gemfile.lock",
    "poetry.lock",
    "Pipfile.lock",
    "uv.lock",
    "pdm.lock",
    "composer.lock",
    "go.sum",
    "mix.lock",
    "pubspec.lock",
    "Podfile.lock",
    "Package.resolved",
    "packages.lock.json",
    "flake.lock",
    "gradle.lockfile",
];

const GENERATED_PATTERNS: &[&str] = &[
    "*.generated.*",
    "*.gen.*",
    "*.g.dart",
    "*.freezed.dart",
    "*.pb.go",
    "*.pb.*",
    "*_pb2.py",
    "*_pb2_grpc.py",
    "*.pb.cc",
    "*.pb.h",
    "*.min.js",
    "*.min.css",
    "*.map",
    "*.bundle.js",
    "*.d.ts.map",
    "__generated__/",
    "generated/",
    ".generated/",
    "dist/",
    "build/",
    "out/",
    "*.snap.js",
    "schema.graphql.json",
    "graphql.schema.json",
    "*.tsbuildinfo",
];

const VENDORED_DIRS: &[&str] = &["vendor", "node_modules", "third_party", "Pods", ".yarn"];
const AGENT_CONFIG_FILES: &[&str] = &[
    "AGENTS.md",
    "CLAUDE.md",
    "GEMINI.md",
    ".cursorrules",
    "copilot-instructions.md",
];
const AGENT_CONFIG_DIRS: &[&str] = &[".claude", ".cursor", ".agents", ".codex", ".windsurf"];
const TEST_DIRS: &[&str] = &[
    "test",
    "tests",
    "__tests__",
    "spec",
    "e2e",
    "__fixtures__",
    "fixtures",
    "__snapshots__",
];
const TEST_PATTERNS: &[&str] = &["*.test.*", "*.spec.*", "*_test.*", "test_*.py", "*.snap"];

impl Settings {
    pub fn hides_file(&self, path: &str) -> bool {
        self.rule_for(path) == FileRule::Apart
    }

    pub fn rule_for(&self, path: &str) -> FileRule {
        if !file_kind(path).is_some_and(|kind| self.files.hidden(kind)) {
            FileRule::Show
        } else if self.set_apart {
            FileRule::Apart
        } else {
            FileRule::Fold
        }
    }
}

pub fn file_kind(path: &str) -> Option<FileKind> {
    if is_lockfile_path(path) {
        Some(FileKind::Lockfile)
    } else if is_generated_path(path) {
        Some(FileKind::Generated)
    } else if has_dir_segment(path, VENDORED_DIRS) {
        Some(FileKind::Vendored)
    } else if is_agent_config(path) {
        Some(FileKind::AgentConfig)
    } else if is_test_path(path) {
        Some(FileKind::Test)
    } else {
        None
    }
}

pub fn is_lockfile_path(path: &str) -> bool {
    let name = file_name(path);
    LOCKFILE_PATTERNS.contains(&name)
}

pub fn is_generated_path(path: &str) -> bool {
    let name = file_name(path);
    GENERATED_PATTERNS
        .iter()
        .any(|pattern| match pattern.strip_suffix('/') {
            Some(directory) => has_dir_segment(path, &[directory]),
            None if pattern.contains('*') => wildcard_match(pattern, name),
            None => name == *pattern,
        })
}

fn is_agent_config(path: &str) -> bool {
    AGENT_CONFIG_FILES.contains(&file_name(path)) || has_dir_segment(path, AGENT_CONFIG_DIRS)
}

fn is_test_path(path: &str) -> bool {
    if has_dir_segment(path, TEST_DIRS) {
        return true;
    }
    let name = file_name(path);
    TEST_PATTERNS
        .iter()
        .any(|pattern| wildcard_match(pattern, name))
}

fn has_dir_segment(path: &str, segments: &[&str]) -> bool {
    let Some((parent, _)) = path.rsplit_once('/') else {
        return false;
    };
    parent.split('/').any(|segment| segments.contains(&segment))
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern = pattern.as_bytes();
    let text = text.as_bytes();
    let (mut p, mut t) = (0, 0);
    let mut star = None;
    let mut resume = 0;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            p += 1;
            resume = t;
        } else if let Some(star) = star {
            p = star + 1;
            resume += 1;
            t = resume;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}
