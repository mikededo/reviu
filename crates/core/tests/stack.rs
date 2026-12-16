use reviu_core::app::stack::Stack;
use reviu_core::domain::workspace::{CommitId, StackGraph, StackNode};

fn node(id: &str, parent: &str, label: &str) -> StackNode {
    StackNode {
        commit: CommitId::new(id),
        parents: vec![CommitId::new(parent)],
        description: format!("subject {id}"),
        refs: (!label.is_empty())
            .then(|| label.to_string())
            .into_iter()
            .collect(),
        workspaces: vec![],
        empty: false,
    }
}

fn graph(head: &str) -> StackGraph {
    StackGraph {
        base: CommitId::new("0"),
        base_name: "main".into(),
        head: CommitId::new(head),
        nodes: vec![
            node("c", "b", "dashboard"),
            node("b", "x", "api"),
            node("side", "0", "sibling"),
            node("a", "0", "auth"),
            node("x", "a", ""),
        ],
    }
}

#[test]
fn middle_has_ancestors_and_descendants_and_counts_named_commits_once() {
    let mut graph = graph("b");
    graph.nodes[1].workspaces.push("workspace-b".into());
    graph.nodes[0].refs.push("also-dashboard".into());
    let stack = Stack::from_graph(graph).expect("linear stack");
    assert_eq!(stack.current, 2);
    assert_eq!(
        stack
            .levels
            .iter()
            .map(|l| l.label.as_str())
            .collect::<Vec<_>>(),
        ["main", "auth", "api", "dashboard · also-dashboard"]
    );
    let selected = |i| {
        let (base, head) = stack.suggested_range(i);
        (base.as_str(), head.map(CommitId::as_str))
    };
    assert_eq!(selected(0), ("0", None));
    assert_eq!(selected(1), ("0", Some("a")));
    assert_eq!(selected(2), ("a", None));
    assert_eq!(selected(3), ("b", Some("c")));
}

#[test]
fn empty_jj_checkout_above_a_bookmark_is_the_same_level() {
    let mut graph = graph("w");
    let mut checkout = node("w", "b", "");
    checkout.empty = true;
    checkout.workspaces.push("default".into());
    graph.nodes.push(checkout);
    graph.nodes.push(node("unnamed", "b", ""));
    let stack = Stack::from_graph(graph).expect("stack");
    assert_eq!(stack.current, 2);
    assert_eq!(stack.levels.len(), 4);
}

#[test]
fn workspace_without_a_branch_is_a_level_and_forks_stop_extension() {
    let mut graph = graph("b");
    graph.nodes[1].refs.clear();
    graph.nodes[1].workspaces.push("agent".into());
    graph.nodes.push(node("d", "b", "different"));
    let stack = Stack::from_graph(graph).expect("ancestors");
    assert_eq!(stack.current, 2);
    assert_eq!(stack.levels.len(), 3);
    assert_eq!(stack.levels[2].label, "agent");
}

#[test]
fn no_indicator_on_trunk_a_single_level_a_merge_or_an_incomplete_chain() {
    for head in ["0", "side", "missing"] {
        assert!(Stack::from_graph(graph(head)).is_none());
    }
    let mut merged = graph("c");
    merged.nodes[1].parents.push(CommitId::new("side"));
    assert!(Stack::from_graph(merged).is_none());
    let mut partial = graph("c");
    partial.nodes.pop();
    assert!(Stack::from_graph(partial).is_none());
}

#[test]
fn a_merge_above_the_checkout_cannot_hide_a_fork() {
    let mut graph = graph("b");
    let mut merge = node("merge", "b", "joined");
    merge.parents.push(CommitId::new("side"));
    graph.nodes.push(merge);
    let stack = Stack::from_graph(graph).expect("known ancestors");
    assert_eq!(stack.levels.len(), 3);
    assert_eq!(stack.levels.last().expect("last level").label, "api");
}

#[test]
fn task_and_stack_must_agree_on_the_fork_and_real_checkout() {
    use reviu_core::domain::workspace::DiffRange;
    let stack = Stack::from_graph(graph("b")).expect("middle level");
    let task = |base: &str, head: &str| DiffRange {
        base: CommitId::new(base),
        head: CommitId::new(head),
    };
    assert!(stack.matches_task(&task("0", "worktree:b:1234")));
    assert!(!stack.matches_task(&task("a", "b")));
    assert!(!stack.matches_task(&task("0", "worktree:c:1234")));
}
