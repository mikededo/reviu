mod files;
mod guide;
mod publisher;

pub(crate) use publisher::Publisher;
#[cfg(test)]
pub(crate) use publisher::Section;
use reviu_core::app::diff_map::DiffMap;
use reviu_core::app::diff_rows::FileNote;
use reviu_core::app::palette::{PaletteGroup, PaletteItem};
use reviu_core::app::state::{
    AppState, DiffLayout, DiffStats, Load, RepoGuideRulesView, Route, ScrollAlign, Tab, ThemeChoice,
};
use reviu_core::app::updates::{self, UpdateDetails, UpdateIntent, UpdateStage};
use reviu_core::app::view::{
    self, DisplayOffset, HomeCard, ProjectItem, ProjectState, RowView, SideLine, SidebarConnector,
    SidebarConnectorStart, SidebarConnectors, SidebarItem, SidebarLevel, SidebarProject,
    TreeRowView,
};
use reviu_core::domain::config::LaunchApp;
use reviu_core::domain::diff::{FileStatus, LineKind};
use reviu_core::domain::review::ReviewStatus;
use reviu_core::domain::settings::FileRules;
use reviu_core::domain::theme::{Appearance, CustomTheme, TokenKind, offered_included_themes};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use zgx_script::Value;

pub(crate) const MODEL_KEY: &str = "app.model";

fn update_details_value(details: Option<&UpdateDetails>) -> Value {
    let Some(details) = details else {
        return Value::Nil;
    };
    let notes = details.notes.as_deref();
    let stage = match details.stage {
        UpdateStage::Available => "available",
        UpdateStage::Updating => "updating",
        UpdateStage::Ready => "ready",
        UpdateStage::Failed => "failed",
    };
    Value::record([
        ("stage", Value::from(stage)),
        ("label", Value::from(details.label)),
        (
            "action",
            optional_text(details.action.map(|(label, _)| label)),
        ),
        (
            "action_intent",
            optional_text(details.action.map(|(_, intent)| match intent {
                UpdateIntent::Install => "install_update",
                UpdateIntent::Restart => "restart_for_update",
            })),
        ),
        ("refusal", optional_text(details.refusal)),
        (
            "target",
            optional_text(details.target.as_ref().map(|id| id.as_str())),
        ),
        ("title", Value::from(details.title)),
        ("version", optional_text(details.version.as_deref())),
        ("message", optional_text(details.message.as_deref())),
        (
            "expand",
            optional_text(notes.and_then(|notes| notes.expand.as_deref())),
        ),
        ("highlights", count(updates::HIGHLIGHTS_PER_SECTION)),
        (
            "sections",
            Value::List(
                notes
                    .into_iter()
                    .flat_map(|notes| &notes.sections)
                    .map(|section| {
                        Value::record([
                            ("heading", Value::from(section.heading)),
                            (
                                "items",
                                Value::List(
                                    section
                                        .items
                                        .iter()
                                        .map(|item| Value::from(item.as_str()))
                                        .collect(),
                                ),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "internal",
            optional_text(notes.and_then(|notes| notes.internal.as_deref())),
        ),
    ])
}

#[cfg(test)]
pub(crate) fn full_value(
    state: &AppState,
    system_dark: bool,
    code_version: u64,
    rows_version: u64,
) -> Value {
    full_value_with_images(state, system_dark, code_version, rows_version, None)
}

#[cfg(test)]
pub(crate) fn full_value_with_images(
    state: &AppState,
    system_dark: bool,
    code_version: u64,
    rows_version: u64,
    images_dir: Option<&Path>,
) -> Value {
    let route = route_name(state);
    let (repo_state, error, needs_project) = repo_projection(state);
    let notice = view::notice_text(state);
    let tab = tab_name(state);
    let progress = view::tree_progress(state);
    Value::record([
        (
            "theme",
            Value::from(theme_name(state.settings.theme, system_dark)),
        ),
        (
            "theme_choice",
            Value::from(theme_choice_name(state.settings.theme)),
        ),
        ("route", Value::from(route)),
        ("tab", Value::from(tab)),
        ("repo_state", Value::from(repo_state)),
        ("needs_project", Value::Bool(needs_project)),
        ("error", optional_text(error)),
        ("notice", optional_text(notice)),
        (
            "asks_before_closing",
            Value::Bool(state.asks_before_closing()),
        ),
        (
            "draft_undo",
            state
                .draft_undo_token()
                .map_or(Value::Nil, |id| Value::Num(id as f64)),
        ),
        (
            "update",
            update_details_value(updates::details(state).as_ref()),
        ),
        ("show_hidden", Value::Bool(state.show_hidden)),
        ("set_apart", Value::Bool(state.settings.set_apart)),
        (
            "simplified_tests",
            Value::Bool(state.settings.simplified_tests),
        ),
        ("test_body", Value::from(state.settings.test_body.as_str())),
        ("file_rules", file_rules_value(&state.settings.files)),
        ("hide_empty", Value::Bool(state.settings.hide_empty)),
        ("guide_days", Value::Num(state.settings.guide_days as f64)),
        (
            "large_diff_lines",
            Value::Num(state.settings.large_diff_lines as f64),
        ),
        (
            "guide_rail_open",
            Value::Bool(state.settings.guide_rail_open),
        ),
        (
            "sidebar_width",
            state.settings.sidebar_width.map_or(Value::Nil, number),
        ),
        (
            "files_width",
            state.settings.files_width.map_or(Value::Nil, number),
        ),
        (
            "guide_rules",
            Value::from(state.guide_rules.general.as_str()),
        ),
        (
            "repo_guide_rules",
            repo_guide_rules_value(reviu_core::app::state::repo_guide_rules_view(state)),
        ),
        (
            "sidebar",
            sidebar_projection(state, &mut SidebarConnectors::default()),
        ),
        ("projects", projects_value(&view::projects(state))),
        ("launch", launch_value(launch_apps(state))),
        ("home", home_value(state)),
        ("header", header_value(state)),
        ("comparison", comparison_value(state)),
        ("pull_request", pull_request_value(state)),
        (
            "code",
            code_value(state, code_version, rows_version, progress),
        ),
        (
            "review_footer",
            footer_value(
                view::tree_footer_with(state, progress, || view::next_pending_workspace(state))
                    .as_ref(),
            ),
        ),
        ("files", files::section(state)),
        ("guide", guide::guide_section(state, images_dir)),
        ("palette", palette_value(state)),
        (
            "palette_shortcut",
            palette_shortcut_value(state.palette_shortcut.as_ref()),
        ),
        ("themes", themes_value(state)),
    ])
}

pub(crate) fn file_rules_value(rules: &FileRules) -> Value {
    Value::record([
        ("generated", Value::Bool(rules.generated)),
        ("lockfiles", Value::Bool(rules.lockfiles)),
        ("vendored", Value::Bool(rules.vendored)),
        ("agent_config", Value::Bool(rules.agent_config)),
        ("tests", Value::Bool(rules.tests)),
    ])
}

pub(crate) fn repo_guide_rules_value(view: Option<RepoGuideRulesView>) -> Value {
    let Some(view) = view else {
        return Value::Nil;
    };
    Value::record([
        ("name", Value::from(view.name.as_str())),
        ("text", Value::from(view.text.as_str())),
        ("disabled", Value::Bool(view.disabled)),
        ("error", optional_text(view.error.as_deref())),
        ("retry_label", optional_text(view.retry_label)),
    ])
}

fn route_name(state: &AppState) -> &'static str {
    match &state.route {
        Route::Home => "home",
        Route::Workspace { .. } => "workspace",
    }
}

fn tab_name(state: &AppState) -> &'static str {
    match &state.route {
        Route::Workspace {
            tab: Tab::Guide, ..
        } => "guide",
        Route::Workspace {
            tab: Tab::Files, ..
        } => "files",
        Route::Home | Route::Workspace { tab: Tab::Code, .. } => "code",
    }
}

fn repo_projection(state: &AppState) -> (&'static str, Option<&str>, bool) {
    match &state.repo {
        Load::Idle => ("idle", None, false),
        Load::Loading => ("loading", None, false),
        Load::Ready(_) => ("ready", None, false),
        Load::Failed(text) => ("failed", Some(text.as_str()), view::needs_project(state)),
    }
}

fn comparison_value(state: &AppState) -> Value {
    use reviu_core::app::{stack::comparison_commits, state::Comparison};
    let Some(open) = state
        .open
        .as_ref()
        .filter(|_| matches!(state.route, Route::Workspace { .. }))
    else {
        return Value::Nil;
    };
    let (kind, base, head) = match &open.comparison {
        Comparison::Task => ("task", None, None),
        Comparison::SinceReview { base, .. } => ("since_review", Some(base.as_str()), None),
        Comparison::Range { base, head } => (
            "range",
            Some(base.as_str()),
            head.as_ref().map(|id| id.as_str()),
        ),
    };
    let since = reviu_core::app::state::since_comparison(state, &open.name);
    let since_label = since
        .as_ref()
        .map_or("Desde mi última revisión", |since| since.label);
    let since_hint = since
        .as_ref()
        .map_or_else(|| "Aún sin revisar".to_owned(), |since| since.hint.clone());
    let history = match &open.revisions {
        Load::Idle => "idle",
        Load::Loading => "loading",
        Load::Ready(_) => "ready",
        Load::Failed(_) => "failed",
    };
    let stack = open.stack.as_ref().map_or(Value::Nil, |stack| {
        let shown = stack.shown_level(&open.comparison);
        let mut rows = Vec::with_capacity(stack.levels.len());
        for (index, (level, connectors)) in stack
            .levels
            .iter()
            .zip(view::stack_connectors(stack))
            .enumerate()
        {
            let (from, to) = stack.suggested_range(index);
            let title = level.title();
            rows.push(Value::record([
                ("index", count(index)),
                ("commit", Value::from(level.commit.as_str())),
                ("title", Value::from(title.as_str())),
                ("active", Value::Bool(index == stack.current)),
                ("shown", Value::Bool(shown == Some(index))),
                ("base", Value::from(from.as_str())),
                ("head", optional_text(to.map(|id| id.as_str()))),
                ("parent", level.parent.map_or(Value::Nil, count)),
                ("branch", Value::Bool(level.branch)),
                (
                    "spine",
                    connectors.spine.map_or(Value::Nil, |spine| {
                        Value::record([
                            ("starts_at_marker", Value::Bool(spine.starts_at_marker)),
                            ("ends_at_marker", Value::Bool(spine.ends_at_marker)),
                        ])
                    }),
                ),
                ("elbow", Value::Bool(connectors.elbow)),
                ("branch_rows", count(connectors.branch_rows)),
            ]));
        }
        Value::record([("levels", Value::List(rows.into()))])
    });
    let history_commits = open.revisions.ready().map_or(&[][..], |list| list);
    let checkout = history_commits
        .first()
        .map(|revision| &revision.commit)
        .or_else(|| {
            let stack = open.stack.as_ref()?;
            Some(&stack.levels.get(stack.current)?.commit)
        });
    let revisions: Vec<Value> = comparison_commits(open.stack.as_ref(), history_commits)
        .into_iter()
        .map(|entry| {
            Value::record([
                ("commit", Value::from(entry.commit.as_str())),
                ("description", Value::from(entry.title.as_str())),
                (
                    "parents",
                    Value::List(
                        entry
                            .parents
                            .iter()
                            .map(|id| Value::from(id.as_str()))
                            .collect(),
                    ),
                ),
            ])
        })
        .collect();
    Value::record([
        ("kind", Value::from(kind)),
        ("base", optional_text(base)),
        ("head", optional_text(head)),
        ("since_label", Value::from(since_label)),
        ("since_hint", Value::from(since_hint.as_str())),
        ("since_enabled", Value::Bool(since.is_some())),
        (
            "since_shown",
            Value::Bool(since.is_some_and(|since| since.is_shown(open))),
        ),
        (
            "shown_since_label",
            optional_text(reviu_core::app::state::shown_since_label(state)),
        ),
        ("loading", Value::Bool(open.pending_comparison.is_some())),
        ("stack", stack),
        ("checkout", optional_text(checkout.map(|id| id.as_str()))),
        ("revisions_state", Value::from(history)),
        ("revisions", Value::List(revisions.into())),
    ])
}

pub(crate) fn pull_request_value(state: &AppState) -> Value {
    use reviu_core::app::pull_request::{ButtonView, CheckView, DialogView};
    fn check_row(row: &CheckView) -> Value {
        Value::record([
            ("index", count(row.index)),
            ("name", Value::from(row.name.as_str())),
            ("note", Value::from(row.note.as_str())),
            ("accessible", Value::from(row.accessible.as_str())),
            ("state", Value::from(row.state)),
            ("url", optional_text(row.url.as_deref())),
        ])
    }
    fn button_value(button: &ButtonView) -> Value {
        Value::record([
            ("label", Value::from(button.label.as_str())),
            ("accessible", Value::from(button.accessible.as_str())),
            ("merged", Value::Bool(button.merged)),
        ])
    }
    fn dialog_value(view: &DialogView) -> Value {
        let checks = view.checks.as_ref().map_or(Value::Nil, |checks| {
            Value::record([
                ("title", Value::from(checks.title)),
                ("count", Value::from(checks.count.as_str())),
                (
                    "open",
                    Value::List(checks.open.iter().map(check_row).collect()),
                ),
                (
                    "passed",
                    Value::List(checks.passed.iter().map(check_row).collect()),
                ),
                (
                    "passed_label",
                    optional_text(checks.passed_label.as_deref()),
                ),
            ])
        });
        let reviews = view.reviews.as_ref().map_or(Value::Nil, |reviews| {
            Value::record([
                ("title", Value::from(reviews.title)),
                (
                    "rows",
                    Value::List(
                        reviews
                            .rows
                            .iter()
                            .map(|row| {
                                Value::record([
                                    ("who", Value::from(row.who.as_str())),
                                    ("verdict", Value::from(row.verdict)),
                                    ("pending", Value::Bool(row.pending)),
                                ])
                            })
                            .collect(),
                    ),
                ),
            ])
        });
        let issues = view.issues.as_ref().map_or(Value::Nil, |issues| {
            Value::record([
                ("title", Value::from(issues.title)),
                (
                    "rows",
                    Value::List(
                        issues
                            .rows
                            .iter()
                            .map(|row| {
                                Value::record([
                                    ("index", count(row.index)),
                                    ("number", Value::from(row.number.as_str())),
                                    ("url", optional_text(row.url.as_deref())),
                                ])
                            })
                            .collect(),
                    ),
                ),
            ])
        });
        Value::record([
            ("title", Value::from(view.title.as_str())),
            ("number", Value::from(view.number.as_str())),
            ("state_label", Value::from(view.state_label)),
            ("merged", Value::Bool(view.merged)),
            ("byline", Value::from(view.byline.as_str())),
            ("additions", Value::Num(view.additions as f64)),
            ("deletions", Value::Num(view.deletions as f64)),
            ("distance", optional_text(view.distance.as_deref())),
            ("not_updated", optional_text(view.not_updated)),
            ("url", optional_text(view.url.as_deref())),
            ("open_label", Value::from(view.open_label)),
            (
                "body",
                Value::record([
                    ("text", Value::from(view.body.text.as_str())),
                    ("formatted", Value::Bool(view.body.formatted)),
                    ("blank", Value::Bool(view.body.blank)),
                ]),
            ),
            ("checks", checks),
            ("reviews", reviews),
            ("issues", issues),
            ("destination_title", Value::from(view.destination_title)),
            ("destination", Value::from(view.destination.as_str())),
        ])
    }
    let button = reviu_core::app::pull_request::button(state);
    let dialog = reviu_core::app::pull_request::dialog(state);
    Value::record([
        ("button", button.as_ref().map_or(Value::Nil, button_value)),
        ("dialog", dialog.as_ref().map_or(Value::Nil, dialog_value)),
    ])
}

fn palette_value(state: &AppState) -> Value {
    let Some(palette) = &state.palette else {
        return Value::Nil;
    };
    let items: Vec<Value> = palette.items.iter().map(palette_item_value).collect();
    Value::record([
        ("query", Value::from(palette.query.as_str())),
        ("selected", count(palette.selected)),
        ("items", Value::List(items.into())),
    ])
}

fn palette_shortcut_value(request: Option<&reviu_core::app::shortcuts::Request>) -> Value {
    request.map_or(Value::Nil, |request| {
        Value::record([
            ("id", Value::Num(request.id as f64)),
            ("surface", Value::from(request.surface.name())),
            ("action", Value::from(request.action)),
        ])
    })
}

fn palette_item_value(item: &PaletteItem) -> Value {
    Value::record([
        ("group", Value::from(palette_group_name(item.group))),
        ("title", Value::from(item.title.as_str())),
        ("detail", Value::from(item.detail.as_str())),
        ("key", optional_text(item.key)),
        ("icon", Value::from(item.icon.name())),
    ])
}

fn palette_group_name(group: PaletteGroup) -> &'static str {
    match group {
        PaletteGroup::Workspaces => "workspaces",
        PaletteGroup::Files => "files",
        PaletteGroup::Guide => "guide",
        PaletteGroup::Actions => "actions",
    }
}

pub(crate) fn workspace_key(state: &AppState) -> String {
    let Route::Workspace { name, .. } = &state.route else {
        return String::new();
    };
    state
        .open
        .as_ref()
        .filter(|open| open.name == *name)
        .and_then(|_| state.workspace_scope(name))
        .unwrap_or_default()
}

pub(crate) fn checkout_identity(root: &Path, path: &Path) -> String {
    location_key(root, path.to_string_lossy().as_ref())
}

fn location_key(root: &Path, location: &str) -> String {
    let root = root.to_string_lossy();
    format!("{}:{}:{}:{}", root.len(), root, location.len(), location)
}

fn workspace_location_key(
    root: &Path,
    workspace: &reviu_core::domain::workspace::Workspace,
) -> String {
    match workspace.checkout_path() {
        Some(path) => checkout_identity(root, path),
        None => format!("bookmark:{}", location_key(root, &workspace.name)),
    }
}

fn checkout_key(state: &AppState) -> String {
    if workspace_key(state).is_empty() {
        return String::new();
    }
    let Some(open) = &state.open else {
        return String::new();
    };
    let Some(repo) = state.repo.ready() else {
        return String::new();
    };
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == open.name)
    else {
        return String::new();
    };
    workspace_location_key(&repo.root, &entry.workspace)
}

pub(crate) fn reading_key(state: &AppState) -> String {
    let key = checkout_key(state);
    let Some(open) = &state.open else { return key };
    if key.is_empty() || matches!(open.comparison, reviu_core::app::state::Comparison::Task) {
        return key;
    }
    let Some(diff) = open.displayed_diff() else {
        return key;
    };
    format!("{key}:{}:{}", diff.range.base, diff.range.head)
}

fn code_value(
    state: &AppState,
    version: u64,
    rows_version: u64,
    progress: view::TreeProgress,
) -> Value {
    let open = state.open.as_ref();
    let workspace = open.map_or("", |open| open.name.as_str());
    let workspace_key = workspace_key(state);
    let base = open
        .and_then(|open| open.diff.ready())
        .map_or("", |diff| diff.range.base.as_str());
    let head = open
        .and_then(|open| open.diff.ready())
        .map_or("", |diff| diff.range.head.as_str());
    let drafts: Vec<Value> = view::drafts(state)
        .into_iter()
        .map(|draft| {
            Value::record([
                ("id", Value::from(draft.id.as_str())),
                ("body", Value::from(draft.body.as_str())),
                ("path", Value::from(draft.path.as_str())),
                (
                    "side",
                    draft.side.map_or(Value::Nil, |side| {
                        Value::from(match side {
                            reviu_core::domain::review::Side::Old => "old",
                            reviu_core::domain::review::Side::New => "new",
                        })
                    }),
                ),
                ("start", draft.start.map_or(Value::Nil, number)),
                ("end", draft.end.map_or(Value::Nil, number)),
                ("excerpt", Value::from(draft.excerpt.as_str())),
                ("outdated", Value::Bool(draft.outdated)),
                (
                    "point",
                    draft.point.as_deref().map_or(Value::Nil, Value::from),
                ),
                (
                    "title",
                    draft.title.as_deref().map_or(Value::Nil, Value::from),
                ),
                (
                    "reply_to",
                    draft.reply_to.as_deref().map_or(Value::Nil, Value::from),
                ),
            ])
        })
        .collect();
    let (load_state, error) = match open.map(|open| &open.diff) {
        None | Some(Load::Idle) => ("idle", None),
        Some(Load::Loading) if view::row_count(state) > 0 => ("preview", None),
        Some(Load::Loading) => ("loading", None),
        Some(Load::Ready(_)) => ("ready", None),
        Some(Load::Failed(text)) => ("failed", Some(text.as_str())),
    };
    let layout = match state.settings.layout {
        DiffLayout::Unified => "unified",
        DiffLayout::Split => "split",
    };
    let sticky: Vec<Value> = open
        .map(|open| {
            open.rows
                .file_starts
                .iter()
                .map(|&row| Value::Num((row + 1) as f64))
                .collect()
        })
        .unwrap_or_default();
    let scroll_to = scroll_value(open.and_then(|open| open.scroll_to));
    let filter = open.map_or("", |open| open.filter.as_str());
    let tree: Vec<Value> = view::tree(state).iter().map(tree_value).collect();
    let selected_count = open.map_or(0, |open| open.selected.len());
    let hidden_files = view::hidden_files(state);
    let review_error = open
        .and_then(|open| {
            state
                .workspaces
                .iter()
                .find(|entry| entry.workspace.name == open.name)
        })
        .and_then(|entry| entry.review_error.as_deref());
    Value::record([
        ("workspace", Value::from(workspace)),
        ("workspace_key", Value::from(workspace_key.as_str())),
        ("reading_key", Value::from(reading_key(state).as_str())),
        ("head", Value::from(head)),
        ("base", Value::from(base)),
        ("drafts", Value::List(drafts.into())),
        ("review", review_value(&view::review_preview(state))),
        ("feedback", feedback_value(state)),
        (
            "comments_panel_width",
            state
                .settings
                .comments_panel_width
                .map_or(Value::Nil, number),
        ),
        ("state", Value::from(load_state)),
        ("error", optional_text(error)),
        ("layout", Value::from(layout)),
        (
            "compact_headers",
            Value::Bool(state.settings.compact_headers),
        ),
        ("wrap", Value::Bool(state.settings.wrap_code)),
        (
            "strip_test_indent",
            Value::Bool(state.settings.strip_test_indent),
        ),
        ("count", count(view::row_count(state))),
        ("sticky", Value::List(sticky.into())),
        ("version", Value::Num(version as f64)),
        ("rows_version", Value::Num(rows_version as f64)),
        ("scroll_to", scroll_to),
        ("filter", Value::from(filter)),
        ("tree", Value::List(tree.into())),
        ("selected_count", count(selected_count)),
        ("seen_count", count(progress.seen)),
        ("seen_ratio", Value::Num(progress.ratio)),
        ("all_collapsed", Value::Bool(view::all_collapsed(state))),
        ("files", count(progress.files)),
        ("hidden_files", count(hidden_files)),
        ("review_error", optional_text(review_error)),
    ])
}

fn footer_value(footer: Option<&view::TreeFooter>) -> Value {
    let Some(footer) = footer else {
        return Value::Nil;
    };
    let target = footer.target.as_ref().map_or(Value::Nil, |target| {
        Value::record([
            (
                "project",
                Value::from(target.project.to_string_lossy().as_ref()),
            ),
            ("workspace", Value::from(target.name.as_str())),
        ])
    });
    Value::record([
        ("kind", Value::from(footer.kind.as_str())),
        ("label", Value::from(footer.label.as_str())),
        ("button", optional_text(footer.button.as_deref())),
        ("target", target),
    ])
}

pub(crate) fn map_value(map: Option<&DiffMap>, state: &AppState) -> Value {
    let Some(map) = map else {
        return Value::record(std::iter::empty::<(&str, Value)>());
    };
    let buckets: Vec<Value> = map
        .buckets
        .iter()
        .map(|bucket| {
            Value::record([
                ("added", Value::Bool(bucket.added)),
                ("removed", Value::Bool(bucket.removed)),
                ("comment", Value::Bool(bucket.comment)),
                ("seen", Value::Bool(bucket.seen)),
            ])
        })
        .collect();
    Value::record([
        ("key", Value::from(reading_key(state).as_str())),
        ("rows", count(map.rows)),
        ("buckets", Value::List(buckets.into())),
    ])
}

fn scroll_value(scroll: Option<reviu_core::app::state::ScrollRequest>) -> Value {
    scroll.map_or(Value::Nil, |scroll| {
        Value::record([
            ("id", Value::Num(scroll.id as f64)),
            ("row", Value::Num((scroll.row + 1) as f64)),
            (
                "align",
                Value::from(match scroll.align {
                    ScrollAlign::Start => "start",
                    ScrollAlign::Nearest => "nearest",
                }),
            ),
            ("delta", scroll.delta.map_or(Value::Nil, Value::Num)),
        ])
    })
}

pub(crate) fn find_value(state: &AppState) -> Value {
    let Some(find) = view::find(state) else {
        return Value::Nil;
    };
    Value::record([
        ("query", Value::from(find.query.as_str())),
        (
            "count",
            find.count.as_deref().map_or(Value::Nil, Value::from),
        ),
        ("current", count(find.current)),
        ("total", count(find.total)),
        ("capped", Value::Bool(find.capped)),
        ("has_matches", Value::Bool(find.has_matches)),
        ("pending", Value::Bool(find.pending)),
        ("focus_token", Value::Num(find.focus_token as f64)),
        ("select_all", Value::Bool(find.select_all)),
        ("version", Value::Num(find.version as f64)),
        (
            "jump",
            find.jump.map_or(Value::Nil, |id| Value::Num(id as f64)),
        ),
    ])
}

fn feedback_value(state: &AppState) -> Value {
    use reviu_core::app::state::feedback::{self, FeedbackNotice, ThreadChoiceView};

    fn choice(choice: &ThreadChoiceView) -> Value {
        Value::record([
            ("id", optional_text(choice.id.as_deref())),
            ("label", Value::from(choice.label.as_str())),
            ("status", Value::from(choice.status)),
            ("waiting", Value::Bool(choice.waiting)),
            ("selected", Value::Bool(choice.selected)),
        ])
    }

    fn notice(notice: Option<FeedbackNotice>) -> Value {
        notice.map_or(Value::Nil, |notice| {
            Value::record([
                ("text", Value::from(notice.text.as_str())),
                ("url", optional_text(notice.url.as_deref())),
                ("warning", Value::Bool(notice.warning)),
            ])
        })
    }

    feedback::panel(state).map_or(Value::Nil, |panel| {
        Value::record([
            ("open", Value::Bool(panel.open)),
            ("ticket", Value::Num(panel.ticket as f64)),
            ("target", choice(&panel.target)),
            (
                "choices",
                Value::List(panel.choices.iter().map(choice).collect::<Vec<_>>().into()),
            ),
            ("load_error", optional_text(panel.load_error.as_deref())),
            ("notice", notice(panel.notice)),
            ("sent", notice(panel.sent)),
            ("show_empty", Value::Bool(panel.show_empty)),
            ("count", count(panel.count)),
            ("send_label", Value::from(panel.send_label)),
            (
                "send_description",
                Value::from(panel.send_description.as_str()),
            ),
            ("can_copy", Value::Bool(panel.can_copy)),
            ("can_send", Value::Bool(panel.can_send)),
            ("sending", Value::Bool(panel.sending)),
        ])
    })
}

fn review_value(preview: &view::ReviewPreview) -> Value {
    let files: Vec<Value> = preview
        .files
        .iter()
        .map(|group| {
            let items: Vec<Value> = group
                .items
                .iter()
                .map(|item| {
                    Value::record([
                        ("id", Value::from(item.id.as_str())),
                        ("range", optional_text(item.range.as_deref())),
                        ("excerpt", Value::from(item.excerpt.as_str())),
                        ("body", Value::from(item.body.as_str())),
                        ("outdated", Value::Bool(item.outdated)),
                        ("reply_to", optional_text(item.reply_to.as_deref())),
                        ("revealable", Value::Bool(item.revealable)),
                    ])
                })
                .collect();
            Value::record([
                ("path", Value::from(group.path.as_str())),
                ("dir", Value::from(group.dir.as_str())),
                ("name", Value::from(group.name.as_str())),
                ("items", Value::List(items.into())),
            ])
        })
        .collect();
    let guide: Vec<Value> = preview.guide.iter().map(guide_item_value).collect();
    let sent_files: Vec<Value> = preview
        .sent
        .files
        .iter()
        .map(|group| {
            let items: Vec<Value> = group
                .items
                .iter()
                .map(|item| {
                    Value::record([
                        ("id", Value::from(item.id.as_str())),
                        ("range", optional_text(item.range.as_deref())),
                        ("body", Value::from(item.body.as_str())),
                        ("answer", optional_text(item.answer.as_deref())),
                        ("answer_formatted", Value::Bool(item.answer_formatted)),
                        (
                            "side",
                            item.side.map_or(Value::Nil, |side| {
                                Value::from(match side {
                                    reviu_core::domain::review::Side::Old => "old",
                                    reviu_core::domain::review::Side::New => "new",
                                })
                            }),
                        ),
                        ("start", item.start.map_or(Value::Nil, number)),
                        ("end", item.end.map_or(Value::Nil, number)),
                        ("code", Value::from(item.code.as_str())),
                        ("revealable", Value::Bool(item.revealable)),
                    ])
                })
                .collect();
            Value::record([
                ("path", Value::from(group.path.as_str())),
                ("dir", Value::from(group.dir.as_str())),
                ("name", Value::from(group.name.as_str())),
                ("items", Value::List(items.into())),
            ])
        })
        .collect();
    let sent_guide: Vec<Value> = preview.sent.guide.iter().map(guide_item_value).collect();
    Value::record([
        ("revision", Value::from(preview.revision.as_str())),
        ("note", Value::from(preview.note.as_str())),
        ("message", Value::from(preview.message.as_str())),
        ("editable", Value::Bool(preview.editable)),
        ("files", Value::List(files.into())),
        ("guide", Value::List(guide.into())),
        (
            "sent",
            Value::record([
                ("files", Value::List(sent_files.into())),
                ("guide", Value::List(sent_guide.into())),
            ]),
        ),
    ])
}

fn guide_item_value(item: &view::ReviewGuideItemView) -> Value {
    Value::record([
        ("id", Value::from(item.id.as_str())),
        ("point", Value::from(item.point.as_str())),
        ("stop_title", Value::from(item.stop_title.as_str())),
        ("title", Value::from(item.title.as_str())),
        ("body", Value::from(item.body.as_str())),
        ("reply_to", optional_text(item.reply_to.as_deref())),
        ("answer", optional_text(item.answer.as_deref())),
        ("answer_formatted", Value::Bool(item.answer_formatted)),
        ("revealable", Value::Bool(item.revealable)),
    ])
}

fn tree_value(row: &TreeRowView) -> Value {
    Value::record([
        ("id", Value::from(row.path.as_str())),
        ("depth", Value::Num(f64::from(row.depth))),
        ("name", Value::from(row.name.as_str())),
        ("path", Value::from(row.path.as_str())),
        ("dir", Value::Bool(row.dir)),
        ("collapsed", Value::Bool(row.collapsed)),
        ("file", row.file.map_or(Value::Nil, count)),
        (
            "status",
            row.status
                .map_or(Value::Nil, |status| Value::from(file_status_name(status))),
        ),
        ("additions", number(row.additions)),
        ("deletions", number(row.deletions)),
        ("additions_text", short_count(row.additions)),
        ("deletions_text", short_count(row.deletions)),
        ("seen", Value::Bool(row.seen)),
        ("selected", Value::Bool(row.selected)),
        ("drafts", number(row.drafts)),
    ])
}

pub(crate) fn row_view_value(
    row: &RowView,
    syntax: Option<&crate::syntax::RowSyntax>,
    row_number: usize,
    across: Option<(&str, usize)>,
    fold: Option<&reviu_core::app::diff_rows::FoldId>,
) -> Value {
    let across = (
        "across",
        across.map_or(Value::Nil, |(path, columns)| {
            Value::record([("path", Value::from(path)), ("columns", count(columns))])
        }),
    );
    let fold_field = (
        "identity",
        fold.map_or(Value::Nil, |id| {
            Value::record([
                ("path", Value::from(id.path.as_str())),
                (
                    "side",
                    Value::from(match id.side {
                        reviu_core::domain::review::Side::Old => "old",
                        reviu_core::domain::review::Side::New => "new",
                    }),
                ),
                ("line", number(id.line)),
            ])
        }),
    );
    let row_field = ("row", count(row_number));
    match row {
        RowView::TestHeader { sort } => Value::record([
            ("type", Value::from("test_header")),
            row_field,
            ("sort", Value::from(*sort)),
        ]),
        RowView::Test {
            title,
            status,
            extra,
            open,
        } => Value::record([
            ("type", Value::from("test")),
            row_field,
            ("title", Value::from(title.as_str())),
            ("status", Value::from(*status)),
            ("extra", optional_text(extra.as_deref())),
            ("open", Value::Bool(*open)),
        ]),
        RowView::FileHeader {
            file,
            path,
            old_path,
            status,
            additions,
            deletions,
            seen,
            collapsed,
            selected,
            held,
            seen_label,
            seen_toggle,
            markdown,
        } => Value::record([
            ("type", Value::from("file_header")),
            row_field,
            ("file", count(*file)),
            ("path", Value::from(path.as_str())),
            ("old_path", optional_text(old_path.as_deref())),
            ("status", Value::from(file_status_name(*status))),
            ("additions", number(*additions)),
            ("deletions", number(*deletions)),
            ("additions_text", short_count(*additions)),
            ("deletions_text", short_count(*deletions)),
            ("seen", Value::Bool(*seen)),
            ("collapsed", Value::Bool(*collapsed)),
            ("selected", Value::Bool(*selected)),
            ("held", Value::Bool(*held)),
            ("seen_label", optional_text(seen_label.as_deref())),
            ("seen_toggle", optional_text(seen_toggle.as_deref())),
            ("markdown", Value::Bool(*markdown)),
        ]),
        RowView::Tail { omitted } => Value::record([
            ("type", Value::from("tail")),
            row_field,
            fold_field,
            ("omitted", omitted.map_or(Value::Nil, number)),
        ]),
        RowView::HunkHeader { text, omitted } => Value::record([
            ("omitted", omitted.map_or(Value::Nil, number)),
            ("type", Value::from("hunk_header")),
            row_field,
            fold_field,
            ("text", Value::from(text.as_str())),
        ]),
        RowView::SeenGap { omitted } => Value::record([
            ("type", Value::from("seen_gap")),
            row_field,
            fold_field,
            ("omitted", number(*omitted)),
        ]),
        RowView::Fold {
            context,
            context_omitted,
            seen,
            text,
        } => Value::record([
            ("type", Value::from("fold")),
            row_field,
            fold_field,
            ("context", Value::Bool(*context)),
            (
                "context_omitted",
                context_omitted.map_or(Value::Nil, number),
            ),
            ("seen", seen.map_or(Value::Nil, number)),
            ("text", Value::from(text.as_str())),
        ]),
        RowView::Line {
            kind,
            old_no,
            new_no,
            text,
            display_offset,
            source_indent,
            one_sided,
            digits,
            no_newline,
            treatment,
            marks,
            move_link,
        } => Value::record([
            ("type", Value::from("line")),
            row_field,
            across,
            ("kind", Value::from(line_kind_name(*kind))),
            ("old_no", old_no.map_or(Value::Nil, number)),
            ("new_no", new_no.map_or(Value::Nil, number)),
            ("text", Value::from(text.as_str())),
            ("source_indent", optional_text(source_indent.as_deref())),
            ("one_sided", Value::Bool(*one_sided)),
            ("digits", number(*digits)),
            ("no_newline", Value::Bool(*no_newline)),
            ("treatment", Value::from(treatment_name(*treatment))),
            ("marks", marks_value(marks)),
            ("move_link", move_link_value(move_link.as_ref())),
            (
                "spans",
                display_spans(syntax.map(|s| s.line.as_slice()), *display_offset),
            ),
        ]),
        RowView::SplitLine {
            left,
            right,
            one_sided,
            digits,
        } => Value::record([
            ("type", Value::from("split_line")),
            row_field,
            across,
            ("one_sided", Value::Bool(*one_sided)),
            ("digits", number(*digits)),
            (
                "left",
                left.as_ref().map_or(Value::Nil, |line| {
                    side_line_value(line, syntax.map(|s| s.left.as_slice()))
                }),
            ),
            (
                "right",
                right.as_ref().map_or(Value::Nil, |line| {
                    side_line_value(line, syntax.map(|s| s.right.as_slice()))
                }),
            ),
        ]),
        RowView::Note { file, note } => Value::record([
            ("type", Value::from("note")),
            row_field,
            ("file", count(*file)),
            ("note", Value::from(file_note_name(*note))),
            (
                "lines",
                match note {
                    FileNote::Large { lines } => short_count(*lines),
                    _ => Value::Nil,
                },
            ),
        ]),
    }
}

fn side_line_value(line: &SideLine, spans: Option<&[crate::syntax::SyntaxSpan]>) -> Value {
    Value::record([
        ("kind", Value::from(line_kind_name(line.kind))),
        ("no", number(line.no)),
        ("text", Value::from(line.text.as_str())),
        (
            "source_indent",
            optional_text(line.source_indent.as_deref()),
        ),
        ("no_newline", Value::Bool(line.no_newline)),
        ("treatment", Value::from(treatment_name(line.treatment))),
        ("marks", marks_value(&line.marks)),
        ("move_link", move_link_value(line.move_link.as_ref())),
        ("spans", display_spans(spans, line.display_offset)),
    ])
}

fn treatment_name(treatment: view::LineTreatment) -> &'static str {
    match treatment {
        view::LineTreatment::Plain => "plain",
        view::LineTreatment::Whitespace => "whitespace",
        view::LineTreatment::Moved => "moved",
    }
}

fn marks_value(marks: &[view::TextMark]) -> Value {
    let items: Vec<Value> = marks
        .iter()
        .map(|mark| Value::record([("start", count(mark.start)), ("finish", count(mark.end))]))
        .collect();
    Value::List(items.into())
}

fn move_link_value(link: Option<&view::MoveLink>) -> Value {
    let Some(link) = link else {
        return Value::Nil;
    };
    let (path, side, line) = &link.destination;
    Value::record([
        (
            "destination",
            Value::record([
                ("path", Value::from(path.as_str())),
                (
                    "side",
                    Value::from(match side {
                        reviu_core::domain::review::Side::Old => "old",
                        reviu_core::domain::review::Side::New => "new",
                    }),
                ),
                ("line", number(*line)),
            ]),
        ),
        ("label", Value::from(link.label.as_str())),
        ("description", Value::from(link.description.as_str())),
        ("path", Value::from(link.path.as_str())),
        (
            "side",
            Value::from(match link.side {
                reviu_core::domain::review::Side::Old => "old",
                reviu_core::domain::review::Side::New => "new",
            }),
        ),
        ("line", number(link.line)),
        ("clickable", Value::Bool(link.clickable)),
    ])
}

pub(crate) fn spans_value(spans: Option<&[crate::syntax::SyntaxSpan]>) -> Value {
    display_spans(spans, DisplayOffset::default())
}

fn display_spans(spans: Option<&[crate::syntax::SyntaxSpan]>, offset: DisplayOffset) -> Value {
    let Some(spans) = spans else {
        return Value::Nil;
    };
    let items: Vec<Value> = spans
        .iter()
        .filter_map(|span| {
            let (start, end) = offset.span(span.start, span.end)?;
            Some(Value::record([
                ("start", count(start)),
                ("finish", count(end)),
                ("token", Value::from(span.token.as_str())),
            ]))
        })
        .collect();
    Value::List(items.into())
}

fn file_status_name(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Added => "added",
        FileStatus::Modified => "modified",
        FileStatus::Deleted => "deleted",
        FileStatus::Renamed => "renamed",
        FileStatus::Copied => "copied",
    }
}

fn line_kind_name(kind: LineKind) -> &'static str {
    match kind {
        LineKind::Context => "context",
        LineKind::Added => "added",
        LineKind::Removed => "removed",
    }
}

fn file_note_name(note: FileNote) -> &'static str {
    match note {
        FileNote::Binary => "binary",
        FileNote::ModeOnly => "mode_only",
        FileNote::RenamedOnly => "renamed_only",
        FileNote::Empty => "empty",
        FileNote::Large { .. } => "large",
    }
}

fn sidebar_projection(state: &AppState, connectors: &mut SidebarConnectors) -> Value {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let projects = view::sidebar(state);
    connectors.update(&projects);
    let groups = projects
        .iter()
        .map(|project| {
            sidebar_project_value(
                project,
                home.as_deref(),
                connectors.for_project(&project.path),
                connectors.for_bookmarks(&project.path),
            )
        })
        .collect::<Vec<_>>();
    Value::List(groups.into())
}

fn sidebar_project_value(
    project: &SidebarProject,
    home: Option<&Path>,
    connectors: &[SidebarConnector],
    bookmark_connectors: &[SidebarConnector],
) -> Value {
    let (state, error) = match &project.state {
        ProjectState::Loading => ("loading", None),
        ProjectState::Ready => ("ready", None),
        ProjectState::Failed(error) => ("failed", Some(error.as_str())),
    };
    let rows = |items: &[SidebarItem]| {
        Value::List(items.iter().map(sidebar_value).collect::<Vec<_>>().into())
    };
    Value::record([
        ("path", Value::from(project.path.to_string_lossy().as_ref())),
        (
            "display_path",
            Value::from(view::tilde_path(&project.path, home).as_str()),
        ),
        ("name", Value::from(project.name.as_str())),
        ("live", Value::Bool(project.live)),
        ("folded", Value::Bool(project.folded)),
        ("state", Value::from(state)),
        ("error", optional_text(error)),
        ("removable", Value::Bool(project.removable)),
        ("inert", Value::Bool(project.inert)),
        ("rows", rows(&project.rows)),
        ("connectors", sidebar_connector_values(connectors)),
        ("bookmark_rows", rows(&project.bookmark_rows)),
        (
            "bookmark_connectors",
            sidebar_connector_values(bookmark_connectors),
        ),
        (
            "rail",
            Value::List(
                project
                    .rail
                    .iter()
                    .map(|&index| count(index))
                    .collect::<Vec<_>>()
                    .into(),
            ),
        ),
        ("empty", rows(&project.empty)),
        ("empty_open", Value::Bool(project.empty_open)),
    ])
}

fn sidebar_connector_values(connectors: &[SidebarConnector]) -> Value {
    Value::List(
        connectors
            .iter()
            .map(sidebar_connector_value)
            .collect::<Vec<_>>()
            .into(),
    )
}

fn sidebar_connector_value(connector: &SidebarConnector) -> Value {
    let start = match connector.start {
        SidebarConnectorStart::ParentRingBottom => "ring_bottom",
        SidebarConnectorStart::ChildRingTop => "ring_top",
        SidebarConnectorStart::ElbowBottom => "elbow_bottom",
    };
    Value::record([
        ("name", Value::from(connector.name.as_str())),
        ("row", count(connector.row)),
        ("start_row", count(connector.start_row)),
        ("start", Value::from(start)),
        ("turn", Value::Bool(connector.turn)),
        ("last", Value::Bool(connector.last)),
    ])
}

fn sidebar_value(item: &SidebarItem) -> Value {
    Value::record([
        ("name", Value::from(item.name.as_str())),
        (
            "path",
            item.checkout_path.as_ref().map_or(Value::Nil, |path| {
                Value::from(path.to_string_lossy().as_ref())
            }),
        ),
        ("status", Value::from(status_name(item.status))),
        ("working", Value::Bool(item.working)),
        ("active", Value::Bool(item.active)),
        ("hidden", Value::Bool(item.hidden)),
        ("visibility_label", Value::from(item.visibility_label)),
        (
            "stats",
            item.stats.map_or(Value::Nil, |stats| {
                Value::record([
                    ("files", number(stats.files)),
                    ("additions", number(stats.additions)),
                    ("deletions", number(stats.deletions)),
                    ("additions_text", short_count(stats.additions)),
                    ("deletions_text", short_count(stats.deletions)),
                ])
            }),
        ),
        ("stacked", Value::Bool(item.stacked)),
        ("parent", optional_text(item.parent.as_deref())),
        ("more", number(item.more)),
        ("open", Value::Bool(item.open)),
        ("levels", number(item.levels)),
        ("levels_open", Value::Bool(item.levels_open)),
        (
            "level",
            item.level.as_ref().map_or(Value::Nil, sidebar_level_value),
        ),
    ])
}

fn sidebar_level_value(level: &SidebarLevel) -> Value {
    Value::record([
        ("workspace", Value::from(level.workspace.as_str())),
        ("label", Value::from(level.label.as_str())),
        ("name", Value::from(level.name.as_str())),
        ("commit", Value::from(level.commit.as_str())),
    ])
}

fn projects_value(items: &[ProjectItem]) -> Value {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let items: Vec<Value> = items
        .iter()
        .map(|item| {
            let path = view::tilde_path(Path::new(&item.root), home.as_deref());
            Value::record([
                ("name", Value::from(item.name.as_str())),
                ("root", Value::from(item.root.as_str())),
                ("path", Value::from(path.as_str())),
                ("active", Value::Bool(item.active)),
                ("removable", Value::Bool(item.removable)),
            ])
        })
        .collect();
    Value::List(items.into())
}

fn launch_apps(state: &AppState) -> (bool, bool) {
    (
        view::can_launch(state, LaunchApp::Editor),
        view::can_launch(state, LaunchApp::Terminal),
    )
}

fn launch_value((editor, terminal): (bool, bool)) -> Value {
    Value::record([
        ("editor", Value::Bool(editor)),
        ("terminal", Value::Bool(terminal)),
    ])
}

fn home_value(state: &AppState) -> Value {
    let model = view::home(state);
    let cards: Vec<Value> = model.cards.iter().map(card_value).collect();
    Value::record([
        ("reviewed", number(model.reviewed)),
        ("total", number(model.total)),
        ("additions", number(model.additions)),
        ("deletions", number(model.deletions)),
        ("drafts", number(model.drafts)),
        ("has_hidden", Value::Bool(model.has_hidden)),
        (
            "next",
            model.next.as_deref().map_or(Value::Nil, Value::from),
        ),
        ("cards", Value::List(cards.into())),
        ("settled", Value::Bool(model.settled)),
        ("inicio_count", optional_text(model.inicio_count.as_deref())),
        ("recent_limit", count(view::HOME_RECENT)),
    ])
}

fn card_value(card: &HomeCard) -> Value {
    Value::record([
        ("name", Value::from(card.name.as_str())),
        (
            "project",
            Value::from(card.project.to_string_lossy().as_ref()),
        ),
        ("repo", Value::from(card.repo.as_str())),
        ("title", Value::from(card.title.as_str())),
        ("status", Value::from(status_name(card.status))),
        ("working", Value::Bool(card.working)),
        ("drafts", number(card.drafts)),
        ("stats", stats_value(&card.stats)),
        ("visibility_label", Value::from(card.visibility_label)),
    ])
}

fn stats_value(stats: &Load<DiffStats>) -> Value {
    let (state, files, additions, deletions) = match stats {
        Load::Idle => ("idle", 0, 0, 0),
        Load::Loading => ("loading", 0, 0, 0),
        Load::Ready(stats) => ("ready", stats.files, stats.additions, stats.deletions),
        Load::Failed(_) => ("failed", 0, 0, 0),
    };
    Value::record([
        ("state", Value::from(state)),
        ("files", number(files)),
        ("additions", number(additions)),
        ("deletions", number(deletions)),
    ])
}

fn header_value(state: &AppState) -> Value {
    let Some(header) = view::header(state) else {
        return Value::Nil;
    };
    Value::record([
        ("can_review", Value::Bool(header.can_review)),
        ("name", Value::from(header.name.as_str())),
        ("repo", Value::from(header.repo.as_str())),
        ("status", Value::from(status_name(header.status))),
        ("working", Value::Bool(header.working)),
        ("base", Value::from(header.base.as_str())),
        ("head", Value::from(header.head.as_str())),
        ("base_id", Value::from(header.base_id.as_str())),
        ("head_id", Value::from(header.head_id.as_str())),
        ("files", number(header.files)),
        ("additions", number(header.additions)),
        ("deletions", number(header.deletions)),
        ("drafts", number(header.drafts)),
    ])
}

#[cfg(test)]
pub(crate) fn themes_value(state: &AppState) -> Value {
    let view = view::themes(state);
    let included = included_themes_value(&state.settings.themes);
    let offered = offered_themes_value(&state.settings.themes);
    let custom = theme_custom_views_value(&view.custom);
    let draft = view
        .draft
        .as_ref()
        .map(|draft| {
            let tokens = theme_token_map_value(&draft.tokens);
            let groups = theme_groups_value(&draft.groups);
            theme_draft_record(
                draft.name.as_str(),
                draft.base,
                draft.is_new,
                draft.dirty,
                draft.name_error.as_deref(),
                draft.can_save,
                draft.filter.as_str(),
                tokens,
                groups,
            )
        })
        .unwrap_or(Value::Nil);
    theme_themes_record(
        view.can_edit,
        view.dark.as_ref(),
        view.light.as_ref(),
        included,
        custom,
        offered,
        draft,
    )
}

pub(crate) fn included_themes_value(custom: &[CustomTheme]) -> Value {
    let items: Vec<Value> = offered_included_themes(custom)
        .map(|theme| {
            theme_custom_theme_value(
                theme.id.as_str(),
                theme.name,
                theme.base,
                theme_token_map_value(&theme.tokens),
            )
        })
        .collect();
    Value::List(items.into())
}

pub(crate) fn theme_custom_theme_value(
    id: &str,
    name: &str,
    base: Appearance,
    tokens: Value,
) -> Value {
    Value::record([
        ("id", Value::from(id)),
        ("name", Value::from(name)),
        ("base", Value::from(base_model_name(base))),
        ("tokens", tokens),
    ])
}

/// Each appearance's themes in the order the picker shows them.
pub(crate) fn offered_themes_value(custom: &[CustomTheme]) -> Value {
    let list = |appearance| {
        let items: Vec<Value> = view::offered_themes(custom, appearance)
            .iter()
            .map(|theme| {
                let (kind, id) = match theme {
                    view::OfferedTheme::Base => return Value::record([("kind", "base".into())]),
                    view::OfferedTheme::Included(id) => ("included", id),
                    view::OfferedTheme::Custom(id) => ("custom", id),
                };
                Value::record([("kind", kind.into()), ("id", id.as_str().into())])
            })
            .collect();
        Value::List(items.into())
    };
    Value::record([
        ("dark", list(Appearance::Dark)),
        ("light", list(Appearance::Light)),
    ])
}

#[cfg(test)]
pub(crate) fn theme_custom_views_value(custom: &[view::CustomThemeView]) -> Value {
    let items: Vec<Value> = custom
        .iter()
        .map(|theme| {
            theme_custom_theme_value(
                theme.id.as_str(),
                theme.name.as_str(),
                theme.base,
                theme_token_map_value(&theme.tokens),
            )
        })
        .collect();
    Value::List(items.into())
}

pub(crate) fn theme_token_map_value(tokens: &BTreeMap<String, String>) -> Value {
    Value::record(
        tokens
            .iter()
            .map(|(name, text)| (name.as_str(), Value::from(text.as_str()))),
    )
}

pub(crate) fn theme_groups_value(groups: &[view::ThemeGroupView]) -> Value {
    let items: Vec<Value> = groups
        .iter()
        .map(|group| {
            let tokens: Vec<Value> = group.tokens.iter().map(theme_token_value).collect();
            Value::record([
                ("id", Value::from(group.id)),
                ("title", Value::from(group.title)),
                ("tokens", Value::List(tokens.into())),
            ])
        })
        .collect();
    Value::List(items.into())
}

fn theme_token_value(row: &view::ThemeTokenView) -> Value {
    let (kind, min, max, step, choices) = match row.kind {
        TokenKind::Color => ("color", None, None, None, None),
        TokenKind::Number { min, max, step } => ("number", Some(min), Some(max), Some(step), None),
        TokenKind::Font => ("font", None, None, None, None),
        TokenKind::Shadow => ("shadow", None, None, None, None),
        TokenKind::Choice(choices) => ("choice", None, None, None, Some(choices)),
    };
    let optional_number =
        |value: Option<f32>| value.map_or(Value::Nil, |value| Value::Num(f64::from(value)));
    Value::record([
        ("name", Value::from(row.name)),
        ("label", Value::from(row.label)),
        ("kind", Value::from(kind)),
        ("min", optional_number(min)),
        ("max", optional_number(max)),
        ("step", optional_number(step)),
        (
            "choices",
            choices.map_or(Value::Nil, |choices| {
                Value::List(choices.iter().map(|choice| Value::from(*choice)).collect())
            }),
        ),
        ("overridden", Value::Bool(row.overridden)),
    ])
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn theme_draft_record(
    name: &str,
    base: Appearance,
    is_new: bool,
    dirty: bool,
    name_error: Option<&str>,
    can_save: bool,
    filter: &str,
    tokens: Value,
    groups: Value,
) -> Value {
    Value::record([
        ("name", Value::from(name)),
        ("base", Value::from(base_model_name(base))),
        ("is_new", Value::Bool(is_new)),
        ("dirty", Value::Bool(dirty)),
        ("name_error", optional_text(name_error)),
        ("can_save", Value::Bool(can_save)),
        ("filter", Value::from(filter)),
        ("tokens", tokens),
        ("groups", groups),
    ])
}

pub(crate) fn theme_themes_record(
    can_edit: bool,
    dark: Option<&reviu_core::domain::theme::ThemeId>,
    light: Option<&reviu_core::domain::theme::ThemeId>,
    included: Value,
    custom: Value,
    offered: Value,
    draft: Value,
) -> Value {
    Value::record([
        ("can_edit", Value::Bool(can_edit)),
        (
            "dark",
            dark.map_or(Value::Nil, |id| Value::from(id.as_str())),
        ),
        (
            "light",
            light.map_or(Value::Nil, |id| Value::from(id.as_str())),
        ),
        ("included", included),
        ("custom", custom),
        ("offered", offered),
        ("draft", draft),
    ])
}

fn base_model_name(base: Appearance) -> &'static str {
    match base {
        Appearance::Dark => "dark",
        Appearance::Light => "light",
    }
}

fn theme_choice_name(choice: ThemeChoice) -> &'static str {
    match choice {
        ThemeChoice::System => "system",
        ThemeChoice::Dark => "dark",
        ThemeChoice::Light => "light",
    }
}

fn theme_name(choice: ThemeChoice, system_dark: bool) -> &'static str {
    match choice {
        ThemeChoice::Dark => "dark",
        ThemeChoice::Light => "light",
        ThemeChoice::System => {
            if system_dark {
                "dark"
            } else {
                "light"
            }
        }
    }
}

fn status_name(status: ReviewStatus) -> &'static str {
    match status {
        ReviewStatus::Unreviewed => "unreviewed",
        ReviewStatus::NewChanges => "new_changes",
        ReviewStatus::FeedbackSent => "feedback_sent",
        ReviewStatus::Reviewed => "reviewed",
    }
}

fn optional_text(value: Option<&str>) -> Value {
    value.map_or(Value::Nil, Value::from)
}

fn number(value: u32) -> Value {
    Value::Num(f64::from(value))
}

pub(crate) fn short_count(value: u32) -> Value {
    Value::from(reviu_core::app::view::short_count(value).as_str())
}

fn count(value: usize) -> Value {
    Value::Num(value as f64)
}
