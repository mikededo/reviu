use std::collections::BTreeMap;

use serde::Serialize;

use crate::app::state::guide::GuideRequestFailure;
use crate::app::state::{
    AppState, CodeKey, CodeRow, GuideLoad, OtherFile, ResolvedCode, ResolvedGuide, Route,
};
use crate::app::view::{DraftView, drafts};
use crate::domain::diff::{Diff, FileStatus};
use crate::domain::guide::{
    DbRelation, DbTable, FlowEdge, FlowNode, GuideImage, Stop, TableColumn, TimelineEvent, Visual,
};
use crate::domain::review::{ReviewStatus, Side};
use crate::domain::settings::Settings;

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum GuideScreen {
    Loading,
    Failed {
        error: String,
        request: Option<RequestView>,
    },
    Empty {
        request: Option<RequestView>,
    },
    Ready(GuideView),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum RequestView {
    Unavailable,
    Sending,
    Failed(GuideRequestFailure),
    Pending {
        stopped: bool,
        /// Titles of the stops being written, once the thread has decided them.
        stops: Vec<String>,
        said: Option<String>,
        thread_title: String,
        thread_url: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RailItem {
    pub id: String,
    pub title: String,
    pub area: String,
    pub read: bool,
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GuideView {
    pub stale: bool,
    /// Whether to say it is stale: not once the reader has ignored it for this guide.
    pub stale_notice: bool,
    pub request: Option<RequestView>,
    pub rail: Vec<RailItem>,
    /// How many of the changed files the stops explain, while the guide is current.
    pub coverage: Option<Coverage>,
    pub comment_points: Vec<String>,
    pub comment_lines: Vec<(CodeKey, Side, u32)>,
    pub position: GuidePosition,
    pub can_review: bool,
    pub reviewed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coverage {
    pub explained: usize,
    pub changed: usize,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum GuidePosition {
    Overview {
        title: String,
        lead: String,
        cards: Vec<OverviewCard>,
        drafts: Vec<DraftView>,
    },
    Stop(StopView),
    Files {
        files: Vec<OtherFile>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OverviewCard {
    pub id: String,
    pub area: String,
    pub title: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub lead: String,
}

/// A file a stop shows code from, with its place in the diff on screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StopFile {
    pub path: String,
    pub file: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StopView {
    pub id: String,
    pub area: String,
    pub title: String,
    pub lead: String,
    pub files: Vec<StopFile>,
    pub before: Option<String>,
    pub after: Option<String>,
    pub read: bool,
    pub visual: Option<VisualView>,
    pub visual_drafts: Vec<DraftView>,
    pub context: Option<ContextView>,
    pub changes: Vec<ChangeView>,
    pub decisions: Vec<DecisionView>,
    pub questions: Vec<QuestionView>,
    pub tests: Vec<CodeRefView>,
    pub more: Vec<CodeRefView>,
    pub drafts: Vec<DraftView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ContextView {
    pub point: String,
    pub title: String,
    pub body: String,
    pub source: Option<String>,
    pub visual: Option<VisualView>,
    pub drafts: Vec<DraftView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChangeView {
    pub id: String,
    pub title: String,
    pub body: String,
    pub code: Vec<CodeRefView>,
    pub drafts: Vec<DraftView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DecisionView {
    pub id: String,
    pub title: String,
    pub body: String,
    pub reason: Option<String>,
    pub drafts: Vec<DraftView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuestionView {
    pub id: String,
    pub title: String,
    pub body: String,
    pub drafts: Vec<DraftView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CodeRefView {
    pub key: CodeKey,
    pub label: String,
    pub path: String,
    pub side: Side,
    pub start: u32,
    pub end: u32,
    pub digits: u32,
    pub code: ResolvedCode,
    pub drafts: Vec<DraftView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VisualView {
    Flow {
        graphs: Vec<FlowGraphView>,
    },
    Timeline {
        events: Vec<TimelineEvent>,
    },
    Tables {
        tables: Vec<DbTable>,
        relations: Vec<DbRelation>,
    },
    Table {
        columns: Vec<TableColumn>,
        rows: Vec<Vec<String>>,
    },
    Images {
        items: Vec<GuideImage>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FlowGraphView {
    pub label: Option<String>,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
    pub layers: Vec<Vec<usize>>,
}

fn visual_view(visual: &Visual) -> VisualView {
    match visual {
        Visual::Flow(flow) => VisualView::Flow {
            graphs: flow
                .graphs
                .iter()
                .map(|graph| FlowGraphView {
                    label: graph.label.clone(),
                    nodes: graph.nodes.clone(),
                    edges: graph.edges.clone(),
                    layers: graph.layers().unwrap_or_default(),
                })
                .collect(),
        },
        Visual::Timeline(timeline) => VisualView::Timeline {
            events: timeline.events.clone(),
        },
        Visual::Tables(tables) => VisualView::Tables {
            tables: tables.tables.clone(),
            relations: tables.relations.clone(),
        },
        Visual::Table(table) => VisualView::Table {
            columns: table.columns.clone(),
            rows: table.rows.clone(),
        },
        Visual::Images(images) => VisualView::Images {
            items: images.items.clone(),
        },
    }
}

fn count_label(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

fn guide_point_drafts(all: &[DraftView]) -> (BTreeMap<String, Vec<DraftView>>, Vec<DraftView>) {
    let mut points: BTreeMap<String, Vec<DraftView>> = BTreeMap::new();
    let mut lines = Vec::new();
    for draft in all {
        if let Some(point) = &draft.point {
            points.entry(point.clone()).or_default().push(draft.clone());
        } else if draft.side.is_some() {
            lines.push(draft.clone());
        }
    }
    (points, lines)
}

/// Line comments whose first line is one of the shown rows, on either side.
fn line_drafts_for(lines: &[DraftView], path: &str, code: &ResolvedCode) -> Vec<DraftView> {
    let shows = |side: Option<Side>, number: Option<u32>| {
        code.rows.iter().any(|row| {
            let CodeRow::Line { left, right } = row else {
                return false;
            };
            let cell = match side {
                Some(Side::Old) => left,
                _ => right,
            };
            cell.as_ref().map(|cell| cell.number) == number && number.is_some()
        })
    };
    lines
        .iter()
        .filter(|draft| draft.path == path && shows(draft.side, draft.start))
        .cloned()
        .collect()
}

fn code_ref_view(
    key: CodeKey,
    reference: &crate::domain::guide::CodeRef,
    resolved: &ResolvedGuide,
    line_drafts: &[DraftView],
) -> CodeRefView {
    let code = resolved.code.get(&key).cloned().unwrap_or(ResolvedCode {
        rows: Vec::new(),
        saved: false,
    });
    let path = reference.path.as_str().to_string();
    let drafts = line_drafts_for(line_drafts, &path, &code);
    let last = code
        .rows
        .iter()
        .filter_map(|row| match row {
            CodeRow::Line { left, right } => left.iter().chain(right).map(|cell| cell.number).max(),
            CodeRow::Gap => None,
        })
        .max()
        .unwrap_or(reference.end);
    CodeRefView {
        key,
        label: reference.label.clone(),
        path,
        side: reference.side,
        start: reference.start,
        end: reference.end,
        digits: crate::app::view::line_digits(last),
        code,
        drafts,
    }
}

fn stop_files(stop: &Stop, shown: Option<&Diff>, settings: &Settings) -> Vec<StopFile> {
    let mut files: Vec<StopFile> = Vec::new();
    let references = stop
        .changes
        .iter()
        .flat_map(|change| change.code.iter())
        .chain(stop.tests.iter())
        .chain(stop.more.iter());
    for reference in references {
        // A renamed file is one file, under the name it has now. A copy leaves its
        // source where it was.
        let found = shown.and_then(|diff| {
            let files = || diff.files.iter().enumerate();
            files()
                .find(|(_, file)| file.path == reference.path)
                .or_else(|| {
                    files().find(|(_, file)| {
                        file.status == FileStatus::Renamed
                            && file.old_path.as_ref() == Some(&reference.path)
                    })
                })
        });
        let path = found
            .map_or(&reference.path, |(_, file)| &file.path)
            .as_str();
        if files.iter().any(|file| file.path == path) {
            continue;
        }
        files.push(StopFile {
            path: path.to_string(),
            // Cambios does not select a file that is set apart.
            file: found
                .filter(|_| !settings.hides_file(path))
                .map(|(index, _)| index),
        });
    }
    files
}

fn build_stop(
    resolved: &ResolvedGuide,
    stop: &Stop,
    points: &BTreeMap<String, Vec<DraftView>>,
    line_drafts: &[DraftView],
    read: bool,
    shown: Option<&Diff>,
    settings: &Settings,
) -> StopView {
    let point = |id: &str| -> Vec<DraftView> { points.get(id).cloned().unwrap_or_default() };
    let visual_drafts = point(&format!("{}/visual", stop.id));
    let context = stop.context.as_ref().map(|context| ContextView {
        point: format!("{}/context", stop.id),
        title: context.title.clone(),
        body: context.body.clone(),
        source: context.source.clone(),
        visual: context.visual.as_ref().map(visual_view),
        drafts: point(&format!("{}/context", stop.id)),
    });
    let changes = stop
        .changes
        .iter()
        .enumerate()
        .map(|(change_index, change)| ChangeView {
            id: change.id.clone(),
            title: change.title.clone(),
            body: change.body.clone(),
            code: change
                .code
                .iter()
                .enumerate()
                .map(|(index, reference)| {
                    let key = CodeKey::Change {
                        stop: stop.id.clone(),
                        change: change_index,
                        index,
                    };
                    code_ref_view(key, reference, resolved, line_drafts)
                })
                .collect(),
            drafts: point(&change.id),
        })
        .collect();
    let decisions = stop
        .decisions
        .iter()
        .map(|decision| DecisionView {
            id: decision.id.clone(),
            title: decision.title.clone(),
            body: decision.body.clone(),
            reason: decision.reason.clone(),
            drafts: point(&decision.id),
        })
        .collect();
    let questions = stop
        .questions
        .iter()
        .map(|question| QuestionView {
            id: question.id.clone(),
            title: question.title.clone(),
            body: question.body.clone(),
            drafts: point(&question.id),
        })
        .collect();
    let tests = stop
        .tests
        .iter()
        .enumerate()
        .map(|(index, reference)| {
            let key = CodeKey::Tests {
                stop: stop.id.clone(),
                index,
            };
            code_ref_view(key, reference, resolved, line_drafts)
        })
        .collect();
    let more = stop
        .more
        .iter()
        .enumerate()
        .map(|(index, reference)| {
            let key = CodeKey::More {
                stop: stop.id.clone(),
                index,
            };
            code_ref_view(key, reference, resolved, line_drafts)
        })
        .collect();
    StopView {
        id: stop.id.clone(),
        area: stop.area.clone(),
        title: stop.title.clone(),
        lead: stop.lead.clone(),
        files: stop_files(stop, shown, settings),
        before: stop.before.clone(),
        after: stop.after.clone(),
        read,
        visual: stop.visual.as_ref().map(visual_view),
        visual_drafts,
        context,
        changes,
        decisions,
        questions,
        tests,
        more,
        drafts: point(&stop.id),
    }
}

fn comment_points(resolved: &ResolvedGuide) -> Vec<String> {
    let mut points = vec!["overview".to_string()];
    for stop in &resolved.guide.guide.stops {
        points.push(stop.id.clone());
        if stop.context.is_some() {
            points.push(format!("{}/context", stop.id));
        }
        if stop.visual.is_some() {
            points.push(format!("{}/visual", stop.id));
        }
        points.extend(stop.changes.iter().map(|change| change.id.clone()));
        points.extend(stop.decisions.iter().map(|decision| decision.id.clone()));
        points.extend(stop.questions.iter().map(|question| question.id.clone()));
    }
    points
}

fn comment_lines(resolved: &ResolvedGuide) -> Vec<(CodeKey, Side, u32)> {
    let mut lines = Vec::new();
    for (key, code) in &resolved.code {
        for row in &code.rows {
            if let CodeRow::Line { left, right } = row {
                lines.extend(
                    [(Side::Old, left), (Side::New, right)]
                        .into_iter()
                        .filter_map(|(side, cell)| {
                            Some((key.clone(), side, cell.as_ref()?.number))
                        }),
                );
            }
        }
    }
    lines
}

fn build_ready(
    state: &AppState,
    resolved: &ResolvedGuide,
    entry: &crate::app::state::WorkspaceEntry,
    open: &crate::app::state::OpenWorkspace,
) -> GuideView {
    let draft = &resolved.guide.guide;
    let request = crate::app::state::guide_view_request(state, &open.name);
    let stale_guide = crate::app::state::guide::stale_guide(open);
    let stale = stale_guide.is_some();
    let stale_notice = stale && entry.review.ignored_stale_guide.as_deref() != stale_guide;
    let all_drafts = drafts(state);
    let (points, line_drafts) = guide_point_drafts(&all_drafts);

    let stop_ids: Vec<String> = draft.stops.iter().map(|stop| stop.id.clone()).collect();
    let files = !resolved.files.is_empty();
    let current = if open.guide_stop == "overview" {
        "overview"
    } else if open.guide_stop == "files" && files {
        "files"
    } else if stop_ids.iter().any(|id| id == &open.guide_stop) {
        open.guide_stop.as_str()
    } else {
        "overview"
    };
    let is_read = |id: &str| {
        resolved
            .fingerprints
            .get(id)
            .is_some_and(|fingerprint| entry.review.is_stop_read(id, *fingerprint))
    };
    let mut rail = Vec::new();
    rail.push(RailItem {
        id: "overview".to_string(),
        title: "Todo el cambio".to_string(),
        area: count_label(draft.stops.len(), "parada", "paradas"),
        read: is_read("overview"),
        current: current == "overview",
    });
    for stop in &draft.stops {
        rail.push(RailItem {
            id: stop.id.clone(),
            title: stop.title.clone(),
            area: stop.area.clone(),
            read: is_read(&stop.id),
            current: current == stop.id,
        });
    }
    if files {
        rail.push(RailItem {
            id: "files".to_string(),
            title: "Otros archivos".to_string(),
            area: count_label(resolved.files.len(), "archivo", "archivos"),
            read: is_read("files"),
            current: current == "files",
        });
    }
    let position = match current {
        "overview" => GuidePosition::Overview {
            title: draft.title.clone(),
            lead: draft.lead.clone(),
            cards: draft
                .stops
                .iter()
                .map(|stop| OverviewCard {
                    id: stop.id.clone(),
                    area: stop.area.clone(),
                    title: stop.title.clone(),
                    before: stop.before.clone(),
                    after: stop.after.clone(),
                    lead: stop.lead.clone(),
                })
                .collect(),
            drafts: points.get("overview").cloned().unwrap_or_default(),
        },
        "files" => GuidePosition::Files {
            // The diff on screen can be newer than the one the guide was resolved with.
            files: resolved
                .files
                .iter()
                .map(|file| OtherFile {
                    file: open.diff.ready().and_then(|diff| {
                        diff.files.iter().position(|shown| shown.path == file.path)
                    }),
                    ..file.clone()
                })
                .collect(),
        },
        id => match draft.stops.iter().find(|stop| stop.id == id) {
            Some(stop) => GuidePosition::Stop(build_stop(
                resolved,
                stop,
                &points,
                &line_drafts,
                is_read(&stop.id),
                open.diff.ready().map(|diff| &**diff),
                &state.settings,
            )),
            None => GuidePosition::Overview {
                title: draft.title.clone(),
                lead: draft.lead.clone(),
                cards: Vec::new(),
                drafts: Vec::new(),
            },
        },
    };
    let (can_review, reviewed) = match open.diff.ready() {
        Some(diff) if entry.review_error.is_none() => (
            true,
            entry.review.status(&diff.range.head) == ReviewStatus::Reviewed,
        ),
        _ => (false, false),
    };
    let explained = resolved.explained;
    let changed = explained + resolved.files.len();
    let coverage = (!stale && changed > 0).then(|| Coverage {
        explained,
        changed,
        label: if changed == 1 {
            format!("{explained} de 1 archivo explicado")
        } else {
            format!("{explained} de {changed} archivos explicados")
        },
    });
    GuideView {
        stale,
        stale_notice,
        request,
        rail,
        coverage,
        comment_points: comment_points(resolved),
        comment_lines: comment_lines(resolved),
        position,
        can_review,
        reviewed,
    }
}

pub fn guide(state: &AppState) -> Option<GuideScreen> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    let open = state.open.as_ref().filter(|open| &open.name == name)?;
    let entry = state
        .workspaces
        .iter()
        .find(|entry| &entry.workspace.name == name)?;
    Some(match &open.guide_load {
        GuideLoad::Idle | GuideLoad::Loading => GuideScreen::Loading,
        GuideLoad::Missing => GuideScreen::Empty {
            request: crate::app::state::guide_view_request(state, name),
        },
        GuideLoad::Failed(text) => GuideScreen::Failed {
            error: text.clone(),
            request: crate::app::state::guide_view_request(state, name),
        },
        GuideLoad::Ready(resolved) => GuideScreen::Ready(build_ready(state, resolved, entry, open)),
    })
}
