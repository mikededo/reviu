use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::app::stack::Stack;

use super::{SidebarItem, SidebarProject};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarConnectorStart {
    ParentRingBottom,
    ChildRingTop,
    ElbowBottom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarConnector {
    pub name: String,
    pub row: usize,
    pub start_row: usize,
    pub start: SidebarConnectorStart,
    pub turn: bool,
    /// The turn ends its line, so its elbow is drawn rounded; a turn that a
    /// later sibling's segment continues stays a straight junction.
    pub last: bool,
}

#[derive(Default)]
pub struct SidebarConnectors {
    projects: HashMap<PathBuf, ProjectConnectors>,
    bookmarks: HashMap<PathBuf, ProjectConnectors>,
    #[cfg(test)]
    builds: usize,
}

#[derive(Default)]
struct ProjectConnectors {
    topology: Vec<(String, Option<String>, bool)>,
    connectors: Vec<SidebarConnector>,
}

impl SidebarConnectors {
    pub fn update(&mut self, projects: &[SidebarProject]) {
        let roots: HashSet<_> = projects.iter().map(|project| &project.path).collect();
        self.projects.retain(|root, _| roots.contains(root));
        self.bookmarks.retain(|root, _| roots.contains(root));
        for project in projects {
            if project.bookmark_rows.is_empty() {
                self.bookmarks.remove(&project.path);
            } else {
                let cached = self.bookmarks.entry(project.path.clone()).or_default();
                if !cached.matches(&project.bookmark_rows) {
                    cached.rebuild(&project.bookmark_rows);
                }
            }
            let cached = self.projects.entry(project.path.clone()).or_default();
            if cached.matches(&project.rows) {
                continue;
            }
            cached.rebuild(&project.rows);
            #[cfg(test)]
            {
                self.builds += 1;
            }
        }
    }

    pub fn for_project(&self, root: &Path) -> &[SidebarConnector] {
        self.projects
            .get(root)
            .map_or(&[], |project| project.connectors.as_slice())
    }
    pub fn for_bookmarks(&self, root: &Path) -> &[SidebarConnector] {
        self.bookmarks
            .get(root)
            .map_or(&[], |project| project.connectors.as_slice())
    }
}

impl ProjectConnectors {
    fn rebuild(&mut self, rows: &[SidebarItem]) {
        self.topology = rows
            .iter()
            .map(|row| (row.name.clone(), row.parent.clone(), row.stacked))
            .collect();
        self.connectors = sidebar_connectors(rows);
    }

    fn matches(&self, rows: &[SidebarItem]) -> bool {
        self.topology.len() == rows.len()
            && self
                .topology
                .iter()
                .zip(rows)
                .all(|((name, parent, stacked), row)| {
                    name == &row.name && parent == &row.parent && *stacked == row.stacked
                })
    }
}

fn sidebar_connectors(rows: &[SidebarItem]) -> Vec<SidebarConnector> {
    let indices: HashMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| (row.name.as_str(), i))
        .collect();
    let mut lane_starts = [None, None];
    let mut edges = rows
        .iter()
        .enumerate()
        .rev()
        .filter_map(|(row, child)| {
            let &parent = indices.get(child.parent.as_deref()?)?;
            let turn = !rows[parent].stacked;
            let start = &mut lane_starts[usize::from(turn)];
            // A later sibling can need the whole span across an earlier row's ring.
            let parent = start.map_or(parent, |later: usize| later.min(parent));
            *start = Some(parent);
            Some((row, parent, turn))
        })
        .collect::<Vec<_>>();
    edges.reverse();
    let mut lane_ends = [None, None];
    let mut connectors: Vec<_> = edges
        .into_iter()
        .map(|(row, parent, turn)| {
            let end = &mut lane_ends[usize::from(turn)];
            let (start_row, start) = match *end {
                Some(previous) if previous > parent => (
                    previous,
                    if turn {
                        SidebarConnectorStart::ElbowBottom
                    } else {
                        SidebarConnectorStart::ChildRingTop
                    },
                ),
                _ => (parent, SidebarConnectorStart::ParentRingBottom),
            };
            *end = Some(row);
            SidebarConnector {
                name: rows[row].name.clone(),
                row,
                start_row,
                start,
                turn,
                last: turn,
            }
        })
        .collect();
    let continued: HashSet<_> = connectors
        .iter()
        .filter(|edge| edge.start == SidebarConnectorStart::ElbowBottom)
        .map(|edge| edge.start_row)
        .collect();
    for edge in &mut connectors {
        edge.last = edge.turn && !continued.contains(&edge.row);
    }
    connectors
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct StackLevelConnectors {
    pub spine: Option<StackSpineSegment>,
    pub elbow: bool,
    pub branch_rows: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct StackSpineSegment {
    pub starts_at_marker: bool,
    pub ends_at_marker: bool,
}

pub fn stack_connectors(stack: &Stack) -> Vec<StackLevelConnectors> {
    let mut rows: Vec<_> = (0..stack.levels.len())
        .map(|_| StackLevelConnectors::default())
        .collect();
    let mut spine_top = None;
    let mut branch_end = 0;
    for (index, level) in stack.levels.iter().enumerate() {
        let Some(parent) = level.parent else { continue };
        if stack.levels[parent].branch {
            rows[index].branch_rows = index - parent.max(branch_end);
            branch_end = index;
        } else {
            spine_top = Some(index);
            rows[index].elbow = level.branch;
        }
    }
    if let Some(top) = spine_top {
        for (index, row) in rows[..=top].iter_mut().enumerate() {
            row.spine = Some(StackSpineSegment {
                starts_at_marker: index == top,
                ends_at_marker: index == 0,
            });
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::DiffStats;
    use crate::app::view::ProjectState;
    use crate::domain::review::ReviewStatus;

    fn row(name: &str, parent: Option<&str>) -> SidebarItem {
        SidebarItem {
            name: name.into(),
            checkout_path: Some(PathBuf::from("/project").join(name)),
            status: ReviewStatus::Unreviewed,
            working: false,
            active: false,
            hidden: false,
            visibility_label: super::super::visibility_label(false),
            stats: None,
            stacked: parent.is_some(),
            parent: parent.map(str::to_owned),
            more: 0,
            open: false,
            levels: 0,
            levels_open: false,
            level: None,
        }
    }

    #[test]
    fn sidebar_connectors_reuse_stats_updates_and_tile_shared_stems() {
        use SidebarConnectorStart::*;
        let mut projects = [SidebarProject {
            path: "/project".into(),
            name: "project".into(),
            live: true,
            folded: false,
            state: ProjectState::Ready,
            removable: false,
            inert: false,
            empty: vec![],
            empty_open: false,
            bookmark_rows: Vec::new(),
            rail: Vec::new(),
            rows: vec![
                row("base", None),
                row("branch", Some("base")),
                row("detail", Some("branch")),
                row("deep", Some("detail")),
                row("detail-sibling", Some("branch")),
                row("sibling", Some("base")),
            ],
        }];
        let mut layout = SidebarConnectors::default();
        layout.update(&projects);
        let segments = |layout: &SidebarConnectors| {
            layout
                .for_project(Path::new("/project"))
                .iter()
                .map(|edge| (edge.row, edge.start_row, edge.start, edge.turn, edge.last))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            segments(&layout),
            [
                (1, 0, ParentRingBottom, true, false),
                (2, 1, ParentRingBottom, false, false),
                (3, 2, ChildRingTop, false, false),
                (4, 3, ChildRingTop, false, false),
                (5, 1, ElbowBottom, true, true),
            ]
        );
        projects[0].rows[2].stats = Some(DiffStats {
            files: 1,
            additions: 20,
            deletions: 1,
        });
        layout.update(&projects);
        assert_eq!(layout.builds, 1, "stats alone must not rebuild connectors");
        projects[0].rows.drain(2..5);
        layout.update(&projects);
        assert_eq!(layout.builds, 2);
        assert_eq!(
            segments(&layout),
            [
                (1, 0, ParentRingBottom, true, false),
                (2, 1, ElbowBottom, true, true)
            ]
        );
    }
}
