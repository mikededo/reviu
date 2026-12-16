use std::collections::{BTreeMap, BTreeSet};

use crate::domain::workspace::{CommitId, DiffRange, StackGraph, StackNode};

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
        let mut levels = vec![StackLevel {
            commit: graph.base.clone(),
            label: graph.base_name,
            description: String::new(),
        }];
        for node in path {
            if node.commit == active.commit || (!empty_child(node) && named(node)) {
                levels.push(level(node));
            }
        }
        let current = levels.len() - 1;

        // Only extend through an unambiguous chain. A sibling is never
        // ordered before or after another sibling by date or branch name.
        let mut children = BTreeMap::<_, Vec<_>>::new();
        let mut linked = BTreeSet::new();
        let mut pending: Vec<_> = graph
            .nodes
            .iter()
            .filter(|n| named(n) && !empty_child(n))
            .collect();
        while let Some(node) = pending.pop() {
            if !linked.insert(&node.commit) {
                continue;
            }
            for parent in &node.parents {
                children.entry(parent).or_default().push(node);
                if let Some(next) = nodes.get(parent) {
                    pending.push(next);
                }
            }
        }
        let mut tip = &active.commit;
        while let Some(children) = children.get(tip) {
            let [child] = children.as_slice() else { break };
            if child.parents.len() != 1 {
                break;
            }
            if !visited.insert(&child.commit) {
                return None;
            }
            if named(child) && !empty_child(child) {
                levels.push(level(child));
            }
            tip = &child.commit;
        }
        (levels.len() > 2).then_some(Self {
            checkout: graph.head,
            current,
            levels,
        })
    }

    pub fn matches_task(&self, range: &DiffRange) -> bool {
        self.levels
            .first()
            .is_some_and(|level| level.commit == range.base)
            && self.checkout.as_str() == range.head.checkout_id()
    }

    pub fn suggested_range(&self, index: usize) -> (&CommitId, Option<&CommitId>) {
        let base = &self.levels[index.saturating_sub(1)].commit;
        let head = (index != 0 && index != self.current).then(|| &self.levels[index].commit);
        (base, head)
    }
}

fn named(node: &StackNode) -> bool {
    !node.refs.is_empty() || !node.workspaces.is_empty()
}

fn level(node: &StackNode) -> StackLevel {
    let names = if node.refs.is_empty() {
        &node.workspaces
    } else {
        &node.refs
    };
    StackLevel {
        commit: node.commit.clone(),
        label: if names.is_empty() {
            node.commit.short()
        } else {
            names.join(" · ")
        },
        description: node.description.clone(),
    }
}
