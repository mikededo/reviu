use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use crate::domain::diff::{Diff, FileDiff, FileStatus};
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
struct DirNode<'a> {
    dirs: BTreeMap<&'a str, DirNode<'a>>,
    files: Vec<usize>,
}

pub fn file_tree(
    diff: &Diff,
    review: &WorkspaceReview,
    filter: &str,
    collapsed_dirs: &BTreeSet<RepoPath>,
) -> Vec<TreeRow> {
    file_tree_filtered(diff, review, filter, collapsed_dirs, |_| true)
}

pub fn file_tree_filtered(
    diff: &Diff,
    review: &WorkspaceReview,
    filter: &str,
    collapsed_dirs: &BTreeSet<RepoPath>,
    visible: impl Fn(&FileDiff) -> bool,
) -> Vec<TreeRow> {
    file_tree_filtered_seen(diff, review, true, filter, collapsed_dirs, visible)
}

pub fn file_tree_filtered_seen(
    diff: &Diff,
    review: &WorkspaceReview,
    task: bool,
    filter: &str,
    collapsed_dirs: &BTreeSet<RepoPath>,
    visible: impl Fn(&FileDiff) -> bool,
) -> Vec<TreeRow> {
    let mut root = DirNode::default();
    let filtering = !filter.is_empty();
    let needle = filter.to_lowercase();
    for (index, file) in diff.files.iter().enumerate() {
        if !visible(file) {
            continue;
        }
        let path = file.path.as_str();
        if !filtering || is_subsequence(&needle, &path.to_lowercase()) {
            insert_file(&mut root, index, path);
        }
    }
    let context = Emit {
        diff,
        review,
        task,
        filtering,
        collapsed_dirs,
    };
    let mut rows = Vec::new();
    emit_children(&mut rows, root, "", 0, &context);
    rows
}

struct Emit<'a> {
    diff: &'a Diff,
    review: &'a WorkspaceReview,
    task: bool,
    filtering: bool,
    collapsed_dirs: &'a BTreeSet<RepoPath>,
}

fn insert_file<'a>(root: &mut DirNode<'a>, file: usize, path: &'a str) {
    let mut segments = path.split('/').peekable();
    let mut node = root;
    while let Some(segment) = segments.next() {
        if segments.peek().is_none() {
            node.files.push(file);
            return;
        }
        node = node.dirs.entry(segment).or_default();
    }
}

fn emit_children(
    rows: &mut Vec<TreeRow>,
    node: DirNode<'_>,
    prefix: &str,
    depth: u16,
    context: &Emit<'_>,
) {
    let mut dirs: Vec<_> = node.dirs.into_iter().collect();
    dirs.sort_by(|(left, _), (right, _)| case_insensitive_cmp(left, right));

    for (segment, child) in dirs {
        let mut label = segment.to_string();
        let mut current = child;
        while current.files.is_empty()
            && current.dirs.len() == 1
            && let Some((child_segment, child_node)) = current.dirs.pop_first()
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

    let mut files = node.files;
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
                seen: context.review.is_seen_in(file, context.task),
            },
        });
    }
}

/// File indices in the same order the tree shows them: directories first,
/// depth first, each level case-insensitive. Patch order is not this order.
pub fn file_display_order(diff: &Diff, visible: impl Fn(&FileDiff) -> bool) -> Vec<usize> {
    let mut root = DirNode::default();
    for (index, file) in diff.files.iter().enumerate() {
        if visible(file) {
            insert_file(&mut root, index, file.path.as_str());
        }
    }
    let mut order = Vec::new();
    collect_files(&mut order, root, diff);
    order
}

fn collect_files(order: &mut Vec<usize>, node: DirNode<'_>, diff: &Diff) {
    let mut dirs: Vec<_> = node.dirs.into_iter().collect();
    dirs.sort_by(|(left, _), (right, _)| case_insensitive_cmp(left, right));
    for (_, child) in dirs {
        collect_files(order, child, diff);
    }
    let mut files = node.files;
    files.sort_by(|&left, &right| {
        case_insensitive_cmp(file_name(diff, left), file_name(diff, right))
    });
    order.extend(files);
}

pub(crate) fn case_insensitive_cmp(left: &str, right: &str) -> Ordering {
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
