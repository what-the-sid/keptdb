//! Notes linked to the files they describe.
//!
//! A note about code is only safe while that code is unchanged. A link
//! records a file's path and a hash of its content at the time the note
//! was written or last confirmed. Reading the note later, the hash is taken
//! again: a file that changed or is gone marks the note as possibly out of
//! date. The note is still returned, with the reason, because a changed
//! file does not prove the note wrong.
//!
//! Paths are relative to a root folder (a project), given on every call:
//! the store does not remember where it was used. A path may not leave the
//! root.

use crate::{now_ms, Error, Result, Store};
use rusqlite::params;
use std::path::{Component, Path};

pub(crate) const SCHEMA: &str = "
-- Files a note describes, with the content hash when it was linked.
-- explicit = 1: named by the writer, holds for the whole note.
-- explicit = 0: found in the note's text, holds for the passages naming it.
CREATE TABLE IF NOT EXISTS file_links (
    item TEXT NOT NULL,
    path TEXT NOT NULL,
    hash TEXT NOT NULL,
    explicit INTEGER NOT NULL DEFAULT 0,
    linked_at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (item, path)
);
";

/// Most links kept for one note.
pub const MAX_LINKS: usize = 24;
/// Files larger than this are compared by size, not content.
const HASH_UP_TO: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLink {
    pub item: String,
    pub path: String,
    pub hash: String,
    pub explicit: bool,
}

/// Why a note may be out of date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    /// The file's content differs from when the note was linked to it.
    Changed,
    /// The file no longer exists at that path.
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stale {
    pub path: String,
    pub state: FileState,
}

impl Stale {
    /// "src/export.ts changed" or "src/export.ts no longer exists".
    pub fn describe(&self) -> String {
        match self.state {
            FileState::Changed => format!("{} changed", self.path),
            FileState::Missing => format!("{} no longer exists", self.path),
        }
    }
}

/// A path as it is stored: forward slashes, no leading "./". `None` if it
/// is absolute or steps out of the root.
pub(crate) fn clean(path: &str) -> Option<String> {
    let path = path.trim().replace('\\', "/");
    let path = path.trim_start_matches("./");
    let parts = Path::new(path).components().collect::<Vec<_>>();
    if path.is_empty() || parts.iter().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(path.to_string())
}

pub(crate) fn hash_bytes(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn hash_file(file: &Path) -> Option<String> {
    let meta = std::fs::metadata(file).ok().filter(|m| m.is_file())?;
    if meta.len() > HASH_UP_TO {
        return Some(format!("size:{}", meta.len()));
    }
    Some(blake3::hash(&std::fs::read(file).ok()?).to_hex().to_string())
}

/// File paths named in a text that exist under `root`, in order, each once.
/// A word counts as a path if it has a folder ("src/export.ts") or a file
/// extension ("Cargo.toml"); a trailing ":42" line number is dropped.
pub fn detect_paths(text: &str, root: &Path) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || "`'\"()[]{}<>,;*".contains(c)) {
        let word = word.trim_end_matches(['.', ':', '!', '?']);
        let word = match word.rsplit_once(':') {
            Some((head, line)) if !line.is_empty() && line.chars().all(|c| c.is_ascii_digit()) => head,
            _ => word,
        };
        let has_extension = word.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && (1..=6).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()));
        if word.len() < 3 || word.contains("://") || !(word.contains('/') || has_extension) {
            continue;
        }
        let Some(path) = clean(word) else { continue };
        if !found.contains(&path) && root.join(&path).is_file() {
            found.push(path);
            if found.len() == MAX_LINKS {
                break;
            }
        }
    }
    found
}

impl Store {
    /// Whether these can be linked: each a path inside `root` to a file that
    /// exists. Call it before storing a note, so a bad path stores nothing.
    pub fn check_files(&self, root: &Path, named: &[&str]) -> Result<()> {
        for path in named {
            let cleaned = clean(path).ok_or_else(|| Error::Invalid(format!("'{path}' is not a path inside the project folder")))?;
            if hash_file(&root.join(&cleaned)).is_none() {
                return Err(Error::Invalid(format!("no file '{cleaned}' in {}", root.display())));
            }
        }
        Ok(())
    }

    /// Link a note to files and record their content as it is now. `named`
    /// are files the writer gave; with none given, the ones named before are
    /// kept. Paths found in `text` are linked too. Every hash is taken again,
    /// so storing a note confirms it against the files as they are. Returns
    /// the linked paths.
    pub fn link_files(&mut self, item: &str, root: &Path, named: &[&str], text: &str) -> Result<Vec<String>> {
        let mut explicit: Vec<String> = Vec::new();
        for path in named {
            let cleaned = clean(path).ok_or_else(|| Error::Invalid(format!("'{path}' is not a path inside the project folder")))?;
            if !explicit.contains(&cleaned) {
                explicit.push(cleaned);
            }
        }
        if explicit.is_empty() {
            explicit = self.file_links(item)?.into_iter().filter(|l| l.explicit).map(|l| l.path).collect();
        }
        let mut rows: Vec<(String, String, bool)> = Vec::new();
        for path in &explicit {
            // A named file that is missing is an error when given now, and dropped when carried over.
            match hash_file(&root.join(path)) {
                Some(hash) => rows.push((path.clone(), hash, true)),
                None if named.is_empty() => {}
                None => return Err(Error::Invalid(format!("no file '{path}' in {}", root.display()))),
            }
        }
        for path in detect_paths(text, root) {
            if rows.len() < MAX_LINKS && !rows.iter().any(|(p, _, _)| *p == path) {
                if let Some(hash) = hash_file(&root.join(&path)) {
                    rows.push((path, hash, false));
                }
            }
        }
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM file_links WHERE item = ?1", params![item])?;
        for (path, hash, explicit) in &rows {
            tx.execute(
                "INSERT INTO file_links (item, path, hash, explicit, linked_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![item, path, hash, *explicit as i64, now_ms()],
            )?;
        }
        tx.commit()?;
        Ok(rows.into_iter().map(|(path, _, _)| path).collect())
    }

    /// The files a note is linked to.
    pub fn file_links(&self, item: &str) -> Result<Vec<FileLink>> {
        let mut stmt = self.conn.prepare("SELECT item, path, hash, explicit FROM file_links WHERE item = ?1 ORDER BY explicit DESC, path")?;
        let rows = stmt.query_map(params![item], |r| Ok(FileLink { item: r.get(0)?, path: r.get(1)?, hash: r.get(2)?, explicit: r.get::<_, i64>(3)? != 0 }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The linked files that changed or are gone. With `passage`, only the
    /// links that bear on that passage: files named by the writer, and files
    /// the passage itself names.
    pub fn stale_files(&self, item: &str, passage: Option<&str>, root: &Path) -> Result<Vec<Stale>> {
        let mut stale = Vec::new();
        for link in self.file_links(item)? {
            if !link.explicit && passage.is_some_and(|text| !text.contains(&link.path)) {
                continue;
            }
            match hash_file(&root.join(&link.path)) {
                Some(now) if now == link.hash => {}
                Some(_) => stale.push(Stale { path: link.path, state: FileState::Changed }),
                None => stale.push(Stale { path: link.path, state: FileState::Missing }),
            }
        }
        Ok(stale)
    }

    /// Every note with a linked file that changed or is gone.
    pub fn stale_items(&self, root: &Path) -> Result<Vec<(String, Vec<Stale>)>> {
        let items: Vec<String> = {
            let mut stmt = self.conn.prepare("SELECT DISTINCT item FROM file_links ORDER BY item")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        for item in items {
            let stale = self.stale_files(&item, None, root)?;
            if !stale.is_empty() {
                out.push((item, stale));
            }
        }
        Ok(out)
    }

    /// Say that a note still holds: record its linked files as they are now.
    /// Links to files that are gone are dropped. Returns how many remain.
    pub fn confirm_files(&mut self, item: &str, root: &Path) -> Result<usize> {
        let links = self.file_links(item)?;
        let tx = self.conn.transaction()?;
        let mut kept = 0;
        for link in &links {
            match hash_file(&root.join(&link.path)) {
                Some(hash) => {
                    tx.execute("UPDATE file_links SET hash = ?1, linked_at = ?2 WHERE item = ?3 AND path = ?4", params![hash, now_ms(), item, link.path])?;
                    kept += 1;
                }
                None => {
                    tx.execute("DELETE FROM file_links WHERE item = ?1 AND path = ?2", params![item, link.path])?;
                }
            }
        }
        tx.commit()?;
        Ok(kept)
    }
}
