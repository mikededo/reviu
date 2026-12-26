use std::collections::{BTreeMap, BTreeSet};

use crate::app::state::Comparison;
use crate::domain::workspace::{CommitId, DiffRange, HistoryCommit, StackGraph, StackNode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stack {
    pub checkout: CommitId,
    pub current: usize,
    pub levels: Vec<StackLevel>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackLevel {
    pub commit: CommitId,
    pub label: String,
    pub description: String,
    pub refs: Vec<String>,
    pub parent: Option<usize>,
    pub branch: bool,
}

impl StackLevel {
    /// Its bookmark, and what its commit says when that adds something.
    pub fn title(&self) -> String {
        if self.description.is_empty() || self.description == self.label {
            return self.label.clone();
        }
        format!("{}  {}", self.label, self.description)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComparisonCommit {
    pub commit: CommitId,
    pub title: String,
    pub parents: Vec<CommitId>,
}

/// The commits a comparison can start or end at, newest first: what the stack
/// has beyond the checkout's history, that history, and the levels it was cut
/// before reaching. A commit in both keeps its place and takes the level's title.
/// A sibling branch can sit between a commit and its ancestor: `parents` tell.
pub fn comparison_commits(
    stack: Option<&Stack>,
    history: &[HistoryCommit],
) -> Vec<ComparisonCommit> {
    let listed: BTreeSet<_> = history.iter().map(|revision| &revision.commit).collect();
    let mut titles = BTreeMap::new();
    let mut beyond = Vec::new();
    let mut below = Vec::new();
    if let Some(stack) = stack {
        let mut ancestors = BTreeSet::new();
        let mut at = Some(stack.current);
        while let Some(index) = at.filter(|&index| ancestors.insert(index)) {
            at = stack.levels.get(index).and_then(|level| level.parent);
        }
        for (index, level) in stack.levels.iter().enumerate().rev() {
            if titles.insert(&level.commit, level.title()).is_some()
                || listed.contains(&level.commit)
            {
                continue;
            }
            let parent = level.parent.and_then(|parent| stack.levels.get(parent));
            let entry = ComparisonCommit {
                commit: level.commit.clone(),
                title: level.title(),
                parents: parent
                    .map(|parent| parent.commit.clone())
                    .into_iter()
                    .collect(),
            };
            if ancestors.contains(&index) {
                below.push(entry);
            } else {
                beyond.push(entry);
            }
        }
    }
    let first_below = below.first().map(|entry| entry.commit.clone());
    let history = history.iter().map(|revision| {
        let title = titles
            .get(&revision.commit)
            .unwrap_or(&revision.description);
        let mut parents = revision.parents.clone();
        // Where the history was cut, the stack says what comes next.
        if !parents.iter().any(|parent| listed.contains(parent)) {
            parents.extend(first_below.clone());
        }
        ComparisonCommit {
            commit: revision.commit.clone(),
            title: title.clone(),
            parents,
        }
    });
    beyond.into_iter().chain(history).chain(below).collect()
}

impl Stack {
    pub fn from_graph(graph: StackGraph) -> Option<Self> {
        if graph.head == graph.base {
            return None;
        }
        let nodes: BTreeMap<_, _> = graph.nodes.iter().map(|n| (&n.commit, n)).collect();
        let mut path = Vec::new();
        let mut visited = BTreeSet::new();
        let mut tip = &graph.head;
        while tip != &graph.base {
            let node = *nodes.get(tip)?;
            let [parent] = node.parents.as_slice() else {
                return None;
            };
            if !visited.insert(tip) {
                return None;
            }
            path.push(node);
            tip = parent;
        }
        path.reverse();

        // jj often leaves an empty working copy just above the bookmarked
        // change. It must not add a level or hide siblings of that empty tip.
        let empty_child = |n: &StackNode| {
            n.empty
                && n.refs.is_empty()
                && n.parents.len() == 1
                && nodes.get(&n.parents[0]).is_some_and(|p| !p.refs.is_empty())
        };
        if path.last().is_some_and(|n| empty_child(n)) {
            path.pop();
        }
        let active = *path.last()?;

        let path_commits: BTreeSet<&CommitId> = path.iter().map(|n| &n.commit).collect();
        let mut children = BTreeMap::<&CommitId, Vec<&StackNode>>::new();
        for node in &graph.nodes {
            for parent in &node.parents {
                children.entry(parent).or_default().push(node);
            }
        }
        let mut relevant = path_commits.clone();
        let mut queue: Vec<&CommitId> = path_commits.iter().copied().collect();
        while let Some(commit) = queue.pop() {
            if let Some(kids) = children.get(commit) {
                for kid in kids {
                    if relevant.insert(&kid.commit) {
                        queue.push(&kid.commit);
                    }
                }
            }
        }

        let mut levels = BTreeMap::<&CommitId, &StackNode>::new();
        for commit in &relevant {
            if *commit == &graph.base {
                continue;
            }
            let node = *nodes.get(commit)?;
            if *commit == &active.commit || (named(node) && !empty_child(node)) {
                levels.insert(*commit, node);
            }
        }

        let mut parents = BTreeMap::<&CommitId, Option<&CommitId>>::new();
        for commit in levels.keys() {
            let mut candidates = BTreeSet::new();
            let mut stack = BTreeSet::from([*commit]);
            let node = *levels.get(commit)?;
            for parent in &node.parents {
                if !resolve_parents(
                    parent,
                    &graph.base,
                    &levels,
                    &relevant,
                    &nodes,
                    &mut stack,
                    &mut candidates,
                ) {
                    return None;
                }
            }
            if candidates.len() != 1 {
                return None;
            }
            parents.insert(*commit, candidates.into_iter().next().flatten());
        }

        let mut level_children = BTreeMap::<Option<&CommitId>, Vec<&CommitId>>::new();
        for (commit, parent) in &parents {
            level_children.entry(*parent).or_default().push(*commit);
        }

        let mut mainline = BTreeSet::new();
        let mut cursor = Some(&active.commit);
        while let Some(commit) = cursor {
            if !mainline.insert(commit) {
                return None;
            }
            cursor = parents.get(commit).copied().flatten();
        }
        let mut cursor = &active.commit;
        while let Some(kids) = level_children.get(&Some(cursor)) {
            let [child] = kids.as_slice() else {
                break;
            };
            if levels
                .get(child)
                .is_some_and(|node| node.parents.len() != 1)
            {
                break;
            }
            if !mainline.insert(*child) {
                return None;
            }
            cursor = child;
        }

        let labels: BTreeMap<&CommitId, String> = levels
            .iter()
            .map(|(commit, node)| (*commit, level_label(node)))
            .collect();
        let mut children_list = BTreeMap::<Option<&CommitId>, Vec<&CommitId>>::new();
        for (commit, parent) in &parents {
            children_list.entry(*parent).or_default().push(*commit);
        }
        let mut ordered_levels = Vec::new();
        push_subtree(
            None,
            &children_list,
            &mainline,
            &labels,
            &mut ordered_levels,
        );

        let mut result = vec![StackLevel {
            commit: graph.base.clone(),
            label: graph.base_name,
            description: String::new(),
            refs: graph.base_refs,
            parent: None,
            branch: false,
        }];
        let mut indices = BTreeMap::<CommitId, usize>::new();
        for commit in ordered_levels {
            let node = *levels.get(commit)?;
            let parent = match parents.get(commit) {
                Some(None) => 0,
                Some(Some(parent)) => *indices.get(*parent)?,
                None => return None,
            };
            let index = result.len();
            let mut refs = node.refs.clone();
            refs.sort();
            refs.dedup();
            result.push(StackLevel {
                commit: node.commit.clone(),
                label: labels.get(commit)?.clone(),
                description: node.description.clone(),
                refs,
                parent: Some(parent),
                branch: !mainline.contains(commit),
            });
            indices.insert(node.commit.clone(), index);
        }
        let current = *indices.get(&active.commit)?;
        (result.len() > 2).then_some(Self {
            checkout: graph.head,
            current,
            levels: result,
        })
    }

    pub fn matches_task(&self, range: &DiffRange) -> bool {
        self.levels
            .first()
            .is_some_and(|level| level.commit == range.base)
            && self.checkout.as_str() == range.head.checkout_id()
    }

    /// The level the open comparison shows: the one whose suggested range it
    /// is. The task counts as the checkout's level only when that level's range
    /// is the whole task. Any other comparison shows no single level, as the
    /// sidebar leaves the fill on the workspace row then.
    pub fn shown_level(&self, comparison: &Comparison) -> Option<usize> {
        let trunk = &self.levels.first()?.commit;
        let (base, head) = match comparison {
            Comparison::Task => (trunk, None),
            Comparison::Range { base, head } => (base, head.as_ref()),
            Comparison::SinceReview { .. } => return None,
        };
        (1..self.levels.len()).find(|&index| self.suggested_range(index) == (base, head))
    }

    pub fn suggested_range(&self, index: usize) -> (&CommitId, Option<&CommitId>) {
        let base = self
            .levels
            .get(index)
            .and_then(|level| level.parent)
            .and_then(|parent| self.levels.get(parent))
            .or_else(|| self.levels.first())
            .map(|level| &level.commit)
            .expect("a stack always has its trunk");
        let head = (index != 0 && index != self.current).then(|| &self.levels[index].commit);
        (base, head)
    }
}

fn resolve_parents<'a>(
    commit: &'a CommitId,
    base: &CommitId,
    levels: &BTreeMap<&'a CommitId, &'a StackNode>,
    relevant: &BTreeSet<&'a CommitId>,
    nodes: &BTreeMap<&'a CommitId, &'a StackNode>,
    stack: &mut BTreeSet<&'a CommitId>,
    candidates: &mut BTreeSet<Option<&'a CommitId>>,
) -> bool {
    if commit == base {
        candidates.insert(None);
        return true;
    }
    if levels.contains_key(commit) {
        candidates.insert(Some(commit));
        return true;
    }
    if !relevant.contains(commit) {
        return true;
    }
    let Some(node) = nodes.get(commit) else {
        return false;
    };
    if !stack.insert(commit) {
        return false;
    }
    let mut valid = true;
    for parent in &node.parents {
        if !resolve_parents(parent, base, levels, relevant, nodes, stack, candidates) {
            valid = false;
            break;
        }
    }
    stack.remove(commit);
    valid
}

/// Side branches come right after the level they fork from, before the main line
/// goes on: their connector meets the line there, so after it they would hang
/// from the main line's last level.
fn push_subtree<'a>(
    parent: Option<&'a CommitId>,
    children: &BTreeMap<Option<&'a CommitId>, Vec<&'a CommitId>>,
    mainline: &BTreeSet<&'a CommitId>,
    labels: &BTreeMap<&'a CommitId, String>,
    out: &mut Vec<&'a CommitId>,
) {
    let Some(kids) = children.get(&parent) else {
        return;
    };
    let mut sorted = kids.clone();
    sorted.sort_by(|a, b| {
        let left = labels.get(*a).map(String::as_str).unwrap_or_default();
        let right = labels.get(*b).map(String::as_str).unwrap_or_default();
        mainline
            .contains(*a)
            .cmp(&mainline.contains(*b))
            .then_with(|| left.to_lowercase().cmp(&right.to_lowercase()))
            .then_with(|| left.cmp(right))
            .then_with(|| a.as_str().cmp(b.as_str()))
    });
    for kid in sorted {
        out.push(kid);
        push_subtree(Some(kid), children, mainline, labels, out);
    }
}

fn named(node: &StackNode) -> bool {
    !node.refs.is_empty() || !node.workspaces.is_empty()
}

fn level_label(node: &StackNode) -> String {
    let names = if node.refs.is_empty() {
        &node.workspaces
    } else {
        &node.refs
    };
    if names.is_empty() {
        node.commit.short()
    } else {
        names.join(" · ")
    }
}
