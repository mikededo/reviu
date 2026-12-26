use std::ops::Range;
use std::sync::Arc;

use crate::domain::review::Side;
use crate::domain::workspace::RepoPath;

/// Past this many sites an answer stops and says so.
pub const MAX_NAME_SITES: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    TypeScript,
    Tsx,
    JavaScript,
    Svelte,
    Rust,
    Swift,
    Luau,
}

impl Language {
    pub fn of(path: &str) -> Option<Self> {
        let (_, extension) = path.rsplit_once('.')?;
        match extension {
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            "js" | "jsx" | "mjs" | "cjs" => Some(Self::JavaScript),
            "svelte" => Some(Self::Svelte),
            "rs" => Some(Self::Rust),
            "swift" => Some(Self::Swift),
            "luau" | "lua" => Some(Self::Luau),
            _ => None,
        }
    }

    /// Whether a name in one can mean something declared in the other.
    pub fn shares_names_with(self, other: Self) -> bool {
        let web = |language| {
            matches!(
                language,
                Self::TypeScript | Self::Tsx | Self::JavaScript | Self::Svelte
            )
        };
        self == other || (web(self) && web(other))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameAsk {
    Definition,
    Uses,
}

/// A name as the reader points at it: `line` counts from one and `column` is
/// the byte of the line where the name starts, both in the version of `side`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameQuery {
    pub name: String,
    pub ask: NameAsk,
    pub side: Side,
    pub path: RepoPath,
    pub line: u32,
    pub column: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Certainty {
    /// Read from the code: a local, an import or a declaration of the same file.
    Exact,
    /// The name is all they are known to share.
    ByName,
}

/// What an answer turned out to be, known before its first site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NameHeading {
    /// `Uses` for a definition asked from the definition itself.
    pub ask: NameAsk,
    /// The version searched: the old one only for a name gone from the new.
    pub side: Side,
    pub certainty: Certainty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameSite {
    pub path: RepoPath,
    pub line: u32,
    /// The line, or the part of a very long one around the name.
    pub text: Arc<str>,
    /// Where the name is in `text`, in bytes.
    pub name: Range<u32>,
    pub defines: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameEvent {
    Heading(NameHeading),
    /// More sites, always after the ones already sent.
    Sites(Vec<NameSite>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameEnd {
    Complete,
    /// There were more than `MAX_NAME_SITES`.
    Capped,
    Stopped,
}
