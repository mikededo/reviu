use std::fmt;

use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

use crate::domain::review::{Anchor, AnchorState};
use crate::domain::workspace::{CommitId, DiffRange, RepoPath};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guide {
    pub schema: u32,
    pub workspace: String,
    pub source: GuideSource,
    pub kind: ChangeKind,
    pub intent: String,
    pub approach: String,
    pub sections: Vec<Section>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuideSource {
    pub base: CommitId,
    pub head: CommitId,
    pub thread_id: Option<String>,
    pub generated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Feature,
    Ui,
    Dx,
    Cleanup,
    Fix,
    Mixed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub kind: SectionKind,
    pub title: String,
    pub body: Option<String>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    Decisions,
    Patterns,
    Concerns,
    Removals,
    Groups,
    OutOfScope,
    Notes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub body: String,
    pub anchors: Vec<Anchor>,
    pub detail: ItemDetail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ItemDetail {
    Decision {
        why: String,
        alternatives: Vec<Alternative>,
        risk: Risk,
    },
    Pattern {
        follows: String,
    },
    Concern {
        question: String,
        risk: Risk,
    },
    Removal {
        impact: String,
        check: String,
    },
    Group {
        files: Vec<RepoPath>,
    },
    Note,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionFields {
    why: String,
    alternatives: Vec<Alternative>,
    risk: Risk,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PatternFields {
    follows: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConcernFields {
    question: String,
    risk: Risk,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemovalFields {
    impact: String,
    check: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupFields {
    files: Vec<RepoPath>,
}

impl<'de> Deserialize<'de> for ItemDetail {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct ItemDetailVisitor;

        impl<'de> Visitor<'de> for ItemDetailVisitor {
            type Value = ItemDetail;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an item detail object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut tag: Option<String> = None;
                let mut entries: Vec<(String, serde_json::Value)> = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    let value: serde_json::Value = map.next_value()?;
                    if key == "type" {
                        if tag.is_some() {
                            return Err(de::Error::duplicate_field("type"));
                        }
                        tag = Some(serde_json::from_value(value).map_err(de::Error::custom)?);
                    } else {
                        if entries.iter().any(|(existing, _)| existing == &key) {
                            return Err(de::Error::custom(format!("duplicate field `{key}`")));
                        }
                        entries.push((key, value));
                    }
                }
                let tag = tag.ok_or_else(|| de::Error::missing_field("type"))?;
                let allowed: &[&str] = match tag.as_str() {
                    "decision" => &["why", "alternatives", "risk"],
                    "pattern" => &["follows"],
                    "concern" => &["question", "risk"],
                    "removal" => &["impact", "check"],
                    "group" => &["files"],
                    "note" => &[],
                    other => {
                        return Err(de::Error::unknown_variant(
                            other,
                            &["decision", "pattern", "concern", "removal", "group", "note"],
                        ));
                    }
                };
                if let Some((key, _)) = entries
                    .iter()
                    .find(|(key, _)| !allowed.contains(&key.as_str()))
                {
                    return Err(de::Error::unknown_field(key, allowed));
                }
                let object: serde_json::Map<String, serde_json::Value> =
                    entries.into_iter().collect();
                let value = serde_json::Value::Object(object);
                let parsed = match tag.as_str() {
                    "decision" => {
                        let fields: DecisionFields =
                            serde_json::from_value(value).map_err(de::Error::custom)?;
                        ItemDetail::Decision {
                            why: fields.why,
                            alternatives: fields.alternatives,
                            risk: fields.risk,
                        }
                    }
                    "pattern" => {
                        let fields: PatternFields =
                            serde_json::from_value(value).map_err(de::Error::custom)?;
                        ItemDetail::Pattern {
                            follows: fields.follows,
                        }
                    }
                    "concern" => {
                        let fields: ConcernFields =
                            serde_json::from_value(value).map_err(de::Error::custom)?;
                        ItemDetail::Concern {
                            question: fields.question,
                            risk: fields.risk,
                        }
                    }
                    "removal" => {
                        let fields: RemovalFields =
                            serde_json::from_value(value).map_err(de::Error::custom)?;
                        ItemDetail::Removal {
                            impact: fields.impact,
                            check: fields.check,
                        }
                    }
                    "group" => {
                        let fields: GroupFields =
                            serde_json::from_value(value).map_err(de::Error::custom)?;
                        ItemDetail::Group {
                            files: fields.files,
                        }
                    }
                    _ => ItemDetail::Note,
                };
                Ok(parsed)
            }
        }

        deserializer.deserialize_map(ItemDetailVisitor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alternative {
    pub option: String,
    pub rejected_because: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "text",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum GuideResponse {
    Ok,
    Comment(String),
    Question(String),
}

#[derive(Debug, Error)]
pub enum GuideError {
    #[error("invalid guide JSON: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuideProblem {
    UnsupportedSchema { found: u32 },
    DuplicateItemId { id: String },
    EmptyItemId { section: usize, item: usize },
    EmptyTitle { section: usize, item: Option<usize> },
    DetailMismatch { id: String, section: SectionKind },
    OutdatedAnchor { item_id: String, anchor: Anchor },
}

impl std::fmt::Display for GuideProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GuideProblem::UnsupportedSchema { found } => {
                write!(f, "unsupported guide schema {found}")
            }
            GuideProblem::DuplicateItemId { id } => write!(f, "duplicate item id {id:?}"),
            GuideProblem::EmptyItemId { section, item } => {
                write!(f, "item {item} in section {section} has an empty id")
            }
            GuideProblem::EmptyTitle { section, item } => match item {
                Some(item) => write!(f, "item {item} in section {section} has an empty title"),
                None => write!(f, "section {section} has an empty title"),
            },
            GuideProblem::DetailMismatch { id, section } => write!(
                f,
                "item {id:?} has a detail that does not match section kind {:?}",
                section
            ),
            GuideProblem::OutdatedAnchor { item_id, anchor } => write!(
                f,
                "item {item_id:?} anchor at {}:{} is outdated",
                anchor.path, anchor.start
            ),
        }
    }
}

impl Guide {
    pub fn from_json(json: &str) -> Result<Self, GuideError> {
        Ok(serde_json::from_str(json)?)
    }

    pub fn validate(&self, diff: Option<&crate::domain::diff::Diff>) -> Vec<GuideProblem> {
        let mut problems = Vec::new();
        if self.schema != 1 {
            problems.push(GuideProblem::UnsupportedSchema { found: self.schema });
        }
        let mut seen_ids = std::collections::BTreeSet::new();
        for (section_index, section) in self.sections.iter().enumerate() {
            if section.title.trim().is_empty() {
                problems.push(GuideProblem::EmptyTitle {
                    section: section_index,
                    item: None,
                });
            }
            for (item_index, item) in section.items.iter().enumerate() {
                if item.id.trim().is_empty() {
                    problems.push(GuideProblem::EmptyItemId {
                        section: section_index,
                        item: item_index,
                    });
                }
                if !seen_ids.insert(item.id.as_str()) {
                    problems.push(GuideProblem::DuplicateItemId {
                        id: item.id.clone(),
                    });
                }
                if item.title.trim().is_empty() {
                    problems.push(GuideProblem::EmptyTitle {
                        section: section_index,
                        item: Some(item_index),
                    });
                }
                if !detail_matches_section(section.kind, &item.detail) {
                    problems.push(GuideProblem::DetailMismatch {
                        id: item.id.clone(),
                        section: section.kind,
                    });
                }
                if let Some(diff) = diff {
                    for anchor in &item.anchors {
                        if anchor.state(diff) == AnchorState::Outdated {
                            problems.push(GuideProblem::OutdatedAnchor {
                                item_id: item.id.clone(),
                                anchor: anchor.clone(),
                            });
                        }
                    }
                }
            }
        }
        problems
    }

    pub fn is_stale_for(&self, range: &DiffRange) -> bool {
        self.source.base != range.base || self.source.head != range.head
    }
}

fn detail_matches_section(section: SectionKind, detail: &ItemDetail) -> bool {
    matches!(
        (section, detail),
        (SectionKind::Decisions, ItemDetail::Decision { .. })
            | (SectionKind::Patterns, ItemDetail::Pattern { .. })
            | (SectionKind::Concerns, ItemDetail::Concern { .. })
            | (SectionKind::Removals, ItemDetail::Removal { .. })
            | (SectionKind::Groups, ItemDetail::Group { .. })
            | (SectionKind::OutOfScope, ItemDetail::Note)
            | (SectionKind::Notes, ItemDetail::Note)
    )
}
