use std::collections::HashSet;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use memchr::memmem;
use reviu_core::domain::names::{Language, NameAsk, NameSite};
use reviu_core::domain::workspace::RepoPath;
use reviu_core::ports::{PortError, SourceFile, SourceReader, SourceTree};

use crate::cache::{Entry, Key, Weighted};
use crate::svelte;
use crate::syntax::{Hit, Matches, Parsers, Syntax};
use crate::{Answer, Names};

const MAX_WORKERS: usize = 12;
const REORDER_WINDOW: usize = 512;
const REORDER_BYTES: usize = 16 * 1024 * 1024;

type Finished = Result<Option<Arc<Matches>>, PortError>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadFor {
    Uses,
    Definitions,
    Module,
}

pub(crate) struct Needle<'a> {
    name: Arc<str>,
    finder: memmem::Finder<'a>,
}

impl<'a> Needle<'a> {
    pub fn new(name: &'a str) -> Self {
        Self {
            name: Arc::from(name),
            finder: memmem::Finder::new(name.as_bytes()),
        }
    }

    fn offsets<'s>(
        &'s self,
        source: &'s [u8],
        language: Language,
    ) -> impl Iterator<Item = Range<usize>> + 's {
        let web = language.shares_names_with(Language::TypeScript);
        let stores = language == Language::Svelte && svelte::store_name(&self.name);
        self.finder.find_iter(source).filter_map(move |start| {
            let end = start + self.name.len();
            let start = if stores && start > 0 && source[start - 1] == b'$' {
                start - 1
            } else {
                start
            };
            (!word_before(source, start, web) && !word_after(source, end, web))
                .then_some(start..end)
        })
    }
}

fn ascii_word(byte: u8, web: bool) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' && web
}

fn word_before(source: &[u8], at: usize, web: bool) -> bool {
    let Some(last) = at.checked_sub(1) else {
        return false;
    };
    if source[last].is_ascii() {
        return ascii_word(source[last], web);
    }
    let mut start = last;
    while start > at.saturating_sub(4) && source[start] & 0xC0 == 0x80 {
        start -= 1;
    }
    unicode_word(&source[start..at])
}

fn word_after(source: &[u8], at: usize, web: bool) -> bool {
    let Some(&first) = source.get(at) else {
        return false;
    };
    if first.is_ascii() {
        return ascii_word(first, web);
    }
    let width = first.leading_ones() as usize;
    source.get(at..at + width).is_none_or(unicode_word)
}

fn unicode_word(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| text.chars().next())
        .is_none_or(unicode_ident::is_xid_continue)
}

fn could_define(source: &[u8], start: usize, language: Language) -> bool {
    if matches!(language, Language::Svelte | Language::Luau) {
        return true;
    }
    let mut before = source[..start]
        .iter()
        .rev()
        .copied()
        .skip_while(u8::is_ascii_whitespace);
    match before.next() {
        Some(b'.') => before.next() == Some(b'.'),
        Some(b'=' | b'+' | b'-') if language.shares_names_with(Language::TypeScript) => false,
        _ => true,
    }
}

pub(crate) fn file_index(tree: &dyn SourceTree, path: &str) -> Option<usize> {
    tree.files()
        .binary_search_by(|file| file.path.as_str().cmp(path))
        .ok()
}

pub(crate) struct Search<'a> {
    pub names: &'a Names,
    pub stop: &'a AtomicBool,
}

fn cache_key(file: &SourceFile, language: Language, needle: &Needle<'_>) -> Option<Key> {
    file.content
        .map(|content| Key(content, language, Arc::clone(&needle.name)))
}

impl Search<'_> {
    fn cached(&self, key: Option<&Key>, mode: ReadFor) -> Option<Entry> {
        let entry = self.names.cache().get(key?);
        entry.filter(|entry| match entry {
            Entry::Parsed(_) => true,
            Entry::Empty { maybe_exports } => mode != ReadFor::Module || !maybe_exports,
            Entry::NoDefinitions => mode == ReadFor::Definitions,
        })
    }

    pub fn worker<'a>(&'a self, tree: &'a dyn SourceTree, capped: &'a AtomicBool) -> Worker<'a> {
        Worker {
            search: self,
            tree,
            capped,
            reader: None,
            parser: Parsers::default(),
            reads: 0,
            parses: 0,
        }
    }

    pub fn inspect(
        &self,
        tree: &dyn SourceTree,
        index: usize,
        needle: &Needle<'_>,
        mode: ReadFor,
    ) -> Result<Option<Arc<Matches>>, PortError> {
        self.worker(tree, &AtomicBool::new(false))
            .read(index, needle, mode)
    }
}

pub(crate) struct Worker<'a> {
    search: &'a Search<'a>,
    tree: &'a dyn SourceTree,
    capped: &'a AtomicBool,
    reader: Option<Box<dyn SourceReader + 'a>>,
    parser: Parsers,
    reads: usize,
    parses: usize,
}

impl Drop for Worker<'_> {
    fn drop(&mut self) {
        self.search.names.read.fetch_add(self.reads, Relaxed);
        self.search.names.parsed.fetch_add(self.parses, Relaxed);
    }
}

impl Worker<'_> {
    pub fn read(
        &mut self,
        index: usize,
        needle: &Needle<'_>,
        mode: ReadFor,
    ) -> Result<Option<Arc<Matches>>, PortError> {
        let stop = || self.capped.load(Relaxed) || self.search.stop.load(Relaxed);
        if stop() {
            return Ok(None);
        }
        let file = &self.tree.files()[index];
        let Some(language) = Language::of(file.path.as_str()) else {
            return Ok(None);
        };
        let key = cache_key(file, language, needle);
        if let Some(entry) = self.search.cached(key.as_ref(), mode) {
            return Ok(entry.matches());
        }
        if self.reader.is_none() {
            self.reader = Some(self.tree.reader()?);
        }
        let Some(reader) = self.reader.as_mut() else {
            return Ok(None);
        };
        self.reads += 1;
        let Some(source) = reader.read(index)? else {
            return Ok(None);
        };
        if stop() {
            return Ok(None);
        }
        let mut offsets = needle.offsets(source, language);
        let first = offsets.next();
        let maybe_exports = first.is_none()
            && language.shares_names_with(Language::TypeScript)
            && memmem::find(source, b"export").is_some();
        let entry = if first.is_none() && !(maybe_exports && mode == ReadFor::Module) {
            Entry::Empty { maybe_exports }
        } else if std::str::from_utf8(source).is_err() {
            Entry::Empty {
                maybe_exports: false,
            }
        } else if mode == ReadFor::Definitions
            && !first
                .into_iter()
                .chain(offsets)
                .any(|hit| could_define(source, hit.start, language))
        {
            Entry::NoDefinitions
        } else {
            self.parses += 1;
            let Some(matches) = self.parser.classify(
                Syntax {
                    language,
                    source,
                    name: &needle.name,
                    offsets: needle.offsets(source, language),
                },
                &stop,
            )?
            else {
                return Ok(None);
            };
            Entry::Parsed(Arc::new(matches))
        };
        let result = match &entry {
            Entry::Parsed(matches) => Some(Arc::clone(matches)),
            _ => None,
        };
        if let Some(key) = key
            && !stop()
            && let Some(weighted) = Weighted::new(&key, entry)
        {
            self.search.names.cache().insert(key, weighted);
        }
        Ok(result)
    }
}

pub(crate) struct Located {
    pub index: usize,
    pub offset: u32,
    pub site: NameSite,
}

impl Located {
    pub fn new(index: usize, path: &RepoPath, hit: &Hit) -> Self {
        Self {
            index,
            offset: hit.start,
            site: NameSite {
                path: path.clone(),
                line: hit.line,
                text: Arc::clone(&hit.text),
                name: hit.range.clone(),
                defines: hit.role.defines(),
            },
        }
    }
}

pub(crate) struct Scan<'a> {
    pub tree: &'a dyn SourceTree,
    pub origin: &'a RepoPath,
    pub changed: &'a [RepoPath],
    pub language: Language,
    pub needle: &'a Needle<'a>,
    pub ask: NameAsk,
    pub extra: Option<Located>,
}

impl Scan<'_> {
    pub fn run(self, search: &Search<'_>, answer: &mut Answer<'_>) -> Result<(), PortError> {
        let jobs = self.jobs();
        let Some((prefix, found)) = self.cached_prefix(search, &jobs, answer) else {
            return Ok(());
        };
        let jobs = &jobs[prefix..];
        let worker_count = thread::available_parallelism()
            .map_or(1, usize::from)
            .min(MAX_WORKERS)
            .min(jobs.len());
        let next = AtomicUsize::new(0);
        let capped = AtomicBool::new(false);
        let window = Window::new();
        thread::scope(|scope| {
            let (send, receive) = mpsc::channel();
            for _ in 0..worker_count {
                let send = send.clone();
                let next = &next;
                let capped = &capped;
                let window = &window;
                let scan = &self;
                scope.spawn(move || {
                    let mut worker = search.worker(scan.tree, capped);
                    while !capped.load(Relaxed) && !search.stop.load(Relaxed) {
                        let rank = next.fetch_add(1, Relaxed);
                        let Some(&index) = jobs.get(rank) else {
                            break;
                        };
                        if !window.enter(rank, capped) {
                            break;
                        }
                        let result = worker.read(index, scan.needle, scan.mode());
                        let bytes = result
                            .as_ref()
                            .ok()
                            .and_then(Option::as_deref)
                            .map_or(0, |matches| matches.bytes);
                        if !window.reserve(rank, bytes, capped)
                            || send.send((rank, result)).is_err()
                        {
                            break;
                        }
                    }
                });
            }
            drop(send);
            let _active = ActiveWindow(&window, &capped);
            self.collect(receive, search, &window, jobs, found, answer)
        })
    }

    fn cached_prefix(
        &self,
        search: &Search<'_>,
        jobs: &[usize],
        answer: &mut Answer<'_>,
    ) -> Option<(usize, bool)> {
        let mut found = self.extra.is_some();
        for (rank, &index) in jobs.iter().enumerate() {
            if search.stop.load(Relaxed) {
                return None;
            }
            let file = &self.tree.files()[index];
            let key = Language::of(file.path.as_str())
                .and_then(|language| cache_key(file, language, self.needle));
            let Some(entry) = search.cached(key.as_ref(), self.mode()) else {
                return Some((rank, found));
            };
            let matches = entry.matches();
            let proof = !found && proves(matches.as_deref());
            found |= proof;
            if !self.append(index, matches.as_deref(), answer, proof) {
                return None;
            }
        }
        None
    }

    fn mode(&self) -> ReadFor {
        match self.ask {
            NameAsk::Definition => ReadFor::Definitions,
            NameAsk::Uses => ReadFor::Uses,
        }
    }

    fn append(
        &self,
        index: usize,
        matches: Option<&Matches>,
        answer: &mut Answer<'_>,
        proof: bool,
    ) -> bool {
        let path = &self.tree.files()[index].path;
        let mut extra = self.extra.as_ref().filter(|extra| extra.index == index);
        let mut hits = matches
            .into_iter()
            .flat_map(|matches| &matches.hits)
            .filter(|hit| self.ask == NameAsk::Uses || hit.role.defines())
            .peekable();
        let sites = std::iter::from_fn(|| {
            if let Some(site) = extra {
                match hits.peek().map(|hit| hit.start.cmp(&site.offset)) {
                    Some(std::cmp::Ordering::Less) => {}
                    Some(std::cmp::Ordering::Equal) => extra = None,
                    _ => return extra.take().map(Err),
                }
            }
            hits.next().map(Ok)
        });
        answer.append(sites, proof, |site| match site {
            Ok(hit) => Located::new(index, path, hit).site,
            Err(extra) => extra.site.clone(),
        })
    }

    fn collect(
        &self,
        receive: mpsc::Receiver<(usize, Finished)>,
        search: &Search<'_>,
        window: &Window,
        jobs: &[usize],
        mut found: bool,
        answer: &mut Answer<'_>,
    ) -> Result<(), PortError> {
        let mut prefix = 0;
        let mut ready = std::array::from_fn::<_, REORDER_WINDOW, _>(|_| None);
        for (rank, matches) in receive {
            if search.stop.load(Relaxed) {
                break;
            }
            let matches = matches?;
            if !found && proves(matches.as_deref()) {
                if !answer.append([], true, std::convert::identity) {
                    break;
                }
                found = true;
            }
            ready[rank % REORDER_WINDOW] = Some(matches);
            let mut released = 0;
            while let Some(matches) = ready[prefix % REORDER_WINDOW].take() {
                if !self.append(jobs[prefix], matches.as_deref(), answer, false) {
                    return Ok(());
                }
                released += matches.as_ref().map_or(0, |matches| matches.bytes);
                prefix += 1;
            }
            window.advance(prefix, released);
        }
        Ok(())
    }

    fn jobs(&self) -> Vec<usize> {
        let changed: HashSet<_> = self.changed.iter().collect();
        let mut origin = None;
        let mut modified = Vec::new();
        let mut rest = Vec::new();
        for (index, file) in self.tree.files().iter().enumerate() {
            if !Language::of(file.path.as_str())
                .is_some_and(|language| self.language.shares_names_with(language))
            {
                continue;
            }
            if &file.path == self.origin {
                origin = Some(index);
            } else if changed.contains(&file.path) {
                modified.push(index);
            } else {
                rest.push(index);
            }
        }
        origin.into_iter().chain(modified).chain(rest).collect()
    }
}

fn proves(matches: Option<&Matches>) -> bool {
    matches.is_some_and(|matches| matches.hits.iter().any(|hit| hit.role.defines()))
}

struct ActiveWindow<'a>(&'a Window, &'a AtomicBool);

impl Drop for ActiveWindow<'_> {
    fn drop(&mut self) {
        self.0.close(self.1);
    }
}

struct Window {
    limit: AtomicUsize,
    state: Mutex<Queue>,
    opened: Condvar,
}

#[derive(Default)]
struct Queue {
    prefix: usize,
    bytes: usize,
    waiting: usize,
}

impl Window {
    fn new() -> Self {
        Self {
            limit: AtomicUsize::new(REORDER_WINDOW),
            state: Mutex::new(Queue::default()),
            opened: Condvar::new(),
        }
    }

    fn enter(&self, rank: usize, capped: &AtomicBool) -> bool {
        if rank >= self.limit.load(Relaxed) {
            let lock = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _waiting = self
                .opened
                .wait_while(lock, |_| {
                    rank >= self.limit.load(Relaxed) && !capped.load(Relaxed)
                })
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        !capped.load(Relaxed)
    }

    fn reserve(&self, rank: usize, bytes: usize, capped: &AtomicBool) -> bool {
        if bytes == 0 {
            return !capped.load(Relaxed);
        }
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.waiting += 1;
        // The next file must pass later files that used the whole budget.
        let mut state = self
            .opened
            .wait_while(state, |state| {
                rank != state.prefix
                    && bytes > REORDER_BYTES.saturating_sub(state.bytes)
                    && !capped.load(Relaxed)
            })
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.waiting -= 1;
        if capped.load(Relaxed) {
            return false;
        }
        state.bytes += bytes;
        true
    }

    fn advance(&self, prefix: usize, released: usize) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let progressed = prefix != state.prefix;
        state.prefix = prefix;
        state.bytes -= released;
        let next = prefix + REORDER_WINDOW;
        let opened = next >= self.limit.load(Relaxed) + REORDER_WINDOW / 4;
        if opened {
            self.limit.store(next, Relaxed);
        }
        if opened || progressed && state.waiting != 0 {
            self.opened.notify_all();
        }
    }

    fn close(&self, capped: &AtomicBool) {
        let _state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        capped.store(true, Relaxed);
        self.opened.notify_all();
    }
}
