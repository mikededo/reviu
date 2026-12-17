use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use crate::app::file_tree::case_insensitive_cmp;
use crate::domain::workspace::RepoPath;

pub const SEARCH_LIMIT: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoRowKind {
    Dir { collapsed: bool },
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRow {
    pub depth: u16,
    pub name: String,
    pub folder: String,
    pub path: RepoPath,
    pub kind: RepoRowKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct DirNode {
    dirs: Vec<DirEntry>,
    files: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DirEntry {
    name: String,
    node: DirNode,
}

#[derive(Default)]
struct TempDir {
    dirs: BTreeMap<String, TempDir>,
    files: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFiles {
    paths: Vec<RepoPath>,
    ascii_lower: Vec<Option<Vec<u8>>>,
    name_starts: Vec<usize>,
    root: DirNode,
}

impl RepoFiles {
    pub fn new(mut paths: Vec<RepoPath>) -> Self {
        paths.sort();
        paths.dedup();
        let mut temp = TempDir::default();
        for (index, path) in paths.iter().enumerate() {
            let mut segments = path.as_str().split('/').peekable();
            let mut node = &mut temp;
            while let Some(segment) = segments.next() {
                if segments.peek().is_none() {
                    node.files.push(index);
                } else {
                    node = node.dirs.entry(segment.to_string()).or_default();
                }
            }
        }
        let root = finalize(temp, &paths);
        let ascii_lower = paths
            .iter()
            .map(|path| {
                let text = path.as_str();
                text.is_ascii()
                    .then(|| text.bytes().map(|byte| byte.to_ascii_lowercase()).collect())
            })
            .collect();
        let name_starts = paths
            .iter()
            .map(|path| {
                let text = path.as_str();
                text.rsplit_once('/')
                    .map_or(0, |(folder, _)| folder.len() + 1)
            })
            .collect();
        Self {
            paths,
            ascii_lower,
            name_starts,
            root,
        }
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn contains(&self, path: &RepoPath) -> bool {
        self.paths.binary_search(path).is_ok()
    }

    pub fn rows(&self, expanded: &BTreeSet<RepoPath>) -> Vec<RepoRow> {
        let mut rows = Vec::new();
        self.emit_rows(&self.root, "", 0, expanded, &mut rows);
        rows
    }

    pub fn search(&self, query: &str) -> Vec<RepoRow> {
        let query = query.trim();
        if query.is_empty() {
            return self.rows(&BTreeSet::new());
        }
        let needle = Needle::new(query);
        let path_only = query.contains('/');
        let mut heap: Vec<Candidate> = Vec::with_capacity(SEARCH_LIMIT + 1);
        for (index, path) in self.paths.iter().enumerate() {
            let text = path.as_str();
            let (tier, span, start) = if let (Some(query_bytes), Some(lower)) =
                (&needle.ascii, &self.ascii_lower[index])
            {
                let name_start = self.name_starts[index];
                if path_only {
                    let Some((span, start)) = match_bytes(lower, query_bytes) else {
                        continue;
                    };
                    (0u8, span, start)
                } else if let Some((span, start)) = match_bytes(&lower[name_start..], query_bytes) {
                    (0u8, span, start)
                } else if let Some((span, start)) = match_bytes(lower, query_bytes) {
                    (1u8, span, start)
                } else {
                    continue;
                }
            } else if path_only {
                let Some((span, start)) = needle.matches(text) else {
                    continue;
                };
                (0u8, span, start)
            } else {
                let name = text.rsplit('/').next().unwrap_or(text);
                if let Some((span, start)) = needle.matches(name) {
                    (0u8, span, start)
                } else if let Some((span, start)) = needle.matches(text) {
                    (1u8, span, start)
                } else {
                    continue;
                }
            };
            let candidate = Candidate {
                tier,
                span,
                start,
                path_len: text.len(),
                index,
            };
            if heap.len() < SEARCH_LIMIT {
                heap.push(candidate);
                let last = heap.len() - 1;
                sift_up(&mut heap, last);
            } else if compare_candidates(&candidate, &heap[0]) == Ordering::Less {
                heap[0] = candidate;
                sift_down(&mut heap, 0);
            }
        }
        heap.sort_by(compare_candidates);
        heap.into_iter()
            .map(|candidate| self.search_row(candidate.index))
            .collect()
    }

    fn search_row(&self, index: usize) -> RepoRow {
        let path = &self.paths[index];
        let text = path.as_str();
        let (folder, name) = match text.rsplit_once('/') {
            Some((folder, name)) => (folder.to_string(), name.to_string()),
            None => (String::new(), text.to_string()),
        };
        RepoRow {
            depth: 0,
            name,
            folder,
            path: path.clone(),
            kind: RepoRowKind::File,
        }
    }

    fn emit_rows(
        &self,
        node: &DirNode,
        prefix: &str,
        depth: u16,
        expanded: &BTreeSet<RepoPath>,
        rows: &mut Vec<RepoRow>,
    ) {
        for entry in &node.dirs {
            let mut label = entry.name.clone();
            let mut current = &entry.node;
            while current.files.is_empty() && current.dirs.len() == 1 {
                let only = &current.dirs[0];
                label.push('/');
                label.push_str(&only.name);
                current = &only.node;
            }
            let full = if prefix.is_empty() {
                label.clone()
            } else {
                format!("{prefix}/{label}")
            };
            let path = RepoPath::new(full);
            let collapsed = !expanded.contains(&path);
            rows.push(RepoRow {
                depth,
                name: label,
                folder: String::new(),
                path: path.clone(),
                kind: RepoRowKind::Dir { collapsed },
            });
            if !collapsed {
                self.emit_rows(current, path.as_str(), depth + 1, expanded, rows);
            }
        }
        for &index in &node.files {
            let path = &self.paths[index];
            let name = path.as_str().rsplit('/').next().unwrap_or("");
            rows.push(RepoRow {
                depth,
                name: name.to_string(),
                folder: String::new(),
                path: path.clone(),
                kind: RepoRowKind::File,
            });
        }
    }
}

fn finalize(temp: TempDir, paths: &[RepoPath]) -> DirNode {
    let mut dirs: Vec<DirEntry> = temp
        .dirs
        .into_iter()
        .map(|(name, node)| DirEntry {
            name,
            node: finalize(node, paths),
        })
        .collect();
    dirs.sort_by(|left, right| case_insensitive_cmp(&left.name, &right.name));
    let mut files = temp.files;
    files.sort_by(|&left, &right| {
        let left = file_name(&paths[left]);
        let right = file_name(&paths[right]);
        case_insensitive_cmp(left, right)
    });
    DirNode { dirs, files }
}

fn file_name(path: &RepoPath) -> &str {
    path.as_str().rsplit('/').next().unwrap_or("")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Candidate {
    tier: u8,
    span: usize,
    start: usize,
    path_len: usize,
    index: usize,
}

fn compare_candidates(left: &Candidate, right: &Candidate) -> Ordering {
    left.tier
        .cmp(&right.tier)
        .then_with(|| left.span.cmp(&right.span))
        .then_with(|| left.start.cmp(&right.start))
        .then_with(|| left.path_len.cmp(&right.path_len))
        .then_with(|| left.index.cmp(&right.index))
}

fn sift_up(heap: &mut [Candidate], mut index: usize) {
    while index > 0 {
        let parent = (index - 1) / 2;
        if compare_candidates(&heap[index], &heap[parent]) != Ordering::Greater {
            break;
        }
        heap.swap(index, parent);
        index = parent;
    }
}

fn sift_down(heap: &mut [Candidate], mut index: usize) {
    loop {
        let left = index * 2 + 1;
        let right = left + 1;
        let mut worst = index;
        if left < heap.len() && compare_candidates(&heap[left], &heap[worst]) == Ordering::Greater {
            worst = left;
        }
        if right < heap.len() && compare_candidates(&heap[right], &heap[worst]) == Ordering::Greater
        {
            worst = right;
        }
        if worst == index {
            break;
        }
        heap.swap(index, worst);
        index = worst;
    }
}

struct Needle {
    ascii: Option<Vec<u8>>,
    chars: Vec<char>,
}

impl Needle {
    fn new(query: &str) -> Self {
        let lower = query.to_lowercase();
        let chars = lower.chars().collect();
        let ascii = query.is_ascii().then(|| {
            query
                .bytes()
                .map(|byte| byte.to_ascii_lowercase())
                .collect()
        });
        Self { ascii, chars }
    }

    fn matches(&self, candidate: &str) -> Option<(usize, usize)> {
        if let Some(needle) = &self.ascii
            && candidate.is_ascii()
        {
            return match_bytes(candidate.as_bytes(), needle);
        }
        let chars: Vec<char> = candidate.to_lowercase().chars().collect();
        match_chars(&chars, &self.chars)
    }
}

fn match_bytes(hay: &[u8], needle: &[u8]) -> Option<(usize, usize)> {
    let Some(&first) = needle.first() else {
        return Some((0, 0));
    };
    if hay.len() < needle.len() {
        return None;
    }
    let mut best: Option<(usize, usize)> = None;
    let mut search_from = 0;
    while search_from < hay.len() {
        let Some(offset) = hay[search_from..].iter().position(|byte| *byte == first) else {
            break;
        };
        let mut matched = 1;
        let mut position = search_from + offset + 1;
        while matched < needle.len() && position < hay.len() {
            if hay[position] == needle[matched] {
                matched += 1;
            }
            position += 1;
        }
        if matched < needle.len() {
            break;
        }
        let end = position - 1;
        let mut wanted = needle.len() - 1;
        let mut start = end;
        loop {
            if hay[start] == needle[wanted] {
                if wanted == 0 {
                    break;
                }
                wanted -= 1;
            }
            if start == 0 {
                return best;
            }
            start -= 1;
        }
        let score = (end - start, start);
        if best.is_none_or(|current| score < current) {
            best = Some(score);
        }
        search_from = start + 1;
    }
    best
}

fn match_chars(hay: &[char], needle: &[char]) -> Option<(usize, usize)> {
    let Some(&first) = needle.first() else {
        return Some((0, 0));
    };
    if hay.len() < needle.len() {
        return None;
    }
    let mut best: Option<(usize, usize)> = None;
    let mut search_from = 0;
    while search_from < hay.len() {
        let Some(offset) = hay[search_from..]
            .iter()
            .position(|character| *character == first)
        else {
            break;
        };
        let mut matched = 1;
        let mut position = search_from + offset + 1;
        while matched < needle.len() && position < hay.len() {
            if hay[position] == needle[matched] {
                matched += 1;
            }
            position += 1;
        }
        if matched < needle.len() {
            break;
        }
        let end = position - 1;
        let mut wanted = needle.len() - 1;
        let mut start = end;
        loop {
            if hay[start] == needle[wanted] {
                if wanted == 0 {
                    break;
                }
                wanted -= 1;
            }
            if start == 0 {
                return best;
            }
            start -= 1;
        }
        let score = (end - start, start);
        if best.is_none_or(|current| score < current) {
            best = Some(score);
        }
        search_from = start + 1;
    }
    best
}
