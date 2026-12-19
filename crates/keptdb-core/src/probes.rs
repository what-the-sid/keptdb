//! Facts that check themselves.
//!
//! A fact about code ("the API port is 8080") is usually a copy of something
//! a file already says. A probe records where: a file and a pattern whose
//! first group captures the value. Before the fact is read, the probe runs.
//! If the file now says 9090, that is recorded as a new fact from now on and
//! the old value is ended, by the same rules as any other write. No language
//! model is involved.
//!
//! What a probe read is remembered by the content of the file it read from,
//! not by the time. A file that has not changed is not parsed again, and a
//! version seen before (the other branch, a reverted edit) is recognised.
//!
//! A probe speaks with the trust of the fact it was attached to: whoever
//! said "the port is 8080" and pointed at the file made the file the
//! authority. So a later reading replaces that value instead of being held
//! as a weaker claim.

use crate::links::{clean, hash_bytes};
use crate::{norm, Error, NewFact, Result, Store, Trust};
use regex::Regex;
use rusqlite::{params, OptionalExtension};
use std::path::Path;

pub(crate) const SCHEMA: &str = "
-- Where a fact can be read from: a file and a pattern whose first group is the value.
CREATE TABLE IF NOT EXISTS probes (
    subject_key TEXT NOT NULL,
    subject TEXT NOT NULL,
    attribute TEXT NOT NULL,
    path TEXT NOT NULL,
    pattern TEXT NOT NULL,
    trust TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'ok',
    last_hash TEXT NOT NULL DEFAULT '',
    checked_at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (subject_key, attribute)
);
-- What a pattern read from one version of a file, by the hash of its content. NULL: no match.
CREATE TABLE IF NOT EXISTS probe_seen (
    path TEXT NOT NULL,
    pattern TEXT NOT NULL,
    hash TEXT NOT NULL,
    value TEXT,
    PRIMARY KEY (path, pattern, hash)
);
";

/// Files larger than this are not probed.
const PROBE_UP_TO: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeState {
    Ok,
    /// The file is gone, or too large to read.
    Missing,
    /// The file is there but the pattern no longer matches.
    NoMatch,
}

impl ProbeState {
    fn as_str(self) -> &'static str {
        match self {
            ProbeState::Ok => "ok",
            ProbeState::Missing => "missing",
            ProbeState::NoMatch => "no_match",
        }
    }
    fn parse(s: &str) -> ProbeState {
        match s {
            "missing" => ProbeState::Missing,
            "no_match" => ProbeState::NoMatch,
            _ => ProbeState::Ok,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub subject: String,
    pub attribute: String,
    pub path: String,
    pub pattern: String,
    pub trust: Trust,
    pub state: ProbeState,
}

impl Probe {
    /// Why the fact could not be checked, or `None` if it could.
    pub fn problem(&self) -> Option<String> {
        match self.state {
            ProbeState::Ok => None,
            ProbeState::Missing => Some(format!("{} no longer exists", self.path)),
            ProbeState::NoMatch => Some(format!("{} no longer says it the way it did", self.path)),
        }
    }
}

/// What happened when a probe ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checked {
    /// The file has not changed since the last check; nothing was parsed.
    Unchanged,
    /// The file changed, and still gives the recorded value.
    Confirmed,
    /// The file gives another value, now recorded. `held`: a more trusted
    /// source disagrees, so the reading is on hold instead of believed.
    Changed { from: Option<String>, to: String, held: bool },
    /// The value could not be read. The recorded fact is left as it is.
    Unreadable(ProbeState),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeResult {
    pub subject: String,
    pub attribute: String,
    pub path: String,
    pub outcome: Checked,
    /// The value came from an earlier reading of the same file content.
    pub reused: bool,
}

fn compile(pattern: &str) -> Result<Regex> {
    let regex = Regex::new(pattern).map_err(|e| Error::Invalid(format!("not a valid pattern: {e}")))?;
    if regex.captures_len() < 2 {
        return Err(Error::Invalid("the pattern needs one group in brackets that captures the value, like PORT = (\\d+)".into()));
    }
    Ok(regex)
}

fn read_value(regex: &Regex, content: &str) -> Option<String> {
    regex.captures(content).and_then(|c| c.get(1)).map(|m| m.as_str().trim().to_string())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Work out a pattern from one example: the file's content and the value it
/// is known to hold. The value must appear exactly once, as a whole word.
/// The pattern is the text before it on its line, then a group shaped like
/// the value, so it keeps matching when the value changes.
pub fn infer_pattern(content: &str, value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(Error::Invalid("there is no value to look for".into()));
    }
    let mut found: Vec<(&str, usize)> = Vec::new();
    for line in content.lines() {
        for (at, _) in line.match_indices(value) {
            let before = line[..at].chars().next_back();
            let after = line[at + value.len()..].chars().next();
            if !before.is_some_and(is_word) && !after.is_some_and(is_word) {
                found.push((line, at));
            }
        }
    }
    let (line, at) = match found.as_slice() {
        [] => return Err(Error::Invalid(format!("'{value}' is not in the file"))),
        [one] => *one,
        many => return Err(Error::Invalid(format!("'{value}' appears {} times in the file; give a pattern to say which one", many.len()))),
    };
    let prefix = line[..at].trim_start();
    if !prefix.chars().any(char::is_alphanumeric) {
        return Err(Error::Invalid(format!("nothing on the line names '{value}'; give a pattern")));
    }
    let quote = prefix.chars().next_back().filter(|c| "\"'`".contains(*c));
    let group = match quote {
        Some(q) => format!("([^{q}\\n]*)"),
        None if value.parse::<f64>().is_ok() => "(-?\\d+(?:\\.\\d+)?)".to_string(),
        None => "([^\\s\"'`,;)\\]}]+)".to_string(),
    };
    // Spacing may be reformatted; the words before the value may not.
    let anchor = prefix.split_whitespace().map(regex::escape).collect::<Vec<_>>().join("\\s*");
    let space = if prefix.ends_with(char::is_whitespace) { "\\s*" } else { "" };
    // A word boundary first, so PORT is not found inside API_PORT.
    let edge = if prefix.starts_with(is_word) { "\\b" } else { "" };
    let pattern = format!("{edge}{anchor}{space}{group}");
    let regex = compile(&pattern)?;
    if regex.find_iter(content).count() != 1 || read_value(&regex, content).as_deref() != Some(value) {
        return Err(Error::Invalid(format!("could not work out a pattern that finds only '{value}'; give one")));
    }
    Ok(pattern)
}

impl Store {
    /// Say where a fact can be read from. With no `pattern`, one is worked
    /// out from the value currently recorded, which must be in the file.
    /// With a pattern and nothing recorded yet, the file's value becomes the
    /// first fact. The attribute must hold one value at a time.
    pub fn attach_probe(&mut self, subject: &str, attribute: &str, path: &str, pattern: Option<&str>, root: &Path, now: i64) -> Result<Probe> {
        match self.cardinality(attribute)? {
            Some(crate::Cardinality::One) => {}
            Some(crate::Cardinality::Many) => return Err(Error::Invalid(format!("'{attribute}' holds several values; only a single value can be read from a file"))),
            None => return Err(Error::Invalid(format!("'{attribute}' is not an attribute in the catalogue"))),
        }
        let path = clean(path).ok_or_else(|| Error::Invalid(format!("'{path}' is not a path inside the project folder")))?;
        let bytes = read_file(&root.join(&path)).ok_or_else(|| Error::Invalid(format!("no readable file '{path}' in {}", root.display())))?;
        let content = String::from_utf8_lossy(&bytes);
        let current = self.fact(subject, attribute)?.facts.into_iter().next();
        let pattern = match (pattern, &current) {
            (Some(pattern), _) => pattern.to_string(),
            (None, Some(fact)) => infer_pattern(&content, &fact.value)?,
            (None, None) => return Err(Error::Invalid(format!("nothing is recorded for {subject} {attribute} yet; record a value first, or give a pattern"))),
        };
        if read_value(&compile(&pattern)?, &content).is_none() {
            return Err(Error::Invalid(format!("the pattern finds nothing in {path}")));
        }
        let trust = current.as_ref().map_or(Trust::Tool, |f| f.trust);
        let key = self.subject_key(subject)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO probes (subject_key, subject, attribute, path, pattern, trust) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![key, current.as_ref().map_or(subject, |f| f.subject.as_str()), attribute, path, pattern, trust.as_str()],
        )?;
        // The first check records the file's value if it differs, or if there is none yet.
        self.check_probes(root, now)?;
        Ok(self.probes()?.into_iter().find(|p| norm(&p.subject) == norm(subject) && p.attribute == attribute).expect("just attached"))
    }

    /// Stop reading a fact from a file. The recorded fact stays.
    pub fn detach_probe(&self, subject: &str, attribute: &str) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM probes WHERE subject_key = ?1 AND attribute = ?2", params![self.subject_key(subject)?, attribute])? > 0)
    }

    pub fn probes(&self) -> Result<Vec<Probe>> {
        let mut stmt = self.conn.prepare("SELECT subject, attribute, path, pattern, trust, state FROM probes ORDER BY subject_key, attribute")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (subject, attribute, path, pattern, trust, state) = row?;
            out.push(Probe { subject, attribute, path, pattern, trust: Trust::parse(&trust)?, state: ProbeState::parse(&state) });
        }
        Ok(out)
    }

    /// Run every probe whose file changed since it was last checked, and
    /// record any value that differs. Cheap when nothing changed: one hash
    /// per file, and no parsing.
    pub fn check_probes(&mut self, root: &Path, now: i64) -> Result<Vec<ProbeResult>> {
        let rows: Vec<(Probe, String)> = {
            let mut stmt = self.conn.prepare("SELECT subject, attribute, path, pattern, trust, state, last_hash FROM probes ORDER BY path")?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (subject, attribute, path, pattern, trust, state, last_hash) = row?;
                out.push((Probe { subject, attribute, path, pattern, trust: Trust::parse(&trust)?, state: ProbeState::parse(&state) }, last_hash));
            }
            out
        };
        let mut files: Vec<(String, Option<ReadFile>)> = Vec::new(); // each file is read once
        let mut results = Vec::new();
        for (probe, last_hash) in rows {
            if !files.iter().any(|(p, _)| *p == probe.path) {
                let read = read_file(&root.join(&probe.path)).map(|bytes| {
                    let hash = hash_bytes(&bytes);
                    (bytes, hash)
                });
                files.push((probe.path.clone(), read));
            }
            let file = &files.iter().find(|(p, _)| *p == probe.path).expect("just read").1;
            let (mut reused, mut hash_now) = (false, String::new());
            let outcome = match file {
                None => Checked::Unreadable(ProbeState::Missing),
                Some((_, hash)) if *hash == last_hash && probe.state == ProbeState::Ok => Checked::Unchanged,
                Some((bytes, hash)) => {
                    hash_now = hash.clone();
                    let seen: Option<Option<String>> = self
                        .conn
                        .query_row("SELECT value FROM probe_seen WHERE path = ?1 AND pattern = ?2 AND hash = ?3", params![probe.path, probe.pattern, hash], |r| r.get(0))
                        .optional()?;
                    let value = match seen {
                        Some(value) => {
                            reused = true;
                            value
                        }
                        None => {
                            let value = read_value(&compile(&probe.pattern)?, &String::from_utf8_lossy(bytes));
                            self.conn.execute("INSERT OR REPLACE INTO probe_seen (path, pattern, hash, value) VALUES (?1, ?2, ?3, ?4)", params![probe.path, probe.pattern, hash, value])?;
                            value
                        }
                    };
                    match value {
                        None => Checked::Unreadable(ProbeState::NoMatch),
                        Some(value) => {
                            let current = self.fact(&probe.subject, &probe.attribute)?.facts.into_iter().next().map(|f| f.value);
                            if current.as_deref() == Some(value.as_str()) {
                                Checked::Confirmed
                            } else {
                                let source = format!("read from {}", probe.path);
                                let fact = self.put_with(NewFact { subject: &probe.subject, attribute: &probe.attribute, value: &value, valid_from: now, trust: probe.trust, source: &source })?;
                                Checked::Changed { from: current, to: value, held: fact.held }
                            }
                        }
                    }
                }
            };
            let state = match &outcome {
                Checked::Unreadable(state) => *state,
                _ => ProbeState::Ok,
            };
            if outcome != Checked::Unchanged {
                self.conn.execute(
                    "UPDATE probes SET state = ?1, last_hash = ?2, checked_at = ?3 WHERE subject_key = ?4 AND attribute = ?5",
                    params![state.as_str(), hash_now, now, self.subject_key(&probe.subject)?, probe.attribute],
                )?;
            }
            results.push(ProbeResult { subject: probe.subject, attribute: probe.attribute, path: probe.path, outcome, reused });
        }
        Ok(results)
    }
}

/// A file's bytes and the hash of them.
type ReadFile = (Vec<u8>, String);

fn read_file(file: &Path) -> Option<Vec<u8>> {
    std::fs::metadata(file).ok().filter(|m| m.is_file() && m.len() <= PROBE_UP_TO)?;
    std::fs::read(file).ok()
}
