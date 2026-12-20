//! KeptDB core: a keyed fact store that knows what is still true.
//!
//! Facts are keyed by (subject, attribute) and carry two timelines:
//!
//! * valid time: `valid_from` / `valid_to`, when the fact was true in the world;
//! * recorded time: `recorded_at`, the sequence number of the write that added it.
//!
//! Rules, all applied inside one transaction per write:
//!
//! 1. Single-value attribute: a newer value ends the older one.
//! 2. Valid time decides, not arrival order: a statement about the past takes
//!    its place in the timeline and does not override what is true now.
//! 3. Trust gates replacement: a lower-trust source cannot end a higher-trust
//!    fact. The new fact is held and the pair is recorded as a conflict.
//! 4. Many-value attribute: a new value is added; it ends only when retracted.
//! 5. Restating a value that already holds adds no new fact. The time of the
//!    restatement is kept, so a change that is learned later but happened
//!    earlier does not erase it.
//!
//! Every write is first appended to an operation log. The fact tables are
//! derived from that log and can be rebuilt from it with [`Store::rebuild`].
//! SQLite is the storage engine; no SQL is exposed.

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};

mod content;
mod links;
mod probes;
pub use probes::{infer_pattern, Checked, Probe, ProbeResult, ProbeState};
pub use links::{detect_paths, FileLink, FileState, Stale, MAX_LINKS};
mod time;
pub use time::{date_to_ms, ms_to_date, parse_time, show_time};
pub use content::{query_terms, split_passages, Change, PAGE_BREAK, Match, PassageHit, PendingVersion, StoreOptions, Stored, Version};
use std::fmt;
use std::path::Path;

#[derive(Debug)]
pub enum Error {
    Storage(rusqlite::Error),
    UnknownAttribute(String),
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Storage(e) => write!(f, "storage error: {e}"),
            Error::UnknownAttribute(a) => write!(f, "attribute '{a}' is not in the catalogue"),
            Error::Invalid(m) => write!(f, "invalid input: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Storage(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cardinality {
    One,
    Many,
}

/// Where a fact came from. A source can only replace facts of equal or lower trust.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    User,
    Document,
    Tool,
    Web,
    Agent,
}

impl Trust {
    pub fn rank(self) -> u8 {
        match self {
            Trust::User => 4,
            Trust::Document => 3,
            Trust::Tool => 2,
            Trust::Web | Trust::Agent => 1,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Trust::User => "user",
            Trust::Document => "document",
            Trust::Tool => "tool",
            Trust::Web => "web",
            Trust::Agent => "agent",
        }
    }

    pub fn parse(s: &str) -> Result<Trust> {
        Ok(match s {
            "user" => Trust::User,
            "document" => Trust::Document,
            "tool" => Trust::Tool,
            "web" => Trust::Web,
            "agent" => Trust::Agent,
            other => return Err(Error::Invalid(format!("unknown trust level '{other}'"))),
        })
    }
}

/// How hard a committed write is pushed to disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    /// A committed write survives power loss. One full flush per write.
    Full,
    /// A crash of the process loses nothing; power loss may lose the last few
    /// writes, but never corrupts the file.
    Fast,
}

/// How to settle a conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// The held statement is right: record it with the user's trust.
    AcceptHeld,
    /// The current fact is right: the held statement stays rejected.
    KeepCurrent,
}

/// One entry of the operation log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub seq: i64,
    pub kind: String,
    pub summary: String,
    pub undone: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// At least one value holds.
    Found,
    /// Nothing is recorded for this key. This is an answer, not an error.
    NotRecorded,
    /// A value holds, but a lower-trust source has disputed it.
    Conflicting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub id: i64,
    pub subject: String,
    pub attribute: String,
    pub value: String,
    pub valid_from: i64,
    /// `None` means still true.
    pub valid_to: Option<i64>,
    /// Sequence number of the write that recorded this fact.
    pub recorded_at: i64,
    pub trust: Trust,
    pub source: String,
    /// Held facts lost a trust check and are not believed.
    pub held: bool,
    pub ended_by: Option<i64>,
    /// The rule that produced this fact's current state.
    pub rule: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub status: Status,
    pub facts: Vec<Fact>,
}

impl Answer {
    pub fn values(&self) -> Vec<&str> {
        self.facts.iter().map(|f| f.value.as_str()).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub current: i64,
    pub held: i64,
    pub recorded_at: i64,
}

/// A fact to record. `valid_from` is in whatever unit the caller uses
/// consistently; milliseconds since the Unix epoch is the convention.
#[derive(Debug, Clone)]
pub struct NewFact<'a> {
    pub subject: &'a str,
    pub attribute: &'a str,
    pub value: &'a str,
    pub valid_from: i64,
    pub trust: Trust,
    pub source: &'a str,
}

/// Lowercase, trimmed, single-spaced. Stands in for entity resolution for now.
pub fn norm(text: &str) -> String {
    text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS attributes (
    name TEXT PRIMARY KEY,
    cardinality TEXT NOT NULL CHECK (cardinality IN ('one', 'many')),
    definition TEXT NOT NULL DEFAULT ''
);
-- Words people use for an attribute, learned from use: 'boss' for 'manager'.
CREATE TABLE IF NOT EXISTS wordings (
    phrase TEXT PRIMARY KEY,
    attribute TEXT NOT NULL REFERENCES attributes(name),
    source TEXT NOT NULL DEFAULT '',
    learned_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS ops (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('put', 'retract', 'content', 'alias', 'undo', 'resolve', 'forget')),
    subject TEXT NOT NULL,
    attribute TEXT NOT NULL,
    value TEXT NOT NULL,
    valid_at INTEGER NOT NULL,
    trust TEXT NOT NULL,
    source TEXT NOT NULL,
    wall_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS facts (
    id INTEGER PRIMARY KEY,
    subject_key TEXT NOT NULL,
    subject TEXT NOT NULL,
    attribute TEXT NOT NULL,
    value TEXT NOT NULL,
    value_norm TEXT NOT NULL,
    valid_from INTEGER NOT NULL,
    valid_to INTEGER,
    recorded_at INTEGER NOT NULL,
    trust TEXT NOT NULL,
    source TEXT NOT NULL,
    held INTEGER NOT NULL DEFAULT 0,
    ended_by INTEGER,
    ended_at_seq INTEGER,
    rule TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS facts_key ON facts (subject_key, attribute, valid_from);
CREATE TABLE IF NOT EXISTS conflicts (
    current_id INTEGER NOT NULL,
    held_id INTEGER NOT NULL,
    recorded_at INTEGER NOT NULL,
    resolved_at INTEGER
);
CREATE TABLE IF NOT EXISTS restated (
    subject_key TEXT NOT NULL,
    attribute TEXT NOT NULL,
    at INTEGER NOT NULL,
    seq INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS restated_key ON restated (subject_key, attribute, at);
CREATE TABLE IF NOT EXISTS aliases (
    alias_key TEXT PRIMARY KEY,
    subject_key TEXT NOT NULL
) WITHOUT ROWID;
CREATE VIRTUAL TABLE IF NOT EXISTS facts_fts USING fts5(subject, attribute, value);
INSERT OR IGNORE INTO meta (key, value) VALUES ('format', '1');
";

const FACT_COLS: &str = "id, subject, attribute, value, valid_from, valid_to, recorded_at, trust, source, held, ended_by, rule";

fn row_to_fact(row: &Row<'_>) -> rusqlite::Result<Fact> {
    let trust: String = row.get(7)?;
    Ok(Fact {
        id: row.get(0)?,
        subject: row.get(1)?,
        attribute: row.get(2)?,
        value: row.get(3)?,
        valid_from: row.get(4)?,
        valid_to: row.get(5)?,
        recorded_at: row.get(6)?,
        trust: Trust::parse(&trust).unwrap_or(Trust::Agent),
        source: row.get(8)?,
        held: row.get::<_, i64>(9)? != 0,
        ended_by: row.get(10)?,
        rule: row.get(11)?,
    })
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub struct Store {
    pub(crate) conn: Connection,
}

impl Store {
    /// Open or create a store in one file.
    pub fn open(path: impl AsRef<Path>) -> Result<Store> {
        Store::open_with(path, Durability::Full)
    }

    /// Open or create a store, choosing how hard each write is pushed to disk.
    pub fn open_with(path: impl AsRef<Path>, durability: Durability) -> Result<Store> {
        Store::init(Connection::open(path)?, durability)
    }

    pub fn open_in_memory() -> Result<Store> {
        Store::init(Connection::open_in_memory()?, Durability::Fast)
    }

    fn init(mut conn: Connection, durability: Durability) -> Result<Store> {
        // Every write takes the write lock when it begins. A write that reads
        // first and locks later fails at once if another connection wrote in
        // between, and no amount of waiting helps it.
        conn.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
        // WAL keeps readers and the writer apart.
        // A second connection (a background worker) waits for the writer instead of failing.
        conn.busy_timeout(std::time::Duration::from_secs(30))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        match durability {
            Durability::Full => {
                conn.pragma_update(None, "synchronous", "FULL")?;
                // On macOS an ordinary sync may leave data in the drive's own
                // cache; these ask for a full flush. They do nothing elsewhere.
                conn.pragma_update(None, "fullfsync", "ON")?;
                conn.pragma_update(None, "checkpoint_fullfsync", "ON")?;
            }
            Durability::Fast => conn.pragma_update(None, "synchronous", "NORMAL")?,
        }
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(content::SCHEMA)?;
        conn.execute_batch(links::SCHEMA)?;
        conn.execute_batch(probes::SCHEMA)?;
        Ok(Store { conn })
    }

    // ---- catalogue --------------------------------------------------------

    /// Add an attribute to the catalogue. Defining it again with the same
    /// cardinality is allowed; changing the cardinality is not.
    pub fn define_attribute(&self, name: &str, cardinality: Cardinality, definition: &str) -> Result<()> {
        let card = if cardinality == Cardinality::One { "one" } else { "many" };
        if let Some(existing) = self.cardinality(name)? {
            if existing != cardinality {
                return Err(Error::Invalid(format!("attribute '{name}' already exists with another cardinality")));
            }
        }
        self.conn.execute(
            "INSERT INTO attributes (name, cardinality, definition) VALUES (?1, ?2, ?3)
             ON CONFLICT (name) DO UPDATE SET definition = excluded.definition",
            params![name, card, definition],
        )?;
        Ok(())
    }

    /// The catalogue: every attribute with its cardinality and definition.
    pub fn attributes(&self) -> Result<Vec<(String, Cardinality, String)>> {
        let mut stmt = self.conn.prepare("SELECT name, cardinality, definition FROM attributes ORDER BY name")?;
        let rows = stmt.query_map([], |r| {
            let card: String = r.get(1)?;
            Ok((r.get(0)?, if card == "one" { Cardinality::One } else { Cardinality::Many }, r.get(2)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Remember that people say `phrase` when they mean `attribute`: "boss"
    /// for `manager`. A phrase means one attribute; teaching it again moves
    /// it. Returns the attribute it meant before, if any.
    pub fn learn_wording(&self, phrase: &str, attribute: &str, source: &str, at: i64) -> Result<Option<String>> {
        let phrase = norm(phrase);
        if phrase.is_empty() {
            return Err(Error::Invalid("a wording needs at least one word".into()));
        }
        if self.cardinality(attribute)?.is_none() {
            return Err(Error::Invalid(format!("'{attribute}' is not an attribute in the catalogue")));
        }
        let before: Option<String> = self.conn.query_row("SELECT attribute FROM wordings WHERE phrase = ?1", params![phrase], |r| r.get(0)).optional()?;
        self.conn.execute(
            "INSERT OR REPLACE INTO wordings (phrase, attribute, source, learned_at) VALUES (?1, ?2, ?3, ?4)",
            params![phrase, attribute, source, at],
        )?;
        Ok(before.filter(|b| b != attribute))
    }

    /// Every learned wording: phrase, attribute, source.
    pub fn wordings(&self) -> Result<Vec<(String, String, String)>> {
        let mut stmt = self.conn.prepare("SELECT phrase, attribute, source FROM wordings ORDER BY attribute, phrase")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Forget a learned wording. Returns whether it was known.
    pub fn forget_wording(&self, phrase: &str) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM wordings WHERE phrase = ?1", params![norm(phrase)])? > 0)
    }

    pub fn cardinality(&self, attribute: &str) -> Result<Option<Cardinality>> {
        cardinality_of(&self.conn, attribute)
    }

    // ---- writes -----------------------------------------------------------

    /// Record a fact from the user, valid from `valid_from`.
    pub fn put(&mut self, subject: &str, attribute: &str, value: &str, valid_from: i64) -> Result<Fact> {
        self.put_with(NewFact { subject, attribute, value, valid_from, trust: Trust::User, source: "" })
    }

    /// Record a fact. Returns the fact that now stands for this statement:
    /// the new one, or the existing one if the statement restated it.
    pub fn put_with(&mut self, new: NewFact<'_>) -> Result<Fact> {
        if new.subject.trim().is_empty() || new.value.trim().is_empty() {
            return Err(Error::Invalid("subject and value must not be empty".into()));
        }
        let tx = self.conn.transaction()?;
        if cardinality_of(&tx, new.attribute)?.is_none() {
            return Err(Error::UnknownAttribute(new.attribute.to_string()));
        }
        let seq = log_op(&tx, "put", new.subject, new.attribute, new.value, new.valid_from, new.trust.as_str(), new.source)?;
        let id = apply_put(&tx, seq, &new)?;
        tx.commit()?;
        self.get(id)
    }

    /// Explicit negation, such as "no longer speaks French". Ends the matching
    /// facts at `at` and returns how many it ended.
    pub fn retract(&mut self, subject: &str, attribute: &str, value: &str, at: i64) -> Result<usize> {
        let tx = self.conn.transaction()?;
        if cardinality_of(&tx, attribute)?.is_none() {
            return Err(Error::UnknownAttribute(attribute.to_string()));
        }
        let seq = log_op(&tx, "retract", subject, attribute, value, at, "user", "")?;
        let n = apply_retract(&tx, seq, subject, attribute, value, at)?;
        tx.commit()?;
        Ok(n)
    }

    /// Declare that `alias` names the same subject as `canonical`. Facts
    /// already recorded under either name are merged into one timeline by
    /// replaying their writes under the shared key, so the rules decide the
    /// outcome exactly as if they had been written under one name.
    pub fn alias(&mut self, alias: &str, canonical: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        if norm(alias).is_empty() || norm(alias) == resolve_key(&tx, canonical)? {
            return Err(Error::Invalid(format!("'{alias}' cannot be an alias of '{canonical}'")));
        }
        let seq = log_op(&tx, "alias", alias, "", canonical, 0, "user", "")?;
        apply_alias(&tx, seq, alias, canonical)?;
        tx.commit()?;
        Ok(())
    }

    /// Take back one earlier write, given its write number: a put, a
    /// retraction, or an alias (which separates two subjects that were merged).
    /// The log keeps the write; the facts are derived again without it.
    pub fn undo(&mut self, seq: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        let kind: Option<String> =
            tx.query_row("SELECT kind FROM ops WHERE seq = ?1", params![seq], |r| r.get(0)).optional()?;
        match kind.as_deref() {
            Some("put") | Some("retract") | Some("alias") => {}
            Some(other) => return Err(Error::Invalid(format!("write {seq} is a '{other}' and cannot be undone"))),
            None => return Err(Error::Invalid(format!("there is no write {seq}"))),
        }
        if undone(&tx, i64::MAX)?.contains(&seq) {
            return Err(Error::Invalid(format!("write {seq} is already undone")));
        }
        let undo_seq = log_op(&tx, "undo", "", "", &seq.to_string(), 0, "user", "")?;
        apply_undo(&tx, undo_seq, seq)?;
        tx.commit()?;
        Ok(())
    }

    /// Settle a conflict, given the id of the held fact. Returns what now
    /// holds for the key.
    pub fn resolve_conflict(&mut self, held_id: i64, resolution: Resolution) -> Result<Answer> {
        let held = self.get(held_id)?;
        if !self.conflicts()?.iter().any(|c| c.held == held_id) {
            return Err(Error::Invalid(format!("fact {held_id} is not part of an open conflict")));
        }
        let how = if resolution == Resolution::AcceptHeld { "accept" } else { "keep" };
        let tx = self.conn.transaction()?;
        let seq = log_op(&tx, "resolve", &held.subject, &held.attribute, &held.value, held.valid_from, "user", how)?;
        apply_resolve(&tx, seq, &held.subject, &held.attribute, &held.value, held.valid_from, how == "accept")?;
        tx.commit()?;
        self.fact(&held.subject, &held.attribute)
    }

    /// Remove everything recorded about a subject, under any of its names:
    /// its facts, and the writes that produced them. Returns the number of
    /// writes removed. The remaining facts are derived again from the log, so
    /// fact ids may change. This cannot be undone.
    pub fn forget_subject(&mut self, subject: &str) -> Result<usize> {
        let key = resolve_key(&self.conn, subject)?;
        let mut names = self.aliases_of(subject)?;
        names.push(key.clone());
        let tx = self.conn.transaction()?;
        let mut doomed = Vec::new();
        for op in load_ops(&tx, i64::MAX)? {
            let about_subject = match op.kind.as_str() {
                "put" | "retract" | "resolve" => resolve_key(&tx, &op.subject)? == key,
                "alias" => names.contains(&norm(&op.subject)) || names.contains(&norm(&op.value)),
                _ => false,
            };
            if about_subject {
                doomed.push(op.seq);
            }
        }
        for seq in &doomed {
            tx.execute("DELETE FROM ops WHERE seq = ?1", params![seq])?;
        }
        log_op(&tx, "forget", "", "", "subject", 0, "user", "")?;
        tx.commit()?;
        self.rebuild()?;
        Ok(doomed.len())
    }

    /// Throw away the derived fact tables and replay the operation log.
    /// The result must equal the state before; the tests check that it does.
    pub fn rebuild(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "DELETE FROM facts; DELETE FROM conflicts; DELETE FROM restated; DELETE FROM aliases; DELETE FROM facts_fts;",
        )?;
        for op in load_ops(&tx, i64::MAX)? {
            apply_op(&tx, &op)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The operation log, oldest first.
    pub fn log(&self) -> Result<Vec<LogEntry>> {
        let gone = undone(&self.conn, i64::MAX)?;
        Ok(load_ops(&self.conn, i64::MAX)?
            .into_iter()
            .map(|op| LogEntry {
                seq: op.seq,
                undone: gone.contains(&op.seq),
                summary: match op.kind.as_str() {
                    "put" => format!("{} / {} = {} (valid from {}, trust {})", op.subject, op.attribute, op.value, show_time(op.valid_at), op.trust),
                    "retract" => format!("{} / {} no longer {} (from {})", op.subject, op.attribute, op.value, show_time(op.valid_at)),
                    "alias" => format!("{} is the same as {}", op.subject, op.value),
                    "undo" => format!("undo of write {}", op.value),
                    "resolve" => format!("conflict on {} / {}: {} \"{}\"", op.subject, op.attribute, op.source, op.value),
                    _ => format!("{} {}", op.subject, op.value),
                },
                kind: op.kind,
            })
            .collect())
    }

    /// Every name that resolves to the same subject as `subject`.
    pub fn aliases_of(&self, subject: &str) -> Result<Vec<String>> {
        let key = resolve_key(&self.conn, subject)?;
        let mut stmt = self.conn.prepare("SELECT alias_key FROM aliases WHERE subject_key = ?1 ORDER BY alias_key")?;
        let rows = stmt.query_map(params![key], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- reads ------------------------------------------------------------

    /// What is true now for this key.
    /// The key a subject is filed under, following its aliases.
    pub(crate) fn subject_key(&self, subject: &str) -> Result<String> {
        resolve_key(&self.conn, subject)
    }

    pub fn fact(&self, subject: &str, attribute: &str) -> Result<Answer> {
        let facts = self.query(
            "subject_key = ?1 AND attribute = ?2 AND held = 0 AND valid_to IS NULL",
            params![resolve_key(&self.conn, subject)?, attribute],
        )?;
        self.answer(subject, attribute, facts, i64::MAX)
    }

    /// What was true at a point in valid time, as known today.
    pub fn fact_at(&self, subject: &str, attribute: &str, at: i64) -> Result<Answer> {
        let facts = self.query(
            "subject_key = ?1 AND attribute = ?2 AND held = 0 AND valid_from <= ?3
             AND (valid_to IS NULL OR ?3 < valid_to)",
            params![resolve_key(&self.conn, subject)?, attribute, at],
        )?;
        self.answer(subject, attribute, facts, i64::MAX)
    }

    /// What the store held as current after write number `seq`.
    pub fn believed_at(&self, seq: i64, subject: &str, attribute: &str) -> Result<Answer> {
        let facts = self.query(
            "subject_key = ?1 AND attribute = ?2 AND held = 0 AND recorded_at <= ?3
             AND (valid_to IS NULL OR ended_at_seq > ?3)",
            params![resolve_key(&self.conn, subject)?, attribute, seq],
        )?;
        self.answer(subject, attribute, facts, seq)
    }

    /// Every fact ever recorded for a key, oldest valid time first.
    pub fn history(&self, subject: &str, attribute: &str) -> Result<Vec<Fact>> {
        self.query("subject_key = ?1 AND attribute = ?2", params![resolve_key(&self.conn, subject)?, attribute])
    }

    /// Every fact recorded about a subject, past, present and held.
    pub fn about(&self, subject: &str) -> Result<Vec<Fact>> {
        self.query("subject_key = ?1", params![resolve_key(&self.conn, subject)?])
    }

    pub fn get(&self, id: i64) -> Result<Fact> {
        self.query("id = ?1", params![id])?
            .pop()
            .ok_or_else(|| Error::Invalid(format!("no fact with id {id}")))
    }

    /// Why a fact is in its current state: its source, the rule applied, and
    /// what it ended or was ended by.
    pub fn why(&self, id: i64) -> Result<Vec<String>> {
        let f = self.get(id)?;
        let mut lines = vec![format!(
            "fact {}: {} / {} = \"{}\" (valid from {}{}, trust {}, source \"{}\", write {})",
            f.id,
            f.subject,
            f.attribute,
            f.value,
            show_time(f.valid_from),
            f.valid_to.map(|t| format!(" to {}", show_time(t))).unwrap_or_default(),
            f.trust.as_str(),
            f.source,
            f.recorded_at
        )];
        lines.push(format!("  rule: {}", f.rule));
        for e in self.query("ended_by = ?1", params![id])? {
            lines.push(format!(
                "  ended fact {}: \"{}\" (valid {} to {})",
                e.id,
                e.value,
                show_time(e.valid_from),
                show_time(e.valid_to.unwrap_or(f.valid_from))
            ));
        }
        if let Some(by) = f.ended_by {
            let b = self.get(by)?;
            lines.push(format!("  ended by fact {}: \"{}\"", b.id, b.value));
        }
        for c in self.conflicts()? {
            if c.current == id {
                lines.push(format!("  disputed by held fact {}: \"{}\"", c.held, self.get(c.held)?.value));
            } else if c.held == id {
                lines.push(format!("  held against fact {}: \"{}\"", c.current, self.get(c.current)?.value));
            }
        }
        Ok(lines)
    }

    /// Unresolved conflicts: a held fact and the fact it failed to replace.
    pub fn conflicts(&self) -> Result<Vec<Conflict>> {
        let mut stmt = self.conn.prepare(
            "SELECT current_id, held_id, recorded_at FROM conflicts WHERE resolved_at IS NULL ORDER BY recorded_at",
        )?;
        let rows = stmt.query_map([], |r| Ok(Conflict { current: r.get(0)?, held: r.get(1)?, recorded_at: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every subject that has at least one fact, as its normalised key.
    pub fn subjects(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT DISTINCT subject_key FROM facts ORDER BY subject_key")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A small named value kept beside the data, such as a worker's position in the log.
    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self.conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    /// Every (subject, attribute) key that has at least one fact.
    pub fn keys(&self) -> Result<Vec<(String, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT subject_key, attribute FROM facts ORDER BY subject_key, attribute")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// All facts in id order. Used to compare states in tests.
    pub fn all_facts(&self) -> Result<Vec<Fact>> {
        let mut stmt = self.conn.prepare(&format!("SELECT {FACT_COLS} FROM facts ORDER BY id"))?;
        let rows = stmt.query_map([], row_to_fact)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keyword search over current facts, best match first.
    pub fn search(&self, query: &str) -> Result<Vec<Fact>> {
        let terms: Vec<String> = query
            .split_whitespace()
            .map(|t| format!("\"{}\"", t.replace('"', "")))
            .collect();
        if terms.is_empty() {
            return Ok(vec![]);
        }
        let cols = FACT_COLS.split(", ").map(|c| format!("f.{c}")).collect::<Vec<_>>().join(", ");
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {cols} FROM facts_fts JOIN facts f ON f.id = facts_fts.rowid
             WHERE facts_fts MATCH ?1 AND f.held = 0 AND f.valid_to IS NULL ORDER BY bm25(facts_fts)"
        ))?;
        let rows = stmt.query_map(params![terms.join(" ")], row_to_fact)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Number of the last write.
    pub fn last_seq(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM ops", [], |r| r.get(0))?)
    }

    /// Storage-level integrity check. `Ok(true)` means the file is sound.
    pub fn check(&self) -> Result<bool> {
        let r: String = self.conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        Ok(r == "ok")
    }

    fn query(&self, filter: &str, args: impl rusqlite::Params) -> Result<Vec<Fact>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {FACT_COLS} FROM facts WHERE {filter} ORDER BY valid_from, id"))?;
        let rows = stmt.query_map(args, row_to_fact)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn answer(&self, subject: &str, attribute: &str, facts: Vec<Fact>, as_of_seq: i64) -> Result<Answer> {
        let disputed: bool = self.conn.query_row(
            "SELECT EXISTS (
                 SELECT 1 FROM conflicts c JOIN facts f ON f.id = c.current_id
                 WHERE f.subject_key = ?1 AND f.attribute = ?2 AND c.resolved_at IS NULL
                   AND c.recorded_at <= ?3 AND (f.valid_to IS NULL OR f.ended_at_seq > ?3))",
            params![resolve_key(&self.conn, subject)?, attribute, as_of_seq],
            |r| r.get(0),
        )?;
        let status = if disputed {
            Status::Conflicting
        } else if facts.is_empty() {
            Status::NotRecorded
        } else {
            Status::Found
        };
        Ok(Answer { status, facts })
    }
}

fn cardinality_of(conn: &Connection, attribute: &str) -> Result<Option<Cardinality>> {
    let c: Option<String> = conn
        .query_row("SELECT cardinality FROM attributes WHERE name = ?1", params![attribute], |r| r.get(0))
        .optional()?;
    Ok(c.map(|c| if c == "one" { Cardinality::One } else { Cardinality::Many }))
}

#[allow(clippy::too_many_arguments)]
fn insert_fact(
    tx: &Transaction<'_>,
    seq: i64,
    new: &NewFact<'_>,
    valid_to: Option<i64>,
    held: bool,
    rule: &str,
) -> Result<i64> {
    tx.execute(
        "INSERT INTO facts (subject_key, subject, attribute, value, value_norm, valid_from, valid_to,
                            recorded_at, trust, source, held, ended_at_seq, rule)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            resolve_key(tx, new.subject)?,
            new.subject,
            new.attribute,
            new.value,
            norm(new.value),
            new.valid_from,
            valid_to,
            seq,
            new.trust.as_str(),
            new.source,
            held as i64,
            valid_to.map(|_| seq),
            rule
        ],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO facts_fts (rowid, subject, attribute, value) VALUES (?1, ?2, ?3, ?4)",
        params![id, new.subject, new.attribute, new.value],
    )?;
    Ok(id)
}

/// Apply the rules for one statement. Used by live writes and by replay, so
/// both always produce the same state.
fn apply_put(tx: &Transaction<'_>, seq: i64, new: &NewFact<'_>) -> Result<i64> {
    let card = cardinality_of(tx, new.attribute)?.ok_or_else(|| Error::UnknownAttribute(new.attribute.to_string()))?;
    let key = resolve_key(tx, new.subject)?;
    let value = norm(new.value);
    let t = new.valid_from;

    if card == Cardinality::Many {
        // Rule 5, then rule 4.
        let same: Option<i64> = tx
            .query_row(
                "SELECT id FROM facts WHERE subject_key = ?1 AND attribute = ?2 AND value_norm = ?3
                 AND held = 0 AND valid_to IS NULL LIMIT 1",
                params![key, new.attribute, value],
                |r| r.get(0),
            )
            .optional()?;
        return match same {
            Some(id) => Ok(id),
            None => insert_fact(tx, seq, new, None, false, "added (many-value attribute)"),
        };
    }

    // The fact that holds at time t, if any, and the start of the next one after t.
    let cover: Option<(i64, String, String, Option<i64>)> = tx
        .query_row(
            "SELECT id, value_norm, trust, valid_to FROM facts
             WHERE subject_key = ?1 AND attribute = ?2 AND held = 0
               AND valid_from <= ?3 AND (valid_to IS NULL OR valid_to > ?3)
             ORDER BY valid_from DESC, id DESC LIMIT 1",
            params![key, new.attribute, t],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let next: Option<i64> = tx.query_row(
        "SELECT MIN(valid_from) FROM facts
         WHERE subject_key = ?1 AND attribute = ?2 AND held = 0 AND valid_from > ?3",
        params![key, new.attribute, t],
        |r| r.get(0),
    )?;

    if let Some((cover_id, cover_value, cover_trust, _)) = &cover {
        if *cover_value == value {
            // Rule 5: restated. Remember when, in case the timeline is split later.
            tx.execute(
                "INSERT INTO restated (subject_key, attribute, at, seq) VALUES (?1, ?2, ?3, ?4)",
                params![key, new.attribute, t, seq],
            )?;
            return Ok(*cover_id);
        }
        if new.trust.rank() < Trust::parse(cover_trust)?.rank() {
            // Rule 3: held, and recorded as a conflict.
            let id = insert_fact(tx, seq, new, None, true, "held: lower trust than the fact it disputes")?;
            tx.execute(
                "INSERT INTO conflicts (current_id, held_id, recorded_at) VALUES (?1, ?2, ?3)",
                params![cover_id, id, seq],
            )?;
            return Ok(id);
        }
    }

    // Rules 1 and 2: take the interval from t to the next fact, and end the
    // fact that held at t.
    let rule = match (&cover, next) {
        (_, Some(_)) => "late arrival; recorded in the past",
        (Some(_), None) => "replaced the previous value",
        (None, None) => "first value",
    };
    // If the fact that held at t was restated at some later time inside its
    // interval, the new value only lasts until then, and the old value resumes.
    let resumed: Option<i64> = match &cover {
        Some((_, _, _, cover_end)) => tx.query_row(
            "SELECT MIN(at) FROM restated WHERE subject_key = ?1 AND attribute = ?2 AND at > ?3 AND at < ?4",
            params![key, new.attribute, t, cover_end.unwrap_or(i64::MAX)],
            |r| r.get(0),
        )?,
        None => None,
    };
    let id = insert_fact(tx, seq, new, resumed.or(next), false, rule)?;
    if let Some((cover_id, _, _, cover_end)) = cover {
        tx.execute(
            "UPDATE facts SET valid_to = ?1, ended_by = ?2, ended_at_seq = COALESCE(ended_at_seq, ?3),
                 rule = 'ended by a newer value'
             WHERE id = ?4",
            params![t, id, seq, cover_id],
        )?;
        if let Some(from) = resumed {
            let (subject, value, trust, source): (String, String, String, String) = tx.query_row(
                "SELECT subject, value, trust, source FROM facts WHERE id = ?1",
                params![cover_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            let again = NewFact {
                subject: &subject,
                attribute: new.attribute,
                value: &value,
                valid_from: from,
                trust: Trust::parse(&trust)?,
                source: &source,
            };
            insert_fact(tx, seq, &again, cover_end, false, "resumed: restated after an earlier change")?;
        }
    }
    Ok(id)
}

fn apply_retract(tx: &Transaction<'_>, seq: i64, subject: &str, attribute: &str, value: &str, at: i64) -> Result<usize> {
    Ok(tx.execute(
        "UPDATE facts SET valid_to = ?1, ended_at_seq = ?2, rule = 'explicitly retracted'
         WHERE subject_key = ?3 AND attribute = ?4 AND value_norm = ?5 AND held = 0 AND valid_to IS NULL",
        params![at, seq, resolve_key(tx, subject)?, attribute, norm(value)],
    )?)
}

// ---- the operation log ----------------------------------------------------

struct Op {
    seq: i64,
    kind: String,
    subject: String,
    attribute: String,
    value: String,
    valid_at: i64,
    trust: String,
    source: String,
}

#[allow(clippy::too_many_arguments)]
fn log_op(
    tx: &Transaction<'_>,
    kind: &str,
    subject: &str,
    attribute: &str,
    value: &str,
    valid_at: i64,
    trust: &str,
    source: &str,
) -> Result<i64> {
    tx.execute(
        "INSERT INTO ops (kind, subject, attribute, value, valid_at, trust, source, wall_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![kind, subject, attribute, value, valid_at, trust, source, now_ms()],
    )?;
    Ok(tx.last_insert_rowid())
}

/// Fact-related operations with a write number below `before`, oldest first.
fn load_ops(conn: &Connection, before: i64) -> Result<Vec<Op>> {
    let mut stmt = conn.prepare(
        "SELECT seq, kind, subject, attribute, value, valid_at, trust, source FROM ops
         WHERE kind NOT IN ('content', 'forget') AND seq < ?1 ORDER BY seq",
    )?;
    let rows = stmt.query_map(params![before], |r| {
        Ok(Op {
            seq: r.get(0)?,
            kind: r.get(1)?,
            subject: r.get(2)?,
            attribute: r.get(3)?,
            value: r.get(4)?,
            valid_at: r.get(5)?,
            trust: r.get(6)?,
            source: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Write numbers taken back by an undo recorded at or before `as_of`.
fn undone(conn: &Connection, as_of: i64) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare("SELECT CAST(value AS INTEGER) FROM ops WHERE kind = 'undo' AND seq <= ?1")?;
    let rows = stmt.query_map(params![as_of], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The key a subject is filed under: its alias target if it has one.
fn resolve_key(conn: &Connection, subject: &str) -> Result<String> {
    let key = norm(subject);
    let target: Option<String> = conn
        .query_row("SELECT subject_key FROM aliases WHERE alias_key = ?1", params![key], |r| r.get(0))
        .optional()?;
    Ok(target.unwrap_or(key))
}

/// Apply one logged operation. Live writes and replay both come through here
/// or through the same `apply_*` functions, so they cannot drift apart.
fn apply_op(tx: &Transaction<'_>, op: &Op) -> Result<()> {
    match op.kind.as_str() {
        "put" => {
            let new = NewFact {
                subject: &op.subject,
                attribute: &op.attribute,
                value: &op.value,
                valid_from: op.valid_at,
                trust: Trust::parse(&op.trust)?,
                source: &op.source,
            };
            apply_put(tx, op.seq, &new)?;
        }
        "retract" => {
            apply_retract(tx, op.seq, &op.subject, &op.attribute, &op.value, op.valid_at)?;
        }
        "resolve" => {
            apply_resolve(tx, op.seq, &op.subject, &op.attribute, &op.value, op.valid_at, op.source == "accept")?
        }
        "alias" => apply_alias(tx, op.seq, &op.subject, &op.value)?,
        "undo" => apply_undo(tx, op.seq, op.value.parse().map_err(|_| Error::Invalid("bad undo entry".into()))?)?,
        _ => {}
    }
    Ok(())
}

/// Drop everything derived for these keys and derive it again from the log,
/// using the writes before `upto` that have not been undone by then.
fn rederive(tx: &Transaction<'_>, keys: &[String], upto: i64) -> Result<()> {
    for key in keys {
        tx.execute("DELETE FROM facts_fts WHERE rowid IN (SELECT id FROM facts WHERE subject_key = ?1)", params![key])?;
        tx.execute(
            "DELETE FROM conflicts WHERE current_id IN (SELECT id FROM facts WHERE subject_key = ?1)
                                      OR held_id IN (SELECT id FROM facts WHERE subject_key = ?1)",
            params![key],
        )?;
        tx.execute("DELETE FROM restated WHERE subject_key = ?1", params![key])?;
        tx.execute("DELETE FROM facts WHERE subject_key = ?1", params![key])?;
    }
    let gone = undone(tx, upto)?;
    for op in load_ops(tx, upto)? {
        let fact_write = matches!(op.kind.as_str(), "put" | "retract" | "resolve");
        if fact_write && !gone.contains(&op.seq) && keys.contains(&resolve_key(tx, &op.subject)?) {
            apply_op(tx, &op)?;
        }
    }
    Ok(())
}

fn apply_alias(tx: &Transaction<'_>, seq: i64, alias: &str, canonical: &str) -> Result<()> {
    let (from, to) = (norm(alias), resolve_key(tx, canonical)?);
    if from == to {
        return Ok(());
    }
    // If the alias already pointed somewhere else, its writes move with it,
    // so the subject it used to point at must be derived again too.
    let before = resolve_key(tx, alias)?;
    tx.execute("UPDATE aliases SET subject_key = ?1 WHERE subject_key = ?2", params![to, from])?;
    tx.execute("INSERT OR REPLACE INTO aliases (alias_key, subject_key) VALUES (?1, ?2)", params![from, to])?;
    let mut keys = vec![from, to];
    if !keys.contains(&before) {
        keys.push(before);
    }
    rederive(tx, &keys, seq)
}

fn apply_undo(tx: &Transaction<'_>, seq: i64, target: i64) -> Result<()> {
    let found: Option<(String, String)> =
        tx.query_row("SELECT kind, subject FROM ops WHERE seq = ?1", params![target], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    match found {
        Some((kind, _)) if kind == "alias" => undo_alias(tx, seq),
        Some((_, subject)) => rederive(tx, &[resolve_key(tx, &subject)?], seq),
        None => Ok(()),
    }
}

fn alias_table(tx: &Transaction<'_>) -> Result<Vec<(String, String)>> {
    let mut stmt = tx.prepare("SELECT alias_key, subject_key FROM aliases ORDER BY alias_key")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// An alias was taken back by the undo at `seq`. Work out the alias table
/// again from the aliases that still stand, then derive again every subject
/// whose names changed hands.
fn undo_alias(tx: &Transaction<'_>, seq: i64) -> Result<()> {
    let before = alias_table(tx)?;
    tx.execute("DELETE FROM aliases", [])?;
    let gone = undone(tx, seq)?;
    for op in load_ops(tx, seq)? {
        if op.kind == "alias" && !gone.contains(&op.seq) {
            let (from, to) = (norm(&op.subject), resolve_key(tx, &op.value)?);
            if from != to {
                tx.execute("UPDATE aliases SET subject_key = ?1 WHERE subject_key = ?2", params![to, from])?;
                tx.execute("INSERT OR REPLACE INTO aliases (alias_key, subject_key) VALUES (?1, ?2)", params![from, to])?;
            }
        }
    }
    let after = alias_table(tx)?;
    let mut keys: Vec<String> = Vec::new();
    for (alias, target) in before.iter().filter(|row| !after.contains(row)).chain(after.iter().filter(|row| !before.contains(row))) {
        for key in [alias, target] {
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
    }
    rederive(tx, &keys, seq)
}

fn apply_resolve(
    tx: &Transaction<'_>,
    seq: i64,
    subject: &str,
    attribute: &str,
    value: &str,
    valid_from: i64,
    accept: bool,
) -> Result<()> {
    let held: Option<i64> = tx
        .query_row(
            "SELECT f.id FROM facts f JOIN conflicts c ON c.held_id = f.id
             WHERE f.subject_key = ?1 AND f.attribute = ?2 AND f.value_norm = ?3 AND f.valid_from = ?4
               AND f.held = 1 AND c.resolved_at IS NULL ORDER BY f.id LIMIT 1",
            params![resolve_key(tx, subject)?, attribute, norm(value), valid_from],
            |r| r.get(0),
        )
        .optional()?;
    let Some(held) = held else { return Ok(()) };
    tx.execute("UPDATE conflicts SET resolved_at = ?1 WHERE held_id = ?2", params![seq, held])?;
    let rule = if accept { "held; later accepted by the user" } else { "held; rejected by the user" };
    tx.execute("UPDATE facts SET rule = ?1 WHERE id = ?2", params![rule, held])?;
    if accept {
        let new = NewFact { subject, attribute, value, valid_from, trust: Trust::User, source: "conflict resolved" };
        apply_put(tx, seq, &new)?;
    }
    Ok(())
}
