use std::collections::BTreeMap;
use std::path::Path;

use reviu_core::app::state::{AppState, CodeKey, CodeRow, GuideLoad, Route, WorkspaceEntry};
use reviu_core::app::view::{self, DraftView, GuidePosition, GuideScreen, VisualView};
use reviu_core::domain::guide::Tone;
use reviu_core::domain::review::{Side, StopMark};
use zgx_script::Value;

use super::{count, line_kind_name, number, optional_text, short_count, workspace_key};

fn tone_name(tone: Tone) -> &'static str {
    match tone {
        Tone::Plain => "plain",
        Tone::Before => "before",
        Tone::After => "after",
    }
}

fn table_state_name(state: reviu_core::domain::guide::TableState) -> &'static str {
    match state {
        reviu_core::domain::guide::TableState::Existing => "existing",
        reviu_core::domain::guide::TableState::New => "new",
        reviu_core::domain::guide::TableState::Changed => "changed",
        reviu_core::domain::guide::TableState::Removed => "removed",
    }
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Old => "old",
        Side::New => "new",
    }
}

fn file_kind_name(kind: reviu_core::domain::settings::FileKind) -> &'static str {
    match kind {
        reviu_core::domain::settings::FileKind::Generated => "generated",
        reviu_core::domain::settings::FileKind::Lockfile => "lockfile",
        reviu_core::domain::settings::FileKind::Vendored => "vendored",
        reviu_core::domain::settings::FileKind::AgentConfig => "agent_config",
        reviu_core::domain::settings::FileKind::Test => "test",
    }
}

fn draft_value(draft: &DraftView) -> Value {
    Value::record([
        ("id", Value::from(draft.id.as_str())),
        ("body", Value::from(draft.body.as_str())),
        ("path", Value::from(draft.path.as_str())),
        (
            "side",
            draft
                .side
                .map_or(Value::Nil, |side| Value::from(side_name(side))),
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
}

fn drafts_value(drafts: &[DraftView]) -> Value {
    Value::List(drafts.iter().map(draft_value).collect())
}

fn request_value(request: &view::RequestView) -> Value {
    match request {
        view::RequestView::Unavailable => Value::record([("state", Value::from("unavailable"))]),
        view::RequestView::Sending => Value::record([("state", Value::from("sending"))]),
        view::RequestView::Failed(failure) => Value::record([
            (
                "state",
                Value::from(if failure.uncertain {
                    "uncertain"
                } else {
                    "failed"
                }),
            ),
            ("error", Value::from(failure.text.as_str())),
            ("thread_url", optional_text(failure.thread_url.as_deref())),
        ]),
        view::RequestView::Pending {
            stopped,
            stops,
            said,
            thread_title,
            thread_url,
        } => Value::record([
            (
                "stops",
                Value::List(
                    stops
                        .iter()
                        .map(|title| Value::from(title.as_str()))
                        .collect(),
                ),
            ),
            ("said", optional_text(said.as_deref())),
            (
                "state",
                Value::from(if *stopped { "stopped" } else { "waiting" }),
            ),
            ("thread_title", Value::from(thread_title.as_str())),
            ("thread_url", optional_text(thread_url.as_deref())),
        ]),
    }
}

fn visual_value(visual: &VisualView, images_dir: Option<&Path>) -> Value {
    match visual {
        VisualView::Flow { graphs } => {
            let graphs: Vec<Value> = graphs
                .iter()
                .map(|graph| {
                    let nodes: Vec<Value> = graph
                        .nodes
                        .iter()
                        .map(|node| {
                            Value::record([
                                ("id", Value::from(node.id.as_str())),
                                ("text", Value::from(node.text.as_str())),
                                (
                                    "detail",
                                    node.detail.as_deref().map_or(Value::Nil, Value::from),
                                ),
                                ("tone", Value::from(tone_name(node.tone))),
                                ("question", Value::Bool(node.question)),
                            ])
                        })
                        .collect();
                    let edges: Vec<Value> = graph
                        .edges
                        .iter()
                        .map(|edge| {
                            Value::record([
                                ("from", Value::from(edge.from.as_str())),
                                ("to", Value::from(edge.to.as_str())),
                                (
                                    "label",
                                    edge.label.as_deref().map_or(Value::Nil, Value::from),
                                ),
                            ])
                        })
                        .collect();
                    let layers: Vec<Value> = graph
                        .layers
                        .iter()
                        .map(|layer| {
                            Value::List(
                                layer
                                    .iter()
                                    .map(|index| Value::Num(*index as f64))
                                    .collect(),
                            )
                        })
                        .collect();
                    Value::record([
                        (
                            "label",
                            graph.label.as_deref().map_or(Value::Nil, Value::from),
                        ),
                        ("nodes", Value::List(nodes.into())),
                        ("edges", Value::List(edges.into())),
                        ("layers", Value::List(layers.into())),
                    ])
                })
                .collect();
            Value::record([
                ("type", Value::from("flow")),
                ("graphs", Value::List(graphs.into())),
            ])
        }
        VisualView::Timeline { events } => {
            let events: Vec<Value> = events
                .iter()
                .map(|event| {
                    Value::record([
                        ("start", Value::from(event.start.as_str())),
                        ("end", event.end.as_deref().map_or(Value::Nil, Value::from)),
                        ("label", Value::from(event.label.as_str())),
                        (
                            "note",
                            event.note.as_deref().map_or(Value::Nil, Value::from),
                        ),
                        ("tone", Value::from(tone_name(event.tone))),
                    ])
                })
                .collect();
            Value::record([
                ("type", Value::from("timeline")),
                ("events", Value::List(events.into())),
            ])
        }
        VisualView::Tables { tables, relations } => {
            let tables: Vec<Value> = tables
                .iter()
                .map(|table| {
                    let columns: Vec<Value> = table
                        .columns
                        .iter()
                        .map(|column| {
                            Value::record([
                                ("name", Value::from(column.name.as_str())),
                                (
                                    "note",
                                    column.note.as_deref().map_or(Value::Nil, Value::from),
                                ),
                                ("state", Value::from(table_state_name(column.state))),
                            ])
                        })
                        .collect();
                    Value::record([
                        ("name", Value::from(table.name.as_str())),
                        ("state", Value::from(table_state_name(table.state))),
                        ("columns", Value::List(columns.into())),
                    ])
                })
                .collect();
            let relations: Vec<Value> = relations
                .iter()
                .map(|relation| {
                    Value::record([
                        ("from_table", Value::from(relation.from_table.as_str())),
                        ("from_column", Value::from(relation.from_column.as_str())),
                        ("to_table", Value::from(relation.to_table.as_str())),
                        (
                            "label",
                            relation.label.as_deref().map_or(Value::Nil, Value::from),
                        ),
                    ])
                })
                .collect();
            Value::record([
                ("type", Value::from("tables")),
                ("tables", Value::List(tables.into())),
                ("relations", Value::List(relations.into())),
            ])
        }
        VisualView::Table { columns, rows } => {
            let columns: Vec<Value> = columns
                .iter()
                .map(|column| {
                    Value::record([
                        ("title", Value::from(column.title.as_str())),
                        ("tone", Value::from(tone_name(column.tone))),
                    ])
                })
                .collect();
            let rows: Vec<Value> = rows
                .iter()
                .map(|row| Value::List(row.iter().map(|cell| Value::from(cell.as_str())).collect()))
                .collect();
            Value::record([
                ("type", Value::from("table")),
                ("columns", Value::List(columns.into())),
                ("rows", Value::List(rows.into())),
            ])
        }
        VisualView::Images { items } => {
            let items: Vec<Value> = items
                .iter()
                .map(|image| {
                    let path = match images_dir {
                        // What `GuideImages` hands to the script.
                        Some(dir) => format!("host:{}", dir.join(&image.file).display()),
                        None => image.file.clone(),
                    };
                    Value::record([
                        ("label", Value::from(image.label.as_str())),
                        ("file", Value::from(path.as_str())),
                    ])
                })
                .collect();
            Value::record([
                ("type", Value::from("images")),
                ("items", Value::List(items.into())),
            ])
        }
    }
}

fn code_key_value(key: &CodeKey) -> Value {
    match key {
        CodeKey::Change {
            stop,
            change,
            index,
        } => Value::record([
            ("list", Value::from("change")),
            ("stop", Value::from(stop.as_str())),
            ("change", count(*change)),
            ("index", count(*index)),
        ]),
        CodeKey::Tests { stop, index } => Value::record([
            ("list", Value::from("tests")),
            ("stop", Value::from(stop.as_str())),
            ("change", Value::Nil),
            ("index", count(*index)),
        ]),
        CodeKey::More { stop, index } => Value::record([
            ("list", Value::from("more")),
            ("stop", Value::from(stop.as_str())),
            ("change", Value::Nil),
            ("index", count(*index)),
        ]),
    }
}

fn code_cell_value(cell: &reviu_core::app::state::CodeCell) -> Value {
    Value::record([
        ("number", number(cell.number)),
        ("kind", Value::from(line_kind_name(cell.kind))),
        ("text", Value::from(cell.text.as_str())),
    ])
}

fn code_row_value(row: &CodeRow) -> Value {
    match row {
        CodeRow::Gap => Value::record([("type", Value::from("gap"))]),
        CodeRow::Line { left, right } => Value::record([
            ("type", Value::from("line")),
            ("left", left.as_ref().map_or(Value::Nil, code_cell_value)),
            ("right", right.as_ref().map_or(Value::Nil, code_cell_value)),
        ]),
    }
}

fn code_ref_value(reference: &view::CodeRefView) -> Value {
    let rows: Vec<Value> = reference.code.rows.iter().map(code_row_value).collect();
    Value::record([
        ("key", code_key_value(&reference.key)),
        ("label", Value::from(reference.label.as_str())),
        ("path", Value::from(reference.path.as_str())),
        ("side", Value::from(side_name(reference.side))),
        ("start", number(reference.start)),
        ("end", number(reference.end)),
        ("digits", number(reference.digits)),
        ("saved", Value::Bool(reference.code.saved)),
        ("rows", Value::List(rows.into())),
        ("drafts", drafts_value(&reference.drafts)),
    ])
}

fn stop_value(stop: &view::StopView, images_dir: Option<&Path>) -> Value {
    let visual = stop
        .visual
        .as_ref()
        .map_or(Value::Nil, |visual| visual_value(visual, images_dir));
    let context = stop.context.as_ref().map_or(Value::Nil, |context| {
        Value::record([
            ("point", Value::from(context.point.as_str())),
            ("title", Value::from(context.title.as_str())),
            ("body", Value::from(context.body.as_str())),
            (
                "source",
                context.source.as_deref().map_or(Value::Nil, Value::from),
            ),
            (
                "visual",
                context
                    .visual
                    .as_ref()
                    .map_or(Value::Nil, |visual| visual_value(visual, images_dir)),
            ),
            ("drafts", drafts_value(&context.drafts)),
        ])
    });
    let changes: Vec<Value> = stop
        .changes
        .iter()
        .map(|change| {
            let code: Vec<Value> = change.code.iter().map(code_ref_value).collect();
            Value::record([
                ("id", Value::from(change.id.as_str())),
                ("title", Value::from(change.title.as_str())),
                ("body", Value::from(change.body.as_str())),
                ("code", Value::List(code.into())),
                ("drafts", drafts_value(&change.drafts)),
            ])
        })
        .collect();
    let decisions: Vec<Value> = stop
        .decisions
        .iter()
        .map(|decision| {
            Value::record([
                ("id", Value::from(decision.id.as_str())),
                ("title", Value::from(decision.title.as_str())),
                ("body", Value::from(decision.body.as_str())),
                (
                    "reason",
                    decision.reason.as_deref().map_or(Value::Nil, Value::from),
                ),
                ("drafts", drafts_value(&decision.drafts)),
            ])
        })
        .collect();
    let questions: Vec<Value> = stop
        .questions
        .iter()
        .map(|question| {
            Value::record([
                ("id", Value::from(question.id.as_str())),
                ("title", Value::from(question.title.as_str())),
                ("body", Value::from(question.body.as_str())),
                ("drafts", drafts_value(&question.drafts)),
            ])
        })
        .collect();
    let tests: Vec<Value> = stop.tests.iter().map(code_ref_value).collect();
    let more: Vec<Value> = stop.more.iter().map(code_ref_value).collect();
    let files: Vec<Value> = stop
        .files
        .iter()
        .map(|file| {
            Value::record([
                ("path", Value::from(file.path.as_str())),
                ("file", file.file.map_or(Value::Nil, count)),
            ])
        })
        .collect();
    Value::record([
        ("type", Value::from("stop")),
        ("id", Value::from(stop.id.as_str())),
        ("point", Value::from(stop.id.as_str())),
        ("point_title", Value::from(stop.title.as_str())),
        ("area", Value::from(stop.area.as_str())),
        ("title", Value::from(stop.title.as_str())),
        ("lead", Value::from(stop.lead.as_str())),
        ("files", Value::List(files.into())),
        (
            "before",
            stop.before.as_deref().map_or(Value::Nil, Value::from),
        ),
        (
            "after",
            stop.after.as_deref().map_or(Value::Nil, Value::from),
        ),
        ("read", Value::Bool(stop.read)),
        ("visual", visual),
        (
            "visual_point",
            Value::from(format!("{}/visual", stop.id).as_str()),
        ),
        ("visual_drafts", drafts_value(&stop.visual_drafts)),
        ("context", context),
        ("changes", Value::List(changes.into())),
        ("decisions", Value::List(decisions.into())),
        ("questions", Value::List(questions.into())),
        ("tests", Value::List(tests.into())),
        ("more", Value::List(more.into())),
        ("drafts", drafts_value(&stop.drafts)),
    ])
}

fn screen_common(state: &AppState, screen: &str) -> Vec<(&'static str, Value)> {
    let workspace = match &state.route {
        Route::Workspace { name, .. } => Some(name.as_str()),
        Route::Home => None,
    };
    let workspace = workspace.or_else(|| state.open.as_ref().map(|open| open.name.as_str()));
    vec![
        ("state", Value::from(screen)),
        ("workspace", workspace.map_or(Value::Nil, Value::from)),
        ("workspace_key", Value::from(workspace_key(state).as_str())),
    ]
}

pub(super) fn guide_value(state: &AppState, images_dir: Option<&Path>) -> Value {
    let Some(screen) = view::guide(state) else {
        return Value::Nil;
    };
    match screen {
        GuideScreen::Loading => {
            let mut fields = screen_common(state, "loading");
            fields.push(("error", Value::Nil));
            Value::record(fields)
        }
        GuideScreen::Failed { error, request } => {
            let mut fields = screen_common(state, "failed");
            fields.push(("error", Value::from(error.as_str())));
            fields.push((
                "request",
                request.as_ref().map_or(Value::Nil, request_value),
            ));
            Value::record(fields)
        }
        GuideScreen::Empty { request } => {
            let mut fields = screen_common(state, "empty");
            fields.push((
                "request",
                request.as_ref().map_or(Value::Nil, request_value),
            ));
            Value::record(fields)
        }
        GuideScreen::Ready(guide) => {
            let mut fields = screen_common(state, "ready");
            fields.push(("stale", Value::Bool(guide.stale)));
            fields.push(("stale_notice", Value::Bool(guide.stale_notice)));
            fields.push((
                "request",
                guide.request.as_ref().map_or(Value::Nil, request_value),
            ));
            let rail: Vec<Value> = guide
                .rail
                .iter()
                .map(|item| {
                    Value::record([
                        ("id", Value::from(item.id.as_str())),
                        ("title", Value::from(item.title.as_str())),
                        ("area", Value::from(item.area.as_str())),
                        ("read", Value::Bool(item.read)),
                        ("current", Value::Bool(item.current)),
                    ])
                })
                .collect();
            fields.push(("rail", Value::List(rail.into())));
            fields.push((
                "coverage",
                guide.coverage.as_ref().map_or(Value::Nil, |coverage| {
                    Value::record([
                        ("explained", Value::Num(coverage.explained as f64)),
                        ("changed", Value::Num(coverage.changed as f64)),
                        ("label", Value::from(coverage.label.as_str())),
                    ])
                }),
            ));
            let points: Vec<_> = guide
                .comment_points
                .iter()
                .map(|point| Value::from(point.as_str()))
                .collect();
            let lines: Vec<_> = guide
                .comment_lines
                .iter()
                .map(|(key, side, line)| {
                    Value::record([
                        ("key", code_key_value(key)),
                        ("side", Value::from(side_name(*side))),
                        ("number", number(*line)),
                    ])
                })
                .collect();
            fields.push(("comment_points", Value::List(points.into())));
            fields.push(("comment_lines", Value::List(lines.into())));
            let position = match &guide.position {
                GuidePosition::Overview {
                    title,
                    lead,
                    cards,
                    drafts,
                } => {
                    let cards: Vec<Value> = cards
                        .iter()
                        .map(|card| {
                            Value::record([
                                ("id", Value::from(card.id.as_str())),
                                ("area", Value::from(card.area.as_str())),
                                ("title", Value::from(card.title.as_str())),
                                (
                                    "before",
                                    card.before.as_deref().map_or(Value::Nil, Value::from),
                                ),
                                (
                                    "after",
                                    card.after.as_deref().map_or(Value::Nil, Value::from),
                                ),
                                ("lead", Value::from(card.lead.as_str())),
                            ])
                        })
                        .collect();
                    Value::record([
                        ("type", Value::from("overview")),
                        ("point", Value::from("overview")),
                        ("point_title", Value::from(title.as_str())),
                        ("title", Value::from(title.as_str())),
                        ("lead", Value::from(lead.as_str())),
                        ("cards", Value::List(cards.into())),
                        ("drafts", drafts_value(drafts)),
                    ])
                }
                GuidePosition::Stop(stop) => stop_value(stop, images_dir),
                GuidePosition::Files { files } => {
                    let files: Vec<Value> = files
                        .iter()
                        .map(|file| {
                            Value::record([
                                ("path", Value::from(file.path.as_str())),
                                ("file", file.file.map_or(Value::Nil, count)),
                                ("additions", number(file.additions)),
                                ("deletions", number(file.deletions)),
                                ("additions_text", short_count(file.additions)),
                                ("deletions_text", short_count(file.deletions)),
                                ("note", file.note.as_deref().map_or(Value::Nil, Value::from)),
                                (
                                    "kind",
                                    file.kind.map_or(Value::Nil, |kind| {
                                        Value::from(file_kind_name(kind))
                                    }),
                                ),
                                ("status", Value::from(super::file_status_name(file.status))),
                            ])
                        })
                        .collect();
                    Value::record([
                        ("type", Value::from("files")),
                        ("files", Value::List(files.into())),
                    ])
                }
            };
            fields.push(("position", position));
            fields.push(("can_review", Value::Bool(guide.can_review)));
            fields.push(("reviewed", Value::Bool(guide.reviewed)));
            Value::record(fields)
        }
    }
}

#[derive(Clone)]
pub(super) struct GuideInput {
    images_dir: Option<std::path::PathBuf>,
    route_workspace: Option<String>,
    open_name: Option<String>,
    guide_load: GuideLoad,
    guide_stop: String,
    diff: Option<std::sync::Arc<reviu_core::domain::diff::Diff>>,
    expanded: Vec<(usize, u64)>,
    review: Option<GuideReviewInput>,
    watch: Option<reviu_core::app::view::RequestView>,
    repo_root: Option<std::path::PathBuf>,
}

#[derive(Clone)]
struct GuideReviewInput {
    reviewed_at: Option<reviu_core::domain::workspace::CommitId>,
    feedback_sent_at: Option<reviu_core::domain::workspace::CommitId>,
    drafts: Vec<reviu_core::domain::review::Comment>,
    read_stops: BTreeMap<String, StopMark>,
    guide_request: Option<reviu_core::domain::review::GuideRequest>,
    ignored_stale_guide: Option<String>,
    review_error: Option<String>,
}

fn entry_for(state: &AppState) -> Option<&WorkspaceEntry> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    state
        .workspaces
        .iter()
        .find(|entry| &entry.workspace.name == name)
}

impl GuideInput {
    pub(super) fn capture(state: &AppState, images_dir: Option<&Path>) -> Self {
        let route_workspace = match &state.route {
            Route::Workspace { name, .. } => Some(name.clone()),
            Route::Home => None,
        };
        let open = state.open.as_ref();
        let guide_load = open
            .map(|open| open.guide_load.clone())
            .unwrap_or(GuideLoad::Idle);
        let entry = entry_for(state);
        let review = entry.map(|entry| GuideReviewInput {
            reviewed_at: entry.review.reviewed_at.clone(),
            feedback_sent_at: entry.review.feedback_sent_at.clone(),
            drafts: entry.review.drafts.clone(),
            read_stops: entry.review.read_stops.clone(),
            guide_request: entry.review.guide_request.clone(),
            ignored_stale_guide: entry.review.ignored_stale_guide.clone(),
            review_error: entry.review_error.clone(),
        });
        let watch =
            open.and_then(|open| reviu_core::app::state::guide_view_request(state, &open.name));
        Self {
            images_dir: images_dir.map(Path::to_path_buf),
            route_workspace,
            open_name: open.map(|open| open.name.clone()),
            guide_load,
            guide_stop: open.map(|open| open.guide_stop.clone()).unwrap_or_default(),
            diff: open.and_then(|open| open.diff.ready().cloned()),
            expanded: open.map_or_else(Vec::new, |open| {
                open.rows
                    .expanded
                    .iter()
                    .map(|(&file, expanded)| (file, expanded.syntax_key))
                    .collect()
            }),
            review,
            watch,
            repo_root: state.repo.ready().map(|repo| repo.root.clone()),
        }
    }

    pub(super) fn matches(&self, state: &AppState, images_dir: Option<&Path>) -> bool {
        let route_workspace = match &state.route {
            Route::Workspace { name, .. } => Some(name.as_str()),
            Route::Home => None,
        };
        if self.route_workspace.as_deref() != route_workspace
            || self.images_dir.as_deref() != images_dir
            || self.repo_root.as_deref() != state.repo.ready().map(|repo| repo.root.as_path())
        {
            return false;
        }
        let open = state.open.as_ref();
        if self.open_name.as_deref() != open.map(|open| open.name.as_str()) {
            return false;
        }
        let same_load = match (&self.guide_load, open.map(|open| &open.guide_load)) {
            (GuideLoad::Ready(stored), Some(GuideLoad::Ready(current))) => {
                std::sync::Arc::ptr_eq(stored, current)
            }
            (stored, Some(current)) => stored == current,
            (stored, None) => matches!(stored, GuideLoad::Idle),
        };
        if !same_load {
            return false;
        }
        if self.guide_stop != open.map(|open| open.guide_stop.as_str()).unwrap_or("") {
            return false;
        }
        let diff = open.and_then(|open| open.diff.ready());
        let same_diff = match (&self.diff, diff) {
            (None, None) => true,
            (Some(stored), Some(current)) => std::sync::Arc::ptr_eq(stored, current),
            _ => false,
        };
        if !same_diff {
            return false;
        }
        let expanded: Vec<(usize, u64)> = open.map_or_else(Vec::new, |open| {
            open.rows
                .expanded
                .iter()
                .map(|(&file, entry)| (file, entry.syntax_key))
                .collect()
        });
        if self.expanded != expanded {
            return false;
        }
        let entry = entry_for(state);
        let review = entry.map(|entry| GuideReviewInput {
            reviewed_at: entry.review.reviewed_at.clone(),
            feedback_sent_at: entry.review.feedback_sent_at.clone(),
            drafts: entry.review.drafts.clone(),
            read_stops: entry.review.read_stops.clone(),
            guide_request: entry.review.guide_request.clone(),
            ignored_stale_guide: entry.review.ignored_stale_guide.clone(),
            review_error: entry.review_error.clone(),
        });
        let same_review = match (&self.review, &review) {
            (None, None) => true,
            (Some(stored), Some(current)) => {
                stored.reviewed_at == current.reviewed_at
                    && stored.feedback_sent_at == current.feedback_sent_at
                    && stored.drafts == current.drafts
                    && stored.read_stops == current.read_stops
                    && stored.guide_request == current.guide_request
                    && stored.ignored_stale_guide == current.ignored_stale_guide
                    && stored.review_error == current.review_error
            }
            _ => false,
        };
        if !same_review {
            return false;
        }
        let watch =
            open.and_then(|open| reviu_core::app::state::guide_view_request(state, &open.name));
        self.watch == watch
    }
}

pub(super) fn guide_section(state: &AppState, images_dir: Option<&Path>) -> Value {
    guide_value(state, images_dir)
}

pub(super) fn guide_input(state: &AppState, images_dir: Option<&Path>) -> GuideInput {
    GuideInput::capture(state, images_dir)
}
