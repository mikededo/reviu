use std::mem::size_of;
use std::sync::Arc;

use lru::LruCache;
use reviu_core::domain::names::Language;
use reviu_core::ports::ContentId;

use crate::syntax::Matches;

const CACHE_BYTES: usize = 8 * 1024 * 1024;
const ENTRY_OVERHEAD: usize = 6 * size_of::<usize>();

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Key(pub ContentId, pub Language, pub Arc<str>);

#[derive(Clone)]
pub(crate) enum Entry {
    Empty { maybe_exports: bool },
    NoDefinitions,
    Parsed(Arc<Matches>),
}

impl Entry {
    pub fn matches(self) -> Option<Arc<Matches>> {
        match self {
            Self::Parsed(matches) => Some(matches),
            _ => None,
        }
    }
}

pub(crate) struct Weighted(Entry, usize);

impl Weighted {
    pub fn new(key: &Key, entry: Entry) -> Option<Self> {
        let weight = ENTRY_OVERHEAD
            + size_of::<Key>()
            + size_of::<Self>()
            + key.2.len()
            + match &entry {
                Entry::Parsed(matches) => matches.bytes,
                _ => 0,
            };
        (weight <= CACHE_BYTES).then_some(Self(entry, weight))
    }
}

pub(crate) struct Cache {
    entries: LruCache<Key, Weighted>,
    used: usize,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            entries: LruCache::unbounded(),
            used: 0,
        }
    }
}

impl Cache {
    pub fn get(&mut self, key: &Key) -> Option<Entry> {
        self.entries
            .get(key)
            .map(|Weighted(entry, _)| entry.clone())
    }

    pub fn insert(&mut self, key: Key, weighted: Weighted) {
        if let Some(Weighted(existing, used)) = self.entries.peek(&key) {
            let downgrade = match existing {
                Entry::Parsed(_) => !matches!(weighted.0, Entry::Parsed(_)),
                Entry::Empty { .. } => matches!(weighted.0, Entry::NoDefinitions),
                Entry::NoDefinitions => false,
            };
            if downgrade {
                return;
            }
            self.used -= used;
        }
        self.used += weighted.1;
        self.entries.put(key, weighted);
        while self.used > CACHE_BYTES {
            let Some((_, Weighted(_, used))) = self.entries.pop_lru() else {
                break;
            };
            self.used -= used;
        }
    }
}
