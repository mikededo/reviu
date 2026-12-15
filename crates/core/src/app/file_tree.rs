use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use crate::domain::diff::{Diff, FileStatus};
use crate::domain::review::WorkspaceReview;
use crate::domain::workspace::RepoPath;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeKind {
    Dir {
        collapsed: bool,
    },
    File {
        file: usize,
        status: FileStatus,
        seen: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub depth: u16,
    pub name: String,
    pub path: RepoPath,
    pub kind: TreeKind,
}

#[derive(Default)]
struct DirNode {
    dirs: BTreeMap<String, DirNode>,
    files: Vec<usize>,
}

pub fn file_tree(
    diff: &Diff,
    review: &WorkspaceReview,
    filter: &str,
    collapsed_dirs: &BTreeSet<RepoPath>,
) -> Vec<TreeRow> {
    let mut root = DirNode::default();
    for (index, file) in diff.files.iter().enumerate() {
        insert_file(&mut root, index, file.path.as_str());
    }
    let filtering = !filter.is_empty();
    let needle = filter.to_lowercase();
    let matches: Vec<bool> = diff
        .files
        .iter()
        .map(|file| !filtering || is_subsequence(&needle, &file.path.as_str().to_lowercase()))
        .collect();
    let context = Emit {
        diff,
        review,
        matches: &matches,
        filtering,
        collapsed_dirs,
    };
    let mut rows = Vec::new();
    emit_children(&mut rows, &root, "", 0, &context);
    rows
}

struct Emit<'a> {
    diff: &'a Diff,
    review: &'a WorkspaceReview,
    matches: &'a [bool],
    filtering: bool,
    collapsed_dirs: &'a BTreeSet<RepoPath>,
}

fn insert_file(root: &mut DirNode, file: usize, path: &str) {
    let mut segments = path.split('/').peekable();
    let mut node = root;
    while let Some(segment) = segments.next() {
        if segments.peek().is_none() {
            node.files.push(file);
            return;
        }
        node = node.dirs.entry(segment.to_string()).or_default();
    }
}

fn emit_children(
    rows: &mut Vec<TreeRow>,
    node: &DirNode,
    prefix: &str,
    depth: u16,
    context: &Emit<'_>,
) {
    let mut dirs: Vec<(&String, &DirNode)> = node
        .dirs
        .iter()
        .filter(|(_, child)| subtree_has_match(child, context.matches))
        .collect();
    dirs.sort_by(|(left, _), (right, _)| case_insensitive_cmp(left, right));

    for (segment, child) in dirs {
        let mut label = segment.clone();
        let mut current = child;
        while let Some((child_segment, child_node)) =
            single_visible_child_dir(current, context.matches)
        {
            label.push('/');
            label.push_str(child_segment);
            current = child_node;
        }
        let path = RepoPath::new(if prefix.is_empty() {
            label.clone()
        } else {
            format!("{prefix}/{label}")
        });
        let collapsed = !context.filtering && context.collapsed_dirs.contains(&path);
        rows.push(TreeRow {
            depth,
            name: label,
            path: path.clone(),
            kind: TreeKind::Dir { collapsed },
        });
        if !collapsed {
            emit_children(rows, current, path.as_str(), depth + 1, context);
        }
    }

    let mut files: Vec<usize> = node
        .files
        .iter()
        .copied()
        .filter(|&index| context.matches.get(index).copied().unwrap_or(false))
        .collect();
    files.sort_by(|&left, &right| {
        case_insensitive_cmp(
            file_name(context.diff, left),
            file_name(context.diff, right),
        )
    });
    for index in files {
        let file = &context.diff.files[index];
        rows.push(TreeRow {
            depth,
            name: file_name(context.diff, index).to_string(),
            path: file.path.clone(),
            kind: TreeKind::File {
                file: index,
                status: file.status,
                seen: context.review.is_seen(file),
            },
        });
    }
}

fn single_visible_child_dir<'a>(
    node: &'a DirNode,
    matches: &[bool],
) -> Option<(&'a str, &'a DirNode)> {
    if node
        .files
        .iter()
        .any(|&index| matches.get(index).copied().unwrap_or(false))
    {
        return None;
    }
    let mut found = None;
    for (segment, child) in &node.dirs {
        if !subtree_has_match(child, matches) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some((segment.as_str(), child));
    }
    found
}

fn subtree_has_match(node: &DirNode, matches: &[bool]) -> bool {
    node.files
        .iter()
        .any(|&index| matches.get(index).copied().unwrap_or(false))
        || node
            .dirs
            .values()
            .any(|child| subtree_has_match(child, matches))
}

fn case_insensitive_cmp(left: &str, right: &str) -> Ordering {
    left.to_lowercase()
        .cmp(&right.to_lowercase())
        .then_with(|| left.cmp(right))
}

fn file_name(diff: &Diff, index: usize) -> &str {
    let path = diff
        .files
        .get(index)
        .map(|file| file.path.as_str())
        .unwrap_or("");
    path.rsplit('/').next().unwrap_or(path)
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut characters = haystack.chars();
    needle
        .chars()
        .all(|wanted| characters.any(|candidate| candidate == wanted))
}
