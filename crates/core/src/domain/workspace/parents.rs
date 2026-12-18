use std::collections::BTreeMap;

use super::{CommitId, StackNode, Workspace, WorkspaceParent};

pub fn workspace_parents(
    trunk: &CommitId,
    workspaces: &[Workspace],
    nodes: &[StackNode],
) -> BTreeMap<String, WorkspaceParent> {
    let graph: BTreeMap<_, _> = nodes.iter().map(|node| (&node.commit, node)).collect();
    let mut actual: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let mut folded: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let eligible: Vec<_> = workspaces
        .iter()
        .filter_map(|workspace| {
            let head = &workspace.head.commit;
            let node = graph.get(head)?;
            let tip = match node.parents.as_slice() {
                [parent] if node.empty && node.refs.is_empty() => parent,
                _ => head,
            };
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
