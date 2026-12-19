use std::collections::BTreeMap;

use super::{
    BookmarkLevel, CommitId, StackNode, Workspace, WorkspaceBookmarks, WorkspaceLayout,
    WorkspaceParent,
};

type Graph<'a> = BTreeMap<&'a CommitId, &'a StackNode>;

/// The parents and bookmark levels of every workspace, read from one set of
/// nodes. Only `stacking` workspaces can be a parent, while every workspace
/// in `workspaces` gets its own bookmark levels.
pub fn workspace_layout(
    trunk: &CommitId,
    stacking: &[Workspace],
    workspaces: &[Workspace],
    nodes: &[StackNode],
) -> WorkspaceLayout {
    let graph: Graph<'_> = nodes.iter().map(|node| (&node.commit, node)).collect();
    let parents = workspace_parents(trunk, stacking, &graph);
    let bookmarks = workspace_bookmarks(trunk, workspaces, &graph, &parents);
    WorkspaceLayout {
        parents,
        bookmarks,
        refs: None,
    }
}

/// The commit a workspace's head folds into: an empty working copy above a
/// commit without bookmarks is part of that commit's level.
fn folded_tip<'a>(node: &'a StackNode, head: &'a CommitId) -> &'a CommitId {
    match node.parents.as_slice() {
        [parent] if node.empty && node.refs.is_empty() => parent,
        _ => head,
    }
}

fn workspace_parents(
    trunk: &CommitId,
    workspaces: &[Workspace],
    graph: &Graph<'_>,
) -> BTreeMap<String, WorkspaceParent> {
    let mut actual: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let mut folded: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let eligible: Vec<_> = workspaces
        .iter()
        .filter_map(|workspace| {
            let head = &workspace.head.commit;
            let node = graph.get(head)?;
            let tip = folded_tip(node, head);
            (head != trunk && tip != trunk).then_some((workspace, head, tip))
        })
        .collect();
    for &(workspace, head, tip) in &eligible {
        actual.entry(head).or_default().push(workspace);
        if tip != head {
            folded.entry(tip).or_default().push(workspace);
        }
    }

    eligible
        .into_iter()
        .filter_map(|(workspace, head, _)| {
            let mut commit = head;
            loop {
                let [parent] = graph.get(commit)?.parents.as_slice() else {
                    return None;
                };
                commit = parent;
                if commit == trunk || graph.get(commit)?.parents.len() > 1 {
                    return None;
                }
                let Some(matches) = actual.get(commit).or_else(|| folded.get(commit)) else {
                    continue;
                };
                let [parent] = matches.as_slice() else {
                    return None;
                };
                if parent.name != workspace.name {
                    return Some((
                        workspace.name.clone(),
                        WorkspaceParent {
                            name: parent.name.clone(),
                            tip: commit.clone(),
                        },
                    ));
                }
            }
        })
        .collect()
}

fn workspace_bookmarks(
    trunk: &CommitId,
    workspaces: &[Workspace],
    graph: &Graph<'_>,
    parents: &BTreeMap<String, WorkspaceParent>,
) -> BTreeMap<String, WorkspaceBookmarks> {
    workspaces
        .iter()
        .filter_map(|workspace| {
            let head = &workspace.head.commit;
            let node = graph.get(head)?;
            let tip = folded_tip(node, head).clone();
            let stop = parents.get(&workspace.name).map(|parent| &parent.tip);
            let (base, levels) = bookmark_levels(trunk, graph, head, stop)?;
            (!levels.is_empty()).then(|| {
                (
                    workspace.name.clone(),
                    WorkspaceBookmarks { base, tip, levels },
                )
            })
        })
        .collect()
}

/// Walks down from `head` to the workspace base, which is its parent's tip
/// when stacked, or else the first commit outside the graph: a trunk ancestor,
/// the fork point. A merge on the way gives no levels at all.
fn bookmark_levels(
    trunk: &CommitId,
    graph: &Graph<'_>,
    head: &CommitId,
    stop: Option<&CommitId>,
) -> Option<(CommitId, Vec<BookmarkLevel>)> {
    let mut levels = Vec::new();
    let mut commit = head;
    loop {
        let node = graph.get(commit)?;
        let [parent] = node.parents.as_slice() else {
            return None;
        };
        if !node.refs.is_empty() {
            let mut refs = node.refs.clone();
            refs.sort();
            levels.push(BookmarkLevel {
                commit: node.commit.clone(),
                refs,
            });
        }
        if Some(parent) == stop || parent == trunk || !graph.contains_key(parent) {
            levels.reverse();
            return Some((parent.clone(), levels));
        }
        commit = parent;
    }
}
