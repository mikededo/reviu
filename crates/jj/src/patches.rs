//! Rendered Git patch sections kept on disk by what they render: their paths
//! and file versions. A later range that shares a file pair, or the same range
//! after a restart, skips its line diff. Each keeps its fingerprint, which
//! takes as long to compute as the rest of the parse.

use std::fs;
use std::io::{ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use jj_lib::content_hash::blake2b_hash;
use jj_lib::copies::CopiesTreeDiffEntry;

// Bump when the rendering options or jj change what a section holds, or the
// file stops being a fingerprint line followed by the section.
const FORMAT: &str = "jj-0.47.1 git context=3 markers=diff fingerprinted";
// Smaller sections render about as fast as they read back.
const MIN_SECTION_BYTES: usize = 32 * 1024;
const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
const KEPT_AFTER_TRIM_BYTES: u64 = MAX_TOTAL_BYTES / 4 * 3;
const SECTION_START: &str = "diff --git ";
const FINGERPRINT_LINE_BYTES: usize = 17;
// Two reads can store the same section at once; each writes its own file.
static NEXT_PARTIAL: AtomicU64 = AtomicU64::new(0);

pub(crate) struct PatchCache {
    dir: PathBuf,
    written_since_trim: AtomicU64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SectionKey(String);

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CachedSection {
    pub(crate) text: String,
    /// `fnv1a_64` of `text`.
    pub(crate) fingerprint: u64,
}

impl SectionKey {
    /// Conflicted sides render with labels that the values do not hold.
    pub(crate) fn of(entry: &CopiesTreeDiffEntry) -> Option<Self> {
        let values = entry.values.as_ref().ok()?;
        let before = values.before.as_resolved()?;
        let after = values.after.as_resolved()?;
        let source =
            entry.path.source.as_ref().map(|(path, operation)| {
                format!("{operation:?} {}", path.as_internal_file_string())
            });
        let identity = format!(
            "{FORMAT}\n{source:?}\n{}\n{before:?}\n{after:?}",
            entry.path.target.as_internal_file_string()
        );
        let digest = blake2b_hash(&identity);
        Some(Self(
            digest.iter().map(|byte| format!("{byte:02x}")).collect(),
        ))
    }
}

impl PatchCache {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            // The first store of a process trims what earlier runs left.
            written_since_trim: AtomicU64::new(MAX_TOTAL_BYTES),
        }
    }

    /// A section that cannot be read is rendered again.
    pub(crate) fn get(&self, key: &SectionKey) -> Option<CachedSection> {
        let path = self.path(key);
        let mut file = fs::File::open(&path).ok()?;
        let mut line = [0u8; FINGERPRINT_LINE_BYTES];
        file.read_exact(&mut line).ok()?;
        let (hex, newline) = line.split_at(FINGERPRINT_LINE_BYTES - 1);
        if newline != b"\n" {
            return None;
        }
        let fingerprint = u64::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
        let length = file.metadata().ok()?.len() as usize;
        let mut text = String::with_capacity(length.saturating_sub(FINGERPRINT_LINE_BYTES));
        file.read_to_string(&mut text).ok()?;
        if !text.starts_with(SECTION_START) {
            return None;
        }
        let _ = fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(SystemTime::now()));
        Some(CachedSection { text, fingerprint })
    }

    /// Losing a section only costs its next render, so failures are dropped.
    pub(crate) fn put(&self, key: &SectionKey, section: &str, fingerprint: u64) {
        if section.len() < MIN_SECTION_BYTES || !section.starts_with(SECTION_START) {
            return;
        }
        if self.write(key, section, fingerprint).is_err() {
            return;
        }
        let written = self
            .written_since_trim
            .fetch_add(section.len() as u64, Ordering::Relaxed)
            + section.len() as u64;
        if written >= MAX_TOTAL_BYTES - KEPT_AFTER_TRIM_BYTES {
            self.written_since_trim.store(0, Ordering::Relaxed);
            let _ = trim(&self.dir, MAX_TOTAL_BYTES, KEPT_AFTER_TRIM_BYTES);
        }
    }

    fn write(&self, key: &SectionKey, section: &str, fingerprint: u64) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let target = self.path(key);
        let partial = self.dir.join(format!(
            ".{}.{}.{}.partial",
            key.0,
            std::process::id(),
            NEXT_PARTIAL.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = fs::File::create(&partial)?;
        writeln!(file, "{fingerprint:016x}")?;
        file.write_all(section.as_bytes())?;
        drop(file);
        fs::rename(&partial, &target).inspect_err(|_| {
            let _ = fs::remove_file(&partial);
        })
    }

    fn path(&self, key: &SectionKey) -> PathBuf {
        self.dir.join(&key.0)
    }
}

/// Past `limit` bytes, drops the least recently used sections down to `keep`.
fn trim(dir: &Path, limit: u64, keep: u64) -> std::io::Result<()> {
    let mut sections = Vec::new();
    let mut total = 0u64;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let metadata = match entry.metadata() {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(_) => continue,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        total += metadata.len();
        let used = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        sections.push((used, metadata.len(), entry.path()));
    }
    if total <= limit {
        return Ok(());
    }
    sections.sort_by_key(|(used, _, _)| *used);
    for (_, bytes, path) in sections {
        if total <= keep {
            break;
        }
        match fs::remove_file(&path) {
            Ok(()) => total -= bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => total -= bytes,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Splits `show_git_diff` output into one section per entry, in order. Every
/// entry writes a header, and content lines start with a sign or a space.
pub(crate) fn split_sections(patch: &str) -> Vec<&str> {
    let mut starts: Vec<usize> = Vec::new();
    let mut offset = 0;
    for line in patch.split_inclusive('\n') {
        if line.starts_with(SECTION_START) {
            starts.push(offset);
        }
        offset += line.len();
    }
    starts
        .iter()
        .enumerate()
        .map(|(index, &start)| {
            let end = starts.get(index + 1).copied().unwrap_or(patch.len());
            &patch[start..end]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_split_at_headers_only() {
        let patch = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-diff --git x\n+ diff --git y\ndiff --git a/b b/b\nnew file mode 100644\n";
        assert_eq!(
            split_sections(patch),
            vec![
                "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-diff --git x\n+ diff --git y\n",
                "diff --git a/b b/b\nnew file mode 100644\n",
            ]
        );
        assert!(split_sections("").is_empty());
    }

    #[test]
    fn large_sections_read_back_and_small_ones_are_not_kept() {
        let temp = tempfile::tempdir().expect("temp dir");
        let cache = PatchCache::new(temp.path().join("patches"));
        let key = SectionKey("a".repeat(128));
        let section = format!("{SECTION_START}a/x b/x\n{}", "+line\n".repeat(10_000));
        cache.put(&key, &section, u64::MAX - 1);
        assert_eq!(
            cache.get(&key),
            Some(CachedSection {
                text: section,
                fingerprint: u64::MAX - 1
            })
        );

        let small = SectionKey("b".repeat(128));
        cache.put(&small, "diff --git a/y b/y\n", 1);
        assert_eq!(cache.get(&small), None);
    }

    #[test]
    fn trimming_drops_the_least_recently_used_sections_first() {
        let temp = tempfile::tempdir().expect("temp dir");
        let at = |seconds| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        for (name, used) in [("old", 1), ("mid", 2), ("new", 3)] {
            let path = temp.path().join(name);
            fs::write(&path, [b'x'; 10]).expect("write");
            fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|file| file.set_modified(at(used)))
                .expect("set time");
        }
        trim(temp.path(), 30, 20).expect("trim under the limit");
        assert!(temp.path().join("old").exists());

        trim(temp.path(), 25, 20).expect("trim");
        assert!(!temp.path().join("old").exists());
        assert!(temp.path().join("mid").exists());
        assert!(temp.path().join("new").exists());
    }
}
