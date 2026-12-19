//! Questions worth asking.
//!
//! `suggest` lists questions the store can answer, for a search box that
//! completes as someone types or for "you could also ask" after an answer.
//! Each one is built from a stored fact and then put through `ask`; it is
//! offered only if `ask` answers it from that same fact. So a suggestion is
//! never a question that would come back "not recorded".

use crate::{AskStatus, Engine, Result};
use keptdb_core::{norm, Cardinality};

/// How many questions `suggest` returns when no number is given.
pub const SUGGESTIONS: usize = 5;

impl Engine {
    /// Up to `limit` questions the store can answer, newest facts first.
    /// `about` narrows them: a subject ("maya"), or what has been typed so
    /// far ("what is may"). Every word must begin a word of the question.
    /// `skip` leaves out one attribute of one subject: the one just answered.
    pub fn suggest(&self, about: &str, limit: usize, skip: Option<(&str, &str)>, now: i64) -> Result<Vec<String>> {
        let typed: Vec<String> = norm(about).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
        let mut facts: Vec<_> = self.store.all_facts()?.into_iter().filter(|f| f.valid_to.is_none() && !f.held).collect();
        facts.sort_by_key(|f| std::cmp::Reverse(f.recorded_at));
        let mut out: Vec<String> = Vec::new();
        let mut seen: Vec<(String, String)> = Vec::new();
        for fact in facts {
            if out.len() >= limit {
                break;
            }
            let key = (norm(&fact.subject), fact.attribute.clone());
            if seen.contains(&key) || skip.is_some_and(|(s, a)| norm(s) == key.0 && a == key.1) {
                continue;
            }
            seen.push(key);
            let name = fact.attribute.replace(['_', '-'], " ");
            // "are" for a plural name that holds several values: allergies, not allergy or status.
            let plural = name.ends_with('s') && !["ss", "us", "is"].iter().any(|end| name.ends_with(end));
            let many = self.store.cardinality(&fact.attribute)? == Some(Cardinality::Many);
            let question = format!("What {} {}'s {name}?", if many && plural { "are" } else { "is" }, fact.subject);
            let words = norm(&question);
            if !typed.iter().all(|t| words.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(t.as_str()))) {
                continue;
            }
            // Offered only if ask really answers it, from this fact.
            let asked = self.ask(&question, now)?;
            let same = asked.attribute.as_deref() == Some(fact.attribute.as_str()) && asked.subject.as_deref().map(norm) == Some(norm(&fact.subject));
            if same && matches!(asked.status, AskStatus::Found | AskStatus::Conflicting) {
                out.push(question);
            }
        }
        Ok(out)
    }
}
