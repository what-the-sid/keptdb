//! Versioned content: documents kept as content-addressed passages.
//!
//! An item is a named document. Each time it is stored with different text it
//! gets a new version. A version is a manifest: an ordered list of passage
//! hashes. Passage text is stored once per hash, so a version that changes one
//! paragraph stores one new passage, and passages shared between items are
//! stored once.
//!
//! Nothing is ever rewritten. A rollback adds a new version with an old
//! manifest; a snapshot is a name for a write number, which can be used to
//! read both items and facts as they were.
//!
//! Passages are split at blank lines for now. The separator between passages
//! is kept in the manifest, so a version reads back byte for byte.

use crate::{now_ms, Error, Result, Store, Trust};
use rusqlite::{params, Connection, OptionalExtension, Transaction};

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS items (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    current_version INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS passages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    hash TEXT NOT NULL UNIQUE,
    text TEXT NOT NULL
);
CREATE VIRTUAL TABLE IF NOT EXISTS passages_fts USING fts5(text, content='passages', content_rowid='id');
CREATE TABLE IF NOT EXISTS versions (
    id INTEGER PRIMARY KEY,
    item_id INTEGER NOT NULL REFERENCES items (id),
    number INTEGER NOT NULL,
    recorded_at INTEGER NOT NULL,
    wall_ms INTEGER NOT NULL,
    trust TEXT NOT NULL,
    source TEXT NOT NULL,
    note TEXT NOT NULL,
    UNIQUE (item_id, number)
);
CREATE TABLE IF NOT EXISTS manifest (
    version_id INTEGER NOT NULL REFERENCES versions (id),
    position INTEGER NOT NULL,
    hash TEXT NOT NULL REFERENCES passages (hash),
    separator TEXT NOT NULL,
    PRIMARY KEY (version_id, position)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS manifest_hash ON manifest (hash);
CREATE TABLE IF NOT EXISTS snapshots (
    name TEXT PRIMARY KEY,
    seq INTEGER NOT NULL,
    wall_ms INTEGER NOT NULL
);
";

/// A passage of a current document that matched a search.
#[derive(Debug, Clone, PartialEq)]
pub struct PassageHit {
    pub passage_id: i64,
    pub item: String,
    /// Position of the passage within the item's current version.
    pub position: i64,
    pub text: String,
    /// Higher is better. Comparable only within one result list.
    pub score: f64,
}

/// How query words must match in a keyword search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    /// Every word must appear in the passage.
    All,
    /// Any word may appear; passages with more of them rank higher.
    Any,
}

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "did", "do", "does", "for", "from", "has", "have", "how", "in",
    "is", "it", "its", "of", "on", "or", "that", "the", "their", "there", "to", "was", "were", "what", "when", "where",
    "which", "who", "why", "will", "with",
];

/// The words of a query that carry meaning: lowercased, without punctuation
/// or common English function words.
pub fn query_terms(query: &str) -> Vec<String> {
    let words: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    let kept: Vec<String> = words.iter().filter(|w| !STOPWORDS.contains(&w.as_str())).cloned().collect();
    if kept.is_empty() { words } else { kept }
}

fn trigram_enabled(conn: &Connection) -> Result<bool> {
    Ok(conn
        .query_row("SELECT 1 FROM sqlite_master WHERE name = 'passages_trigram'", [], |_| Ok(()))
        .optional()?
        .is_some())
}

fn index_passage(conn: &Connection, id: i64, text: &str) -> Result<()> {
    conn.execute("INSERT INTO passages_fts (rowid, text) VALUES (?1, ?2)", params![id, text])?;
    if trigram_enabled(conn)? {
        conn.execute("INSERT INTO passages_trigram (rowid, text) VALUES (?1, ?2)", params![id, text])?;
    }
    Ok(())
}

fn unindex_passage(conn: &Connection, id: i64, text: &str) -> Result<()> {
    conn.execute("INSERT INTO passages_fts (passages_fts, rowid, text) VALUES ('delete', ?1, ?2)", params![id, text])?;
    if trigram_enabled(conn)? {
        conn.execute(
            "INSERT INTO passages_trigram (passages_trigram, rowid, text) VALUES ('delete', ?1, ?2)",
            params![id, text],
        )?;
    }
    Ok(())
}

/// Passages of current versions only, joined to their item and position.
const CURRENT: &str = "JOIN manifest m ON m.hash = p.hash
     JOIN versions v ON v.id = m.version_id
     JOIN items i ON i.id = v.item_id AND i.current_version = v.number";

/// One stored version of an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub item: String,
    pub number: i64,
    /// Write number at which this version was recorded.
    pub recorded_at: i64,
    pub trust: Trust,
    pub source: String,
    pub note: String,
    pub passages: usize,
}

/// A stored version whose text has not been read for facts yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingVersion {
    pub item: String,
    pub number: i64,
    /// Write number at which this version was recorded.
    pub recorded_at: i64,
    /// Wall-clock time of the write, in milliseconds since 1970.
    pub wall_ms: i64,
    pub trust: Trust,
    pub source: String,
    /// Passages of this version that the previous version did not have.
    pub new_passages: Vec<String>,
}

/// The result of storing an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub version: Version,
    /// False when the text equalled the current version and nothing was added.
    pub changed: bool,
    /// Passages whose text was not already in the store.
    pub new_passages: usize,
}

/// One step of a passage-level diff between two versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Same(String),
    Removed(String),
    Added(String),
}

/// Options for storing an item.
#[derive(Debug, Clone)]
pub struct StoreOptions<'a> {
    pub trust: Trust,
    pub source: &'a str,
    pub note: &'a str,
}

impl Default for StoreOptions<'_> {
    fn default() -> Self {
        StoreOptions { trust: Trust::User, source: "", note: "" }
    }
}

/// The character that ends a page in stored text: a form feed, as in the
/// text of a PDF. See [`Store::page_of`].
pub const PAGE_BREAK: char = '\u{c}';

/// Split text into (passage, separator) pairs at runs of two or more newlines
/// and at page breaks. Concatenating every pair in order gives back the text
/// exactly.
pub fn split_passages(text: &str) -> Vec<(&str, &str)> {
    let bytes = text.as_bytes();
    let between = |b: u8| b == b'\n' || b == PAGE_BREAK as u8;
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < bytes.len() {
        if between(bytes[i]) {
            let mut j = i;
            while j < bytes.len() && between(bytes[j]) {
                j += 1;
            }
            if j - i >= 2 || bytes[i] == PAGE_BREAK as u8 {
                out.push((&text[start..i], &text[i..j]));
                start = j;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    if start < bytes.len() || out.is_empty() {
        out.push((&text[start..], ""));
    }
    out
}

fn hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

fn next_seq(tx: &Transaction<'_>, item: &str, detail: &str, opts: &StoreOptions<'_>) -> Result<i64> {
    tx.execute(
        "INSERT INTO ops (kind, subject, attribute, value, valid_at, trust, source, wall_ms)
         VALUES ('content', ?1, '', ?2, 0, ?3, ?4, ?5)",
        params![item, detail, opts.trust.as_str(), opts.source, now_ms()],
    )?;
    Ok(tx.last_insert_rowid())
}

/// Add a version with the given manifest and make it current.
fn add_version(
    tx: &Transaction<'_>,
    item_id: i64,
    item: &str,
    rows: &[(String, String)],
    opts: &StoreOptions<'_>,
) -> Result<i64> {
    let number: i64 = tx.query_row(
        "SELECT COALESCE(MAX(number), 0) + 1 FROM versions WHERE item_id = ?1",
        params![item_id],
        |r| r.get(0),
    )?;
    let seq = next_seq(tx, item, &format!("version {number}"), opts)?;
    tx.execute(
        "INSERT INTO versions (item_id, number, recorded_at, wall_ms, trust, source, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![item_id, number, seq, now_ms(), opts.trust.as_str(), opts.source, opts.note],
    )?;
    let version_id = tx.last_insert_rowid();
    let mut insert = tx.prepare("INSERT INTO manifest (version_id, position, hash, separator) VALUES (?1, ?2, ?3, ?4)")?;
    for (position, (hash, separator)) in rows.iter().enumerate() {
        insert.execute(params![version_id, position as i64, hash, separator])?;
    }
    tx.execute("UPDATE items SET current_version = ?1 WHERE id = ?2", params![number, item_id])?;
    Ok(number)
}

fn manifest_of(conn: &rusqlite::Connection, item_id: i64, number: i64) -> Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT m.hash, m.separator FROM manifest m JOIN versions v ON v.id = m.version_id
         WHERE v.item_id = ?1 AND v.number = ?2 ORDER BY m.position",
    )?;
    let rows = stmt.query_map(params![item_id, number], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl Store {
    fn item(&self, name: &str) -> Result<Option<(i64, i64)>> {
        Ok(self
            .conn
            .query_row("SELECT id, current_version FROM items WHERE name = ?1", params![name], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }

    fn known_item(&self, name: &str) -> Result<(i64, i64)> {
        self.item(name)?.ok_or_else(|| Error::Invalid(format!("no item named '{name}'")))
    }

    /// Store an item from the user. See [`Store::store_item_with`].
    pub fn store_item(&mut self, name: &str, text: &str) -> Result<Stored> {
        self.store_item_with(name, text, StoreOptions::default())
    }

    /// Store an item. If the text differs from the current version a new
    /// version is added; otherwise nothing changes.
    pub fn store_item_with(&mut self, name: &str, text: &str, opts: StoreOptions<'_>) -> Result<Stored> {
        if name.trim().is_empty() {
            return Err(Error::Invalid("item name must not be empty".into()));
        }
        let rows: Vec<(String, String)> =
            split_passages(text).iter().map(|(p, sep)| (hash(p), sep.to_string())).collect();
        let tx = self.conn.transaction()?;
        tx.execute("INSERT OR IGNORE INTO items (name) VALUES (?1)", params![name])?;
        let (item_id, current): (i64, i64) =
            tx.query_row("SELECT id, current_version FROM items WHERE name = ?1", params![name], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let changed = current == 0 || manifest_of(&tx, item_id, current)? != rows;
        let mut new_passages = 0;
        let number = if changed {
            for ((passage, _), (hash, _)) in split_passages(text).iter().zip(&rows) {
                if tx.execute("INSERT OR IGNORE INTO passages (hash, text) VALUES (?1, ?2)", params![hash, passage])? == 1 {
                    new_passages += 1;
                    index_passage(&tx, tx.last_insert_rowid(), passage)?;
                }
            }
            add_version(&tx, item_id, name, &rows, &opts)?
        } else {
            current
        };
        tx.commit()?;
        Ok(Stored { version: self.version(name, number)?, changed, new_passages })
    }

    /// The current text of an item, or `None` if there is no such item.
    pub fn read_item(&self, name: &str) -> Result<Option<String>> {
        match self.item(name)? {
            Some((_, current)) => self.read_version(name, current).map(Some),
            None => Ok(None),
        }
    }

    /// The text of one version of an item.
    pub fn read_version(&self, name: &str, number: i64) -> Result<String> {
        let (item_id, _) = self.known_item(name)?;
        let mut stmt = self.conn.prepare(
            "SELECT p.text, m.separator FROM manifest m
             JOIN versions v ON v.id = m.version_id JOIN passages p ON p.hash = m.hash
             WHERE v.item_id = ?1 AND v.number = ?2 ORDER BY m.position",
        )?;
        let parts: Vec<(String, String)> =
            stmt.query_map(params![item_id, number], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        if parts.is_empty() {
            return Err(Error::Invalid(format!("item '{name}' has no version {number}")));
        }
        Ok(parts.into_iter().flat_map(|(text, sep)| [text, sep]).collect())
    }

    /// The text of an item as it was after write number `seq`, or `None` if
    /// it did not exist yet.
    pub fn read_item_at(&self, name: &str, seq: i64) -> Result<Option<String>> {
        let Some((item_id, _)) = self.item(name)? else { return Ok(None) };
        let number: Option<i64> = self.conn.query_row(
            "SELECT MAX(number) FROM versions WHERE item_id = ?1 AND recorded_at <= ?2",
            params![item_id, seq],
            |r| r.get(0),
        )?;
        number.map(|n| self.read_version(name, n)).transpose()
    }

    pub fn version(&self, name: &str, number: i64) -> Result<Version> {
        self.item_history(name)?
            .into_iter()
            .find(|v| v.number == number)
            .ok_or_else(|| Error::Invalid(format!("item '{name}' has no version {number}")))
    }

    /// Every version of an item, oldest first.
    pub fn item_history(&self, name: &str) -> Result<Vec<Version>> {
        let (item_id, _) = self.known_item(name)?;
        let mut stmt = self.conn.prepare(
            "SELECT v.number, v.recorded_at, v.trust, v.source, v.note,
                    (SELECT COUNT(*) FROM manifest m WHERE m.version_id = v.id)
             FROM versions v WHERE v.item_id = ?1 ORDER BY v.number",
        )?;
        let rows = stmt.query_map(params![item_id], |r| {
            let trust: String = r.get(2)?;
            Ok(Version {
                item: name.to_string(),
                number: r.get(0)?,
                recorded_at: r.get(1)?,
                trust: Trust::parse(&trust).unwrap_or(Trust::Agent),
                source: r.get(3)?,
                note: r.get(4)?,
                passages: r.get::<_, i64>(5)? as usize,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What changed between two versions of an item, passage by passage.
    pub fn diff(&self, name: &str, from: i64, to: i64) -> Result<Vec<Change>> {
        let (item_id, _) = self.known_item(name)?;
        let (a, b) = (manifest_of(&self.conn, item_id, from)?, manifest_of(&self.conn, item_id, to)?);
        if a.is_empty() || b.is_empty() {
            return Err(Error::Invalid(format!("item '{name}' has no version {from} or {to}")));
        }
        let text = |h: &str| -> Result<String> {
            Ok(self.conn.query_row("SELECT text FROM passages WHERE hash = ?1", params![h], |r| r.get(0))?)
        };
        // Longest common subsequence over passage hashes.
        let (n, m) = (a.len(), b.len());
        let mut lcs = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i][j] = if a[i].0 == b[j].0 { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
            }
        }
        let (mut i, mut j, mut out) = (0, 0, Vec::new());
        while i < n || j < m {
            if i < n && j < m && a[i].0 == b[j].0 {
                out.push(Change::Same(text(&a[i].0)?));
                i += 1;
                j += 1;
            } else if j < m && (i == n || lcs[i][j + 1] > lcs[i + 1][j]) {
                out.push(Change::Added(text(&b[j].0)?));
                j += 1;
            } else {
                out.push(Change::Removed(text(&a[i].0)?));
                i += 1;
            }
        }
        Ok(out)
    }

    /// Make an earlier version current again by adding a new version with the
    /// same content. History is kept; nothing is deleted.
    pub fn rollback_item(&mut self, name: &str, to: i64) -> Result<Version> {
        let (item_id, current) = self.known_item(name)?;
        let rows = manifest_of(&self.conn, item_id, to)?;
        if rows.is_empty() {
            return Err(Error::Invalid(format!("item '{name}' has no version {to}")));
        }
        if to == current {
            return self.version(name, current);
        }
        let note = format!("rollback to version {to}");
        let tx = self.conn.transaction()?;
        let number = add_version(&tx, item_id, name, &rows, &StoreOptions { note: &note, ..Default::default() })?;
        tx.commit()?;
        self.version(name, number)
    }

    /// Name the current state. Returns the write number the name stands for,
    /// which can be passed to [`Store::read_item_at`] and [`Store::believed_at`].
    pub fn snapshot(&mut self, name: &str) -> Result<i64> {
        let seq = self.last_seq()?;
        let inserted = self.conn.execute(
            "INSERT OR IGNORE INTO snapshots (name, seq, wall_ms) VALUES (?1, ?2, ?3)",
            params![name, seq, now_ms()],
        )?;
        if inserted == 0 {
            return Err(Error::Invalid(format!("a snapshot named '{name}' already exists")));
        }
        Ok(seq)
    }

    /// The write number a snapshot stands for.
    pub fn snapshot_seq(&self, name: &str) -> Result<i64> {
        self.conn
            .query_row("SELECT seq FROM snapshots WHERE name = ?1", params![name], |r| r.get(0))
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no snapshot named '{name}'")))
    }

    /// All snapshots, oldest first.
    pub fn snapshots(&self) -> Result<Vec<(String, i64)>> {
        let mut stmt = self.conn.prepare("SELECT name, seq FROM snapshots ORDER BY seq, name")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Names of all items.
    pub fn items(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT name FROM items ORDER BY name")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Number of distinct passages stored.
    pub fn passage_count(&self) -> Result<usize> {
        Ok(self.conn.query_row("SELECT COUNT(*) FROM passages", [], |r| r.get::<_, i64>(0))? as usize)
    }

    /// Check stored content: every passage matches its hash, every manifest
    /// entry points at a stored passage, and every item's current version exists.
    pub fn verify_content(&self) -> Result<bool> {
        let mut stmt = self.conn.prepare("SELECT hash, text FROM passages")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (h, text): (String, String) = (r.get(0)?, r.get(1)?);
            if hash(&text) != h {
                return Ok(false);
            }
        }
        let dangling: i64 = self.conn.query_row(
            "SELECT (SELECT COUNT(*) FROM manifest m WHERE NOT EXISTS (SELECT 1 FROM passages p WHERE p.hash = m.hash))
                  + (SELECT COUNT(*) FROM items i WHERE NOT EXISTS
                        (SELECT 1 FROM versions v WHERE v.item_id = i.id AND v.number = i.current_version))
                  + (SELECT COUNT(*) FROM versions v WHERE NOT EXISTS (SELECT 1 FROM manifest m WHERE m.version_id = v.id))",
            [],
            |r| r.get(0),
        )?;
        Ok(dangling == 0)
    }
}

// ---- search over passages ---------------------------------------------------

impl Store {
    /// Keyword search over the current version of every item, best first.
    pub fn search_passages(&self, query: &str, how: Match, limit: usize) -> Result<Vec<PassageHit>> {
        let terms = query_terms(query);
        if terms.is_empty() {
            return Ok(vec![]);
        }
        let joiner = if how == Match::All { " " } else { " OR " };
        let fts = terms.iter().map(|t| format!("\"{t}\"")).collect::<Vec<_>>().join(joiner);
        let mut stmt = self.conn.prepare(&format!(
            "SELECT p.id, i.name, m.position, p.text, -bm25(passages_fts)
             FROM passages_fts JOIN passages p ON p.id = passages_fts.rowid {CURRENT}
             WHERE passages_fts MATCH ?1 ORDER BY bm25(passages_fts), i.name, m.position LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![fts, limit as i64], hit)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Exact text search (case-insensitive substring) over current items.
    /// Uses the trigram index when it is enabled and the text has at least
    /// three characters; otherwise reads every current passage.
    pub fn grep(&self, text: &str, limit: usize) -> Result<Vec<PassageHit>> {
        if text.is_empty() {
            return Ok(vec![]);
        }
        let indexed = trigram_enabled(&self.conn)? && text.chars().count() >= 3;
        let sql = if indexed {
            format!(
                "SELECT p.id, i.name, m.position, p.text, 1.0
                 FROM passages_trigram t JOIN passages p ON p.id = t.rowid {CURRENT}
                 WHERE passages_trigram MATCH ?1 ORDER BY i.name, m.position LIMIT ?2"
            )
        } else {
            format!(
                "SELECT p.id, i.name, m.position, p.text, 1.0 FROM passages p {CURRENT}
                 WHERE instr(lower(p.text), lower(?1)) > 0 ORDER BY i.name, m.position LIMIT ?2"
            )
        };
        let arg = if indexed { format!("\"{}\"", text.replace('"', "\"\"")) } else { text.to_string() };
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![arg, limit as i64], hit)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Build a trigram index so `grep` stays fast on large stores. It costs
    /// roughly as much space again as the text it covers.
    pub fn enable_trigram_index(&mut self) -> Result<()> {
        if trigram_enabled(&self.conn)? {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "CREATE VIRTUAL TABLE passages_trigram USING fts5(text, content='passages', content_rowid='id', tokenize='trigram');
             INSERT INTO passages_trigram (rowid, text) SELECT id, text FROM passages;",
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Versions recorded after write number `seq`, oldest first, each with the
    /// passages it added. A worker that derives something from stored text
    /// remembers the last write number it handled and asks for what follows.
    pub fn versions_after(&self, seq: i64, limit: usize) -> Result<Vec<PendingVersion>> {
        let mut stmt = self.conn.prepare(
            "SELECT v.id, i.name, v.number, v.recorded_at, v.wall_ms, v.trust, v.source, v.item_id
             FROM versions v JOIN items i ON i.id = v.item_id
             WHERE v.recorded_at > ?1 ORDER BY v.recorded_at LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(rusqlite::params![seq, limit as i64], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?, r.get::<_, i64>(7)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut added = self.conn.prepare(
            "SELECT p.text FROM manifest m JOIN passages p ON p.hash = m.hash
             WHERE m.version_id = ?1 AND m.hash NOT IN (
                 SELECT m2.hash FROM manifest m2 JOIN versions v2 ON v2.id = m2.version_id
                 WHERE v2.item_id = ?2 AND v2.number = ?3 - 1)
             ORDER BY m.position",
        )?;
        let mut out = Vec::new();
        for (id, item, number, recorded_at, wall_ms, trust, source, item_id) in rows {
            let new_passages = added
                .query_map(rusqlite::params![id, item_id, number], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            out.push(PendingVersion { item, number, recorded_at, wall_ms, trust: Trust::parse(&trust)?, source, new_passages });
        }
        Ok(out)
    }

    /// How many passages have an id above `after`.
    pub fn passages_after_count(&self, after: i64) -> Result<usize> {
        Ok(self.conn.query_row("SELECT count(*) FROM passages WHERE id > ?1", [after], |r| r.get::<_, i64>(0))? as usize)
    }

    /// Passages with an id above `after`, in id order. Passage ids only grow,
    /// so a derived index can catch up by remembering the last id it has.
    pub fn passages_after(&self, after: i64, limit: usize) -> Result<Vec<(i64, String)>> {
        let mut stmt = self.conn.prepare("SELECT id, text FROM passages WHERE id > ?1 ORDER BY id LIMIT ?2")?;
        let rows = stmt.query_map(params![after, limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The page a passage is on, counting from 1, in an item whose text holds
    /// page breaks, such as the text of a PDF. `None` for any other item.
    pub fn page_of(&self, item: &str, position: i64) -> Result<Option<i64>> {
        let breaks = "LENGTH(m.separator) - LENGTH(REPLACE(m.separator, char(12), ''))";
        let (before, all): (i64, i64) = self.conn.query_row(
            &format!(
                "SELECT COALESCE(SUM(CASE WHEN m.position < ?2 THEN {breaks} ELSE 0 END), 0), COALESCE(SUM({breaks}), 0)
                 FROM manifest m JOIN versions v ON v.id = m.version_id
                 JOIN items i ON i.id = v.item_id AND i.current_version = v.number WHERE i.name = ?1"
            ),
            params![item, position],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((all > 0).then_some(before + 1))
    }

    /// Where a passage appears in current items. Empty if it is no longer
    /// part of any current version, or has been forgotten.
    pub fn locate_passage(&self, passage_id: i64) -> Result<Vec<PassageHit>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT p.id, i.name, m.position, p.text, 0.0 FROM passages p {CURRENT}
             WHERE p.id = ?1 ORDER BY i.name, m.position"
        ))?;
        let rows = stmt.query_map(params![passage_id], hit)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Remove an item for good: every version, and every passage that no other
    /// item uses. Returns the number of passages removed, or `None` if there
    /// was no such item. Unlike everything else in the store, this cannot be
    /// undone or replayed.
    pub fn forget_item(&mut self, name: &str) -> Result<Option<usize>> {
        let Some((item_id, _)) = self.item(name)? else { return Ok(None) };
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO ops (kind, subject, attribute, value, valid_at, trust, source, wall_ms)
             VALUES ('forget', '', '', 'item', 0, 'user', '', ?1)",
            params![now_ms()],
        )?;
        tx.execute("DELETE FROM manifest WHERE version_id IN (SELECT id FROM versions WHERE item_id = ?1)", params![item_id])?;
        tx.execute("DELETE FROM versions WHERE item_id = ?1", params![item_id])?;
        tx.execute("DELETE FROM items WHERE id = ?1", params![item_id])?;
        tx.execute("DELETE FROM file_links WHERE item = ?1", params![name])?;
        tx.execute("UPDATE ops SET subject = '', value = '' WHERE kind = 'content' AND subject = ?1", params![name])?;
        let orphans: Vec<(i64, String)> = {
            let mut stmt = tx.prepare(
                "SELECT id, text FROM passages p WHERE NOT EXISTS (SELECT 1 FROM manifest m WHERE m.hash = p.hash)",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (id, text) in &orphans {
            unindex_passage(&tx, *id, text)?;
            tx.execute("DELETE FROM passages WHERE id = ?1", params![id])?;
        }
        tx.commit()?;
        Ok(Some(orphans.len()))
    }
}

fn hit(r: &rusqlite::Row<'_>) -> rusqlite::Result<PassageHit> {
    Ok(PassageHit { passage_id: r.get(0)?, item: r.get(1)?, position: r.get(2)?, text: r.get(3)?, score: r.get(4)? })
}
