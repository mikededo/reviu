mod cache;
mod resolve;
mod search;
mod svelte;
mod syntax;

use std::cell::OnceCell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};

use reviu_core::domain::names::{
    Certainty, Language, MAX_NAME_SITES, NameAsk, NameEnd, NameEvent, NameHeading, NameQuery,
    NameSite,
};
use reviu_core::domain::review::Side;
use reviu_core::domain::workspace::RepoPath;
use reviu_core::ports::{PortError, SourceTree};

use cache::Cache;
use resolve::{Exact, File, stopped};
use search::{Needle, Scan, Search};

const BATCH_SIZE: usize = 64;

/// The two versions of a diff. `old` is only listed when it is needed.
pub struct Versions<'a> {
    pub new: Arc<dyn SourceTree>,
    pub old: &'a dyn Fn() -> Result<Arc<dyn SourceTree>, PortError>,
    /// The files of the diff: what is found in them comes before the rest.
    pub changed: &'a [RepoPath],
}

/// Answers questions about names, one or several at a time and from any
/// thread. What it remembers is shared by every workspace and bounded.
#[derive(Default)]
pub struct Names {
    cache: Mutex<Cache>,
    read: AtomicUsize,
    parsed: AtomicUsize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub files_read: usize,
    pub files_parsed: usize,
}

impl Names {
    pub fn stats(&self) -> Stats {
        Stats {
            files_read: self.read.load(Relaxed),
            files_parsed: self.parsed.load(Relaxed),
        }
    }

    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Blocks until the answer ends or `stop` is set. `emit` gets one heading
    /// and then the sites, in an order that never depends on timing.
    pub fn find(
        &self,
        query: &NameQuery,
        versions: &Versions<'_>,
        stop: &AtomicBool,
        emit: &mut dyn FnMut(NameEvent),
    ) -> Result<NameEnd, PortError> {
        if stop.load(Relaxed) {
            return Ok(NameEnd::Stopped);
        }
        let search = Search { names: self, stop };
        let result = Find {
            search,
            query,
            versions,
            old: OnceCell::new(),
            needle: Needle::new(spelling(query)),
        }
        .run(emit);
        if stop.load(Relaxed) {
            Ok(NameEnd::Stopped)
        } else {
            result
        }
    }
}

fn spelling(query: &NameQuery) -> &str {
    if Language::of(query.path.as_str()) == Some(Language::Svelte)
        && let Some(base) = query
            .name
            .strip_prefix('$')
            .filter(|name| svelte::store_name(name))
    {
        return base;
    }
    &query.name
}

struct Find<'a> {
    search: Search<'a>,
    query: &'a NameQuery,
    versions: &'a Versions<'a>,
    old: OnceCell<Arc<dyn SourceTree>>,
    needle: Needle<'a>,
}

impl Find<'_> {
    fn tree(&self, side: Side) -> Result<&dyn SourceTree, PortError> {
        if side == Side::New {
            return Ok(self.versions.new.as_ref());
        }
        if let Some(tree) = self.old.get() {
            return Ok(tree.as_ref());
        }
        let tree = (self.versions.old)()?;
        Ok(self.old.get_or_init(|| tree).as_ref())
    }

    fn run(&self, emit: &mut dyn FnMut(NameEvent)) -> Result<NameEnd, PortError> {
        let query = self.query;
        let stop = self.search.stop;
        let Some(language) = Language::of(query.path.as_str()).filter(|_| !query.name.is_empty())
        else {
            return Ok(Answer::new(query.ask, query.side, Certainty::ByName, stop, emit).finish());
        };
        let origin_tree = self.tree(query.side)?;
        let origin_file = File::inspect(&self.search, origin_tree, &query.path, &self.needle)?;
        let origin = origin_file.as_ref().and_then(|file| file.origin(query));
        let ask = origin
            .as_ref()
            .map_or(query.ask, |origin| origin.ask(query.ask));
        if let Some(sites) = origin
            .as_ref()
            .and_then(|origin| origin.local(&query.path, ask))
        {
            return Ok(Answer::new(ask, query.side, Certainty::Exact, stop, emit).exact(sites));
        }
        let exact_on = |side| -> Result<Option<Exact>, PortError> {
            let Some(origin) = &origin else {
                return Ok(None);
            };
            if stopped(&self.search) {
                return Ok(None);
            }
            let tree = self.tree(side)?;
            if side == query.side {
                origin.resolve(&self.search, tree, origin_tree, query, origin_file.as_ref())
            } else {
                let target = File::inspect(&self.search, tree, &query.path, &self.needle)?;
                origin.resolve(&self.search, tree, origin_tree, query, target.as_ref())
            }
        };
        let mut exact_new = exact_on(Side::New)?;
        let mut exact_old = if query.side == Side::Old && exact_new.is_none() {
            exact_on(Side::Old)?
        } else {
            None
        };
        let order = if exact_old.is_some() {
            [Side::Old, Side::New]
        } else {
            [Side::New, Side::Old]
        };
        let mut fallback = Buffered::default();
        for side in order {
            if stopped(&self.search) {
                return Ok(NameEnd::Stopped);
            }
            let tree = self.tree(side)?;
            let mut answer = Answer::new(ask, side, Certainty::ByName, stop, emit);
            let exact = match (side, query.side) {
                (Side::New, _) => exact_new.take(),
                (Side::Old, Side::Old) => exact_old.take(),
                (Side::Old, Side::New) => exact_on(Side::Old)?,
            };
            if ask == NameAsk::Uses && query.side == Side::New && exact.is_none() {
                answer.activate();
            }
            let extra = match exact {
                Some(Exact::Exported(location) | Exact::Private { location, .. })
                    if ask == NameAsk::Definition =>
                {
                    answer.heading.certainty = Certainty::Exact;
                    return Ok(answer.exact(vec![location.site]));
                }
                Some(Exact::Private { uses, .. }) => {
                    answer.heading.certainty = Certainty::Exact;
                    return Ok(answer.exact(uses));
                }
                Some(Exact::Exported(location)) => {
                    answer.activate();
                    Some(location)
                }
                None => None,
            };
            Scan {
                tree,
                origin: &query.path,
                changed: self.versions.changed,
                language,
                needle: &self.needle,
                ask,
                extra,
            }
            .run(&self.search, &mut answer)?;
            if answer.sent || stopped(&self.search) {
                return Ok(answer.finish());
            }
            if side == query.side {
                fallback = answer.buffer;
            }
        }
        let mut answer = Answer::new(ask, query.side, Certainty::ByName, stop, emit);
        answer.buffer = fallback;
        Ok(answer.finish())
    }
}

#[derive(Default)]
struct Buffered {
    sites: Vec<NameSite>,
    accepted: usize,
    overflow: bool,
}

struct Answer<'a> {
    heading: NameHeading,
    stop: &'a AtomicBool,
    emit: &'a mut dyn FnMut(NameEvent),
    buffer: Buffered,
    sent: bool,
}

impl<'a> Answer<'a> {
    fn new(
        ask: NameAsk,
        side: Side,
        certainty: Certainty,
        stop: &'a AtomicBool,
        emit: &'a mut dyn FnMut(NameEvent),
    ) -> Self {
        Self {
            heading: NameHeading {
                ask,
                side,
                certainty,
            },
            stop,
            emit,
            buffer: Buffered::default(),
            sent: false,
        }
    }

    fn activate(&mut self) {
        if !self.sent && !self.stop.load(Relaxed) {
            (self.emit)(NameEvent::Heading(self.heading));
            self.sent = true;
        }
    }

    fn append<S>(
        &mut self,
        sites: impl IntoIterator<Item = S>,
        proof: bool,
        materialize: impl FnMut(S) -> NameSite,
    ) -> bool {
        if self.stop.load(Relaxed) {
            return false;
        }
        if proof {
            self.activate();
        }
        let remaining = MAX_NAME_SITES - self.buffer.accepted;
        let mut sites = sites.into_iter();
        let before = self.buffer.sites.len();
        self.buffer
            .sites
            .extend(sites.by_ref().take(remaining).map(materialize));
        self.buffer.accepted += self.buffer.sites.len() - before;
        self.buffer.overflow |= !self.buffer.overflow && sites.next().is_some();
        if self.sent
            && (self.buffer.sites.len() >= BATCH_SIZE
                || self.buffer.accepted == MAX_NAME_SITES
                || self.buffer.accepted == self.buffer.sites.len())
        {
            self.flush();
        }
        !self.stop.load(Relaxed) && !(self.sent && self.buffer.overflow)
    }

    fn flush(&mut self) {
        if !self.buffer.sites.is_empty() && !self.stop.load(Relaxed) {
            (self.emit)(NameEvent::Sites(std::mem::take(&mut self.buffer.sites)));
        }
    }

    fn exact(mut self, sites: Vec<NameSite>) -> NameEnd {
        self.append(sites, true, std::convert::identity);
        self.finish()
    }

    fn finish(mut self) -> NameEnd {
        self.activate();
        self.flush();
        if self.stop.load(Relaxed) {
            NameEnd::Stopped
        } else if self.buffer.overflow {
            NameEnd::Capped
        } else {
            NameEnd::Complete
        }
    }
}

#[cfg(test)]
mod tests;
