//! Memory delivered without being asked for.
//!
//! Agents rarely call a memory tool on their own, so a store that waits to
//! be asked is mostly not read. These two calls are made for hooks, which
//! run at fixed moments and put their output in front of the model:
//!
//! - `brief`, at the start of a session: what is currently true, what is
//!   disputed, and which notes exist, within a size limit.
//! - `recall`, on each message: what the store holds about that message,
//!   and nothing at all unless it is confident. Text in the context that
//!   does not help makes a model worse, so silence is the normal result.

use crate::{AskStatus, Engine, Result, SearchOptions, SearchStatus};
use keptdb_core::Fact;

/// Default size of a brief, in characters. About four make one token.
pub const BRIEF_CHARS: usize = 1_600;
/// Most that `recall` adds to one message, in characters.
pub const RECALL_CHARS: usize = 800;
/// A note is recalled by meaning only at or above this similarity. Higher
/// than search's own bar: nobody asked for this text.
pub const RECALL_NOTE: f32 = 0.45;
/// Only the start of a long message is looked up; the rest is usually pasted material.
const RECALL_READS: usize = 400;

fn current(facts: Vec<Fact>) -> Vec<Fact> {
    facts.into_iter().filter(|f| f.valid_to.is_none() && !f.held).collect()
}

fn clip(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        return text;
    }
    let cut: String = text.chars().take(max).collect();
    format!("{}…", cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head))
}

impl Engine {
    /// What a session should know before it starts, within `max_chars`.
    /// Empty when nothing is stored. Subjects written to most recently come
    /// first, so what is cut off is the oldest.
    pub fn brief(&self, max_chars: usize) -> Result<String> {
        let mut subjects: Vec<(i64, String, Vec<Fact>)> = Vec::new();
        for key in self.store.subjects()? {
            let facts = current(self.store.about(&key)?);
            if let Some(latest) = facts.iter().map(|f| f.recorded_at).max() {
                subjects.push((latest, facts[0].subject.clone(), facts));
            }
        }
        subjects.sort_by_key(|(latest, _, _)| std::cmp::Reverse(*latest));
        let notes = self.store.items()?;
        let conflicts = self.store.conflicts()?;
        if subjects.is_empty() && notes.is_empty() {
            return Ok(String::new());
        }

        let mut out = String::from("Project memory (keptdb). Recorded earlier; check against the code before relying on a detail.\n");
        // Disputes first: they are the lines most worth a person's attention.
        for c in &conflicts {
            let (kept, held) = (self.store.get(c.current)?, self.store.get(c.held)?);
            out.push_str(&format!(
                "Disputed: {} {} is {} ({}), but {} says {}. Not settled.\n",
                kept.subject,
                kept.attribute,
                kept.value,
                kept.trust.as_str(),
                if held.source.is_empty() { held.trust.as_str() } else { &held.source },
                held.value
            ));
        }
        for (item, stale) in self.store.stale_items(&self.files_root)?.iter().take(5) {
            out.push_str(&format!("May be out of date: {item} ({}).\n", stale.iter().map(|s| s.describe()).collect::<Vec<_>>().join(", ")));
        }
        for probe in self.store.probes()? {
            if let Some(problem) = probe.problem() {
                out.push_str(&format!("Could not re-check {} {}: {problem}. The recorded value may be wrong.\n", probe.subject, probe.attribute));
            }
        }
        let mut left_out = 0;
        for (_, subject, facts) in &subjects {
            let mut by_attribute: Vec<(String, Vec<String>)> = Vec::new();
            for f in facts {
                match by_attribute.iter_mut().find(|(a, _)| *a == f.attribute) {
                    Some((_, values)) => values.push(f.value.clone()),
                    None => by_attribute.push((f.attribute.clone(), vec![f.value.clone()])),
                }
            }
            let line = format!("{subject}: {}\n", by_attribute.iter().map(|(a, v)| format!("{a} = {}", v.join(", "))).collect::<Vec<_>>().join("; "));
            if out.len() + line.len() > max_chars.saturating_sub(160) {
                left_out += 1;
            } else {
                out.push_str(&line);
            }
        }
        if left_out > 0 {
            out.push_str(&format!("({left_out} more subjects are stored.)\n"));
        }
        if !notes.is_empty() {
            let mut line = String::from("Notes:");
            let mut shown = 0;
            for name in &notes {
                if out.len() + line.len() + name.len() + 2 > max_chars.saturating_sub(90) {
                    break;
                }
                line.push_str(if shown == 0 { " " } else { ", " });
                line.push_str(name);
                shown += 1;
            }
            if shown < notes.len() {
                line.push_str(&format!(" and {} more", notes.len() - shown));
            }
            out.push_str(&line);
            out.push('\n');
        }
        out.push_str("For history, reasons or a note's text, use the keptdb tools (ask, read, timeline).\n");
        Ok(out)
    }

    /// A recalled note, with a warning when a file it describes has changed.
    fn note_line(&self, hit: &keptdb_core::PassageHit) -> Result<String> {
        let stale = self.stale(hit)?;
        let warning = if stale.is_empty() {
            String::new()
        } else {
            format!(" [May be out of date: {} since this was written. Check the file.]", stale.iter().map(|s| s.describe()).collect::<Vec<_>>().join(", "))
        };
        let page = self.store.page_of(&hit.item, hit.position)?.map(|p| format!(", page {p}")).unwrap_or_default();
        Ok(format!("Note {}{page}: {}{warning}", hit.item, clip(&hit.text, 300)))
    }

    /// What the store holds about a message, or `None`. It answers only when
    /// the message names a stored subject and something recorded about it,
    /// or when a note is close in meaning; a guess is never returned.
    pub fn recall(&self, message: &str, now: i64) -> Result<Option<String>> {
        let message: String = strip_code(message).chars().take(RECALL_READS).collect();
        if message.split_whitespace().count() < 2 {
            return Ok(None);
        }
        let mut lines: Vec<String> = Vec::new();
        let asked = self.ask(&message, now)?;
        let mut seen = None;
        if matches!(asked.status, AskStatus::Found | AskStatus::Conflicting) {
            if !asked.facts.is_empty() {
                // A yes or no belongs to a question; this message may not be one.
                let answer = asked.answer.trim_start_matches("Yes. ").trim_start_matches("No. ");
                lines.push(clip(answer, 300));
            } else if let Some(hit) = asked.passages.first() {
                seen = Some(hit.passage_id);
                lines.push(self.note_line(hit)?);
            }
        }
        // Notes close in meaning. Keyword-only stores get these just when every word matches.
        // One note only: the status describes the best match, and the ones after it are often unrelated.
        let opts = SearchOptions { limit: 1, budget_chars: 700, weak_below: RECALL_NOTE, ..SearchOptions::default() };
        let found = self.search(&message, &opts)?;
        if found.status == SearchStatus::Found {
            for hit in found.hits.iter().filter(|h| Some(h.passage_id) != seen) {
                lines.push(self.note_line(hit)?);
            }
        }
        if lines.is_empty() {
            return Ok(None);
        }
        let mut out = String::from("From project memory (keptdb), recorded earlier; check before relying on it:\n");
        for line in lines {
            if out.len() + line.len() + 3 > RECALL_CHARS {
                break;
            }
            out.push_str(&format!("- {line}\n"));
        }
        Ok(Some(out))
    }
}

impl Engine {
    /// What is stored that bears on a request, as text to put in front of a
    /// language model. For a request that is not a lookup ("help me find
    /// recipes for Maya"): everything currently believed about the subject
    /// it names, then the notes that fit. Empty when nothing is known.
    ///
    /// KeptDB does not write the reply. This is the part of the prompt that
    /// stops the model from guessing or using what is out of date.
    pub fn context(&self, message: &str, max_chars: usize, now: i64) -> Result<String> {
        let mut out = String::new();
        let subject = self.ask(message, now)?.subject;
        if let Some(subject) = &subject {
            let mut facts = current(self.store.about(subject)?);
            facts.sort_by(|a, b| (&a.attribute, a.id).cmp(&(&b.attribute, b.id))); // the same order every time
            if !facts.is_empty() {
                out.push_str(&format!("Known about {}:\n", facts[0].subject));
                let mut seen: Vec<&str> = Vec::new();
                for fact in &facts {
                    if seen.contains(&fact.attribute.as_str()) {
                        continue;
                    }
                    seen.push(&fact.attribute);
                    let values: Vec<&str> = facts.iter().filter(|f| f.attribute == fact.attribute).map(|f| f.value.as_str()).collect();
                    out.push_str(&format!("- {}: {}\n", fact.attribute.replace(['_', '-'], " "), values.join(", ")));
                }
                for c in self.store.conflicts()? {
                    let (kept, held) = (self.store.get(c.current)?, self.store.get(c.held)?);
                    if facts.iter().any(|f| f.id == kept.id) {
                        out.push_str(&format!("- Unconfirmed, do not rely on it: {} {} ({})\n", held.attribute.replace(['_', '-'], " "), held.value, held.source));
                    }
                }
            }
        }
        // Notes: the ones search is confident of, and the ones that name the subject.
        let opts = SearchOptions { limit: 3, budget_chars: 900, weak_below: RECALL_NOTE, ..SearchOptions::default() };
        let found = self.search(&strip_code(message), &opts)?;
        let name = subject.as_deref().map(str::to_lowercase);
        let mut notes = Vec::new();
        for (i, hit) in found.hits.iter().enumerate() {
            let names_subject = name.as_ref().is_some_and(|n| hit.text.to_lowercase().contains(n) || hit.item.to_lowercase().contains(n));
            if (found.status == SearchStatus::Found && i == 0) || names_subject {
                notes.push(self.note_line(hit)?);
            }
        }
        if !notes.is_empty() {
            out.push_str("Notes:\n");
            for note in notes {
                out.push_str(&format!("- {note}\n"));
            }
        }
        Ok(clip_lines(&out, max_chars))
    }
}

/// Whole lines of a text, up to a number of characters.
fn clip_lines(text: &str, max: usize) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if out.chars().count() + line.chars().count() + 1 > max {
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim_end().to_string()
}

/// A message without its fenced code blocks: those are material, not the request.
fn strip_code(message: &str) -> String {
    message.split("```").step_by(2).collect::<Vec<_>>().join(" ")
}
