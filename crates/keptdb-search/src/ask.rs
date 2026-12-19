//! Ask: a question in plain words, answered from the stored facts.
//!
//! No language model is involved. The question is taken apart into three
//! things the store already understands, and the store answers:
//!
//! 1. **who**: a stored subject, or one of its other names, found in the question;
//! 2. **when**: "now", a date, a month or a year found in the question;
//! 3. **what**: the attribute, found by its name ("diet"), by a stored value
//!    ("vegan" is a diet), by a wording it was taught ("boss" for manager),
//!    by a word of its description, or by meaning with the embedding model.
//!
//! When no fact fits, the question is passed to passage search. When nothing
//! fits at all, the answer is "not recorded". This handles a direct question
//! about one subject and one attribute. It does not join facts together or
//! reason over several of them.

use crate::{Engine, Result, SearchOptions};
use keptdb_core::{date_to_ms, ms_to_date, Cardinality, Fact, PassageHit};
use std::collections::{BTreeSet, HashMap};

/// The attribute found by meaning must be at least this similar to the
/// question. Measured in `tests/ask.rs` with `potion-base-8M`: right matches
/// scored 0.35 to 0.61, and questions about things that are not stored
/// scored at most 0.24 against any attribute.
pub const ASK_BY_MEANING: f32 = 0.30;
/// And must beat the next attribute by this much, or the question is unclear.
pub const ASK_MARGIN: f32 = 0.05;
/// A note this close in meaning to the question's own words, and holding
/// more than half of them, is given as the answer.
pub const ASK_NOTE_ANSWER: f32 = 0.45;
/// A note this close is offered as a lead.
pub const ASK_NOTE_LEAD: f32 = 0.30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskStatus {
    Found,
    /// The subject or the attribute is known, but no value is recorded.
    NotRecorded,
    /// A value is believed and another claim is on hold against it.
    Conflicting,
    /// No fact fits; the passages are leads, not answers.
    WeakMatch,
    /// The question names a subject, but not something stored about it.
    Unclear,
}

/// How the attribute was recognized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    /// The attribute's name is in the question.
    Name,
    /// A stored value is in the question.
    Value,
    /// A wording that was taught is in the question.
    Taught,
    /// A word of the attribute's description is in the question.
    Description,
    /// The embedding model matched the question to the attribute.
    Meaning,
    /// The question named nothing to ask; the attribute of the question before was used.
    Context,
    /// No fact fitted; passages were searched.
    Search,
    Nothing,
}

#[derive(Debug, Clone)]
pub struct Asked {
    pub status: AskStatus,
    /// One sentence a person can read.
    pub answer: String,
    /// For a yes-or-no question about a stored value.
    pub yes: Option<bool>,
    pub subject: Option<String>,
    pub attribute: Option<String>,
    pub values: Vec<String>,
    pub facts: Vec<Fact>,
    /// Claims on hold against the answer.
    pub held: Vec<Fact>,
    pub passages: Vec<PassageHit>,
    pub via: Via,
    /// Similarity, when the attribute was found by meaning.
    pub score: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    Now,
    At(i64),
    /// From the first instant up to, not including, the second.
    Range(i64, i64),
}

const DAY: i64 = 86_400_000;
const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
const NOW_WORDS: [&str; 7] = ["now", "currently", "today", "current", "presently", "nowadays", "still"];
const YES_NO: [&str; 13] = ["is", "are", "was", "were", "does", "do", "did", "has", "have", "had", "can", "isn't", "will"];
/// Words that say nothing about which attribute is meant.
const FILLER: &[&str] = &[
    "she", "he", "they", "them", "him", "then", "also", "so", "ok",
    "can", "i", "should", "would", "could", "my", "we", "you", "many", "much",
    "what", "which", "who", "whom", "where", "when", "how", "is", "are", "was", "were", "does", "do", "did", "has", "have", "had", "the", "a",
    "an", "of", "in", "on", "at", "to", "for", "their", "his", "her", "its", "be", "been", "tell", "me", "about", "please", "and", "or", "it",
    "that", "this", "with", "by", "from",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace("'s ", " ")
        .replace("’s ", " ")
        .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
        .map(|w| w.trim_matches('-').to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

/// A crude stem, enough to meet "allergies" with "allergy" and "served" with
/// "serves". It leaves "-ing" alone: "for a living" is not "lives in". Both sides of every comparison go
/// through it, so it only has to be consistent.
fn stem(word: &str) -> String {
    let mut w = word.to_string();
    if w.len() > 4 && w.ends_with("ies") {
        w.truncate(w.len() - 3);
        w.push('y');
    } else if w.len() > 4 && w.ends_with("ed") {
        w.truncate(w.len() - 2);
    } else if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") {
        w.truncate(w.len() - 1);
    }
    if w.len() > 3 && w.ends_with('e') {
        w.truncate(w.len() - 1);
    }
    w
}

/// Where `needle` occurs as a run of whole words in `hay`, comparing stems.
fn find_run(hay: &[String], needle: &[String]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| needle.iter().zip(&hay[i..]).all(|(n, h)| stem(n) == stem(h)))
}

fn civil(y: i64, m: i64, d: i64) -> Option<i64> {
    date_to_ms(&format!("{y:04}-{m:02}-{d:02}"))
}

fn month_range(y: i64, m: i64) -> Option<When> {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    Some(When::Range(civil(y, m, 1)?, civil(ny, nm, 1)?))
}

fn month_of(word: &str) -> Option<i64> {
    MONTHS.iter().position(|m| *m == word || (word.len() == 3 && m.starts_with(word))).map(|i| i as i64 + 1)
}

fn day_of(word: &str) -> Option<i64> {
    let digits = word.trim_end_matches(|c: char| c.is_alphabetic());
    let suffix = &word[digits.len()..];
    if !matches!(suffix, "" | "st" | "nd" | "rd" | "th") {
        return None;
    }
    digits.parse::<i64>().ok().filter(|d| (1..=31).contains(d))
}

fn year_of(word: &str) -> Option<i64> {
    (word.len() == 4).then(|| word.parse::<i64>().ok()).flatten().filter(|y| (1900..=2200).contains(y))
}

/// The time a question is about, and which of its words said so.
fn when_of(q: &[String], now: i64) -> (When, BTreeSet<usize>) {
    let today = ms_to_date(now);
    let (ty, tm) = (today[..4].parse::<i64>().unwrap_or(1970), today[5..7].parse::<i64>().unwrap_or(1));
    let mut used = BTreeSet::new();
    for (i, w) in q.iter().enumerate() {
        // 2026-02-15
        if w.len() == 10 && w.as_bytes()[4] == b'-' {
            if let Some(t) = date_to_ms(w) {
                used.insert(i);
                return (When::At(t), used);
            }
        }
        if let Some(m) = month_of(w) {
            // "may" is also a verb; take it as a month only after "in", "of", "on", "during", "since" or a day.
            let before = i.checked_sub(1).map(|j| q[j].as_str());
            let day_before = before.and_then(day_of);
            if w == "may" && day_before.is_none() && !matches!(before, Some("in" | "of" | "on" | "during" | "since")) {
                continue;
            }
            used.insert(i);
            let mut next = i + 1;
            let mut day = day_before;
            if day.is_some() {
                used.insert(i - 1);
            } else if let Some(d) = q.get(next).and_then(|w| day_of(w)) {
                day = Some(d);
                used.insert(next);
                next += 1;
            }
            let year = match q.get(next).and_then(|w| year_of(w)) {
                Some(y) => {
                    used.insert(next);
                    y
                }
                // No year given: the latest such month that has begun.
                None if m <= tm => ty,
                None => ty - 1,
            };
            let when = match day {
                Some(d) => civil(year, m, d).map(When::At),
                None => month_range(year, m),
            };
            if let Some(when) = when {
                return (when, used);
            }
        }
        if let Some(y) = year_of(w) {
            if let (Some(a), Some(b)) = (civil(y, 1, 1), civil(y + 1, 1, 1)) {
                used.insert(i);
                return (When::Range(a, b), used);
            }
        }
        let pair = (w.as_str(), q.get(i + 1).map(String::as_str));
        let relative = match pair {
            ("yesterday", _) => Some((When::At(now - DAY), 1)),
            ("last", Some("year")) => civil(ty - 1, 1, 1).zip(civil(ty, 1, 1)).map(|(a, b)| (When::Range(a, b), 2)),
            ("last", Some("month")) => {
                let (y, m) = if tm == 1 { (ty - 1, 12) } else { (ty, tm - 1) };
                month_range(y, m).map(|r| (r, 2))
            }
            ("last", Some("week")) => Some((When::Range(now - 7 * DAY, now), 2)),
            ("this", Some("year")) | ("this", Some("month")) | ("this", Some("week")) | ("right", Some("now")) => Some((When::Now, 2)),
            _ => None,
        };
        if let Some((when, n)) = relative {
            used.extend(i..i + n);
            return (when, used);
        }
    }
    for (i, w) in q.iter().enumerate() {
        if NOW_WORDS.contains(&w.as_str()) {
            used.insert(i);
        }
    }
    (When::Now, used)
}

fn readable(attribute: &str) -> String {
    attribute.replace(['_', '-'], " ")
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let len = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
    dot / (len(a) * len(b))
}

fn nothing(status: AskStatus, answer: String, subject: Option<String>) -> Asked {
    Asked { status, answer, yes: None, subject, attribute: None, values: vec![], facts: vec![], held: vec![], passages: vec![], via: Via::Nothing, score: 0.0 }
}

fn span(f: &Fact) -> String {
    match f.valid_to {
        Some(end) => format!("from {} to {}", ms_to_date(f.valid_from), ms_to_date(end)),
        None => format!("since {}", ms_to_date(f.valid_from)),
    }
}

fn sourced(f: &Fact) -> String {
    if f.source.trim().is_empty() { String::new() } else { format!(" ({})", f.source.trim()) }
}

impl Engine {
    /// Answer a question in plain words from the stored facts. `now` is the
    /// current time in milliseconds since 1970; it decides what "now" and
    /// "in February" mean.
    pub fn ask(&self, question: &str, now: i64) -> Result<Asked> {
        self.ask_after(question, now, None)
    }

    /// A follow-up question. `previous` is the subject, and the attribute if
    /// there was one, of the answer before it. A question that names no
    /// subject is about the same one ("what about her allergies?"), and a
    /// question that names nothing to ask is about the same attribute ("and
    /// in February?", "and Arjun?").
    pub fn ask_after(&self, question: &str, now: i64, previous: Option<(&str, Option<&str>)>) -> Result<Asked> {
        let q = words(question);
        if q.is_empty() {
            return Ok(nothing(AskStatus::Unclear, "Ask a question about something stored.".into(), None));
        }
        let (when, when_words) = when_of(&q, now);

        let who = match (self.who(&q, &when_words)?, previous) {
            (Some(found), _) => Some(found),
            // No subject in the question: it is about the one before. It takes up no words.
            (None, Some((subject, _))) => Some((subject.to_string(), usize::MAX, 0)),
            (None, None) => None,
        };
        let Some((subject, at, len)) = who else {
            let asked: Vec<String> = q.iter().enumerate().filter(|(i, w)| !when_words.contains(i) && !FILLER.contains(&w.as_str())).map(|(_, w)| w.clone()).collect();
            return self.ask_passages(question, None, &asked);
        };
        let about = self.store.about(&subject)?;
        let display = about.first().map_or(subject.clone(), |f| f.subject.clone());

        // The question without the subject and the time: what is left says what is asked.
        let rest: Vec<String> = q.iter().enumerate().filter(|(i, _)| !(at..at + len).contains(i) && !when_words.contains(i)).map(|(_, w)| w.clone()).collect();
        let content: Vec<String> = rest.iter().filter(|w| !FILLER.contains(&w.as_str())).cloned().collect();
        let catalogue = self.store.attributes()?;

        // ---- what ----
        let mut attribute: Option<(String, Via, f32)> = None;
        let mut mentioned: Option<String> = None;
        // 1. The attribute's own name, longest first.
        let mut by_name: Vec<&(String, Cardinality, String)> = catalogue.iter().filter(|(name, _, _)| find_run(&content, &words(&readable(name))).is_some()).collect();
        by_name.sort_by_key(|(name, _, _)| std::cmp::Reverse(name.len()));
        if let Some((name, _, _)) = by_name.first() {
            attribute = Some((name.clone(), Via::Name, 1.0));
        }
        // 2. A value stored for this subject, longest first: "vegan" is a diet.
        let mut by_value: Vec<&Fact> = about.iter().filter(|f| find_run(&rest, &words(&f.value)).is_some()).collect();
        by_value.sort_by_key(|f| (std::cmp::Reverse(words(&f.value).len()), f.held));
        match (&attribute, by_value.first()) {
            (None, Some(f)) => {
                attribute = Some((f.attribute.clone(), Via::Value, 1.0));
                mentioned = Some(f.value.clone());
            }
            (Some((name, _, _)), _) => mentioned = by_value.iter().find(|f| &f.attribute == name).map(|f| f.value.clone()),
            _ => {}
        }
        // 3. A wording that was taught: "boss" for manager. The longest one found wins.
        if attribute.is_none() {
            let mut taught: Vec<(usize, String)> = self.store.wordings()?.into_iter().filter(|(phrase, _, _)| find_run(&content, &words(phrase)).is_some()).map(|(phrase, name, _)| (words(&phrase).len(), name)).collect();
            taught.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
            if let Some((_, name)) = taught.into_iter().next() {
                attribute = Some((name, Via::Taught, 1.0));
            }
        }
        // 4. A word from an attribute's description: "live" for "the city a
        //    person lives in". Only words that a single description uses count,
        //    so that "person" or "company" decide nothing.
        if attribute.is_none() {
            let described: Vec<(&String, BTreeSet<String>)> =
                catalogue.iter().map(|(name, _, d)| (name, words(d).iter().filter(|w| !FILLER.contains(&w.as_str())).map(|w| stem(w)).collect())).collect();
            let asked: BTreeSet<String> = content.iter().map(|w| stem(w)).collect();
            let mut hits: Vec<(usize, &String)> = described
                .iter()
                .map(|(name, own)| (own.iter().filter(|w| asked.contains(*w) && described.iter().filter(|(_, other)| other.contains(*w)).count() == 1).count(), *name))
                .filter(|(n, _)| *n > 0)
                .collect();
            hits.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
            if hits.len() == 1 || hits.len() > 1 && hits[0].0 > hits[1].0 {
                attribute = Some((hits[0].1.clone(), Via::Description, 1.0));
            }
        }
        // 5. Meaning: the attribute, described by its name, its definition and
        //    this subject's values, closest to what is left of the question.
        if attribute.is_none() && !rest.is_empty() {
            if let Some((_, embedder)) = self.meaning.as_ref().filter(|(_, e)| !e.name().starts_with("hash-")) {
                let mut texts: Vec<String> = catalogue
                    .iter()
                    .map(|(name, _, definition)| {
                        let mut values: Vec<&str> = about.iter().filter(|f| &f.attribute == name).map(|f| f.value.as_str()).collect();
                        values.dedup();
                        values.truncate(6);
                        let mut text = readable(name);
                        if !definition.trim().is_empty() {
                            text.push_str(&format!(": {definition}"));
                        }
                        if !values.is_empty() {
                            text.push_str(&format!(" ({})", values.join(", ")));
                        }
                        text
                    })
                    .collect();
                // The words that carry the question: "live", not "where does ... live".
                texts.push(if content.is_empty() { rest.join(" ") } else { content.join(" ") });
                let vectors = embedder.embed(&texts);
                if let Some((asked, known)) = vectors.split_last() {
                    let mut ranked: Vec<(f32, &String)> = known.iter().zip(&catalogue).map(|(v, (name, _, _))| (cosine(asked, v), name)).collect();
                    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
                    let runner_up = ranked.get(1).map_or(0.0, |r| r.0);
                    if let Some((score, name)) = ranked.first() {
                        if *score >= ASK_BY_MEANING && score - runner_up >= ASK_MARGIN {
                            attribute = Some(((*name).clone(), Via::Meaning, *score));
                        }
                    }
                }
            }
        }
        // 6. Nothing to ask in the question itself: the same thing as before.
        if attribute.is_none() && content.is_empty() {
            if let Some((_, Some(same))) = previous {
                if self.store.cardinality(same)?.is_some() {
                    attribute = Some((same.to_string(), Via::Context, 1.0));
                }
            }
        }
        let Some((attribute, via, score)) = attribute else {
            let mut found = self.ask_passages(question, Some(display.clone()), &content)?;
            if found.status != AskStatus::Found {
                let mut known: Vec<String> = about.iter().filter(|f| !f.held).map(|f| readable(&f.attribute)).collect();
                known.sort();
                known.dedup();
                found.status = if found.passages.is_empty() { AskStatus::Unclear } else { AskStatus::WeakMatch };
                let lead = found.passages.first().map_or(String::new(), |p| format!(" The closest note: {}", p.text));
                found.answer = format!("Not recorded as a fact about {display}. Known about {display}: {}.{lead}", if known.is_empty() { "nothing".into() } else { known.join(", ") });
            }
            return Ok(found);
        };

        // ---- answer ----
        let history: Vec<Fact> = self.store.history(&subject, &attribute)?;
        let facts: Vec<Fact> = match when {
            When::Now => self.store.fact(&subject, &attribute)?.facts,
            When::At(t) => self.store.fact_at(&subject, &attribute, t)?.facts,
            When::Range(a, b) => history.iter().filter(|f| !f.held && f.valid_from < b && f.valid_to.is_none_or(|end| end > a)).cloned().collect(),
        };
        let held: Vec<Fact> = if when == When::Now {
            self.store.conflicts()?.iter().filter(|c| facts.iter().any(|f| f.id == c.current)).filter_map(|c| self.store.get(c.held).ok()).collect()
        } else {
            vec![]
        };
        let what = readable(&attribute);
        let values: Vec<String> = facts.iter().map(|f| f.value.clone()).collect();
        let yes_no = YES_NO.contains(&q[0].as_str());
        let yes = match (&mentioned, yes_no) {
            (Some(value), true) => Some(values.iter().any(|v| keptdb_core::norm(v) == keptdb_core::norm(value))),
            _ => None,
        };
        let mut answer = match yes {
            Some(true) => "Yes. ".to_string(),
            Some(false) => "No. ".to_string(),
            None => String::new(),
        };
        if facts.is_empty() {
            let detail = match when {
                When::Now if history.iter().any(|f| !f.held) => format!("{display}'s {what} has no current value."),
                When::Now => format!("Not recorded: {display}'s {what}."),
                _ => format!("Not recorded: {display}'s {what} at that time."),
            };
            answer.push_str(&detail);
            return Ok(Asked { status: AskStatus::NotRecorded, answer, yes, subject: Some(display), attribute: Some(attribute), values, facts, held, passages: vec![], via, score });
        }
        let many = facts.len() > 1;
        answer.push_str(&match (when, many) {
            (When::Now, false) => format!("{display}'s {what} is {}, {}{}.", facts[0].value, span(&facts[0]), sourced(&facts[0])),
            (When::Now, true) => format!("{display}'s {what}: {}.", values.join(", ")),
            (_, false) => format!("{display}'s {what} was {}, {}{}.", facts[0].value, span(&facts[0]), sourced(&facts[0])),
            (_, true) => format!("{display}'s {what}: {}.", facts.iter().map(|f| format!("{} ({})", f.value, span(f))).collect::<Vec<_>>().join("; ")),
        });
        for claim in &held {
            answer.push_str(&format!(" On hold, not believed: {}{}.", claim.value, sourced(claim)));
        }
        let status = if held.is_empty() { AskStatus::Found } else { AskStatus::Conflicting };
        Ok(Asked { status, answer, yes, subject: Some(display), attribute: Some(attribute), values, facts, held, passages: vec![], via, score })
    }

    /// The stored subject a question names: (subject, first word, word count).
    fn who(&self, q: &[String], when_words: &BTreeSet<usize>) -> Result<Option<(String, usize, usize)>> {
        // Every stored name, by its words. The longest name found in the question wins.
        let mut names: HashMap<Vec<String>, String> = HashMap::new();
        let mut single: HashMap<String, BTreeSet<String>> = HashMap::new();
        for subject in self.store.subjects()? {
            let mut all = self.store.aliases_of(&subject)?;
            all.push(subject.clone());
            for name in all {
                let tokens = words(&name);
                for t in &tokens {
                    single.entry(stem(t)).or_default().insert(subject.clone());
                }
                names.insert(tokens.iter().map(|t| stem(t)).collect(), subject.clone());
            }
        }
        let stems: Vec<String> = q.iter().map(|w| stem(w)).collect();
        let mut who: Option<(String, usize, usize)> = None; // subject, start, length
        'found: for n in (1..=stems.len().min(5)).rev() {
            for i in 0..=stems.len() - n {
                if let Some(subject) = names.get(&stems[i..i + n]) {
                    who = Some((subject.clone(), i, n));
                    break 'found;
                }
            }
        }
        if who.is_none() {
            // One word of a longer name ("Asha" for "Asha Rao"), if only one subject has it.
            for (i, s) in stems.iter().enumerate() {
                if FILLER.contains(&q[i].as_str()) || when_words.contains(&i) {
                    continue;
                }
                if let Some(owners) = single.get(s).filter(|o| o.len() == 1) {
                    who = Some((owners.iter().next().unwrap().clone(), i, 1));
                    break;
                }
            }
        }
        Ok(who)
    }

    /// Learn that a wording means an attribute, so that `ask` understands it
    /// next time. `wording` is a few words ("boss") or a whole question
    /// ("Who is Arjun's boss?"): the subject, the date and the small words
    /// are dropped and what is left is remembered. Returns the phrase learned.
    pub fn teach(&self, wording: &str, attribute: &str, source: &str, now: i64) -> Result<String> {
        let q = words(wording);
        let (_, when_words) = when_of(&q, now);
        let named = self.who(&q, &when_words)?;
        let phrase: Vec<String> = q
            .iter()
            .enumerate()
            .filter(|(i, w)| !when_words.contains(i) && !FILLER.contains(&w.as_str()) && named.as_ref().is_none_or(|(_, at, len)| !(*at..at + len).contains(i)))
            .map(|(_, w)| w.clone())
            .collect();
        if phrase.is_empty() {
            return Err(format!("nothing to learn from '{wording}': it has no words of its own besides the subject, the date and small words").into());
        }
        let phrase = phrase.join(" ");
        self.store.learn_wording(&phrase, attribute, source, now)?;
        Ok(phrase)
    }

    /// No fact fits: look in the stored passages. A passage is given as the
    /// answer only when it holds every meaningful word of the question, or
    /// when the embedding model finds it close to those words. Anything
    /// weaker is offered as the closest note, or not at all.
    fn ask_passages(&self, question: &str, subject: Option<String>, asked: &[String]) -> Result<Asked> {
        let found = self.search(question, &SearchOptions { limit: 3, ..SearchOptions::default() })?;
        let asked_stems: BTreeSet<String> = asked.iter().map(|w| stem(w)).collect();
        let mut best: Option<(bool, f32, usize)> = None; // holds every word, similarity, position
        let mut most = vec![false; found.hits.len()]; // holds more than half of the words
        if !asked_stems.is_empty() {
            let texts: Vec<&str> = found.hits.iter().map(|h| h.text.as_str()).collect();
            let close: Vec<f32> = match self.meaning.as_ref().filter(|(_, e)| !e.name().starts_with("hash-")) {
                Some((_, embedder)) if !texts.is_empty() => {
                    let mut batch: Vec<String> = texts.iter().map(|t| t.to_string()).collect();
                    batch.push(asked.join(" "));
                    let vectors = embedder.embed(&batch);
                    let (query, passages) = vectors.split_last().unwrap();
                    passages.iter().map(|v| cosine(query, v)).collect()
                }
                _ => vec![0.0; texts.len()],
            };
            for (i, text) in texts.iter().enumerate() {
                let have: BTreeSet<String> = words(text).iter().map(|w| stem(w)).collect();
                let shared = asked_stems.iter().filter(|w| have.contains(*w)).count();
                let all = shared == asked_stems.len();
                most[i] = shared * 2 > asked_stems.len();
                if (shared > 0 || close[i] >= ASK_NOTE_LEAD) && best.is_none_or(|(a, c, _)| (all, close[i]) > (a, c)) {
                    best = Some((all, close[i], i));
                }
            }
        }
        let (status, answer, passages) = match best {
            Some((all, close, i)) if all || (close >= ASK_NOTE_ANSWER && most[i]) => (AskStatus::Found, found.hits[i].text.clone(), vec![found.hits[i].clone()]),
            Some((_, _, i)) => (AskStatus::WeakMatch, format!("Not recorded as a fact. The closest note: {}", found.hits[i].text), vec![found.hits[i].clone()]),
            None => (AskStatus::NotRecorded, "Not recorded.".to_string(), vec![]),
        };
        let via = if passages.is_empty() { Via::Nothing } else { Via::Search };
        let score = best.map_or(0.0, |b| b.1);
        Ok(Asked { status, answer, yes: None, subject, attribute: None, values: vec![], facts: vec![], held: vec![], passages, via, score })
    }
}
