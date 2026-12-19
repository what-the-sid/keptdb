//! Storing what was read: subject linking, the confidence gate, and the
//! queue that follows the log.

use crate::catalogue::Catalogue;
use crate::model::Model;
use crate::pipeline::{strict, Extracted, Extractor};
use keptdb_core::{Fact, NewFact, Store, Trust};
use std::collections::BTreeSet;

#[derive(Debug, Clone)]
pub struct IngestOptions<'a> {
    pub trust: Trust,
    pub source: &'a str,
    /// When the facts became true, in the store's time unit.
    pub valid_from: i64,
    /// Proposals the model is less sure of than this are not stored. Off by
    /// default: on the test messages the model's scores did not separate
    /// right proposals from wrong ones, so a gate cost more than it saved.
    pub min_score: f32,
    /// File a new name under an existing subject when exactly one fits.
    pub link_subjects: bool,
}

impl Default for IngestOptions<'_> {
    fn default() -> Self {
        IngestOptions { trust: Trust::Agent, source: "", valid_from: 0, min_score: 0.0, link_subjects: true }
    }
}

/// A new name that was filed under an existing subject. `undo(seq)` separates them again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub name: String,
    pub subject: String,
    pub seq: i64,
}

#[derive(Debug, Default)]
pub struct IngestReport {
    /// Facts that changed what is believed.
    pub recorded: Vec<Fact>,
    /// Proposals that restated something already known.
    pub restated: usize,
    /// Facts held as conflicts because a more trusted source disagrees.
    pub held: Vec<Fact>,
    /// Proposals below the confidence gate, kept out of the store.
    pub uncertain: Vec<Extracted>,
    pub links: Vec<Link>,
    /// Names that fit more than one existing subject and were left separate.
    pub ambiguous: Vec<String>,
}

const TITLES: [&str; 6] = ["mr", "mrs", "ms", "dr", "prof", "the"];

fn name_tokens(name: &str) -> BTreeSet<String> {
    strict(name)
        .split(|c: char| c.is_whitespace() || c == '-')
        .map(|t| t.trim_matches('.').to_string())
        .filter(|t| !t.is_empty() && !TITLES.contains(&t.as_str()))
        .collect()
}

/// Two names are compatible when one's words are all among the other's:
/// "Asha" and "Asha Rao", "Orion" and "Project Orion". "Asha Rao" and
/// "Asha Menon" are not.
fn compatible(a: &BTreeSet<String>, b: &BTreeSet<String>) -> bool {
    !a.is_empty() && !b.is_empty() && (a.is_subset(b) || b.is_subset(a))
}

/// A name that refers through another, such as "Nora's manager", is never linked.
fn relational(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("'s ") || n.contains("’s ") || n.contains(" of ")
}

pub enum Linking {
    /// The name is already a subject or an alias.
    Known,
    /// Exactly one existing subject fits.
    One(String),
    /// More than one fits.
    Ambiguous(Vec<String>),
    /// Nothing fits: a new subject.
    New,
}

/// Find the existing subject a new name most likely refers to.
pub fn find_subject(store: &Store, name: &str) -> keptdb_core::Result<Linking> {
    let key = keptdb_core::norm(name);
    let subjects = store.subjects()?;
    if subjects.contains(&key) || subjects.iter().any(|s| store.aliases_of(s).is_ok_and(|a| a.contains(&key))) {
        return Ok(Linking::Known);
    }
    if relational(name) {
        return Ok(Linking::New);
    }
    let tokens = name_tokens(name);
    let mut fitting = Vec::new();
    for subject in subjects {
        if relational(&subject) || !compatible(&tokens, &name_tokens(&subject)) {
            continue;
        }
        // Every name already filed under the subject must fit too, so that
        // "Asha Menon" is not filed under an "Asha" who is known as "Asha Rao".
        if store.aliases_of(&subject)?.iter().all(|alias| compatible(&tokens, &name_tokens(alias))) {
            fitting.push(subject);
        }
    }
    Ok(match fitting.len() {
        0 => Linking::New,
        1 => Linking::One(fitting.remove(0)),
        _ => Linking::Ambiguous(fitting),
    })
}

/// Store facts that were already extracted.
pub fn store_extracted(store: &mut Store, facts: Vec<Extracted>, opts: &IngestOptions<'_>) -> keptdb_core::Result<IngestReport> {
    let mut report = IngestReport::default();
    for fact in facts {
        if fact.score < opts.min_score {
            report.uncertain.push(fact);
            continue;
        }
        if store.cardinality(&fact.attribute)?.is_none() {
            continue;
        }
        if opts.link_subjects {
            match find_subject(store, &fact.subject)? {
                Linking::One(subject) => {
                    store.alias(&fact.subject, &subject)?;
                    report.links.push(Link { name: fact.subject.clone(), subject, seq: store.last_seq()? });
                }
                Linking::Ambiguous(_) => {
                    if !report.ambiguous.contains(&fact.subject) {
                        report.ambiguous.push(fact.subject.clone());
                    }
                }
                Linking::Known | Linking::New => {}
            }
        }
        let before = store.last_seq()?;
        let stored = store.put_with(NewFact {
            subject: &fact.subject,
            attribute: &fact.attribute,
            value: &fact.value,
            valid_from: opts.valid_from,
            trust: opts.trust,
            source: opts.source,
        })?;
        if stored.held {
            report.held.push(stored);
        } else if stored.recorded_at <= before {
            report.restated += 1;
        } else {
            report.recorded.push(stored);
        }
    }
    Ok(report)
}

/// Read a message and store its facts.
pub fn ingest_text(store: &mut Store, model: &dyn Model, text: &str, opts: &IngestOptions<'_>) -> Result<IngestReport, String> {
    let catalogue = Catalogue::for_store(store).map_err(|e| e.to_string())?;
    let facts = Extractor::new(model, &catalogue).extract(text)?;
    store_extracted(store, facts, opts).map_err(|e| e.to_string())
}

const CURSOR: &str = "extract.cursor";

#[derive(Debug, Default)]
pub struct QueueReport {
    pub versions: usize,
    pub passages: usize,
    pub recorded: usize,
    pub restated: usize,
    pub held: usize,
    pub uncertain: usize,
    pub links: Vec<Link>,
}

/// How many stored versions are waiting to be read for facts.
pub fn pending(store: &Store) -> keptdb_core::Result<usize> {
    Ok(store.versions_after(cursor(store)?, usize::MAX >> 1)?.len())
}

fn cursor(store: &Store) -> keptdb_core::Result<i64> {
    Ok(store.meta(CURSOR)?.and_then(|v| v.parse().ok()).unwrap_or(0))
}

/// Read stored documents for facts, oldest first, up to `limit` versions.
///
/// The position in the log is saved after each version. If the process dies
/// part-way through a version, that version is read again on the next run;
/// its facts are restatements the second time, so nothing is duplicated.
/// A version's facts take the version's trust and are valid from the time it
/// was stored.
pub fn run_pending(store: &mut Store, model: &dyn Model, limit: usize, min_score: f32) -> Result<QueueReport, String> {
    let e = |e: keptdb_core::Error| e.to_string();
    let mut report = QueueReport::default();
    for version in store.versions_after(cursor(store).map_err(e)?, limit).map_err(e)? {
        let source = format!("{}@v{}", version.item, version.number);
        let opts = IngestOptions { trust: version.trust, source: &source, valid_from: version.wall_ms, min_score, link_subjects: true };
        for passage in &version.new_passages {
            let r = ingest_text(store, model, passage, &opts)?;
            report.passages += 1;
            report.recorded += r.recorded.len();
            report.restated += r.restated;
            report.held += r.held.len();
            report.uncertain += r.uncertain.len();
            report.links.extend(r.links);
        }
        store.set_meta(CURSOR, &version.recorded_at.to_string()).map_err(e)?;
        report.versions += 1;
    }
    Ok(report)
}
