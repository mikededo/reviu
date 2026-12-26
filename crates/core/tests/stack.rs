use reviu_core::app::stack::{Stack, comparison_commits};
use reviu_core::app::state::Comparison;
use reviu_core::app::view::stack_connectors;
use reviu_core::domain::workspace::{CommitId, HistoryCommit, StackGraph, StackNode};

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
        base_refs: Vec::new(),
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

fn fork(head: &str) -> StackGraph {
    StackGraph {
        base: CommitId::new("0"),
        base_name: "main".into(),
        base_refs: Vec::new(),
        head: CommitId::new(head),
        nodes: vec![
            node("contact", "layers", "contact-dialog-layers"),
            node("product", "layers", "product-dialog-layers"),
            node("first", "layers", "first-details-layers"),
            node("layers", "0", "contact-import-layers"),
        ],
    }
}

fn shapes(stack: &Stack) -> Vec<(Option<usize>, bool)> {
    stack
        .levels
        .iter()
        .map(|level| (level.parent, level.branch))
        .collect()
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
    assert_eq!(
        shapes(&stack),
        [
            (None, false),
            (Some(0), false),
            (Some(1), false),
            (Some(2), false),
        ]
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
fn fork_seen_from_its_base_lists_every_child_as_a_branch() {
    let stack = Stack::from_graph(fork("layers")).expect("fork stack");
    assert_eq!(stack.current, 1);
    assert_eq!(
        stack
            .levels
            .iter()
            .map(|l| l.label.as_str())
            .collect::<Vec<_>>(),
        [
            "main",
            "contact-import-layers",
            "contact-dialog-layers",
            "first-details-layers",
            "product-dialog-layers",
        ]
    );
    assert_eq!(
        shapes(&stack),
        [
            (None, false),
            (Some(0), false),
            (Some(1), true),
            (Some(1), true),
            (Some(1), true),
        ]
    );
    let selected = |i| {
        let (base, head) = stack.suggested_range(i);
        (base.as_str(), head.map(CommitId::as_str))
    };
    assert_eq!(selected(0), ("0", None));
    assert_eq!(selected(1), ("0", None));
    assert_eq!(selected(2), ("layers", Some("contact")));
    assert_eq!(selected(3), ("layers", Some("first")));
    assert_eq!(selected(4), ("layers", Some("product")));
}

#[test]
fn fork_seen_from_each_child_keeps_the_base_and_its_siblings() {
    for (head, siblings) in [
        ("contact", ["first", "product"]),
        ("first", ["contact", "product"]),
        ("product", ["contact", "first"]),
    ] {
        let stack = Stack::from_graph(fork(head)).expect("fork stack");
        assert_eq!(stack.current, 4);
        assert_eq!(
            stack
                .levels
                .iter()
                .map(|level| level.commit.as_str())
                .collect::<Vec<_>>(),
            ["0", "layers", siblings[0], siblings[1], head]
        );
        assert_eq!(
            stack
                .levels
                .iter()
                .map(|level| level.branch)
                .collect::<Vec<_>>(),
            [false, false, true, true, false]
        );
        let selected = |i| {
            let (base, head) = stack.suggested_range(i);
            (base.as_str(), head.map(CommitId::as_str))
        };
        assert_eq!(selected(1), ("0", Some("layers")));
        assert_eq!(selected(2), ("layers", Some(siblings[0])));
        assert_eq!(selected(3), ("layers", Some(siblings[1])));
        assert_eq!(selected(4), ("layers", None));
    }
}

#[test]
fn a_side_branch_sits_between_its_fork_and_the_rest_of_the_checkout_line() {
    let graph = StackGraph {
        base: CommitId::new("0"),
        base_name: "main".into(),
        base_refs: Vec::new(),
        head: CommitId::new("tip"),
        nodes: vec![
            node("tip", "middle", "banner-dismissal"),
            node("middle", "fork", "account-api"),
            node("fork", "0", "banner"),
            node("side", "fork", "releases"),
            node("side-child", "side", "blog"),
        ],
    };
    let stack = Stack::from_graph(graph).expect("forked stack");
    assert_eq!(
        stack
            .levels
            .iter()
            .map(|l| l.label.as_str())
            .collect::<Vec<_>>(),
        [
            "main",
            "banner",
            "releases",
            "blog",
            "account-api",
            "banner-dismissal",
        ]
    );
    assert_eq!(
        shapes(&stack),
        [
            (None, false),
            (Some(0), false),
            (Some(1), true),
            (Some(2), true),
            (Some(1), false),
            (Some(4), false),
        ]
    );
    assert_eq!(stack.current, 5);
    let connectors = stack_connectors(&stack);
    let elbows: Vec<_> = connectors.iter().map(|row| row.elbow).collect();
    assert_eq!(elbows, [false, false, true, false, false, false]);
    assert!(
        connectors.iter().all(|row| row.spine.is_some()),
        "the spine runs past the side branch up to the checkout"
    );
}

#[test]
fn branch_children_stay_branches_and_siblings_order_by_label() {
    let graph = StackGraph {
        base: CommitId::new("0"),
        base_name: "main".into(),
        base_refs: Vec::new(),
        head: CommitId::new("layers"),
        nodes: vec![
            node("beta", "layers", "beta"),
            node("alpha", "layers", "Alpha"),
            node("alpha-child", "alpha", "alpha-child"),
            node("layers", "0", "contact-import-layers"),
        ],
    };
    let stack = Stack::from_graph(graph).expect("branch stack");
    assert_eq!(stack.current, 1);
    assert_eq!(
        stack
            .levels
            .iter()
            .map(|l| l.label.as_str())
            .collect::<Vec<_>>(),
        [
            "main",
            "contact-import-layers",
            "Alpha",
            "alpha-child",
            "beta",
        ]
    );
    assert_eq!(
        shapes(&stack),
        [
            (None, false),
            (Some(0), false),
            (Some(1), true),
            (Some(2), true),
            (Some(1), true),
        ]
    );
    let (base, head) = stack.suggested_range(3);
    assert_eq!(base.as_str(), "alpha");
    assert_eq!(head.map(CommitId::as_str), Some("alpha-child"));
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
    assert_eq!(stack.levels[2].label, "api");
}

#[test]
fn workspace_without_a_branch_is_a_level_and_forks_become_branches() {
    let mut graph = graph("b");
    graph.nodes[1].refs.clear();
    graph.nodes[1].workspaces.push("agent".into());
    graph.nodes.push(node("d", "b", "different"));
    let stack = Stack::from_graph(graph).expect("ancestors");
    assert_eq!(stack.current, 2);
    assert_eq!(
        stack
            .levels
            .iter()
            .map(|l| l.label.as_str())
            .collect::<Vec<_>>(),
        ["main", "auth", "agent", "dashboard", "different"]
    );
    assert_eq!(
        shapes(&stack),
        [
            (None, false),
            (Some(0), false),
            (Some(1), false),
            (Some(2), true),
            (Some(2), true),
        ]
    );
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
    assert_eq!(
        stack
            .levels
            .iter()
            .map(|l| l.label.as_str())
            .collect::<Vec<_>>(),
        ["main", "auth", "api", "dashboard", "joined"]
    );
    assert_eq!(stack.current, 2);
    assert!(stack.levels[3].branch);
    assert!(stack.levels[4].branch);
}

#[test]
fn ambiguous_merge_ancestry_hides_the_tree() {
    let graph = StackGraph {
        base: CommitId::new("0"),
        base_name: "main".into(),
        base_refs: Vec::new(),
        head: CommitId::new("layers"),
        nodes: vec![
            node("alpha", "layers", "alpha"),
            node("beta", "layers", "beta"),
            {
                let mut merge = node("merge", "alpha", "joined");
                merge.parents.push(CommitId::new("beta"));
                merge
            },
            node("layers", "0", "contact-import-layers"),
        ],
    };
    assert!(Stack::from_graph(graph).is_none());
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

#[test]
fn the_open_level_is_the_one_whose_range_is_shown() {
    let stack = Stack::from_graph(graph("b")).expect("linear stack");
    for index in 1..stack.levels.len() {
        let (base, head) = stack.suggested_range(index);
        let comparison = Comparison::Range {
            base: base.clone(),
            head: head.cloned(),
        };
        assert_eq!(stack.shown_level(&comparison), Some(index));
    }
    // The task spans auth and api: neither level is all of it.
    let spanning = Comparison::Range {
        base: CommitId::new("0"),
        head: Some(CommitId::new("c")),
    };
    for comparison in [
        Comparison::Task,
        Comparison::SinceReview {
            base: CommitId::new("a"),
            mark: reviu_core::domain::review::ReviewMark::Reviewed,
        },
        spanning,
    ] {
        assert_eq!(stack.shown_level(&comparison), None);
    }
    // On the first level, the task is that level's range.
    let first = Stack::from_graph(graph("a")).expect("stack from its first level");
    assert_eq!(first.shown_level(&Comparison::Task), Some(first.current));
}

#[test]
fn comparison_commits_run_newest_first_around_the_history() {
    let revision = |id: &str, parent: &str| HistoryCommit {
        commit: CommitId::new(id),
        description: format!("history {id}"),
        parents: vec![CommitId::new(parent)],
    };
    let stack = Stack::from_graph(graph("b")).expect("a stack");
    // The history was cut before reaching `a` and the trunk.
    let commits = comparison_commits(Some(&stack), &[revision("b", "x"), revision("x", "a")]);
    let listed: Vec<_> = commits
        .iter()
        .map(|entry| (entry.commit.as_str(), entry.title.as_str()))
        .collect();
    assert_eq!(
        listed,
        [
            ("c", "dashboard  subject c"),
            ("b", "api  subject b"),
            ("x", "history x"),
            ("a", "auth  subject a"),
            ("0", "main"),
        ]
    );
}

#[test]
fn comparison_commits_name_what_each_one_builds_on() {
    let parents = |stack: &Stack, history: &[HistoryCommit]| {
        comparison_commits(Some(stack), history)
            .into_iter()
            .map(|entry| {
                let parents: Vec<_> = entry.parents.iter().map(CommitId::to_string).collect();
                (entry.commit.to_string(), parents.join(" "))
            })
            .collect::<Vec<_>>()
    };
    let entry = |id: &str, parents: &str| (id.to_string(), parents.to_string());
    let stack = Stack::from_graph(fork("product")).expect("a stack");
    // The siblings come between the checkout and the level it builds on.
    let alone = parents(&stack, &[]);
    for id in ["contact", "product", "first"] {
        assert!(alone.contains(&entry(id, "layers")), "{alone:?}");
    }
    assert!(alone.contains(&entry("layers", "0")), "{alone:?}");

    let logged = |id: &str, parents: &[&str]| HistoryCommit {
        commit: CommitId::new(id),
        description: String::new(),
        parents: parents.iter().copied().map(CommitId::new).collect(),
    };
    // A merge keeps both parents, not the row under it, and a cut history goes
    // on where the stack does.
    let history = [
        logged("product", &["m"]),
        logged("m", &["y", "z"]),
        logged("y", &["old"]),
        logged("z", &["y"]),
    ];
    let merged = parents(&stack, &history);
    assert!(merged.contains(&entry("m", "y z")), "{merged:?}");
    assert!(merged.contains(&entry("z", "y")), "{merged:?}");
    assert!(merged.contains(&entry("y", "old layers")), "{merged:?}");
}
