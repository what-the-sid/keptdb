//! The interface apps use from Swift and Kotlin, generated with UniFFI.
//!
//! One object, [`Memory`], with typed calls. Three things here exist for
//! phones in particular:
//!
//! - **Declared limits.** The app says how much download and memory it will
//!   allow and how slow a search may be. [`Memory::status`] says which level
//!   of search that buys and what was left out, so behaviour is predictable.
//! - **A model the app controls.** Nothing is downloaded until
//!   [`Memory::download_model`] is called. Until then search is by keyword.
//! - **Memory given back.** The model is loaded on the first search that
//!   needs it and dropped after a period without one, or at once with
//!   [`Memory::release_memory`].

mod plan;

pub use plan::{plan, Level, Limits, Plan, MODEL_MEMORY_MB};

use keptdb_core as core;
use keptdb_search::download::{self, DownloadError, ModelSpec, ModelState as DiskState, HUGGING_FACE};
use keptdb_search::{Engine, Mode, Model2Vec, Path_, SearchOptions, SearchStatus};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

uniffi::setup_scaffolding!();

#[derive(Debug, uniffi::Error)]
pub enum KeptError {
    /// The request cannot be carried out as given; the message says why.
    Invalid { message: String },
    /// The attribute is not in the catalogue. Define it first.
    UnknownAttribute { attribute: String },
    Storage { message: String },
    /// A download failed; calling again continues it.
    Network { message: String },
    /// A download was stopped by the listener; calling again continues it.
    Cancelled,
}

impl std::fmt::Display for KeptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeptError::Invalid { message } | KeptError::Storage { message } | KeptError::Network { message } => f.write_str(message),
            KeptError::UnknownAttribute { attribute } => write!(f, "attribute '{attribute}' is not in the catalogue"),
            KeptError::Cancelled => f.write_str("the download was cancelled"),
        }
    }
}

impl std::error::Error for KeptError {}

impl From<core::Error> for KeptError {
    fn from(e: core::Error) -> Self {
        match e {
            core::Error::UnknownAttribute(attribute) => KeptError::UnknownAttribute { attribute },
            core::Error::Invalid(message) => KeptError::Invalid { message },
            core::Error::Storage(e) => KeptError::Storage { message: e.to_string() },
        }
    }
}

fn storage(e: impl std::fmt::Display) -> KeptError {
    KeptError::Storage { message: e.to_string() }
}

type Result<T> = std::result::Result<T, KeptError>;

/// Who asserted something. A less trusted source cannot replace a more
/// trusted one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Trust {
    User,
    Document,
    Tool,
    Web,
    Agent,
}

impl From<Trust> for core::Trust {
    fn from(t: Trust) -> Self {
        match t {
            Trust::User => core::Trust::User,
            Trust::Document => core::Trust::Document,
            Trust::Tool => core::Trust::Tool,
            Trust::Web => core::Trust::Web,
            Trust::Agent => core::Trust::Agent,
        }
    }
}

impl From<core::Trust> for Trust {
    fn from(t: core::Trust) -> Self {
        match t {
            core::Trust::User => Trust::User,
            core::Trust::Document => Trust::Document,
            core::Trust::Tool => Trust::Tool,
            core::Trust::Web => Trust::Web,
            core::Trust::Agent => Trust::Agent,
        }
    }
}

/// Whether a subject has one value at a time for an attribute, or many.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Cardinality {
    One,
    Many,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Status {
    Found,
    /// Nothing is stored. This is an answer, not an error.
    NotRecorded,
    /// A value is believed, and a less trusted source disputes it.
    Conflicting,
    /// Search only: the results are leads, not answers.
    WeakMatch,
}

/// Times are milliseconds since 1970.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Fact {
    pub id: i64,
    pub subject: String,
    pub attribute: String,
    pub value: String,
    pub valid_from: i64,
    /// `None` while the fact is still true.
    pub valid_to: Option<i64>,
    /// The number of the write that recorded it; pass it to `undo`.
    pub write: i64,
    pub trust: Trust,
    pub source: String,
    /// True for a claim that was recorded but is not believed.
    pub held: bool,
    /// The rule that produced this fact's state, in words.
    pub rule: String,
}

impl From<core::Fact> for Fact {
    fn from(f: core::Fact) -> Self {
        Fact {
            id: f.id,
            subject: f.subject,
            attribute: f.attribute,
            value: f.value,
            valid_from: f.valid_from,
            valid_to: f.valid_to,
            write: f.recorded_at,
            trust: f.trust.into(),
            source: f.source,
            held: f.held,
            rule: f.rule,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Answer {
    pub status: Status,
    pub facts: Vec<Fact>,
}

/// A believed fact and a held claim that disagrees with it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Dispute {
    pub believed: Fact,
    pub held: Fact,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WriteEntry {
    pub number: i64,
    pub kind: String,
    pub summary: String,
    pub undone: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StoredDocument {
    pub version: i64,
    pub passages: u32,
    /// Passages whose text was not already stored.
    pub new_passages: u32,
    /// False when the text equalled the current version.
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Passage {
    pub document: String,
    pub position: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SearchResult {
    pub status: Status,
    pub passages: Vec<Passage>,
    /// True when the embedding model ran for this search.
    pub used_model: bool,
    /// Time spent searching, not counting a model load.
    pub millis: f64,
    /// Time spent loading the model for this search; zero when it was loaded already.
    pub model_load_millis: f64,
}

/// Where the model's files are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ModelFiles {
    Missing,
    /// A download was started and can be continued.
    Partial,
    Ready,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Config {
    /// A folder the app owns, for model files. `None` means the app will
    /// never download a model, and search is by keyword.
    pub model_dir: Option<String>,
    pub limits: Limits,
    /// Drop the model from memory after this many seconds without a search
    /// that used it. Zero keeps it until `release_memory` is called.
    pub unload_after_seconds: u32,
    /// Skip the full flush on each write. A crash of the app loses nothing;
    /// loss of power may lose the last few writes.
    pub fast_writes: bool,
}

/// What the store is doing and why. Nothing here changes by itself between
/// calls except `model_loaded`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MemoryStatus {
    /// The level of search the declared limits allow.
    pub allowed: Level,
    /// The level in use right now. Lower than `allowed` until the model is downloaded.
    pub active: Level,
    /// One sentence for each thing the limits ruled out or that is not ready.
    pub notes: Vec<String>,
    pub model_files: ModelFiles,
    pub model_loaded: bool,
    /// Bytes `download_model` still has to fetch.
    pub model_download_bytes_left: u64,
    pub documents: u32,
    pub passages: u32,
    /// Passages stored since the model last ran; embedded on the next search that needs it.
    pub passages_waiting_for_model: u32,
    pub attributes: u32,
    pub open_disputes: u32,
    /// The slowest of the recent searches that used the model, without load time.
    pub recent_model_search_millis: Option<f64>,
}

/// Called while a model downloads, on the thread that called `download_model`.
#[uniffi::export(with_foreign)]
pub trait DownloadListener: Send + Sync {
    /// Return false to stop. What was fetched is kept.
    fn progress(&self, bytes_done: u64, bytes_total: u64) -> bool;
}

struct Inner {
    engine: Engine,
    spec: ModelSpec,
    model_dir: Option<PathBuf>,
    plan: Plan,
    last_model_use: Instant,
    /// Search times with the model, newest last.
    recent: Vec<f64>,
    /// Set when measured searches broke the declared limit.
    too_slow: Option<String>,
}

impl Inner {
    fn files(&self) -> DiskState {
        match &self.model_dir {
            Some(dir) => download::state(dir, &self.spec),
            None => DiskState::Missing,
        }
    }

    fn may_use_model(&self) -> bool {
        self.plan.level == Level::Meaning && self.too_slow.is_none() && self.files() == DiskState::Ready
    }

    /// Load the model if it is not loaded. Returns the time it took.
    fn load(&mut self) -> Result<f64> {
        if self.engine.has_embedder() {
            return Ok(0.0);
        }
        let start = Instant::now();
        let dir = self.spec.dir(self.model_dir.as_ref().expect("checked by may_use_model"));
        // Mapped, so that releasing the model gives its memory back at once.
        let model = Model2Vec::load_mapped(&dir.to_string_lossy(), &self.spec.name).map_err(storage)?;
        self.engine.attach(Box::new(model)).map_err(storage)?;
        Ok(start.elapsed().as_secs_f64() * 1000.0)
    }
}

/// One memory file. Safe to share between threads; calls take turns.
#[derive(uniffi::Object)]
pub struct Memory {
    inner: Mutex<Inner>,
    unload_after: Duration,
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn answer(a: core::Answer) -> Answer {
    let status = match a.status {
        core::Status::Found => Status::Found,
        core::Status::NotRecorded => Status::NotRecorded,
        core::Status::Conflicting => Status::Conflicting,
    };
    Answer { status, facts: a.facts.into_iter().map(Fact::from).collect() }
}

fn passage(hit: core::PassageHit) -> Passage {
    Passage { document: hit.item, position: hit.position as u32, text: hit.text }
}

#[uniffi::export]
impl Memory {
    /// Open or create a memory file. Cheap: no model is loaded.
    #[uniffi::constructor]
    pub fn open(path: String, config: Config) -> Result<Arc<Memory>> {
        let durability = if config.fast_writes { core::Durability::Fast } else { core::Durability::Full };
        let store = core::Store::open_with(&path, durability)?;
        let engine = Engine::with_store(store, &path).map_err(storage)?;
        let spec = ModelSpec::potion_base_8m();
        let mut plan = plan(&config.limits, spec.bytes());
        if config.model_dir.is_none() && plan.level == Level::Meaning {
            plan.level = Level::Keyword;
            plan.notes.push("Search by meaning is off: no model folder was given.".into());
        }
        let inner = Inner {
            engine,
            spec,
            model_dir: config.model_dir.map(PathBuf::from),
            plan,
            last_model_use: Instant::now(),
            recent: Vec::new(),
            too_slow: None,
        };
        let memory = Arc::new(Memory { inner: Mutex::new(inner), unload_after: Duration::from_secs(config.unload_after_seconds as u64) });
        if config.unload_after_seconds > 0 {
            watch_idle(Arc::downgrade(&memory));
        }
        Ok(memory)
    }

    // ---- facts ----

    /// Add an attribute to the catalogue. Facts can only use attributes in it.
    pub fn define_attribute(&self, name: String, cardinality: Cardinality, definition: String) -> Result<()> {
        let cardinality = if cardinality == Cardinality::One { core::Cardinality::One } else { core::Cardinality::Many };
        Ok(self.lock().engine.store.define_attribute(&name, cardinality, &definition)?)
    }

    /// Record a fact. `valid_from` is when it became true; `None` means now.
    /// The returned fact says what happened to it in `rule` and `held`.
    pub fn put(&self, subject: String, attribute: String, value: String, valid_from: Option<i64>, trust: Trust, source: String) -> Result<Fact> {
        let new = core::NewFact {
            subject: &subject,
            attribute: &attribute,
            value: &value,
            valid_from: valid_from.unwrap_or_else(now_ms),
            trust: trust.into(),
            source: &source,
        };
        Ok(self.lock().engine.store.put_with(new)?.into())
    }

    /// Say that a value stopped being true. Returns how many facts it ended.
    pub fn retract(&self, subject: String, attribute: String, value: String, at: Option<i64>) -> Result<u32> {
        Ok(self.lock().engine.store.retract(&subject, &attribute, &value, at.unwrap_or_else(now_ms))? as u32)
    }

    /// What is true now.
    pub fn fact(&self, subject: String, attribute: String) -> Result<Answer> {
        Ok(answer(self.lock().engine.store.fact(&subject, &attribute)?))
    }

    /// What was true at a point in time.
    pub fn fact_at(&self, subject: String, attribute: String, at: i64) -> Result<Answer> {
        Ok(answer(self.lock().engine.store.fact_at(&subject, &attribute, at)?))
    }

    /// Every value recorded for a subject and attribute, oldest first.
    pub fn history(&self, subject: String, attribute: String) -> Result<Vec<Fact>> {
        Ok(self.lock().engine.store.history(&subject, &attribute)?.into_iter().map(Fact::from).collect())
    }

    /// Why a fact is in the state it is in, as lines of text.
    pub fn why(&self, fact_id: i64) -> Result<Vec<String>> {
        Ok(self.lock().engine.store.why(fact_id)?)
    }

    /// Claims that were held because a more trusted source says otherwise.
    pub fn disputes(&self) -> Result<Vec<Dispute>> {
        let inner = self.lock();
        let store = &inner.engine.store;
        store.conflicts()?.into_iter().map(|c| Ok(Dispute { believed: store.get(c.current)?.into(), held: store.get(c.held)?.into() })).collect()
    }

    /// Settle a dispute: `accept` believes the held claim, otherwise the
    /// current value is kept. Returns what is believed afterwards.
    pub fn resolve(&self, held_id: i64, accept: bool) -> Result<Answer> {
        let how = if accept { core::Resolution::AcceptHeld } else { core::Resolution::KeepCurrent };
        Ok(answer(self.lock().engine.store.resolve_conflict(held_id, how)?))
    }

    /// The most recent writes, newest first.
    pub fn recent_writes(&self, limit: u32) -> Result<Vec<WriteEntry>> {
        let log = self.lock().engine.store.log()?;
        Ok(log.into_iter().rev().take(limit as usize).map(|e| WriteEntry { number: e.seq, kind: e.kind, summary: e.summary, undone: e.undone }).collect())
    }

    /// Take back one write by its number. The log keeps it, marked as undone.
    pub fn undo(&self, write: i64) -> Result<()> {
        Ok(self.lock().engine.store.undo(write)?)
    }

    /// Remove everything known about a subject, for good. Returns the writes removed.
    pub fn forget_subject(&self, subject: String) -> Result<u32> {
        Ok(self.lock().engine.store.forget_subject(&subject)? as u32)
    }

    // ---- documents ----

    /// Store a document. Storing a name again adds a version. This never
    /// loads the model: new passages are embedded on the next search that needs it.
    pub fn store_document(&self, name: String, text: String, trust: Trust, source: String) -> Result<StoredDocument> {
        let options = core::StoreOptions { trust: trust.into(), source: &source, note: "" };
        let stored = self.lock().engine.store_item(&name, &text, options).map_err(storage)?;
        Ok(StoredDocument {
            version: stored.version.number,
            passages: stored.version.passages as u32,
            new_passages: stored.new_passages as u32,
            changed: stored.changed,
        })
    }

    /// A document's text: the current version, or an earlier one. `None` if there is no such document.
    pub fn read_document(&self, name: String, version: Option<i64>) -> Result<Option<String>> {
        let inner = self.lock();
        match version {
            None => Ok(inner.engine.store.read_item(&name)?),
            Some(number) => Ok(Some(inner.engine.store.read_version(&name, number)?)),
        }
    }

    /// Remove a document and all its versions, for good. False if there was none.
    pub fn forget_document(&self, name: String) -> Result<bool> {
        Ok(self.lock().engine.store.forget_item(&name)?.is_some())
    }

    /// Passages containing an exact piece of text, ignoring case.
    pub fn grep(&self, text: String, limit: u32) -> Result<Vec<Passage>> {
        Ok(self.lock().engine.store.grep(&text, limit as usize)?.into_iter().map(passage).collect())
    }

    /// Find passages. Keywords run first; the model runs only when no passage
    /// has every word of the query, the limits allow it, and it is downloaded.
    /// The first such search loads the model, which takes longer.
    pub fn search(&self, query: String, limit: u32) -> Result<SearchResult> {
        let mut inner = self.lock();
        let options = SearchOptions { limit: limit.max(1) as usize, ..SearchOptions::default() };
        let by_words = inner.engine.search(&query, &SearchOptions { mode: Mode::Keyword, ..options.clone() }).map_err(storage)?;
        let (result, load) = if by_words.hits.is_empty() && inner.may_use_model() {
            let load = inner.load()?;
            let result = inner.engine.search(&query, &options).map_err(storage)?;
            inner.note_model_search(result.took.as_secs_f64() * 1000.0);
            (result, load)
        } else if by_words.hits.is_empty() {
            // No model: fall back to passages that have some of the words.
            (inner.engine.search(&query, &options).map_err(storage)?, 0.0)
        } else {
            (by_words, 0.0)
        };
        let status = match result.status {
            SearchStatus::Found => Status::Found,
            SearchStatus::WeakMatch => Status::WeakMatch,
            SearchStatus::NotRecorded => Status::NotRecorded,
        };
        Ok(SearchResult {
            status,
            used_model: result.path != Path_::Keyword,
            millis: result.took.as_secs_f64() * 1000.0,
            model_load_millis: load,
            passages: result.hits.into_iter().map(passage).collect(),
        })
    }

    // ---- the model ----

    /// Fetch the model's files, continuing any earlier attempt. Blocks until
    /// done, so call it from a background thread. Other calls on this object
    /// are not held up while it runs.
    pub fn download_model(&self, listener: Option<Arc<dyn DownloadListener>>) -> Result<()> {
        let (dir, spec) = {
            let inner = self.lock();
            if inner.plan.level != Level::Meaning {
                return Err(KeptError::Invalid { message: format!("The declared limits do not allow a model. {}", inner.plan.notes.join(" ")) });
            }
            (inner.model_dir.clone().expect("a model level implies a folder"), inner.spec.clone())
        };
        let mut report = |done, total| listener.as_ref().is_none_or(|l| l.progress(done, total));
        match download::download(&dir, &spec, HUGGING_FACE, &mut report) {
            Ok(_) => Ok(()),
            Err(DownloadError::Cancelled) => Err(KeptError::Cancelled),
            Err(DownloadError::Storage(e)) => Err(storage(e)),
            Err(e) => Err(KeptError::Network { message: e.to_string() }),
        }
    }

    /// Delete the model's files and stop using it. Returns the bytes freed.
    /// The vectors already computed stay, and are used again after a new download.
    pub fn delete_model(&self) -> Result<u64> {
        let mut inner = self.lock();
        inner.engine.detach();
        match &inner.model_dir {
            Some(dir) => download::remove(dir, &inner.spec).map_err(storage),
            None => Ok(0),
        }
    }

    /// Drop the model from memory now. Call it when the system reports low
    /// memory. Returns true if a model was loaded. The next search that
    /// needs it loads it again.
    pub fn release_memory(&self) -> bool {
        self.lock().engine.detach()
    }

    /// What the store is doing and why.
    pub fn status(&self) -> Result<MemoryStatus> {
        let inner = self.lock();
        let store = &inner.engine.store;
        let files = inner.files();
        let mut notes = inner.plan.notes.clone();
        if let Some(reason) = &inner.too_slow {
            notes.push(reason.clone());
        }
        if inner.plan.level == Level::Meaning && files != DiskState::Ready {
            notes.push("Search by meaning is waiting for the model: call download_model.".into());
        }
        let left = match files {
            DiskState::Ready => 0,
            DiskState::Partial { bytes_present } => inner.spec.bytes().saturating_sub(bytes_present),
            DiskState::Missing => inner.spec.bytes(),
        };
        let waiting = if inner.plan.level == Level::Meaning {
            inner.engine.waiting_for(&inner.spec.name, inner.spec.dim).map_err(storage)?
        } else {
            0
        };
        Ok(MemoryStatus {
            allowed: inner.plan.level,
            active: if inner.may_use_model() { Level::Meaning } else { Level::Keyword },
            notes,
            model_files: match files {
                DiskState::Missing => ModelFiles::Missing,
                DiskState::Partial { .. } => ModelFiles::Partial,
                DiskState::Ready => ModelFiles::Ready,
            },
            model_loaded: inner.engine.has_embedder(),
            model_download_bytes_left: if inner.plan.level == Level::Meaning { left } else { 0 },
            documents: store.items()?.len() as u32,
            passages: store.passage_count()? as u32,
            passages_waiting_for_model: waiting as u32,
            attributes: store.attributes()?.len() as u32,
            open_disputes: store.conflicts()?.len() as u32,
            recent_model_search_millis: inner.recent.iter().copied().reduce(f64::max),
        })
    }
}

impl Inner {
    /// Record a search that used the model, and give the model up if the
    /// recent ones were slower than the app allows.
    fn note_model_search(&mut self, millis: f64) {
        self.last_model_use = Instant::now();
        self.recent.push(millis);
        if self.recent.len() > 5 {
            self.recent.remove(0);
        }
        let Some(limit) = self.plan.max_search_ms else { return };
        // Judge on several searches, so one slow start does not decide it.
        if self.recent.len() == 5 {
            let mut sorted = self.recent.clone();
            sorted.sort_by(f64::total_cmp);
            if sorted[2] > limit as f64 {
                self.too_slow = Some(format!(
                    "Search by meaning was turned off: recent searches took about {:.0} ms and the limit is {limit} ms.",
                    sorted[2]
                ));
                self.engine.detach();
            }
        }
    }
}

impl Memory {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A panic in one call must not make the store unusable for the rest of the app.
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Drop the model if it has not been used for the configured time.
    /// Returns true if it was dropped.
    pub fn unload_if_idle(&self) -> bool {
        let mut inner = self.lock();
        inner.engine.has_embedder() && inner.last_model_use.elapsed() >= self.unload_after && inner.engine.detach()
    }
}

/// A thread that drops the model after a quiet period. It holds no strong
/// reference, so it ends soon after the app lets go of the object.
fn watch_idle(memory: Weak<Memory>) {
    std::thread::spawn(move || loop {
        let Some(strong) = memory.upgrade() else { return };
        let pause = (strong.unload_after / 2).clamp(Duration::from_millis(200), Duration::from_secs(10));
        strong.unload_if_idle();
        drop(strong);
        std::thread::sleep(pause);
    });
}
