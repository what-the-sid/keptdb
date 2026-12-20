//! The agent tools for KeptDB, and a Model Context Protocol server for them.
//!
//! The server keeps no state between requests: every request names what it
//! needs, and anything that spans calls (a snapshot, a version number, a write
//! number) is passed back to the agent as a plain value.

pub use keptdb_core::{date_to_ms, ms_to_date};
use keptdb_core::{Cardinality, Fact, NewFact, PassageHit, Resolution, Status, Store, StoreOptions, Trust};
use keptdb_extract::Model;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;
use keptdb_search::{Engine, Mode, Path_, SearchOptions, SearchStatus};
use serde_json::{json, Value};

pub struct Tools {
    pub engine: Engine,
    /// Wakes the background reader after a document is stored.
    reader: Option<Sender<()>>,
}

/// A proposed attribute this close in meaning to an existing one is treated
/// as a duplicate. Measured with `potion-base-8M`: at 0.60, 13 of 14 reworded
/// duplicates were caught and none of 12 new attributes was blocked.
const SAME_ATTRIBUTE: f32 = 0.60;

/// Start a thread that reads stored documents for facts. It has its own
/// connection to the database, so tool calls are answered while it works.
///
/// The model is large, so it is loaded only when a document is waiting and
/// dropped again after 30 seconds with nothing to read. When the sender is
/// dropped the thread finishes what is waiting and ends.
pub fn spawn_reader(
    database: PathBuf,
    make_model: impl Fn() -> Result<Box<dyn Model>, String> + Send + 'static,
) -> (Sender<()>, JoinHandle<()>) {
    let (wake, woken) = channel::<()>();
    let handle = std::thread::spawn(move || {
        let run = || -> Result<(), String> {
            let mut store = Store::open(&database).map_err(err)?;
            let mut model: Option<Box<dyn Model>> = None;
            loop {
                while keptdb_extract::pending(&store).map_err(err)? > 0 {
                    if model.is_none() {
                        model = Some(make_model()?);
                    }
                    keptdb_extract::run_pending(&mut store, model.as_deref().unwrap(), 4, 0.0)?;
                }
                match woken.recv_timeout(Duration::from_secs(30)) {
                    Ok(()) => {}
                    Err(RecvTimeoutError::Timeout) => model = None,
                    Err(RecvTimeoutError::Disconnected) => {
                        if keptdb_extract::pending(&store).map_err(err)? == 0 {
                            return Ok(());
                        }
                    }
                }
            }
        };
        if let Err(e) = run() {
            eprintln!("keptdb: the background reader stopped: {e}");
        }
    });
    (wake, handle)
}

type ToolResult = Result<Value, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn text<'a>(args: &'a Value, name: &str) -> Result<&'a str, String> {
    args.get(name).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or_else(|| format!("missing '{name}'"))
}

fn opt<'a>(args: &'a Value, name: &str) -> Option<&'a str> {
    args.get(name).and_then(Value::as_str)
}

fn number(args: &Value, name: &str) -> Option<i64> {
    args.get(name).and_then(Value::as_i64)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// A time argument: a date string, or a number of milliseconds since 1970.
fn time(args: &Value, name: &str) -> Result<Option<i64>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_i64().map(Some).ok_or_else(|| format!("'{name}' must be a whole number")),
        Some(Value::String(s)) => date_to_ms(s).map(Some).ok_or_else(|| format!("'{name}' must be a date like 2026-03-14")),
        Some(_) => Err(format!("'{name}' must be a date like 2026-03-14")),
    }
}

fn show_time(t: i64) -> Value {
    // Calendar times are shown as dates; a caller's own small numbers are left as they are.
    match keptdb_core::show_time(t).parse::<i64>() {
        Ok(number) => json!(number),
        Err(_) => json!(keptdb_core::show_time(t)),
    }
}

fn fact_json(f: &Fact) -> Value {
    json!({
        "id": f.id, "subject": f.subject, "attribute": f.attribute, "value": f.value,
        "valid_from": show_time(f.valid_from), "valid_to": f.valid_to.map(show_time),
        "trust": f.trust.as_str(), "source": f.source, "write": f.recorded_at, "rule": f.rule,
        "held": f.held,
    })
}

/// "src/export.ts changed", for each linked file that changed or is gone.
fn stale_json(stale: &[keptdb_core::Stale]) -> Value {
    json!(stale.iter().map(|s| s.describe()).collect::<Vec<_>>())
}

fn status(s: Status) -> &'static str {
    match s {
        Status::Found => "found",
        Status::NotRecorded => "not_recorded",
        Status::Conflicting => "conflicting",
    }
}

/// The tool definitions, in the shape `tools/list` returns.
pub fn definitions() -> Value {
    let s = |d: &str| json!({ "type": "string", "description": d });
    let i = |d: &str| json!({ "type": "integer", "description": d });
    let when = |d: &str| json!({ "type": ["string", "integer"], "description": format!("{d} A date like 2026-03-14, or milliseconds since 1970.") });
    let tool = |name: &str, description: &str, properties: Value, required: Value| {
        json!({ "name": name, "description": description,
                "inputSchema": { "type": "object", "properties": properties, "required": required } })
    };
    json!([
        tool("store",
            "Save something to memory. Either a document (give 'name' and 'text', or 'file' to read a PDF or text file from disk; storing the same name again adds a new version) or a single fact (give 'subject', 'attribute' and 'value'). A fact's attribute must be in the catalogue: to add one, also pass 'cardinality'. Always say where the information came from in 'source'.",
            json!({
                "name": s("Document name, for example 'notes/meeting-2026-03-14'."),
                "text": s("Document text. Paragraphs separated by blank lines become separate passages."),
                "file": s("In place of 'text': the path of a PDF or plain text file to read and store, for example 'docs/handbook.pdf'. A PDF is read page by page, and search results from it carry the page number. Scanned pages have no text to read. Without 'name', the file's name is used."),
                "subject": s("Who or what the fact is about, for example 'Asha' or 'Project Orion'."),
                "attribute": s("What kind of fact, in snake_case, for example 'lives_in'."),
                "value": s("The value, for example 'Pune'."),
                "valid_from": when("When the fact became true. Defaults to now."),
                "cardinality": { "type": "string", "enum": ["one", "many"], "description": "Only when adding a new attribute: 'one' if a subject has a single value at a time (a newer value replaces the older), 'many' if values accumulate." },
                "definition": s("Only when adding a new attribute: one line saying what it means."),
                "new_attribute": { "type": "boolean", "description": "Only after being told a new attribute looks like an existing one: true to add it anyway." },
                "files": { "type": "array", "items": { "type": "string" }, "description": "For a document about code: the files it describes, as paths inside the project. Paths written in the text are linked by themselves. When a linked file later changes or is removed, the note comes back marked 'may_be_out_of_date'." },
                "read_from": { "description": "For a fact that a file in the project states (a port, a version, a tool name in a config file): the file's path, or {file, pattern} where the pattern's first group captures the value. The fact is then re-read from the file before every answer, so it cannot go stale. With only a path, the pattern is worked out from the value, which must appear exactly once in the file." },
                "source": s("Where this came from: a conversation, file, URL or tool."),
                "trust": { "type": "string", "enum": ["user", "document", "tool", "web", "agent"], "description": "Who asserted it. A lower-trust source cannot replace a higher-trust fact; it is held as a conflict instead. Defaults to 'agent'." },
            }), json!([])),
        tool("search",
            "Find passages in stored documents by keywords or meaning. Returns a status: 'found', 'weak_match' (results are leads, not answers) or 'not_recorded' (nothing relevant is stored; say so, do not guess).",
            json!({
                "query": s("What to look for, in plain words."),
                "limit": i("Maximum number of passages. Default 5."),
                "mode": { "type": "string", "enum": ["auto", "keyword", "semantic", "hybrid"], "description": "Default 'auto': keywords first, meaning when keywords are not enough." },
                "max_tokens": i("Rough cap on the size of the returned text. Default 2000."),
            }), json!(["query"])),
        tool("grep",
            "Find passages containing an exact piece of text (case-insensitive), such as a name, an id or a code.",
            json!({ "text": s("The exact text to find."), "limit": i("Maximum number of passages. Default 10.") }), json!(["text"])),
        tool("read",
            "Return a stored document in full, or one earlier version of it.",
            json!({
                "name": s("Document name."),
                "version": i("Version number. Default: the current version."),
                "max_tokens": i("Rough cap on the size of the returned text. Default 4000."),
            }), json!(["name"])),
        tool("fact",
            "Look up what is true now for a subject and attribute. Status is 'found', 'not_recorded' (nothing is known; say so) or 'conflicting' (a lower-trust source disputes the value; mention the dispute). Each value comes with its source and the rule that produced it.",
            json!({ "subject": s("Who or what."), "attribute": s("Which attribute. Omit to list the attributes in the catalogue.") }), json!([])),
        tool("ask",
            "Answer a question in plain words from the stored facts, for example 'is Maya vegan now?' or 'what was Acme's plan last year?'. Finds the subject, the attribute and any date in the question, with no language model. Returns 'answer' (a sentence), 'yes' for a yes-or-no question, 'values', and the facts behind it. Status is 'found', 'conflicting', 'not_recorded', 'weak_match' (the closest note, as a lead) or 'unclear' (the subject is known but not what is asked; the answer lists what is known). Use it for a quick direct question; use 'fact' and 'timeline' when you know the exact subject and attribute.",
            json!({ "question": s("The question, in plain words."), "now": when("Treat this as the current time. Default: now."),
                "after": { "type": "object", "description": "For a follow-up question: the 'subject' and 'attribute' of the answer before. Then 'and in February?' or 'what about her allergies?' is understood.", "properties": { "subject": { "type": "string" }, "attribute": { "type": "string" } } },
                "means": s("Teach the wording: the attribute this question is about. Use it after an 'unclear' answer when you know which attribute was meant; the words are remembered, so the same wording works next time without it.") }), json!(["question"])),
        tool("timeline",
            "The history of a subject and attribute: every value with the period it was true. Pass 'at' for the value true at one point in time, or 'as_of_write' for what memory held after a given write number.",
            json!({
                "subject": s("Who or what."), "attribute": s("Which attribute."),
                "at": when("Return only the value true at this time."),
                "as_of_write": i("Return what was believed after this write number."),
            }), json!(["subject", "attribute"])),
        tool("resolve",
            "Settle a disputed fact. With no arguments, lists the open disputes: for each, the believed fact and the held one. With 'held_id' and 'accept', settles one: accept=true makes the held value the believed one, accept=false keeps the current value. Only settle a dispute when the user has said which value is right.",
            json!({ "held_id": i("The id of the held fact, from the list."), "accept": { "type": "boolean", "description": "true to believe the held value, false to keep the current one." } }), json!([])),
        tool("undo",
            "Take back an earlier write. With no arguments, lists the most recent writes with their numbers. With 'write', undoes that put, retraction or alias; undoing an alias separates two names that were filed as one subject. The log keeps the undone write.",
            json!({ "write": i("The write number to undo.") }), json!([])),
        tool("forget",
            "Permanently remove a document (all versions) or everything known about a subject. This cannot be undone. Use only when asked to forget or delete.",
            json!({ "name": s("Document name to remove."), "subject": s("Subject whose facts to remove.") }), json!([])),
    ])
}

impl Tools {
    pub fn new(engine: Engine) -> Tools {
        Tools { engine, reader: None }
    }

    /// Wake this reader whenever a document is stored.
    pub fn with_reader(mut self, wake: Sender<()>) -> Tools {
        self.reader = Some(wake);
        self
    }

    /// Run one tool. `Err` is a message the agent can act on.
    pub fn call(&mut self, name: &str, args: &Value) -> ToolResult {
        // Facts read from files are re-read first, so no tool answers with a
        // value the file has since changed. A failure here must not fail the call.
        let _ = self.engine.recheck(now_ms());
        match name {
            "store" => self.store(args),
            "search" => self.search(args),
            "grep" => self.grep(args),
            "read" => self.read(args),
            "fact" => self.fact(args),
            "ask" => self.ask(args),
            "timeline" => self.timeline(args),
            "forget" => self.forget(args),
            "resolve" => self.resolve(args),
            "undo" => self.undo(args),
            other => Err(format!("unknown tool '{other}'")),
        }
    }

    /// Run a tool, or one of two calls that only programs make: `define` an
    /// attribute, or `retract` a value. The language packages use this.
    /// Agents get the ten tools of [`Tools::call`].
    pub fn call_from_code(&mut self, name: &str, args: &Value) -> ToolResult {
        match name {
            "define" => {
                let attribute = text(args, "attribute")?;
                let many = args.get("many").and_then(Value::as_bool).unwrap_or(false);
                let cardinality = if many { Cardinality::Many } else { Cardinality::One };
                self.engine.store.define_attribute(attribute, cardinality, opt(args, "definition").unwrap_or("")).map_err(err)?;
                Ok(json!({ "defined": attribute, "cardinality": if many { "many" } else { "one" } }))
            }
            "retract" => {
                let (subject, attribute, value) = (text(args, "subject")?, text(args, "attribute")?, text(args, "value")?);
                let at = time(args, "at")?.unwrap_or_else(now_ms);
                let ended = self.engine.store.retract(subject, attribute, value, at).map_err(err)?;
                Ok(json!({ "ended": ended }))
            }
            "teach" => {
                let attribute = text(args, "attribute")?;
                let phrase = self.engine.teach(text(args, "wording")?, attribute, opt(args, "source").unwrap_or(""), now_ms()).map_err(err)?;
                Ok(json!({ "learned": phrase, "attribute": attribute }))
            }
            "unteach" => Ok(json!({ "forgotten": self.engine.store.forget_wording(text(args, "wording")?).map_err(err)? })),
            "stale" => Ok(json!(self.engine.store.stale_items(&self.engine.files_root).map_err(err)?.into_iter().map(|(item, stale)| json!({ "name": item, "because": stale_json(&stale) })).collect::<Vec<_>>())),
            "confirm" => {
                let name = text(args, "name")?;
                Ok(json!({ "name": name, "linked_files": self.engine.store.confirm_files(name, &self.engine.files_root.clone()).map_err(err)? }))
            }
            "probes" => Ok(json!(self.engine.store.probes().map_err(err)?.into_iter().map(|p| json!({ "subject": p.subject, "attribute": p.attribute, "file": p.path, "pattern": p.pattern, "could_not_check": p.problem() })).collect::<Vec<_>>())),
            "unprobe" => Ok(json!({ "removed": self.engine.store.detach_probe(text(args, "subject")?, text(args, "attribute")?).map_err(err)? })),
            "recheck" => Ok(json!(self.engine.recheck(now_ms()).map_err(err)?.into_iter().filter_map(|r| match r.outcome {
                keptdb_core::Checked::Changed { from, to, held } => Some(json!({ "subject": r.subject, "attribute": r.attribute, "file": r.path, "was": from, "now": to, "held": held })),
                _ => None,
            }).collect::<Vec<_>>())),
            "context" => {
                let chars = args.get("max_chars").and_then(Value::as_u64).map_or(keptdb_search::BRIEF_CHARS, |n| n as usize);
                Ok(json!(self.engine.context(text(args, "message")?, chars, time(args, "now")?.unwrap_or_else(now_ms)).map_err(err)?))
            }
            "suggest" => {
                let limit = args.get("limit").and_then(Value::as_u64).map_or(keptdb_search::SUGGESTIONS, |n| n as usize);
                let after = args.get("after").and_then(|a| Some((a.get("subject")?.as_str()?, a.get("attribute")?.as_str()?)));
                Ok(json!(self.engine.suggest(opt(args, "about").unwrap_or(""), limit, after, now_ms()).map_err(err)?))
            }
            "wordings" => Ok(json!(self.engine.store.wordings().map_err(err)?.into_iter().map(|(phrase, attribute, source)| json!({ "wording": phrase, "attribute": attribute, "source": source })).collect::<Vec<_>>())),
            _ => self.call(name, args),
        }
    }

    fn catalogue(&self) -> Result<Vec<Value>, String> {
        Ok(self.engine.store.attributes().map_err(err)?.into_iter().map(|(name, card, definition)| {
            json!({ "attribute": name, "cardinality": if card == Cardinality::One { "one" } else { "many" }, "definition": definition })
        }).collect())
    }

    /// A passage, with `may_be_out_of_date` when a file it is linked to changed or is gone.
    fn hit_json(&self, h: &PassageHit) -> Value {
        let mut hit = json!({ "item": h.item, "passage": h.position, "text": h.text });
        if let Ok(Some(page)) = self.engine.store.page_of(&h.item, h.position) {
            hit["page"] = json!(page);
        }
        match self.engine.stale(h) {
            Ok(stale) if !stale.is_empty() => hit["may_be_out_of_date"] = stale_json(&stale),
            _ => {}
        }
        hit
    }

    fn files(args: &Value) -> Vec<&str> {
        args.get("files").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
    }

    fn store(&mut self, args: &Value) -> ToolResult {
        let trust = Trust::parse(opt(args, "trust").unwrap_or("agent")).map_err(err)?;
        let source = opt(args, "source").unwrap_or("");
        if args.get("text").is_some() && args.get("file").is_some() {
            return Err("give 'text' or 'file', not both".into());
        }
        if args.get("text").is_some() || args.get("file").is_some() {
            let file = opt(args, "file");
            let name = match (opt(args, "name"), file) {
                (Some(name), _) => name,
                (None, Some(file)) => Path::new(file).file_name().and_then(|n| n.to_str()).ok_or("'file' must name a file")?,
                (None, None) => text(args, "name")?,
            };
            self.engine.store.check_files(&self.engine.files_root, &Self::files(args)).map_err(err)?;
            let opts = StoreOptions { trust, source, note: "" };
            let (stored, read) = match file {
                Some(file) => self.engine.store_file(name, file, opts).map(|(stored, read)| (stored, Some(read))).map_err(err)?,
                None => (self.engine.store_item(name, text(args, "text")?, opts).map_err(err)?, None),
            };
            let named = Self::files(args);
            let linked: Vec<String> = if named.is_empty() {
                self.engine.store.file_links(name).map_err(err)?.into_iter().map(|l| l.path).collect()
            } else {
                self.engine.link_files(name, &named).map_err(err)?
            };
            let facts = match &self.reader {
                Some(wake) => {
                    let _ = wake.send(());
                    "its new passages are being read for facts in the background"
                }
                None => "not read for facts: the server was started without --extract",
            };
            let mut reply = json!({
                "stored": "document", "name": name, "version": stored.version.number,
                "changed": stored.changed, "passages": stored.version.passages, "new_passages": stored.new_passages,
                "facts": facts, "linked_files": linked,
            });
            if let Some(pages) = read.as_ref().and_then(|r| r.pages) {
                reply["pages"] = json!(pages);
                let without = &read.as_ref().expect("checked").pages_without_text;
                if !without.is_empty() {
                    reply["pages_without_text"] = json!(without);
                    reply["note"] = json!("pages without text are probably scanned pictures or blank; nothing from them can be found");
                }
            }
            return Ok(reply);
        }
        let (subject, attribute, value) = (text(args, "subject")?, text(args, "attribute")?, text(args, "value")?);
        let store = &mut self.engine.store;
        if let Some(card) = opt(args, "cardinality") {
            let card = match card {
                "one" => Cardinality::One,
                "many" => Cardinality::Many,
                _ => return Err("'cardinality' must be 'one' or 'many'".into()),
            };
            let definition = opt(args, "definition").unwrap_or("");
            let is_new = store.cardinality(attribute).map_err(err)?.is_none();
            let insist = args.get("new_attribute").and_then(Value::as_bool).unwrap_or(false);
            // Spelling-based vectors cannot judge meaning, so the check needs a real embedding model.
            if is_new && !insist && !self.engine.embedder_name().starts_with("hash-") {
                if let Some((existing, score)) = self.engine.similar_attributes(attribute, definition).map_err(err)?.into_iter().next() {
                    if score >= SAME_ATTRIBUTE {
                        let meaning = self.engine.store.attributes().map_err(err)?.into_iter().find(|a| a.0 == existing).map(|a| a.2).unwrap_or_default();
                        return Err(format!(
                            "attribute '{attribute}' looks like the existing attribute '{existing}' ({meaning}); similarity {score:.2}. \
                             Store the fact under '{existing}' so that old and new values meet. If it really means something else, \
                             call store again with 'new_attribute': true."
                        ));
                    }
                }
            }
            self.engine.store.define_attribute(attribute, card, definition).map_err(err)?;
        } else if store.cardinality(attribute).map_err(err)?.is_none() {
            return Err(format!(
                "attribute '{attribute}' is not in the catalogue. Use one of the existing attributes if it fits: {}. \
                 Otherwise call store again with 'cardinality' ('one' or 'many') and a 'definition' to add it.",
                serde_json::to_string(&self.catalogue()?).map_err(err)?
            ));
        }
        let valid_from = time(args, "valid_from")?.unwrap_or_else(now_ms);
        let fact = self
            .engine
            .store
            .put_with(NewFact { subject, attribute, value, valid_from, trust, source })
            .map_err(err)?;
        let outcome = if fact.held {
            "held: a more trusted source says otherwise, so this was recorded as a conflict and is not believed"
        } else if fact.recorded_at < self.engine.store.last_seq().map_err(err)? {
            "already known: this restates an existing fact"
        } else {
            "recorded"
        };
        // 'read_from': from now on, read this fact from a file instead of trusting the copy.
        let mut reads = Value::Null;
        if let Some(from) = args.get("read_from") {
            let (file, pattern) = match from {
                Value::String(file) => (file.as_str(), None),
                other => (other.get("file").and_then(Value::as_str).ok_or("'read_from' needs a 'file'")?, other.get("pattern").and_then(Value::as_str)),
            };
            let root = self.engine.files_root.clone();
            let probe = self.engine.store.attach_probe(subject, attribute, file, pattern, &root, now_ms()).map_err(err)?;
            reads = json!({ "file": probe.path, "pattern": probe.pattern });
        }
        Ok(json!({ "stored": "fact", "outcome": outcome, "fact": fact_json(&fact), "read_from": reads }))
    }

    fn search(&mut self, args: &Value) -> ToolResult {
        let mode = match opt(args, "mode").unwrap_or("auto") {
            "auto" => Mode::Auto,
            "keyword" => Mode::Keyword,
            "semantic" => Mode::Semantic,
            "hybrid" => Mode::Hybrid,
            other => return Err(format!("unknown mode '{other}'")),
        };
        let opts = SearchOptions {
            limit: number(args, "limit").unwrap_or(5).clamp(1, 50) as usize,
            mode,
            budget_chars: number(args, "max_tokens").unwrap_or(2000).max(1) as usize * 4,
            ..Default::default()
        };
        let r = self.engine.search(text(args, "query")?, &opts).map_err(err)?;
        Ok(json!({
            "status": match r.status { SearchStatus::Found => "found", SearchStatus::WeakMatch => "weak_match", SearchStatus::NotRecorded => "not_recorded" },
            "matched_by": match r.path { Path_::Keyword => "keywords", Path_::Semantic => "meaning", Path_::Hybrid => "keywords and meaning" },
            "results": r.hits.iter().map(|h| self.hit_json(h)).collect::<Vec<_>>(),
            "more_available": r.truncated,
        }))
    }

    fn grep(&mut self, args: &Value) -> ToolResult {
        let limit = number(args, "limit").unwrap_or(10).clamp(1, 100) as usize;
        let hits = self.engine.store.grep(text(args, "text")?, limit + 1).map_err(err)?;
        Ok(json!({
            "status": if hits.is_empty() { "not_recorded" } else { "found" },
            "results": hits.iter().take(limit).map(|h| self.hit_json(h)).collect::<Vec<_>>(),
            "more_available": hits.len() > limit,
        }))
    }

    fn read(&mut self, args: &Value) -> ToolResult {
        let name = text(args, "name")?;
        let store = &self.engine.store;
        let stale = store.stale_files(name, None, &self.engine.files_root).map_err(err)?;
        let Some(current) = store.read_item(name).map_err(err)? else {
            return Ok(json!({ "status": "not_recorded", "name": name, "known_documents": store.items().map_err(err)? }));
        };
        let history = store.item_history(name).map_err(err)?;
        let version = number(args, "version").unwrap_or(history.len() as i64);
        let mut body = if version == history.len() as i64 { current } else { store.read_version(name, version).map_err(err)? };
        let budget = number(args, "max_tokens").unwrap_or(4000).max(1) as usize * 4;
        let truncated = body.len() > budget;
        if truncated {
            let mut cut = budget;
            while !body.is_char_boundary(cut) {
                cut -= 1;
            }
            body.truncate(cut);
        }
        let info = history.iter().find(|v| v.number == version);
        Ok(json!({
            "status": "found", "name": name, "version": version, "latest_version": history.len(),
            "source": info.map(|v| v.source.clone()), "trust": info.map(|v| v.trust.as_str()),
            "text": body, "truncated": truncated,
            "linked_files": store.file_links(name).map_err(err)?.into_iter().map(|l| l.path).collect::<Vec<_>>(),
            "may_be_out_of_date": stale_json(&stale),
        }))
    }

    fn fact(&mut self, args: &Value) -> ToolResult {
        let (Some(subject), Some(attribute)) = (opt(args, "subject"), opt(args, "attribute")) else {
            let waiting = keptdb_extract::pending(&self.engine.store).map_err(err)?;
            return Ok(json!({ "catalogue": self.catalogue()?, "documents_waiting_to_be_read_for_facts": waiting }));
        };
        let store = &self.engine.store;
        if store.cardinality(attribute).map_err(err)?.is_none() {
            return Ok(json!({ "status": "not_recorded", "note": format!("'{attribute}' is not an attribute in the catalogue"), "catalogue": self.catalogue()? }));
        }
        let mut answer = store.fact(subject, attribute).map_err(err)?;
        // "Asha" when the store knows "Asha Rao": answer for the one subject the name fits, and say so.
        let mut matched = None;
        if answer.status == Status::NotRecorded {
            if let keptdb_extract::Linking::One(known) = keptdb_extract::find_subject(store, subject).map_err(err)? {
                answer = store.fact(&known, attribute).map_err(err)?;
                matched = Some(known);
            }
        }
        let key = keptdb_core::norm(matched.as_deref().unwrap_or(subject));
        let probe = store.probes().map_err(err)?.into_iter().find(|p| keptdb_core::norm(&p.subject) == key && p.attribute == attribute);
        let disputes: Vec<Value> = store
            .conflicts()
            .map_err(err)?
            .iter()
            .filter(|c| answer.facts.iter().any(|f| f.id == c.current))
            .filter_map(|c| store.get(c.held).ok())
            .map(|f| fact_json(&f))
            .collect();
        Ok(json!({
            "status": status(answer.status), "subject": subject, "attribute": attribute,
            "answered_for_subject": matched,
            "values": answer.values(),
            "facts": answer.facts.iter().map(fact_json).collect::<Vec<_>>(),
            "disputed_by": disputes,
            "read_from": probe.as_ref().map(|p| p.path.clone()),
            "could_not_check": probe.as_ref().and_then(|p| p.problem()),
        }))
    }

    fn ask(&mut self, args: &Value) -> ToolResult {
        // 'means' teaches the wording first: "boss" means the attribute manager.
        let mut learned = None;
        if let Some(attribute) = opt(args, "means") {
            learned = Some(self.engine.teach(text(args, "question")?, attribute, opt(args, "source").unwrap_or("ask"), now_ms()).map_err(err)?);
        }
        // 'after' carries the subject and attribute of the answer before, for a follow-up question.
        let after = args.get("after").filter(|a| a.is_object());
        let previous = after.and_then(|a| a.get("subject").and_then(Value::as_str)).map(|subject| (subject, after.and_then(|a| a.get("attribute").and_then(Value::as_str))));
        let asked = self.engine.ask_after(text(args, "question")?, time(args, "now")?.unwrap_or_else(now_ms), previous).map_err(err)?;
        let status = match asked.status {
            keptdb_search::AskStatus::Found => "found",
            keptdb_search::AskStatus::NotRecorded => "not_recorded",
            keptdb_search::AskStatus::Conflicting => "conflicting",
            keptdb_search::AskStatus::WeakMatch => "weak_match",
            keptdb_search::AskStatus::Unclear => "unclear",
        };
        let via = match asked.via {
            keptdb_search::Via::Name => "name",
            keptdb_search::Via::Value => "value",
            keptdb_search::Via::Taught => "taught",
            keptdb_search::Via::Context => "context",
            keptdb_search::Via::Description => "description",
            keptdb_search::Via::Meaning => "meaning",
            keptdb_search::Via::Search => "search",
            keptdb_search::Via::Nothing => "nothing",
        };
        // Other questions the store can answer about the same subject.
        let also_ask = match (&asked.subject, &asked.attribute) {
            (Some(subject), Some(attribute)) => self.engine.suggest(subject, 3, Some((subject, attribute)), time(args, "now")?.unwrap_or_else(now_ms)).map_err(err)?,
            _ => Vec::new(),
        };
        Ok(json!({
            "also_ask": also_ask,
            "status": status, "answer": asked.answer, "yes": asked.yes, "subject": asked.subject, "learned": learned,
            "attribute": asked.attribute, "values": asked.values, "via": via,
            "facts": asked.facts.iter().map(fact_json).collect::<Vec<_>>(),
            "held": asked.held.iter().map(fact_json).collect::<Vec<_>>(),
            "passages": asked.passages.iter().map(|p| p.text.clone()).collect::<Vec<_>>(),
            "may_be_out_of_date": stale_json(&asked.passages.iter().flat_map(|p| self.engine.stale(p).unwrap_or_default()).collect::<Vec<_>>()),
        }))
    }

    fn timeline(&mut self, args: &Value) -> ToolResult {
        let (subject, attribute) = (text(args, "subject")?, text(args, "attribute")?);
        let store = &self.engine.store;
        let answer = if let Some(at) = time(args, "at")? {
            store.fact_at(subject, attribute, at)
        } else if let Some(seq) = number(args, "as_of_write") {
            store.believed_at(seq, subject, attribute)
        } else {
            let facts: Vec<Value> = store.history(subject, attribute).map_err(err)?.iter().map(fact_json).collect();
            return Ok(json!({ "status": if facts.is_empty() { "not_recorded" } else { "found" }, "history": facts }));
        }
        .map_err(err)?;
        Ok(json!({ "status": status(answer.status), "values": answer.values(), "facts": answer.facts.iter().map(fact_json).collect::<Vec<_>>() }))
    }

    fn forget(&mut self, args: &Value) -> ToolResult {
        match (opt(args, "name"), opt(args, "subject")) {
            (Some(name), None) => Ok(match self.engine.store.forget_item(name).map_err(err)? {
                Some(n) => json!({ "forgotten": "document", "name": name, "passages_removed": n }),
                None => json!({ "status": "not_recorded", "name": name }),
            }),
            (None, Some(subject)) => {
                let n = self.engine.store.forget_subject(subject).map_err(err)?;
                Ok(json!({ "forgotten": "subject", "subject": subject, "writes_removed": n }))
            }
            _ => Err("give exactly one of 'name' (a document) or 'subject'".into()),
        }
    }

    fn resolve(&mut self, args: &Value) -> ToolResult {
        let store = &mut self.engine.store;
        let Some(held) = number(args, "held_id") else {
            let mut open = Vec::new();
            for c in store.conflicts().map_err(err)? {
                open.push(json!({ "held_id": c.held, "believed": fact_json(&store.get(c.current).map_err(err)?), "held": fact_json(&store.get(c.held).map_err(err)?) }));
            }
            return Ok(json!({ "open_disputes": open }));
        };
        let accept = args.get("accept").and_then(Value::as_bool).ok_or("missing 'accept' (true or false)")?;
        let answer = store.resolve_conflict(held, if accept { Resolution::AcceptHeld } else { Resolution::KeepCurrent }).map_err(err)?;
        Ok(json!({ "resolved": true, "status": status(answer.status), "values": answer.values(), "facts": answer.facts.iter().map(fact_json).collect::<Vec<_>>() }))
    }

    fn undo(&mut self, args: &Value) -> ToolResult {
        let store = &mut self.engine.store;
        let Some(write) = number(args, "write") else {
            let log = store.log().map_err(err)?;
            let recent: Vec<Value> = log.iter().rev().take(20).map(|e| json!({ "write": e.seq, "kind": e.kind, "what": e.summary, "undone": e.undone })).collect();
            return Ok(json!({ "recent_writes": recent }));
        };
        store.undo(write).map_err(err)?;
        Ok(json!({ "undone": write }))
    }

    /// Answer one JSON-RPC message. Returns `None` for notifications.
    pub fn handle(&mut self, request: &Value) -> Option<Value> {
        let id = request.get("id").cloned()?;
        let method = request.get("method").and_then(Value::as_str).unwrap_or("");
        let params = request.get("params").cloned().unwrap_or(json!({}));
        let result = match method {
            // Older clients open with this; newer ones may skip it.
            "initialize" => Ok(json!({
                "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "keptdb", "version": env!("CARGO_PKG_VERSION") },
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": definitions() })),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let (body, failed) = match self.call(name, &args) {
                    Ok(v) => (v.to_string(), false),
                    Err(message) => (message, true),
                };
                Ok(json!({ "content": [{ "type": "text", "text": body }], "isError": failed }))
            }
            other => Err(json!({ "code": -32601, "message": format!("method '{other}' is not supported") })),
        };
        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
        })
    }
}
