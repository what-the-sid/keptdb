//! From a message to candidate facts.
//!
//! The model proposes; these steps decide. For each sentence:
//!
//! 1. pronouns are replaced by the last subject seen;
//! 2. the model proposes relations and entity types;
//! 3. each proposal is checked against the types its attribute allows, which
//!    corrects reversed sides and drops attributes that cannot apply;
//! 4. the attribute's own noun is trimmed from the subject
//!    ("the marketing budget" becomes "marketing");
//! 5. a single-value attribute keeps one value per sentence.

use crate::catalogue::Catalogue;
use crate::model::{Hit, Model};
use keptdb_core::{norm, Cardinality};
use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

/// A fact read from text, not yet stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Extracted {
    pub subject: String,
    pub attribute: String,
    pub value: String,
    /// The model's confidence in the relation it proposed, 0 to 1.
    pub score: f32,
    /// The sentence it came from, after pronoun replacement.
    pub sentence: String,
}

const POSSESSIVE: &str = r"(?:'s|’s|s'|s’)";
static SUBJECT_PRONOUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(^|(?:,|\band|\bbut)\s+)(he|she|they|it)\b").unwrap());
static POSSESSIVE_PRONOUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(his|her|their|its)\s+([a-z])").unwrap());
static LEADING_THE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^the\s+").unwrap());
static TRAILING_POSSESSIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("{POSSESSIVE}$")).unwrap());
const ABBREVIATIONS: [&str; 8] = ["mr.", "mrs.", "ms.", "dr.", "prof.", "e.g.", "i.e.", "vs."];

/// Split text into sentences at `.`, `!` or `?` followed by white space.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    for (i, c) in text.char_indices() {
        if matches!(c, '.' | '!' | '?') && bytes.get(i + 1).is_some_and(|b| b.is_ascii_whitespace()) {
            let piece = text[start..=i].trim();
            let last_word = piece.rsplit(char::is_whitespace).next().unwrap_or("").to_lowercase();
            if ABBREVIATIONS.contains(&last_word.as_str()) {
                continue;
            }
            if !piece.is_empty() {
                out.push(piece.to_string());
            }
            start = i + 1;
        }
    }
    let rest = text[start..].trim();
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    out
}

/// A subject as it is compared: lower case, no leading "the", no stray punctuation.
pub fn strict(subject: &str) -> String {
    let s = norm(subject);
    LEADING_THE.replace(&s, "").trim_matches(|c| " .,'\"".contains(c)).to_string()
}

/// Replace pronouns with the last subject seen. Deliberately naive.
pub fn resolve_pronouns(sentence: &str, last_person: Option<&str>, last_any: Option<&str>) -> String {
    let pick = |word: &str| {
        if matches!(word.to_lowercase().as_str(), "he" | "she" | "his" | "her") { last_person } else { last_any.or(last_person) }
    };
    let s = SUBJECT_PRONOUN.replace_all(sentence, |m: &regex::Captures| match pick(&m[2]) {
        Some(who) => format!("{}{who}", &m[1]),
        None => m[0].to_string(),
    });
    POSSESSIVE_PRONOUN
        .replace_all(&s, |m: &regex::Captures| match pick(&m[1]) {
            Some(who) => format!("{who}'s {}", &m[2]),
            None => m[0].to_string(),
        })
        .into_owned()
}

/// Trim the attribute's own noun off a subject span.
pub fn normalize_subject(subject: &str, nouns: &[String]) -> String {
    let mut s = subject.trim().to_string();
    let mut sorted: Vec<&String> = nouns.iter().collect();
    sorted.sort_by_key(|n| std::cmp::Reverse(n.len()));
    for noun in sorted {
        let n = regex::escape(noun);
        let of = Regex::new(&format!(r"(?i)^(?:the\s+)?{n}\s+(?:of|for)\s+(.+)$")).unwrap();
        if let Some(m) = of.captures(&s) {
            s = m[1].to_string();
            break;
        }
        let owned = Regex::new(&format!(r"(?i)^(.+?){POSSESSIVE}?\s+{n}$")).unwrap();
        if let Some(m) = owned.captures(&s) {
            s = m[1].to_string();
            break;
        }
    }
    let s = LEADING_THE.replace(&s, "");
    let s = TRAILING_POSSESSIVE.replace(&s, "");
    let s = s.trim();
    if s.is_empty() { subject.to_string() } else { s.to_string() }
}

pub struct Extractor<'a> {
    pub model: &'a dyn Model,
    pub catalogue: &'a Catalogue,
    /// A re-typed or reversed alternative must score at least this to replace the model's first choice.
    pub min_alternative: f32,
    /// Replace pronouns with the last subject seen. Turning this off is only
    /// useful as a control when measuring.
    pub carry_subject: bool,
}

type Entities = Vec<(String, String)>;

/// The entity type of a span: an exact match first, then a containing or contained span.
pub fn type_of<'e>(span: &str, entities: &'e Entities) -> Option<&'e str> {
    let s = span.to_lowercase();
    if let Some((_, kind)) = entities.iter().find(|(text, _)| text.to_lowercase() == s) {
        return Some(kind);
    }
    entities
        .iter()
        .find(|(text, _)| {
            let t = text.to_lowercase();
            !s.is_empty() && (t.contains(&s) || s.contains(&t))
        })
        .map(|(_, kind)| kind.as_str())
}

/// Whether a type fits a slot: `None` when the type is unknown or the slot is untyped.
fn fits(kind: Option<&str>, allowed: &[String]) -> Option<bool> {
    let typed = allowed.iter().any(|a| a != "other");
    match kind {
        Some(kind) if typed => Some(allowed.iter().any(|a| a == kind)),
        _ => None,
    }
}

impl<'a> Extractor<'a> {
    pub fn new(model: &'a dyn Model, catalogue: &'a Catalogue) -> Extractor<'a> {
        Extractor { model, catalogue, min_alternative: 0.25, carry_subject: true }
    }

    fn roles(&self, attribute: &str) -> (&[String], &[String]) {
        match self.catalogue.specs.get(attribute) {
            Some(spec) => (&spec.subject, &spec.value),
            None => (&[], &[]),
        }
    }

    /// (type checks failed, type checks passed) for one reading of a relation.
    fn violations(&self, subject: &str, attribute: &str, value: &str, entities: &Entities) -> (usize, usize) {
        let (st, vt) = self.roles(attribute);
        let checks = [fits(type_of(subject, entities), st), fits(type_of(value, entities), vt)];
        (checks.iter().filter(|c| **c == Some(false)).count(), checks.iter().filter(|c| **c == Some(true)).count())
    }

    /// Pick the reading of a group of competing proposals that fits the types.
    fn choose(&self, hits: &[Hit], entities: &Entities) -> (String, String, String) {
        let first = &hits[0];
        if self.violations(&first.head, &first.attribute, &first.tail, entities).0 == 0 {
            return (first.head.clone(), first.attribute.clone(), first.tail.clone());
        }
        let mut best: Option<(usize, f32, &str, &str, &str)> = None;
        for hit in hits {
            let (st, vt) = self.roles(&hit.attribute);
            let mut options = vec![(hit.head.as_str(), hit.tail.as_str())];
            if !st.iter().any(|t| vt.contains(t)) {
                // Reversal only makes sense when the two sides differ in type.
                options.push((hit.tail.as_str(), hit.head.as_str()));
            }
            for (subject, value) in options {
                let (bad, good) = self.violations(subject, &hit.attribute, value, entities);
                if bad == 0 && good > 0 && hit.score >= self.min_alternative {
                    let candidate = (good, hit.score, subject, hit.attribute.as_str(), value);
                    let better = match &best {
                        None => true,
                        Some(b) => (candidate.0, candidate.1).partial_cmp(&(b.0, b.1)) == Some(std::cmp::Ordering::Greater),
                    };
                    if better {
                        best = Some(candidate);
                    }
                }
            }
        }
        match best {
            Some((_, _, subject, attribute, value)) => (subject.to_string(), attribute.to_string(), value.to_string()),
            None => (first.head.clone(), first.attribute.clone(), first.tail.clone()),
        }
    }

    /// Every type-consistent fact in one sentence, and the entities found in it.
    pub fn sentence_facts(&self, sentence: &str) -> Result<(Vec<Extracted>, Entities), String> {
        let entities = self.model.entities(sentence, &self.catalogue.entity_types)?;
        let names = self.catalogue.definitions();
        // Ask once at a low threshold. Confident proposals are used alone
        // when there are any; the weaker ones only when there is nothing else.
        let mut hits = self.model.relations(sentence, &names, 0.3)?;
        if hits.iter().any(|h| h.floor >= 0.5) {
            hits.retain(|h| h.floor >= 0.5);
        }
        hits.retain(|h| self.catalogue.specs.contains_key(&h.attribute));

        // Proposals for the same two spans compete; each pair of spans yields one fact.
        let mut groups: Vec<((String, String), Vec<Hit>)> = Vec::new();
        for hit in hits {
            let (a, b) = (hit.head.to_lowercase(), hit.tail.to_lowercase());
            let key = if a <= b { (a, b) } else { (b, a) };
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, group)) => group.push(hit),
                None => groups.push((key, vec![hit])),
            }
        }
        let mut facts = Vec::new();
        for ((a, b), group) in &groups {
            if a == b {
                continue;
            }
            let (subject, attribute, value) = self.choose(group, &entities);
            let nouns = &self.catalogue.specs[&attribute].nouns;
            facts.push(Extracted { subject: normalize_subject(&subject, nouns), attribute, value, score: group[0].score, sentence: sentence.to_string() });
        }
        facts.sort_by(|x, y| y.score.total_cmp(&x.score));
        let mut seen: HashSet<(String, String, Option<String>)> = HashSet::new();
        facts.retain(|f| {
            let one = (strict(&f.subject), f.attribute.clone(), None);
            let full = (one.0.clone(), one.1.clone(), Some(f.value.to_lowercase()));
            let single = self.catalogue.specs[&f.attribute].cardinality == Cardinality::One;
            if seen.contains(&full) || (single && seen.contains(&one)) {
                return false;
            }
            seen.insert(one);
            seen.insert(full);
            true
        });
        Ok((facts, entities))
    }

    /// Every fact in a message, sentence by sentence, carrying the subject
    /// forward so that "She moved to Pune" is filed under the right person.
    pub fn extract(&self, text: &str) -> Result<Vec<Extracted>, String> {
        let (mut facts, mut last_person, mut last_any): (Vec<Extracted>, Option<String>, Option<String>) = (Vec::new(), None, None);
        for sentence in sentences(text) {
            let sentence = if self.carry_subject { resolve_pronouns(&sentence, last_person.as_deref(), last_any.as_deref()) } else { sentence };
            let (found, entities) = self.sentence_facts(&sentence)?;
            let subject = found.first().map(|f| f.subject.clone()).or_else(|| entities.first().map(|e| e.0.clone()));
            if let Some(subject) = subject {
                let kind = type_of(&subject, &entities);
                let person_attribute = found.first().is_some_and(|f| self.roles(&f.attribute).0.iter().any(|t| t == "person"));
                if kind == Some("person") || (kind.is_none() && person_attribute) {
                    last_person = Some(subject.clone());
                }
                last_any = Some(subject);
            }
            facts.extend(found);
        }
        Ok(facts)
    }
}
