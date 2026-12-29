use super::*;
use reviu_core::app::file_tree::TreeRow;
use reviu_core::app::palette::PaletteState;
use reviu_core::app::projects::{ProjectOverview, ProjectSlot};
use reviu_core::app::pull_request::{self, ButtonView, DialogView};
use reviu_core::app::stack::Stack;
use reviu_core::app::state::OpenWorkspace;
use reviu_core::app::state::guide::{GuideLoad, ResolvedGuide};
use reviu_core::app::state::{
    Comparison, ScrollRequest, ThemeDraft, WorkspaceEntry, sidebar_pending, workspace_visible,
};
use reviu_core::domain::diff::Diff;
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::settings::FileRules;
use reviu_core::domain::theme::{CustomTheme, ThemeId, resolve_theme, valid_tokens};
use reviu_core::domain::workspace::{
    CommitId, HistoryCommit, Repo, WorkspaceBookmarks, WorkspaceParent,
};
use reviu_core::ports::ThreadInfo;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    Scalars,
    Sidebar,
    Projects,
    Home,
    Header,
    Comparison,
    PullRequest,
    Code,
    ReviewFooter,
    Guide,
    Palette,
    Themes,
    Files,
}

// A section's inputs are captured only on a miss. In particular, comparing a
// palette action with the last projection must not clone reviews or diff data.
struct Cached<K> {
    input: K,
    value: Value,
    #[cfg(test)]
    builds: u64,
}

impl<K> Cached<K> {
    fn new(input: K, value: Value) -> Self {
        Self {
            input,
            value,
            #[cfg(test)]
            builds: 1,
        }
    }

    fn passive(input: K, value: Value) -> Self {
        Self {
            input,
            value,
            #[cfg(test)]
            builds: 0,
        }
    }

    fn replace(&mut self, input: K, value: Value) {
        self.input = input;
        self.value = value;
        #[cfg(test)]
        {
            self.builds += 1;
        }
    }
}

#[derive(Default)]
pub(crate) struct Publisher {
    cached: Option<CachedModel>,
}

struct CachedModel {
    scalars: ScalarInput,
    #[cfg(test)]
    scalar_builds: u64,
    update: Cached<Option<UpdateDetails>>,
    sidebar: Cached<SidebarInput>,
    sidebar_connectors: SidebarConnectors,
    projects: Cached<Vec<ProjectItem>>,
    home: Cached<HomeInput>,
    header: Cached<HeaderInput>,
    comparison: Cached<ComparisonInput>,
    pull_request: Cached<PullRequestInput>,
    code: Cached<CodeInput>,
    progress: view::TreeProgress,
    review_footer: Cached<Option<view::TreeFooter>>,
    next_pending: NextPending,
    files: Cached<super::files::FilesInput>,
    guide: Cached<super::guide::GuideInput>,
    palette: Cached<Option<PaletteState>>,
    themes: Cached<ThemesInput>,
    theme_cache: ThemeCache,
}

#[derive(Default)]
struct ThemeCache {
    included: Option<Value>,
    offered: Option<Value>,
    custom: Option<Cached<Vec<CustomTheme>>>,
    draft_tokens: Option<Cached<std::collections::BTreeMap<String, String>>>,
    draft_groups: Option<Cached<DraftGroupsInput>>,
    #[cfg(test)]
    custom_builds: u64,
    #[cfg(test)]
    token_builds: u64,
    #[cfg(test)]
    group_builds: u64,
}

struct ThemesInput {
    can_edit: bool,
    themes: Vec<CustomTheme>,
    dark_theme: Option<ThemeId>,
    light_theme: Option<ThemeId>,
    draft: Option<ThemeDraft>,
}

#[derive(PartialEq, Eq)]
struct DraftGroupsInput {
    filter: String,
    overridden: std::collections::BTreeSet<String>,
}

impl ThemesInput {
    fn capture(state: &AppState) -> Self {
        Self {
            can_edit: state.can_edit_themes(),
            themes: state.settings.themes.clone(),
            dark_theme: state.settings.dark_theme.clone(),
            light_theme: state.settings.light_theme.clone(),
            draft: state.theme_draft.clone(),
        }
    }

    fn matches(&self, state: &AppState) -> bool {
        self.can_edit == state.can_edit_themes()
            && self.themes == state.settings.themes
            && self.dark_theme == state.settings.dark_theme
            && self.light_theme == state.settings.light_theme
            && self.draft == state.theme_draft
    }
}

fn custom_themes_value(themes: &[CustomTheme]) -> Value {
    let items: Vec<Value> = themes
        .iter()
        .map(|theme| {
            theme_custom_theme_value(
                theme.id.as_str(),
                theme.name.as_str(),
                theme.base,
                theme_token_map_value(&valid_tokens(theme)),
            )
        })
        .collect();
    Value::List(items.into())
}

impl ThemeCache {
    fn build(&mut self, state: &AppState) -> Value {
        let dark = resolve_theme(
            &state.settings.themes,
            state.settings.dark_theme.as_ref(),
            Appearance::Dark,
        );
        let light = resolve_theme(
            &state.settings.themes,
            state.settings.light_theme.as_ref(),
            Appearance::Light,
        );
        let custom = if self
            .custom
            .as_ref()
            .is_some_and(|cached| cached.input == state.settings.themes)
        {
            self.custom.as_ref().expect("cached custom").value.clone()
        } else {
            // Which included themes are offered depends on the custom ids,
            // and their order on the custom names.
            self.included = Some(included_themes_value(&state.settings.themes));
            self.offered = Some(offered_themes_value(&state.settings.themes));
            let value = custom_themes_value(&state.settings.themes);
            match &mut self.custom {
                Some(cached) => cached.replace(state.settings.themes.clone(), value.clone()),
                None => {
                    self.custom = Some(Cached::new(state.settings.themes.clone(), value.clone()))
                }
            }
            #[cfg(test)]
            {
                self.custom_builds += 1;
            }
            value
        };
        let draft = state
            .theme_draft
            .as_ref()
            .map(|draft| self.draft_value(state, draft))
            .unwrap_or(Value::Nil);
        let included = self
            .included
            .get_or_insert_with(|| included_themes_value(&state.settings.themes))
            .clone();
        let offered = self
            .offered
            .get_or_insert_with(|| offered_themes_value(&state.settings.themes))
            .clone();
        theme_themes_record(
            state.can_edit_themes(),
            dark.as_ref(),
            light.as_ref(),
            included,
            custom,
            offered,
            draft,
        )
    }

    fn draft_value(&mut self, state: &AppState, draft: &ThemeDraft) -> Value {
        let tokens_map = valid_tokens(&draft.theme);
        let overridden = tokens_map.keys().cloned().collect();
        let tokens_value = if self
            .draft_tokens
            .as_ref()
            .is_some_and(|cached| cached.input == tokens_map)
        {
            self.draft_tokens
                .as_ref()
                .expect("cached draft tokens")
                .value
                .clone()
        } else {
            let value = theme_token_map_value(&tokens_map);
            match &mut self.draft_tokens {
                Some(cached) => cached.replace(tokens_map, value.clone()),
                None => self.draft_tokens = Some(Cached::new(tokens_map, value.clone())),
            }
            #[cfg(test)]
            {
                self.token_builds += 1;
            }
            value
        };
        let groups_input = DraftGroupsInput {
            filter: draft.filter.clone(),
            overridden,
        };
        let groups_value = if self
            .draft_groups
            .as_ref()
            .is_some_and(|cached| cached.input == groups_input)
        {
            self.draft_groups
                .as_ref()
                .expect("cached draft groups")
                .value
                .clone()
        } else {
            let value = theme_groups_value(&view::theme_groups(draft));
            match &mut self.draft_groups {
                Some(cached) => cached.replace(groups_input, value.clone()),
                None => self.draft_groups = Some(Cached::new(groups_input, value.clone())),
            }
            #[cfg(test)]
            {
                self.group_builds += 1;
            }
            value
        };
        let editing = draft.saved.as_ref().map(|saved| saved.id.as_str());
        let name_error = view::theme_name_error(&draft.theme.name, &state.settings.themes, editing);
        theme_draft_record(
            draft.theme.name.as_str(),
            draft.theme.base,
            draft.saved.is_none(),
            draft.dirty(),
            name_error.as_deref(),
            view::theme_can_save(draft, name_error.as_deref()),
            draft.filter.as_str(),
            tokens_value,
            groups_value,
        )
    }
}

#[derive(Default)]
enum NextPending {
    #[default]
    Unread,
    Read(Option<view::PendingWorkspace>),
}

impl NextPending {
    fn get(&mut self, state: &AppState) -> Option<view::PendingWorkspace> {
        if matches!(self, Self::Unread) {
            *self = Self::Read(view::next_pending_workspace(state));
        }
        match self {
            Self::Unread => None,
            Self::Read(pending) => pending.clone(),
        }
    }
}

impl Publisher {
    pub(crate) fn publish(
        &mut self,
        state: &AppState,
        system_dark: bool,
        code_version: u64,
        rows_version: u64,
        images_dir: Option<&Path>,
    ) -> Option<Value> {
        let Some(model) = self.cached.as_mut() else {
            let mut theme_cache = ThemeCache::default();
            let themes_value = theme_cache.build(state);
            let mut sidebar_connectors = SidebarConnectors::default();
            let progress = view::tree_progress(state);
            let mut next_pending = NextPending::default();
            let footer = view::tree_footer_with(state, progress, || next_pending.get(state));
            let model = CachedModel {
                scalars: ScalarInput::capture(state, system_dark),
                #[cfg(test)]
                scalar_builds: 1,
                update: {
                    let details = updates::details(state);
                    let value = update_details_value(details.as_ref());
                    Cached::new(details, value)
                },
                sidebar: Cached::new(
                    SidebarInput::capture(state),
                    sidebar_projection(state, &mut sidebar_connectors),
                ),
                sidebar_connectors,
                projects: {
                    let items = view::projects(state);
                    let value = projects_value(&items);
                    Cached::new(items, value)
                },
                home: Cached::new(HomeInput::capture(state), home_value(state)),
                header: Cached::new(HeaderInput::capture(state), header_value(state)),
                comparison: Cached::new(ComparisonInput::capture(state), comparison_value(state)),
                pull_request: Cached::new(
                    PullRequestInput::capture(state),
                    super::pull_request_value(state),
                ),
                code: Cached::new(
                    CodeInput::capture(state, code_version, rows_version),
                    code_value(state, code_version, rows_version, progress),
                ),
                progress,
                review_footer: Cached::new(footer.clone(), footer_value(footer.as_ref())),
                next_pending,
                files: Cached::passive(
                    super::files::FilesInput::capture(state),
                    super::files::section(state),
                ),
                guide: Cached::new(
                    super::guide::guide_input(state, images_dir),
                    super::guide::guide_section(state, images_dir),
                ),
                palette: Cached::new(state.palette.clone(), palette_value(state)),
                themes: Cached::new(ThemesInput::capture(state), themes_value),
                theme_cache,
            };
            let value = model.record();
            self.cached = Some(model);
            return Some(value);
        };

        let mut changed = false;
        if !model.scalars.matches(state, system_dark) {
            model.scalars = ScalarInput::capture(state, system_dark);
            #[cfg(test)]
            {
                model.scalar_builds += 1;
            }
            changed = true;
        }
        let details = updates::details(state);
        if model.update.input != details {
            let value = update_details_value(details.as_ref());
            model.update.replace(details, value);
            changed = true;
        }
        if !model.sidebar.input.matches(state) {
            model.next_pending = NextPending::Unread;
            model.sidebar.replace(
                SidebarInput::capture(state),
                sidebar_projection(state, &mut model.sidebar_connectors),
            );
            changed = true;
        }
        // A handful of rows: projecting them is cheaper than tracking their inputs.
        let projects = view::projects(state);
        if model.projects.input != projects {
            let value = projects_value(&projects);
            model.projects.replace(projects, value);
            changed = true;
        }
        if !model.home.input.matches(state) {
            model
                .home
                .replace(HomeInput::capture(state), home_value(state));
            changed = true;
        }
        if !model.header.input.matches(state) {
            model
                .header
                .replace(HeaderInput::capture(state), header_value(state));
            changed = true;
        }
        if !model.comparison.input.matches(state) {
            model
                .comparison
                .replace(ComparisonInput::capture(state), comparison_value(state));
            changed = true;
        }
        let pull_request = PullRequestInput::capture(state);
        if model.pull_request.input != pull_request {
            let value = super::pull_request_value(state);
            model.pull_request.replace(pull_request, value);
            changed = true;
        }
        if !model.code.input.matches(state, code_version, rows_version) {
            model.code.input.update(state, code_version, rows_version);
            model.progress = view::tree_progress(state);
            model.code.value = code_value(state, code_version, rows_version, model.progress);
            #[cfg(test)]
            {
                model.code.builds += 1;
            }
            changed = true;
        }
        let footer =
            view::tree_footer_with(state, model.progress, || model.next_pending.get(state));
        if model.review_footer.input != footer {
            let value = footer_value(footer.as_ref());
            model.review_footer.replace(footer, value);
            changed = true;
        }
        if !model.files.input.matches(state) {
            let value =
                super::files::section_reusing(state, &model.files.input, &model.files.value);
            model
                .files
                .replace(super::files::FilesInput::capture(state), value);
            changed = true;
        }
        if !model.guide.input.matches(state, images_dir) {
            model.guide.replace(
                super::guide::guide_input(state, images_dir),
                super::guide::guide_section(state, images_dir),
            );
            changed = true;
        }
        if model.palette.input != state.palette {
            model
                .palette
                .replace(state.palette.clone(), palette_value(state));
            changed = true;
        }
        if !model.themes.input.matches(state) {
            let input = ThemesInput::capture(state);
            let value = model.theme_cache.build(state);
            model.themes.replace(input, value);
            changed = true;
        }
        changed.then(|| model.record())
    }

    // Shared::set may reuse old subtrees. Keep those exact handles so the
    // next unrelated publish can skip comparison of the entire section.
    pub(crate) fn adopt(&mut self, published: &Value) {
        let Some(model) = self.cached.as_mut() else {
            return;
        };
        for (key, slot) in [
            ("update", &mut model.update.value),
            ("sidebar", &mut model.sidebar.value),
            ("projects", &mut model.projects.value),
            ("home", &mut model.home.value),
            ("header", &mut model.header.value),
            ("comparison", &mut model.comparison.value),
            ("pull_request", &mut model.pull_request.value),
            ("code", &mut model.code.value),
            ("review_footer", &mut model.review_footer.value),
            ("files", &mut model.files.value),
            ("guide", &mut model.guide.value),
            ("palette", &mut model.palette.value),
            ("themes", &mut model.themes.value),
        ] {
            if let Some(value) = published.field(key) {
                *slot = value.clone();
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn cached_code(&self) -> Option<&Value> {
        self.cached.as_ref().map(|model| &model.code.value)
    }

    #[cfg(test)]
    pub(crate) fn build_count(&self, section: Section) -> u64 {
        let Some(model) = self.cached.as_ref() else {
            return 0;
        };
        match section {
            Section::Scalars => model.scalar_builds,
            Section::Sidebar => model.sidebar.builds,
            Section::Projects => model.projects.builds,
            Section::Home => model.home.builds,
            Section::Header => model.header.builds,
            Section::Comparison => model.comparison.builds,
            Section::PullRequest => model.pull_request.builds,
            Section::Code => model.code.builds,
            Section::ReviewFooter => model.review_footer.builds,
            Section::Guide => model.guide.builds,
            Section::Palette => model.palette.builds,
            Section::Themes => model.themes.builds,
            Section::Files => model.files.builds,
        }
    }

    #[cfg(test)]
    pub(crate) fn theme_build_counts(&self) -> (u64, u64, u64) {
        let Some(model) = self.cached.as_ref() else {
            return (0, 0, 0);
        };
        (
            model.theme_cache.custom_builds,
            model.theme_cache.token_builds,
            model.theme_cache.group_builds,
        )
    }
}

impl CachedModel {
    fn record(&self) -> Value {
        let input = &self.scalars;
        Value::record([
            ("theme", Value::from(input.theme)),
            ("theme_choice", Value::from(input.theme_choice)),
            ("route", Value::from(input.route)),
            ("tab", Value::from(input.tab)),
            ("repo_state", Value::from(input.repo_state)),
            ("needs_project", Value::Bool(input.needs_project)),
            ("error", optional_text(input.error.as_deref())),
            ("notice", optional_text(input.notice.as_deref())),
            (
                "asks_before_closing",
                Value::Bool(input.asks_before_closing),
            ),
            (
                "draft_undo",
                input
                    .draft_undo
                    .map_or(Value::Nil, |id| Value::Num(id as f64)),
            ),
            ("update", self.update.value.clone()),
            ("show_hidden", Value::Bool(input.show_hidden)),
            ("set_apart", Value::Bool(input.set_apart)),
            ("simplified_tests", Value::Bool(input.simplified_tests)),
            ("test_body", Value::from(input.test_body)),
            ("file_rules", file_rules_value(&input.files)),
            ("hide_empty", Value::Bool(input.hide_empty)),
            ("guide_days", Value::Num(input.guide_days as f64)),
            (
                "large_diff_lines",
                Value::Num(input.large_diff_lines as f64),
            ),
            ("guide_rail_open", Value::Bool(input.guide_rail_open)),
            (
                "sidebar_width",
                input
                    .sidebar_width
                    .map_or(Value::Nil, |width| Value::Num(f64::from(width))),
            ),
            (
                "files_width",
                input
                    .files_width
                    .map_or(Value::Nil, |width| Value::Num(f64::from(width))),
            ),
            ("guide_rules", Value::from(input.guide_rules.as_str())),
            (
                "repo_guide_rules",
                repo_guide_rules_value(input.repo_guide_rules.clone()),
            ),
            ("sidebar", self.sidebar.value.clone()),
            ("projects", self.projects.value.clone()),
            ("launch", launch_value(input.launch)),
            ("home", self.home.value.clone()),
            ("header", self.header.value.clone()),
            ("comparison", self.comparison.value.clone()),
            ("pull_request", self.pull_request.value.clone()),
            ("code", self.code.value.clone()),
            ("review_footer", self.review_footer.value.clone()),
            ("files", self.files.value.clone()),
            ("guide", self.guide.value.clone()),
            ("palette", self.palette.value.clone()),
            (
                "palette_shortcut",
                super::palette_shortcut_value(input.palette_shortcut.as_ref()),
            ),
            ("themes", self.themes.value.clone()),
        ])
    }
}

struct ScalarInput {
    theme: &'static str,
    theme_choice: &'static str,
    route: &'static str,
    tab: &'static str,
    repo_state: &'static str,
    needs_project: bool,
    error: Option<String>,
    notice: Option<String>,
    asks_before_closing: bool,
    draft_undo: Option<u64>,
    palette_shortcut: Option<reviu_core::app::shortcuts::Request>,
    show_hidden: bool,
    set_apart: bool,
    simplified_tests: bool,
    test_body: &'static str,
    files: FileRules,
    hide_empty: bool,
    guide_days: u32,
    large_diff_lines: u32,
    guide_rail_open: bool,
    sidebar_width: Option<u32>,
    files_width: Option<u32>,
    guide_rules: String,
    repo_guide_rules: Option<reviu_core::app::state::RepoGuideRulesView>,
    launch: (bool, bool),
}

impl ScalarInput {
    fn capture(state: &AppState, system_dark: bool) -> Self {
        let (repo_state, error, needs_project) = repo_projection(state);
        Self {
            theme: theme_name(state.settings.theme, system_dark),
            theme_choice: theme_choice_name(state.settings.theme),
            route: route_name(state),
            tab: tab_name(state),
            repo_state,
            needs_project,
            error: error.map(str::to_string),
            notice: view::notice_text(state).map(str::to_owned),
            asks_before_closing: state.asks_before_closing(),
            draft_undo: state.draft_undo_token(),
            palette_shortcut: state.palette_shortcut.clone(),
            show_hidden: state.show_hidden,
            set_apart: state.settings.set_apart,
            simplified_tests: state.settings.simplified_tests,
            test_body: state.settings.test_body.as_str(),
            files: state.settings.files,
            hide_empty: state.settings.hide_empty,
            guide_days: state.settings.guide_days,
            large_diff_lines: state.settings.large_diff_lines,
            guide_rail_open: state.settings.guide_rail_open,
            sidebar_width: state.settings.sidebar_width,
            files_width: state.settings.files_width,
            guide_rules: state.guide_rules.general.clone(),
            repo_guide_rules: reviu_core::app::state::repo_guide_rules_view(state),
            launch: launch_apps(state),
        }
    }

    fn matches(&self, state: &AppState, system_dark: bool) -> bool {
        let (repo_state, error, needs_project) = repo_projection(state);
        self.theme == theme_name(state.settings.theme, system_dark)
            && self.theme_choice == theme_choice_name(state.settings.theme)
            && self.route == route_name(state)
            && self.tab == tab_name(state)
            && self.repo_state == repo_state
            && self.needs_project == needs_project
            && self.error.as_deref() == error
            && self.notice.as_deref() == view::notice_text(state)
            && self.asks_before_closing == state.asks_before_closing()
            && self.draft_undo == state.draft_undo_token()
            && self.palette_shortcut == state.palette_shortcut
            && self.show_hidden == state.show_hidden
            && self.set_apart == state.settings.set_apart
            && self.simplified_tests == state.settings.simplified_tests
            && self.test_body == state.settings.test_body.as_str()
            && self.files == state.settings.files
            && self.hide_empty == state.settings.hide_empty
            && self.guide_days == state.settings.guide_days
            && self.large_diff_lines == state.settings.large_diff_lines
            && self.guide_rail_open == state.settings.guide_rail_open
            && self.sidebar_width == state.settings.sidebar_width
            && self.files_width == state.settings.files_width
            && self.guide_rules == state.guide_rules.general
            && self.repo_guide_rules == reviu_core::app::state::repo_guide_rules_view(state)
            && self.launch == launch_apps(state)
    }
}

struct SidebarInput {
    live: Option<Repo>,
    active: Option<String>,
    show_hidden: bool,
    hide_empty: bool,
    folded: BTreeSet<PathBuf>,
    open_empty: BTreeSet<PathBuf>,
    open_stacks: BTreeSet<(PathBuf, String)>,
    open_levels: BTreeSet<(PathBuf, String)>,
    parents: BTreeMap<String, WorkspaceParent>,
    bookmarks: BTreeMap<String, WorkspaceBookmarks>,
    level_stats: u64,
    // A level row takes the current fill from the open comparison, which can
    // change while the open workspace stays the same.
    comparison: Option<(String, Comparison)>,
    entries: Vec<SidebarEntryInput>,
    projects: Vec<SidebarSlotInput>,
}

impl SidebarInput {
    fn capture(state: &AppState) -> Self {
        Self {
            live: state.repo.ready().cloned(),
            active: active_workspace(state).map(str::to_string),
            show_hidden: state.show_hidden,
            hide_empty: state.settings.hide_empty,
            folded: state.folded_projects.clone(),
            open_empty: state.open_empty.clone(),
            open_stacks: state.open_stacks.clone(),
            open_levels: state.open_levels.clone(),
            parents: state.parents.clone(),
            bookmarks: state.bookmarks.clone(),
            level_stats: state.level_stats_version(),
            comparison: open_comparison(state),
            entries: state
                .workspaces
                .iter()
                .map(|entry| SidebarEntryInput::capture(entry, live_sidebar_listing(state, entry)))
                .collect(),
            projects: state
                .projects
                .iter()
                .map(|slot| SidebarSlotInput::capture(state, slot))
                .collect(),
        }
    }

    fn matches(&self, state: &AppState) -> bool {
        self.live.as_ref() == state.repo.ready()
            && self.active.as_deref() == active_workspace(state)
            && self.show_hidden == state.show_hidden
            && self.hide_empty == state.settings.hide_empty
            && self.folded == state.folded_projects
            && self.open_empty == state.open_empty
            && self.open_stacks == state.open_stacks
            && self.open_levels == state.open_levels
            && self.parents == state.parents
            && self.bookmarks == state.bookmarks
            && self.level_stats == state.level_stats_version()
            && self
                .comparison
                .as_ref()
                .map(|(name, comparison)| (name.as_str(), comparison))
                == state
                    .open
                    .as_ref()
                    .map(|open| (open.name.as_str(), &open.comparison))
            && sidebar_entries_match(&self.entries, &state.workspaces, |entry| {
                live_sidebar_listing(state, entry)
            })
            && self.projects.len() == state.projects.len()
            && self
                .projects
                .iter()
                .zip(&state.projects)
                .all(|(stored, slot)| stored.matches(state, slot))
    }
}

struct SidebarSlotInput {
    path: PathBuf,
    declared: bool,
    overview: Load<SidebarOverviewInput>,
}

struct SidebarOverviewInput {
    name: String,
    parents: BTreeMap<String, WorkspaceParent>,
    bookmarks: BTreeMap<String, WorkspaceBookmarks>,
    entries: Vec<SidebarEntryInput>,
}

impl SidebarSlotInput {
    fn capture(state: &AppState, slot: &ProjectSlot) -> Self {
        let overview = match &slot.overview {
            Load::Idle | Load::Loading => Load::Loading,
            Load::Failed(error) => Load::Failed(error.clone()),
            Load::Ready(overview) => Load::Ready(SidebarOverviewInput {
                name: overview.repo.name.clone(),
                parents: overview.parents.clone(),
                bookmarks: overview.bookmarks.clone(),
                entries: overview
                    .workspaces
                    .iter()
                    .map(|entry| {
                        SidebarEntryInput::capture(
                            entry,
                            sidebar_listing(state, &overview.repo.root, &overview.parents, entry),
                        )
                    })
                    .collect(),
            }),
        };
        Self {
            path: state.project_key(slot).to_path_buf(),
            declared: slot.declared,
            overview,
        }
    }

    fn matches(&self, state: &AppState, slot: &ProjectSlot) -> bool {
        self.path == state.project_key(slot)
            && self.declared == slot.declared
            && self.overview_matches(state, &slot.overview)
    }

    fn overview_matches(&self, state: &AppState, overview: &Load<ProjectOverview>) -> bool {
        match (&self.overview, overview) {
            (Load::Loading, Load::Idle | Load::Loading) => true,
            (Load::Failed(stored), Load::Failed(error)) => stored == error,
            (Load::Ready(stored), Load::Ready(overview)) => {
                stored.name == overview.repo.name
                    && stored.parents == overview.parents
                    && stored.bookmarks == overview.bookmarks
                    && sidebar_entries_match(&stored.entries, &overview.workspaces, |entry| {
                        sidebar_listing(state, &overview.repo.root, &overview.parents, entry)
                    })
            }
            _ => false,
        }
    }
}

struct SidebarEntryInput {
    name: String,
    path: PathBuf,
    default: bool,
    kind: reviu_core::domain::workspace::WorkspaceKind,
    head: CommitId,
    // Orders Home's workspaces and projects; it can change while the head stays.
    active_at: Option<i64>,
    reviewed_at: Option<CommitId>,
    feedback_sent_at: Option<CommitId>,
    hidden: bool,
    working: bool,
    listing: SidebarListing,
}

// A failed read and one still due both show no stats, but only the second
// keeps the row out under `hide_empty`.
#[derive(Clone, Copy, PartialEq, Eq)]
struct SidebarListing {
    stats: Option<DiffStats>,
    pending: bool,
}

impl SidebarEntryInput {
    fn capture(entry: &WorkspaceEntry, listing: SidebarListing) -> Self {
        Self {
            name: entry.workspace.name.clone(),
            path: entry.workspace.path.clone(),
            default: entry.workspace.is_default,
            kind: entry.workspace.kind,
            head: entry.workspace.head.commit.clone(),
            active_at: entry.workspace.active_at,
            reviewed_at: entry.review.reviewed_at.clone(),
            feedback_sent_at: entry.review.feedback_sent_at.clone(),
            hidden: entry.review.hidden,
            working: threads_working(&entry.threads),
            listing,
        }
    }

    fn matches(&self, entry: &WorkspaceEntry, listing: SidebarListing) -> bool {
        self.name == entry.workspace.name
            && self.path == entry.workspace.path
            && self.default == entry.workspace.is_default
            && self.kind == entry.workspace.kind
            && self.head == entry.workspace.head.commit
            && self.active_at == entry.workspace.active_at
            && self.reviewed_at == entry.review.reviewed_at
            && self.feedback_sent_at == entry.review.feedback_sent_at
            && self.hidden == entry.review.hidden
            && self.working == threads_working(&entry.threads)
            && self.listing == listing
    }
}

fn sidebar_listing(
    state: &AppState,
    root: &Path,
    parents: &BTreeMap<String, WorkspaceParent>,
    entry: &WorkspaceEntry,
) -> SidebarListing {
    SidebarListing {
        stats: view::sidebar_stats(state, root, parents, entry),
        pending: sidebar_pending(state, root, parents, entry),
    }
}

fn live_sidebar_listing(state: &AppState, entry: &WorkspaceEntry) -> SidebarListing {
    state.repo.ready().map_or(
        SidebarListing {
            stats: None,
            pending: false,
        },
        |repo| sidebar_listing(state, &repo.root, &state.parents, entry),
    )
}

fn sidebar_entries_match(
    stored: &[SidebarEntryInput],
    entries: &[WorkspaceEntry],
    listing: impl Fn(&WorkspaceEntry) -> SidebarListing,
) -> bool {
    stored.len() == entries.len()
        && stored
            .iter()
            .zip(entries)
            .all(|(stored, entry)| stored.matches(entry, listing(entry)))
}

struct HomeInput {
    repo_name: Option<String>,
    active: Option<String>,
    show_hidden: bool,
    hide_empty: bool,
    entries: Vec<HomeEntryInput>,
    // Home lists every project's workspaces, as the sidebar does.
    projects: Vec<SidebarSlotInput>,
    // Home's cards show task stats, which the sidebar's input does not hold.
    overview_entries: Vec<HomeEntryInput>,
    settled: bool,
}

impl HomeInput {
    fn capture(state: &AppState) -> Self {
        Self {
            repo_name: state.repo.ready().map(|repo| repo.name.clone()),
            active: active_workspace(state).map(str::to_string),
            show_hidden: state.show_hidden,
            hide_empty: state.settings.hide_empty,
            entries: state
                .workspaces
                .iter()
                .map(|entry| HomeEntryInput::capture(entry, live_visible(state, entry)))
                .collect(),
            projects: state
                .projects
                .iter()
                .map(|slot| SidebarSlotInput::capture(state, slot))
                .collect(),
            overview_entries: overview_entries(state)
                .map(|(root, entry)| {
                    HomeEntryInput::capture(entry, workspace_visible(state, root, entry))
                })
                .collect(),
            settled: view::home_settled(state),
        }
    }

    fn matches(&self, state: &AppState) -> bool {
        if self.repo_name.as_deref() != state.repo.ready().map(|repo| repo.name.as_str())
            || self.active.as_deref() != active_workspace(state)
            || self.show_hidden != state.show_hidden
            || self.hide_empty != state.settings.hide_empty
            || self.entries.len() != state.workspaces.len()
            || self.settled != view::home_settled(state)
            || self.projects.len() != state.projects.len()
            || !self
                .projects
                .iter()
                .zip(&state.projects)
                .all(|(stored, slot)| stored.matches(state, slot))
        {
            return false;
        }
        let live = self
            .entries
            .iter()
            .zip(&state.workspaces)
            .all(|(stored, entry)| stored.matches(entry, live_visible(state, entry)));
        let mut overviews = overview_entries(state);
        let mut stored = self.overview_entries.iter();
        live && overviews
            .by_ref()
            .zip(stored.by_ref())
            .all(|((root, entry), stored)| {
                stored.matches(entry, workspace_visible(state, root, entry))
            })
            && overviews.next().is_none()
            && stored.next().is_none()
    }
}

fn live_root(state: &AppState) -> Option<&Path> {
    state.repo.ready().map(|repo| repo.root.as_path())
}

fn live_visible(state: &AppState, entry: &WorkspaceEntry) -> bool {
    state
        .repo
        .ready()
        .is_some_and(|repo| workspace_visible(state, &repo.root, entry))
}

// The sidebar's input holds each entry's sidebar stats, which for a stacked
// workspace are not the task stats Home's visibility follows.
/// Every overview entry Home can show a card for, with its project's root.
fn overview_entries(state: &AppState) -> impl Iterator<Item = (&Path, &WorkspaceEntry)> {
    state
        .projects
        .iter()
        .filter_map(|slot| Some((state.project_key(slot), slot.overview.ready()?)))
        .filter(|(root, _)| live_root(state) != Some(*root))
        .flat_map(|(root, overview)| overview.workspaces.iter().map(move |entry| (root, entry)))
}

struct HomeEntryInput {
    name: String,
    head: CommitId,
    // Orders Home; it can change while the head stays.
    active_at: Option<i64>,
    description: String,
    reviewed_at: Option<CommitId>,
    feedback_sent_at: Option<CommitId>,
    hidden: bool,
    drafts: usize,
    working: bool,
    stats: Load<DiffStats>,
    // Visibility can follow stats remembered outside the entry.
    visible: bool,
}

impl HomeEntryInput {
    fn capture(entry: &WorkspaceEntry, visible: bool) -> Self {
        Self {
            name: entry.workspace.name.clone(),
            head: entry.workspace.head.commit.clone(),
            active_at: entry.workspace.active_at,
            description: entry.workspace.head.description.clone(),
            reviewed_at: entry.review.reviewed_at.clone(),
            feedback_sent_at: entry.review.feedback_sent_at.clone(),
            hidden: entry.review.hidden,
            drafts: entry.review.drafts.len(),
            working: threads_working(&entry.threads),
            stats: entry.stats.clone(),
            visible,
        }
    }

    fn matches(&self, entry: &WorkspaceEntry, visible: bool) -> bool {
        self.name == entry.workspace.name
            && self.head == entry.workspace.head.commit
            && self.active_at == entry.workspace.active_at
            && self.description == entry.workspace.head.description
            && self.reviewed_at == entry.review.reviewed_at
            && self.feedback_sent_at == entry.review.feedback_sent_at
            && self.hidden == entry.review.hidden
            && self.drafts == entry.review.drafts.len()
            && self.working == threads_working(&entry.threads)
            && self.stats == entry.stats
            && self.visible == visible
    }
}

struct HeaderInput {
    route_name: Option<String>,
    repo_name: Option<String>,
    matched_diff: Option<Arc<Diff>>,
    comparison: Option<Comparison>,
    stack: Option<Stack>,
    parent: Option<WorkspaceParent>,
    bookmarks: BTreeMap<String, WorkspaceBookmarks>,
    since_label: Option<&'static str>,
    entry: Option<HeaderEntryInput>,
}

impl HeaderInput {
    fn capture(state: &AppState) -> Self {
        let route_name = active_workspace(state);
        let open = route_name.and_then(|name| state.open.as_ref().filter(|open| open.name == name));
        let matched_diff = open.and_then(|open| open.diff.ready().cloned());
        let entry = route_name
            .and_then(|name| {
                state
                    .workspaces
                    .iter()
                    .find(|entry| entry.workspace.name == name)
            })
            .map(HeaderEntryInput::capture);
        Self {
            route_name: route_name.map(str::to_string),
            repo_name: state.repo.ready().map(|repo| repo.name.clone()),
            matched_diff,
            comparison: open.map(|open| open.comparison.clone()),
            stack: open.and_then(|open| open.stack.clone()),
            parent: route_name.and_then(|name| state.parents.get(name).cloned()),
            bookmarks: state.bookmarks.clone(),
            since_label: reviu_core::app::state::shown_since_label(state),
            entry,
        }
    }

    fn matches(&self, state: &AppState) -> bool {
        let route_name = active_workspace(state);
        if self.route_name.as_deref() != route_name
            || self.repo_name.as_deref() != state.repo.ready().map(|repo| repo.name.as_str())
        {
            return false;
        }
        let open = route_name.and_then(|name| state.open.as_ref().filter(|open| open.name == name));
        let matched_diff = open.and_then(|open| open.diff.ready());
        if self.comparison.as_ref() != open.map(|open| &open.comparison)
            || self.stack.as_ref() != open.and_then(|open| open.stack.as_ref())
            || self.parent.as_ref() != route_name.and_then(|name| state.parents.get(name))
            || self.bookmarks != state.bookmarks
            || self.since_label != reviu_core::app::state::shown_since_label(state)
        {
            return false;
        }
        let same_diff = match (&self.matched_diff, matched_diff) {
            (None, None) => true,
            (Some(stored), Some(current)) => Arc::ptr_eq(stored, current),
            _ => false,
        };
        if !same_diff {
            return false;
        }
        let entry = route_name.and_then(|name| {
            state
                .workspaces
                .iter()
                .find(|entry| entry.workspace.name == name)
        });
        match (&self.entry, entry) {
            (None, None) => true,
            (Some(stored), Some(current)) => stored.matches(current),
            _ => false,
        }
    }
}

struct HeaderEntryInput {
    head: CommitId,
    kind: reviu_core::domain::workspace::WorkspaceKind,
    reviewed_at: Option<CommitId>,
    feedback_sent_at: Option<CommitId>,
    drafts: usize,
    working: bool,
    review_error: Option<String>,
}

impl HeaderEntryInput {
    fn capture(entry: &reviu_core::app::state::WorkspaceEntry) -> Self {
        Self {
            head: entry.workspace.head.commit.clone(),
            kind: entry.workspace.kind,
            reviewed_at: entry.review.reviewed_at.clone(),
            feedback_sent_at: entry.review.feedback_sent_at.clone(),
            drafts: entry.review.drafts.len(),
            working: threads_working(&entry.threads),
            review_error: entry.review_error.clone(),
        }
    }

    fn matches(&self, entry: &reviu_core::app::state::WorkspaceEntry) -> bool {
        self.head == entry.workspace.head.commit
            && self.kind == entry.workspace.kind
            && self.reviewed_at == entry.review.reviewed_at
            && self.feedback_sent_at == entry.review.feedback_sent_at
            && self.drafts == entry.review.drafts.len()
            && self.working == threads_working(&entry.threads)
            && self.review_error == entry.review_error
    }
}

#[derive(PartialEq, Eq)]
struct PullRequestInput {
    button: Option<ButtonView>,
    dialog: Option<DialogView>,
}

impl PullRequestInput {
    fn capture(state: &AppState) -> Self {
        Self {
            button: pull_request::button(state),
            dialog: pull_request::dialog(state),
        }
    }
}

struct ComparisonInput {
    workspace_route: bool,
    open: Option<ComparisonOpenInput>,
    since: Option<(CommitId, reviu_core::domain::review::ReviewMark)>,
    shown_since_label: Option<&'static str>,
}

impl ComparisonInput {
    fn capture(state: &AppState) -> Self {
        Self {
            workspace_route: matches!(state.route, Route::Workspace { .. }),
            open: state.open.as_ref().map(ComparisonOpenInput::capture),
            since: state
                .open
                .as_ref()
                .and_then(|open| {
                    state
                        .workspaces
                        .iter()
                        .find(|entry| entry.workspace.name == open.name)
                })
                .and_then(|entry| entry.review.since_base()),
            shown_since_label: reviu_core::app::state::shown_since_label(state),
        }
    }

    fn matches(&self, state: &AppState) -> bool {
        let workspace_route = matches!(state.route, Route::Workspace { .. });
        if self.workspace_route != workspace_route {
            return false;
        }
        if !workspace_route {
            return true;
        }
        let same_open = match (&self.open, state.open.as_ref()) {
            (None, None) => true,
            (Some(stored), Some(current)) => stored.matches(current),
            _ => false,
        };
        if !same_open {
            return false;
        }
        let since = state
            .open
            .as_ref()
            .and_then(|open| {
                state
                    .workspaces
                    .iter()
                    .find(|entry| entry.workspace.name == open.name)
            })
            .and_then(|entry| entry.review.since_base());
        self.since == since
            && self.shown_since_label == reviu_core::app::state::shown_since_label(state)
    }
}

struct ComparisonOpenInput {
    name: String,
    comparison: Comparison,
    pending: Option<Comparison>,
    revisions: Load<Vec<HistoryCommit>>,
    stack: Option<Stack>,
}

impl ComparisonOpenInput {
    fn capture(open: &reviu_core::app::state::OpenWorkspace) -> Self {
        Self {
            name: open.name.clone(),
            comparison: open.comparison.clone(),
            pending: open.pending_comparison.clone(),
            revisions: open.revisions.clone(),
            stack: open.stack.clone(),
        }
    }

    fn matches(&self, open: &reviu_core::app::state::OpenWorkspace) -> bool {
        self.name == open.name
            && self.comparison == open.comparison
            && self.pending == open.pending_comparison
            && self.revisions == open.revisions
            && self.stack == open.stack
    }
}

struct CodeInput {
    layout: DiffLayout,
    comments_panel_width: Option<u32>,
    compact_headers: bool,
    wrap_code: bool,
    strip_test_indent: bool,
    set_apart: bool,
    simplified_tests: bool,
    files: FileRules,
    code_version: u64,
    rows_version: u64,
    feedback_version: u64,
    route_workspace: Option<String>,
    repo_root: Option<PathBuf>,
    open: Option<CodeOpenInput>,
    reviews: Vec<OpenEntryInput>,
}

// Home retains the last open task. The preview follows the route, but the
// tree still reads the retained task. Never copy a review twice.
fn code_reviews(state: &AppState) -> impl Iterator<Item = &WorkspaceEntry> {
    let active = active_workspace(state);
    let open = state.open.as_ref().map(|open| open.name.as_str());
    state.workspaces.iter().filter(move |entry| {
        let name = Some(entry.workspace.name.as_str());
        name == active || name == open
    })
}

impl CodeInput {
    fn capture(state: &AppState, code_version: u64, rows_version: u64) -> Self {
        Self {
            layout: state.settings.layout,
            comments_panel_width: state.settings.comments_panel_width,
            compact_headers: state.settings.compact_headers,
            wrap_code: state.settings.wrap_code,
            strip_test_indent: state.settings.strip_test_indent,
            set_apart: state.settings.set_apart,
            simplified_tests: state.settings.simplified_tests,
            files: state.settings.files,
            code_version,
            rows_version,
            feedback_version: state.feedback_version(),
            route_workspace: active_workspace(state).map(str::to_owned),
            repo_root: state.repo.ready().map(|repo| repo.root.clone()),
            open: state.open.as_ref().map(CodeOpenInput::capture),
            reviews: code_reviews(state).map(OpenEntryInput::capture).collect(),
        }
    }

    fn update(&mut self, state: &AppState, code_version: u64, rows_version: u64) {
        self.layout = state.settings.layout;
        self.comments_panel_width = state.settings.comments_panel_width;
        self.compact_headers = state.settings.compact_headers;
        self.wrap_code = state.settings.wrap_code;
        self.strip_test_indent = state.settings.strip_test_indent;
        self.set_apart = state.settings.set_apart;
        self.simplified_tests = state.settings.simplified_tests;
        self.files = state.settings.files;
        self.code_version = code_version;
        self.rows_version = rows_version;
        self.feedback_version = state.feedback_version();
        self.route_workspace = active_workspace(state).map(str::to_owned);
        self.repo_root = state.repo.ready().map(|repo| repo.root.clone());
        self.open = state.open.as_ref().map(CodeOpenInput::capture);
        let mut current = code_reviews(state);
        self.reviews.retain_mut(|stored| {
            let Some(entry) = current.next() else {
                return false;
            };
            stored.update(entry);
            true
        });
        self.reviews.extend(current.map(OpenEntryInput::capture));
    }

    fn matches(&self, state: &AppState, code_version: u64, rows_version: u64) -> bool {
        if self.layout != state.settings.layout
            || self.comments_panel_width != state.settings.comments_panel_width
            || self.compact_headers != state.settings.compact_headers
            || self.wrap_code != state.settings.wrap_code
            || self.strip_test_indent != state.settings.strip_test_indent
            || self.set_apart != state.settings.set_apart
            || self.simplified_tests != state.settings.simplified_tests
            || self.files != state.settings.files
            || self.code_version != code_version
            || self.rows_version != rows_version
            || self.feedback_version != state.feedback_version()
            || self.route_workspace.as_deref() != active_workspace(state)
            || self.repo_root.as_deref() != state.repo.ready().map(|repo| repo.root.as_path())
        {
            return false;
        }
        let same_open = match (&self.open, state.open.as_ref()) {
            (None, None) => true,
            (Some(stored), Some(current)) => stored.matches(current),
            _ => false,
        };
        let mut current = code_reviews(state);
        same_open
            && self
                .reviews
                .iter()
                .all(|stored| current.next().is_some_and(|entry| stored.matches(entry)))
            && current.next().is_none()
    }
}

// sync_code_version already tracks row identity, workspace and selection.
struct CodeOpenInput {
    comparison: Comparison,
    guide: Option<Arc<ResolvedGuide>>,
    diff: Load<Arc<Diff>>,
    tree: Arc<Vec<TreeRow>>,
    filter: String,
    scroll_to: Option<ScrollRequest>,
    selected: BTreeSet<usize>,
}

fn ready_guide(open: &reviu_core::app::state::OpenWorkspace) -> Option<&Arc<ResolvedGuide>> {
    match &open.guide_load {
        GuideLoad::Ready(resolved) => Some(resolved),
        _ => None,
    }
}

impl CodeOpenInput {
    fn capture(open: &OpenWorkspace) -> Self {
        Self {
            comparison: open.comparison.clone(),
            diff: open.diff.clone(),
            guide: ready_guide(open).cloned(),
            tree: Arc::clone(&open.tree),
            filter: open.filter.clone(),
            scroll_to: open.scroll_to,
            selected: open.selected.clone(),
        }
    }

    fn matches(&self, open: &OpenWorkspace) -> bool {
        let same_diff = match (&self.diff, &open.diff) {
            (Load::Ready(stored), Load::Ready(current)) => Arc::ptr_eq(stored, current),
            _ => self.diff == open.diff,
        };
        let same_guide = match (self.guide.as_ref(), ready_guide(open)) {
            (Some(stored), Some(current)) => Arc::ptr_eq(stored, current),
            (None, None) => true,
            _ => false,
        };
        same_diff
            && same_guide
            && self.comparison == open.comparison
            && Arc::ptr_eq(&self.tree, &open.tree)
            && self.filter == open.filter
            && self.scroll_to == open.scroll_to
            && self.selected == open.selected
    }
}

struct OpenEntryInput {
    kind: reviu_core::domain::workspace::WorkspaceKind,
    name: String,
    path: PathBuf,
    head: CommitId,
    review: WorkspaceReview,
    review_error: Option<String>,
}

impl OpenEntryInput {
    fn capture(entry: &WorkspaceEntry) -> Self {
        Self {
            kind: entry.workspace.kind,
            name: entry.workspace.name.clone(),
            path: entry.workspace.path.clone(),
            head: entry.workspace.head.commit.clone(),
            review: entry.review.clone(),
            review_error: entry.review_error.clone(),
        }
    }

    fn matches(&self, entry: &WorkspaceEntry) -> bool {
        self.name == entry.workspace.name
            && self.path == entry.workspace.path
            && self.head == entry.workspace.head.commit
            && self.kind == entry.workspace.kind
            && self.same_code_review(&entry.review)
            && self.review_error == entry.review_error
    }

    fn same_code_review(&self, review: &WorkspaceReview) -> bool {
        self.review.seen == review.seen
            && self.review.drafts == review.drafts
            && self.review.sent_comments == review.sent_comments
            && self.review.read_stops == review.read_stops
            && self.review.guide_request == review.guide_request
            && self.review.note == review.note
            && self.review.feedback_thread == review.feedback_thread
    }

    fn update(&mut self, entry: &WorkspaceEntry) {
        self.name.clone_from(&entry.workspace.name);
        self.path.clone_from(&entry.workspace.path);
        self.kind = entry.workspace.kind;
        if self.head != entry.workspace.head.commit {
            self.head.clone_from(&entry.workspace.head.commit);
        }
        if !self.same_code_review(&entry.review) {
            self.review.clone_from(&entry.review);
        }
        if self.review_error != entry.review_error {
            self.review_error.clone_from(&entry.review_error);
        }
    }
}
fn active_workspace(state: &AppState) -> Option<&str> {
    match &state.route {
        Route::Workspace { name, .. } => Some(name.as_str()),
        Route::Home => None,
    }
}

fn threads_working(threads: &[ThreadInfo]) -> bool {
    threads.iter().any(|thread| thread.working)
}

fn open_comparison(state: &AppState) -> Option<(String, Comparison)> {
    let open = state.open.as_ref()?;
    Some((open.name.clone(), open.comparison.clone()))
}
