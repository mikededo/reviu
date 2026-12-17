use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::domain::review::Side;
use crate::domain::workspace::{CommitId, DiffRange, RepoPath};

pub const GUIDE_SCHEMA: u32 = 3;
pub const CODE_REF_LINE_LIMIT: u32 = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guide {
    pub schema: u32,
    pub source: GuideSource,
    pub guide: GuideDraft,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuideSource {
    pub workspace: String,
    pub base: CommitId,
    pub head: CommitId,
    #[serde(default)]
    pub thread_id: Option<String>,
    pub generated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct GuideDraft {
    pub title: String,
    pub lead: String,
    #[serde(default)]
    pub stops: Vec<Stop>,
    #[serde(default)]
    pub set_aside: Vec<SetAside>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetAside {
    pub path: RepoPath,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Stop {
    pub id: String,
    pub area: String,
    pub title: String,
    pub lead: String,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default)]
    pub visual: Option<Visual>,
    #[serde(default)]
    pub context: Option<Context>,
    #[serde(default)]
    pub changes: Vec<Change>,
    #[serde(default)]
    pub decisions: Vec<Decision>,
    #[serde(default)]
    pub questions: Vec<Question>,
    #[serde(default)]
    pub tests: Vec<CodeRef>,
    #[serde(default)]
    pub more: Vec<CodeRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Context {
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub visual: Option<Visual>,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub id: String,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub code: Vec<CodeRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub id: String,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub id: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeRef {
    pub label: String,
    pub path: RepoPath,
    #[serde(default)]
    pub side: Side,
    pub start: u32,
    pub end: u32,
    pub excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Visual {
    Flow(FlowVisual),
    Timeline(TimelineVisual),
    Tables(TablesVisual),
    Table(TableVisual),
    Images(ImagesVisual),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FlowVisual {
    #[serde(default)]
    pub graphs: Vec<FlowGraph>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FlowGraph {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub nodes: Vec<FlowNode>,
    #[serde(default)]
    pub edges: Vec<FlowEdge>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FlowNode {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub tone: Tone,
    #[serde(default)]
    pub question: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FlowEdge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Plain,
    Before,
    After,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct TimelineVisual {
    #[serde(default)]
    pub events: Vec<TimelineEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct TimelineEvent {
    pub start: String,
    #[serde(default)]
    pub end: Option<String>,
    pub label: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub tone: Tone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct TablesVisual {
    #[serde(default)]
    pub tables: Vec<DbTable>,
    #[serde(default)]
    pub relations: Vec<DbRelation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct DbTable {
    pub name: String,
    #[serde(default)]
    pub state: TableState,
    #[serde(default)]
    pub columns: Vec<DbColumn>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TableState {
    #[default]
    Existing,
    New,
    Changed,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct DbColumn {
    pub name: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub state: TableState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct DbRelation {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct TableVisual {
    #[serde(default)]
    pub columns: Vec<TableColumn>,
    #[serde(default)]
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct TableColumn {
    pub title: String,
    #[serde(default)]
    pub tone: Tone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ImagesVisual {
    #[serde(default)]
    pub items: Vec<GuideImage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct GuideImage {
    pub label: String,
    pub file: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideProblem {
    pub place: String,
    pub message: String,
}

impl fmt::Display for GuideProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.place, self.message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CodeRefProblem {
    #[error("invalid line range {start}..={end}")]
    InvalidRange { start: u32, end: u32 },
    #[error("range ends at line {end}, past the end of the file ({lines} lines)")]
    PastEnd { end: u32, lines: usize },
    #[error("line {line} is `{found}`, not `{expected}`")]
    ExcerptMismatch {
        line: u32,
        found: String,
        expected: String,
    },
}

impl Guide {
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    pub fn is_stale_for(&self, range: &DiffRange) -> bool {
        self.source.base != range.base || self.source.head != range.head
    }

    pub fn problems(&self) -> Vec<GuideProblem> {
        let mut problems = Vec::new();
        if self.schema != GUIDE_SCHEMA {
            problems.push(GuideProblem {
                place: "schema".to_string(),
                message: format!("schema is {}, expected {GUIDE_SCHEMA}", self.schema),
            });
        }
        problems.extend(self.guide.problems());
        problems
    }
}

impl GuideDraft {
    pub fn problems(&self) -> Vec<GuideProblem> {
        let mut problems = Vec::new();
        check_text(
            &mut problems,
            "title",
            "title",
            &self.title,
            TextRule::Required(90),
        );
        check_text(
            &mut problems,
            "lead",
            "lead",
            &self.lead,
            TextRule::Required(280),
        );
        if self.stops.is_empty() {
            problems.push(GuideProblem {
                place: "stops".to_string(),
                message: "the guide needs at least 1 stop".to_string(),
            });
        } else if self.stops.len() > 12 {
            problems.push(GuideProblem {
                place: "stops".to_string(),
                message: format!("the guide has {} stops, the limit is 12", self.stops.len()),
            });
        }
        for (index, item) in self.set_aside.iter().enumerate() {
            let place = format!("set_aside[{index}]");
            if item.path.as_str().trim().is_empty() {
                problems.push(GuideProblem {
                    place: format!("{place}.path"),
                    message: "path cannot be blank".to_string(),
                });
            }
            check_text(
                &mut problems,
                &format!("{place}.note"),
                "note",
                &item.note,
                TextRule::Required(900),
            );
        }

        let mut ids: BTreeMap<String, String> = BTreeMap::new();
        for (index, stop) in self.stops.iter().enumerate() {
            let place = format!("stops[{index}] \"{}\"", stop.id);
            check_id(&mut problems, &format!("{place}.id"), &stop.id, &mut ids);
            check_text(
                &mut problems,
                &format!("{place}.area"),
                "area",
                &stop.area,
                TextRule::Required(40),
            );
            check_text(
                &mut problems,
                &format!("{place}.title"),
                "title",
                &stop.title,
                TextRule::Required(90),
            );
            check_text(
                &mut problems,
                &format!("{place}.lead"),
                "lead",
                &stop.lead,
                TextRule::Required(280),
            );
            check_text(
                &mut problems,
                &format!("{place}.before"),
                "before",
                stop.before.as_deref().unwrap_or(""),
                TextRule::Optional(160),
            );
            check_text(
                &mut problems,
                &format!("{place}.after"),
                "after",
                stop.after.as_deref().unwrap_or(""),
                TextRule::Optional(160),
            );
            if stop.before.is_some() != stop.after.is_some() {
                problems.push(GuideProblem {
                    place: format!("{place}.before"),
                    message: "before and after must both be set or both be left out".to_string(),
                });
            }
            if let Some(visual) = &stop.visual {
                check_visual(&mut problems, &format!("{place} · visual"), visual);
            }
            if let Some(context) = &stop.context {
                let context_place = format!("{place} · context");
                check_text(
                    &mut problems,
                    &format!("{context_place}.title"),
                    "title",
                    &context.title,
                    TextRule::Required(90),
                );
                check_text(
                    &mut problems,
                    &format!("{context_place}.body"),
                    "body",
                    &context.body,
                    TextRule::Required(900),
                );
                check_text(
                    &mut problems,
                    &format!("{context_place}.source"),
                    "source",
                    context.source.as_deref().unwrap_or(""),
                    TextRule::Optional(900),
                );
                if let Some(visual) = &context.visual {
                    check_visual(&mut problems, &format!("{context_place}.visual"), visual);
                }
            }

            if stop.changes.len() > 4 {
                problems.push(GuideProblem {
                    place: format!("{place} · changes"),
                    message: format!("stop has {} changes, the limit is 4", stop.changes.len()),
                });
            }
            for (change_index, change) in stop.changes.iter().enumerate() {
                let change_place = format!("{place} · changes[{change_index}]");
                check_id(
                    &mut problems,
                    &format!("{change_place}.id"),
                    &change.id,
                    &mut ids,
                );
                check_text(
                    &mut problems,
                    &format!("{change_place}.title"),
                    "title",
                    &change.title,
                    TextRule::Required(90),
                );
                check_text(
                    &mut problems,
                    &format!("{change_place}.body"),
                    "body",
                    &change.body,
                    TextRule::Optional(900),
                );
                for (code_index, reference) in change.code.iter().enumerate() {
                    check_code_ref(
                        &mut problems,
                        &format!("{change_place}.code[{code_index}]"),
                        reference,
                    );
                }
            }

            if stop.decisions.len() > 6 {
                problems.push(GuideProblem {
                    place: format!("{place} · decisions"),
                    message: format!(
                        "stop has {} decisions, the limit is 6",
                        stop.decisions.len()
                    ),
                });
            }
            for (decision_index, decision) in stop.decisions.iter().enumerate() {
                let decision_place = format!("{place} · decisions[{decision_index}]");
                check_id(
                    &mut problems,
                    &format!("{decision_place}.id"),
                    &decision.id,
                    &mut ids,
                );
                check_text(
                    &mut problems,
                    &format!("{decision_place}.title"),
                    "title",
                    &decision.title,
                    TextRule::Required(90),
                );
                check_text(
                    &mut problems,
                    &format!("{decision_place}.body"),
                    "body",
                    &decision.body,
                    TextRule::Required(900),
                );
                check_text(
                    &mut problems,
                    &format!("{decision_place}.reason"),
                    "reason",
                    decision.reason.as_deref().unwrap_or(""),
                    TextRule::Optional(900),
                );
            }

            if stop.questions.len() > 6 {
                problems.push(GuideProblem {
                    place: format!("{place} · questions"),
                    message: format!(
                        "stop has {} questions, the limit is 6",
                        stop.questions.len()
                    ),
                });
            }
            for (question_index, question) in stop.questions.iter().enumerate() {
                let question_place = format!("{place} · questions[{question_index}]");
                check_id(
                    &mut problems,
                    &format!("{question_place}.id"),
                    &question.id,
                    &mut ids,
                );
                check_text(
                    &mut problems,
                    &format!("{question_place}.title"),
                    "title",
                    &question.title,
                    TextRule::Required(90),
                );
                check_text(
                    &mut problems,
                    &format!("{question_place}.body"),
                    "body",
                    &question.body,
                    TextRule::Required(900),
                );
            }

            for (test_index, reference) in stop.tests.iter().enumerate() {
                check_code_ref(
                    &mut problems,
                    &format!("{place} · tests[{test_index}]"),
                    reference,
                );
            }
            for (more_index, reference) in stop.more.iter().enumerate() {
                check_code_ref(
                    &mut problems,
                    &format!("{place} · more[{more_index}]"),
                    reference,
                );
            }
        }
        problems
    }
}

enum TextRule {
    Required(usize),
    Optional(usize),
}

fn check_text(
    problems: &mut Vec<GuideProblem>,
    place: &str,
    name: &str,
    text: &str,
    rule: TextRule,
) {
    let limit = match rule {
        TextRule::Required(limit) | TextRule::Optional(limit) => limit,
    };
    if text.trim().is_empty() {
        if matches!(rule, TextRule::Required(_)) {
            problems.push(GuideProblem {
                place: place.to_string(),
                message: format!("{name} cannot be blank"),
            });
        }
        return;
    }
    let count = text.chars().count();
    if count > limit {
        problems.push(GuideProblem {
            place: place.to_string(),
            message: format!("{name} has {count} characters, the limit is {limit}"),
        });
    }
}

fn check_id(
    problems: &mut Vec<GuideProblem>,
    place: &str,
    id: &str,
    ids: &mut BTreeMap<String, String>,
) {
    if id.trim().is_empty() {
        problems.push(GuideProblem {
            place: place.to_string(),
            message: "id cannot be blank".to_string(),
        });
        return;
    }
    if !id
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        problems.push(GuideProblem {
            place: place.to_string(),
            message: format!("id `{id}` must only contain lowercase letters, digits and hyphens"),
        });
    }
    if id == "overview" || id == "files" {
        problems.push(GuideProblem {
            place: place.to_string(),
            message: format!("id `{id}` is reserved; choose another"),
        });
    }
    if let Some(first) = ids.get(id) {
        problems.push(GuideProblem {
            place: place.to_string(),
            message: format!("id `{id}` is already used at {first}; ids must be unique"),
        });
    } else {
        ids.insert(id.to_string(), place.to_string());
    }
}

fn check_code_ref(problems: &mut Vec<GuideProblem>, place: &str, reference: &CodeRef) {
    check_text(
        problems,
        &format!("{place}.label"),
        "label",
        &reference.label,
        TextRule::Required(90),
    );
    if reference.path.as_str().trim().is_empty() {
        problems.push(GuideProblem {
            place: format!("{place}.path"),
            message: "path cannot be blank".to_string(),
        });
    }
    if reference.start == 0 {
        problems.push(GuideProblem {
            place: format!("{place}.start"),
            message: "start must be at least 1".to_string(),
        });
    } else if reference.start > reference.end {
        problems.push(GuideProblem {
            place: format!("{place}.start"),
            message: format!(
                "start {} must not be after end {}",
                reference.start, reference.end
            ),
        });
    } else {
        let lines = u64::from(reference.end) - u64::from(reference.start) + 1;
        if lines > u64::from(CODE_REF_LINE_LIMIT) {
            problems.push(GuideProblem {
                place: format!("{place}.end"),
                message: format!("the range spans {lines} lines, the limit is 120"),
            });
        }
    }
    check_text(
        problems,
        &format!("{place}.excerpt"),
        "excerpt",
        &reference.excerpt,
        TextRule::Required(900),
    );
}

fn check_visual(problems: &mut Vec<GuideProblem>, place: &str, visual: &Visual) {
    match visual {
        Visual::Flow(flow) => {
            if flow.graphs.is_empty() {
                problems.push(GuideProblem {
                    place: format!("{place}.graphs"),
                    message: "a flow needs at least 1 graph".to_string(),
                });
            } else if flow.graphs.len() > 2 {
                problems.push(GuideProblem {
                    place: format!("{place}.graphs"),
                    message: format!("the flow has {} graphs, the limit is 2", flow.graphs.len()),
                });
            }
            for (index, graph) in flow.graphs.iter().enumerate() {
                check_flow_graph(problems, &format!("{place}.graphs[{index}]"), graph);
            }
        }
        Visual::Timeline(timeline) => {
            if timeline.events.len() < 2 {
                problems.push(GuideProblem {
                    place: format!("{place}.events"),
                    message: "a timeline needs at least 2 events".to_string(),
                });
            } else if timeline.events.len() > 8 {
                problems.push(GuideProblem {
                    place: format!("{place}.events"),
                    message: format!(
                        "the timeline has {} events, the limit is 8",
                        timeline.events.len()
                    ),
                });
            }
            for (index, event) in timeline.events.iter().enumerate() {
                let event_place = format!("{place}.events[{index}]");
                check_text(
                    problems,
                    &format!("{event_place}.start"),
                    "start",
                    &event.start,
                    TextRule::Required(900),
                );
                check_text(
                    problems,
                    &format!("{event_place}.end"),
                    "end",
                    event.end.as_deref().unwrap_or(""),
                    TextRule::Optional(900),
                );
                check_text(
                    problems,
                    &format!("{event_place}.label"),
                    "label",
                    &event.label,
                    TextRule::Required(90),
                );
                check_text(
                    problems,
                    &format!("{event_place}.note"),
                    "note",
                    event.note.as_deref().unwrap_or(""),
                    TextRule::Optional(900),
                );
            }
        }
        Visual::Tables(tables) => {
            if tables.tables.is_empty() {
                problems.push(GuideProblem {
                    place: format!("{place}.tables"),
                    message: "a database visual needs at least 1 table".to_string(),
                });
            } else if tables.tables.len() > 6 {
                problems.push(GuideProblem {
                    place: format!("{place}.tables"),
                    message: format!(
                        "the visual has {} tables, the limit is 6",
                        tables.tables.len()
                    ),
                });
            }
            for (index, table) in tables.tables.iter().enumerate() {
                let table_place = format!("{place}.tables[{index}]");
                check_text(
                    problems,
                    &format!("{table_place}.name"),
                    "name",
                    &table.name,
                    TextRule::Required(900),
                );
                if table.columns.len() > 16 {
                    problems.push(GuideProblem {
                        place: format!("{table_place}.columns"),
                        message: format!(
                            "table has {} columns, the limit is 16",
                            table.columns.len()
                        ),
                    });
                }
                for (column_index, column) in table.columns.iter().enumerate() {
                    let column_place = format!("{table_place}.columns[{column_index}]");
                    check_text(
                        problems,
                        &format!("{column_place}.name"),
                        "name",
                        &column.name,
                        TextRule::Required(900),
                    );
                    check_text(
                        problems,
                        &format!("{column_place}.note"),
                        "note",
                        column.note.as_deref().unwrap_or(""),
                        TextRule::Optional(900),
                    );
                }
            }
            for (index, relation) in tables.relations.iter().enumerate() {
                let relation_place = format!("{place}.relations[{index}]");
                check_text(
                    problems,
                    &format!("{relation_place}.from_table"),
                    "from_table",
                    &relation.from_table,
                    TextRule::Required(900),
                );
                check_text(
                    problems,
                    &format!("{relation_place}.from_column"),
                    "from_column",
                    &relation.from_column,
                    TextRule::Required(900),
                );
                check_text(
                    problems,
                    &format!("{relation_place}.to_table"),
                    "to_table",
                    &relation.to_table,
                    TextRule::Required(900),
                );
                check_text(
                    problems,
                    &format!("{relation_place}.label"),
                    "label",
                    relation.label.as_deref().unwrap_or(""),
                    TextRule::Optional(90),
                );
                let from_table = tables
                    .tables
                    .iter()
                    .find(|table| table.name == relation.from_table);
                let Some(from_table) = from_table else {
                    problems.push(GuideProblem {
                        place: format!("{relation_place}.from_table"),
                        message: format!(
                            "relation names table `{}`, which is not in this visual",
                            relation.from_table
                        ),
                    });
                    continue;
                };
                if !from_table
                    .columns
                    .iter()
                    .any(|column| column.name == relation.from_column)
                {
                    problems.push(GuideProblem {
                        place: format!("{relation_place}.from_column"),
                        message: format!(
                            "relation names column `{}` on table `{}`, which is not in this visual",
                            relation.from_column, relation.from_table
                        ),
                    });
                }
                if !tables
                    .tables
                    .iter()
                    .any(|table| table.name == relation.to_table)
                {
                    problems.push(GuideProblem {
                        place: format!("{relation_place}.to_table"),
                        message: format!(
                            "relation names table `{}`, which is not in this visual",
                            relation.to_table
                        ),
                    });
                }
            }
        }
        Visual::Table(table) => {
            if table.columns.len() < 2 {
                problems.push(GuideProblem {
                    place: format!("{place}.columns"),
                    message: "a table needs at least 2 columns".to_string(),
                });
            } else if table.columns.len() > 5 {
                problems.push(GuideProblem {
                    place: format!("{place}.columns"),
                    message: format!(
                        "the table has {} columns, the limit is 5",
                        table.columns.len()
                    ),
                });
            }
            if table.rows.is_empty() {
                problems.push(GuideProblem {
                    place: format!("{place}.rows"),
                    message: "a table needs at least 1 row".to_string(),
                });
            } else if table.rows.len() > 12 {
                problems.push(GuideProblem {
                    place: format!("{place}.rows"),
                    message: format!("the table has {} rows, the limit is 12", table.rows.len()),
                });
            }
            for (index, column) in table.columns.iter().enumerate() {
                check_text(
                    problems,
                    &format!("{place}.columns[{index}].title"),
                    "title",
                    &column.title,
                    TextRule::Required(90),
                );
            }
            for (row_index, row) in table.rows.iter().enumerate() {
                if row.len() != table.columns.len() {
                    problems.push(GuideProblem {
                        place: format!("{place}.rows[{row_index}]"),
                        message: format!(
                            "row has {} cells, but the table has {} columns",
                            row.len(),
                            table.columns.len()
                        ),
                    });
                }
                for (cell_index, cell) in row.iter().enumerate() {
                    check_text(
                        problems,
                        &format!("{place}.rows[{row_index}][{cell_index}]"),
                        "cell",
                        cell,
                        TextRule::Optional(900),
                    );
                }
            }
        }
        Visual::Images(images) => {
            if images.items.is_empty() {
                problems.push(GuideProblem {
                    place: format!("{place}.items"),
                    message: "an image visual needs at least 1 image".to_string(),
                });
            } else if images.items.len() > 4 {
                problems.push(GuideProblem {
                    place: format!("{place}.items"),
                    message: format!(
                        "the visual has {} images, the limit is 4",
                        images.items.len()
                    ),
                });
            }
            for (index, image) in images.items.iter().enumerate() {
                let image_place = format!("{place}.items[{index}]");
                check_text(
                    problems,
                    &format!("{image_place}.label"),
                    "label",
                    &image.label,
                    TextRule::Required(90),
                );
                check_text(
                    problems,
                    &format!("{image_place}.file"),
                    "file",
                    &image.file,
                    TextRule::Required(900),
                );
                if !image.file.trim().is_empty() && !image_extension(&image.file) {
                    problems.push(GuideProblem {
                        place: format!("{image_place}.file"),
                        message: format!("image `{}` must be a png, jpg or gif file", image.file),
                    });
                }
            }
        }
    }
}

fn image_extension(file: &str) -> bool {
    Path::new(file)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif"
            )
        })
}

fn check_flow_graph(problems: &mut Vec<GuideProblem>, place: &str, graph: &FlowGraph) {
    check_text(
        problems,
        &format!("{place}.label"),
        "label",
        graph.label.as_deref().unwrap_or(""),
        TextRule::Optional(90),
    );
    if graph.nodes.is_empty() {
        problems.push(GuideProblem {
            place: format!("{place}.nodes"),
            message: "a flow graph needs at least 1 node".to_string(),
        });
    } else if graph.nodes.len() > 12 {
        problems.push(GuideProblem {
            place: format!("{place}.nodes"),
            message: format!("the flow has {} nodes, the limit is 12", graph.nodes.len()),
        });
    }
    let mut node_ids = BTreeSet::new();
    for (index, node) in graph.nodes.iter().enumerate() {
        let node_place = format!("{place}.nodes[{index}]");
        if node.id.trim().is_empty() {
            problems.push(GuideProblem {
                place: format!("{node_place}.id"),
                message: "id cannot be blank".to_string(),
            });
        } else if !node_ids.insert(node.id.as_str()) {
            problems.push(GuideProblem {
                place: format!("{node_place}.id"),
                message: format!("node id `{}` is used more than once", node.id),
            });
        }
        check_text(
            problems,
            &format!("{node_place}.text"),
            "text",
            &node.text,
            TextRule::Required(900),
        );
        check_text(
            problems,
            &format!("{node_place}.detail"),
            "detail",
            node.detail.as_deref().unwrap_or(""),
            TextRule::Optional(900),
        );
    }
    let node_ids: BTreeSet<&str> = graph.nodes.iter().map(|node| node.id.as_str()).collect();
    let mut edges_valid = true;
    for (index, edge) in graph.edges.iter().enumerate() {
        let edge_place = format!("{place}.edges[{index}]");
        check_text(
            problems,
            &format!("{edge_place}.label"),
            "label",
            edge.label.as_deref().unwrap_or(""),
            TextRule::Optional(90),
        );
        if !node_ids.contains(edge.from.as_str()) {
            edges_valid = false;
            problems.push(GuideProblem {
                place: format!("{edge_place}.from"),
                message: format!("edge starts at unknown node `{}`", edge.from),
            });
        }
        if !node_ids.contains(edge.to.as_str()) {
            edges_valid = false;
            problems.push(GuideProblem {
                place: format!("{edge_place}.to"),
                message: format!("edge ends at unknown node `{}`", edge.to),
            });
        }
        if edge.from == edge.to && !edge.from.is_empty() {
            edges_valid = false;
            problems.push(GuideProblem {
                place: edge_place,
                message: format!("an edge cannot go from `{}` to itself", edge.from),
            });
        }
    }
    if !edges_valid || graph.nodes.is_empty() || node_ids.len() != graph.nodes.len() {
        return;
    }
    let Some(layers) = graph.layers() else {
        problems.push(GuideProblem {
            place: format!("{place}.edges"),
            message: "the flow contains a cycle".to_string(),
        });
        return;
    };
    if layers.len() > 5 {
        problems.push(GuideProblem {
            place: format!("{place}.edges"),
            message: format!("the flow has {} layers, the limit is 5", layers.len()),
        });
    }
    for (index, layer) in layers.iter().enumerate() {
        if layer.len() > 4 {
            problems.push(GuideProblem {
                place: format!("{place}.nodes"),
                message: format!("layer {index} has {} nodes, the limit is 4", layer.len()),
            });
        }
    }
}

impl CodeRef {
    pub fn locate(&self, source: &str) -> Result<String, CodeRefProblem> {
        if self.start == 0 || self.start > self.end {
            return Err(CodeRefProblem::InvalidRange {
                start: self.start,
                end: self.end,
            });
        }
        let lines: Vec<&str> = source.lines().collect();
        if self.end as usize > lines.len() {
            return Err(CodeRefProblem::PastEnd {
                end: self.end,
                lines: lines.len(),
            });
        }
        let start = self.start as usize;
        let first = lines[start - 1];
        if first.trim() == self.excerpt.trim() {
            Ok(first.to_string())
        } else {
            Err(CodeRefProblem::ExcerptMismatch {
                line: self.start,
                found: first.to_string(),
                expected: self.excerpt.clone(),
            })
        }
    }
}

impl FlowGraph {
    pub fn layers(&self) -> Option<Vec<Vec<usize>>> {
        if self.nodes.is_empty() {
            return Some(Vec::new());
        }
        let mut index = BTreeMap::new();
        for (node_index, node) in self.nodes.iter().enumerate() {
            if node.id.is_empty() || index.insert(node.id.as_str(), node_index).is_some() {
                return None;
            }
        }
        let count = self.nodes.len();
        let mut outgoing = vec![Vec::new(); count];
        let mut indegree = vec![0usize; count];
        for edge in &self.edges {
            let from = *index.get(edge.from.as_str())?;
            let to = *index.get(edge.to.as_str())?;
            if from == to {
                return None;
            }
            outgoing[from].push(to);
            indegree[to] += 1;
        }
        let mut layer = vec![0usize; count];
        let mut queue: VecDeque<usize> = (0..count).filter(|&node| indegree[node] == 0).collect();
        let mut processed = 0;
        while let Some(from) = queue.pop_front() {
            processed += 1;
            for &to in &outgoing[from] {
                layer[to] = layer[to].max(layer[from] + 1);
                indegree[to] -= 1;
                if indegree[to] == 0 {
                    queue.push_back(to);
                }
            }
        }
        if processed != count {
            return None;
        }
        let depth = layer.iter().copied().max().unwrap_or(0) + 1;
        let mut layers = vec![Vec::new(); depth];
        for (node, &level) in layer.iter().enumerate() {
            layers[level].push(node);
        }
        Some(layers)
    }
}
