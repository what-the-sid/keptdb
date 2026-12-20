//! Search for KeptDB: vector segments, embedders and adaptive search.
//!
//! [`Engine`] wraps a [`keptdb_core::Store`] with a vector index and an
//! embedder. Search is adaptive: keyword search runs first, and the embedder
//! runs only when no passage contains every word of the query.

mod ask;
mod brief;
mod suggest;
pub use suggest::SUGGESTIONS;
mod attributes;
#[cfg(feature = "download")]
pub mod download;
mod embed;
mod files;
mod vectors;

#[cfg(any(feature = "model2vec", feature = "model2vec-local"))]
pub use embed::Model2Vec;
pub use embed::{Embedder, HashEmbedder};
pub use brief::{BRIEF_CHARS, RECALL_CHARS, RECALL_NOTE};
pub use ask::{AskStatus, Asked, Via, ASK_BY_MEANING, ASK_MARGIN};
pub use attributes::similar_attributes;
pub use vectors::VectorIndex;
pub use files::{file_text, FileText, MAX_FILE_BYTES};

use keptdb_core::{Match, PassageHit, Store, StoreOptions, Stored};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Keyword first; vectors only when keywords are not enough.
    Auto,
    Keyword,
    Semantic,
    /// Always run both and merge.
    Hybrid,
}

/// Which retrieval actually ran for a query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path_ {
    Keyword,
    Semantic,
    Hybrid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchStatus {
    Found,
    /// Results exist, but none matched strongly. Treat them as leads, not answers.
    WeakMatch,
    /// Nothing relevant is stored.
    NotRecorded,
}

#[derive(Debug, Clone)]
pub struct SearchOptions {
    pub limit: usize,
    pub mode: Mode,
    /// Stop adding results once their text exceeds this many characters.
    /// About four characters make one token.
    pub budget_chars: usize,
    /// A semantic-only result set whose best similarity is below this is
    /// reported as a weak match. The right value depends on the embedder.
    pub weak_below: f32,
}

impl Default for SearchOptions {
    fn default() -> Self {
        SearchOptions { limit: 5, mode: Mode::Auto, budget_chars: 8_000, weak_below: 0.35 }
    }
}

#[derive(Debug, Clone)]
pub struct SearchResult {
    pub status: SearchStatus,
    pub path: Path_,
    pub hits: Vec<PassageHit>,
    /// True when more results were found than fitted in the limit or budget.
    pub truncated: bool,
    pub took: Duration,
}

pub struct Engine {
    pub store: Store,
    db: PathBuf,
    /// The embedder and its vector files. `None` while no model is loaded:
    /// search then uses keywords only, and stored passages wait to be embedded.
    meaning: Option<(VectorIndex, Box<dyn Embedder>)>,
    /// The project folder that linked file paths are relative to. Starts as
    /// the folder the program runs in.
    pub files_root: PathBuf,
}

/// Where the vector files for a database and embedder live.
pub fn vector_dir(db: &Path, embedder: &str) -> PathBuf {
    let mut dir = db.as_os_str().to_owned();
    dir.push(".vectors");
    PathBuf::from(dir).join(embedder)
}

impl Engine {
    /// Open a database with an embedder, and embed any passages that do not
    /// have vectors yet.
    pub fn open(db: impl AsRef<Path>, embedder: Box<dyn Embedder>) -> Result<Engine> {
        let mut engine = Engine::open_keyword_only(db)?;
        engine.attach(embedder)?;
        Ok(engine)
    }

    /// Open a database without an embedder. Search uses keywords only until
    /// [`Engine::attach`] is called.
    pub fn open_keyword_only(db: impl AsRef<Path>) -> Result<Engine> {
        Engine::with_store(Store::open(&db)?, db)
    }

    /// Wrap a store that is already open. `db` is its file, which decides
    /// where vector files go.
    pub fn with_store(store: Store, db: impl AsRef<Path>) -> Result<Engine> {
        Ok(Engine { store, db: db.as_ref().to_path_buf(), meaning: None, files_root: std::env::current_dir().unwrap_or_default() })
    }

    /// Start using an embedder: open its vector files and embed every passage
    /// stored since it was last attached. Returns how many were embedded.
    pub fn attach(&mut self, embedder: Box<dyn Embedder>) -> Result<usize> {
        let vectors = VectorIndex::open(vector_dir(&self.db, &embedder.name()), &embedder.name(), embedder.dim())?;
        self.meaning = Some((vectors, embedder));
        self.sync()
    }

    /// Stop using the embedder and release its memory. The vector files stay
    /// on disk. Returns false if none was attached.
    pub fn detach(&mut self) -> bool {
        self.meaning.take().is_some()
    }

    /// How many stored passages the named embedder has not embedded yet.
    /// Works whether or not it is attached, without loading it.
    pub fn waiting_for(&self, embedder: &str, dim: usize) -> Result<usize> {
        let last = match &self.meaning {
            Some((vectors, e)) if e.name() == embedder => vectors.last_id(),
            _ => VectorIndex::open(vector_dir(&self.db, embedder), embedder, dim)?.last_id(),
        };
        Ok(self.store.passages_after_count(last)?)
    }

    pub fn has_embedder(&self) -> bool {
        self.meaning.is_some()
    }

    /// Embed passages that are stored but not yet in the vector index.
    /// Returns how many were added; none when no embedder is attached.
    pub fn sync(&mut self) -> Result<usize> {
        let Some((vectors, embedder)) = self.meaning.as_mut() else { return Ok(0) };
        let mut added = 0;
        loop {
            let batch = self.store.passages_after(vectors.last_id(), 256)?;
            if batch.is_empty() {
                return Ok(added);
            }
            let texts: Vec<String> = batch.iter().map(|(_, text)| text.clone()).collect();
            let embedded = embedder.embed(&texts);
            let records: Vec<(i64, Vec<f32>)> = batch.iter().map(|(id, _)| *id).zip(embedded).collect();
            vectors.append(&records)?;
            added += records.len();
        }
    }

    /// Store a document and index its new passages.
    pub fn store_item(&mut self, name: &str, text: &str, opts: StoreOptions<'_>) -> Result<Stored> {
        let stored = self.store.store_item_with(name, text, opts)?;
        // File paths named in the text are linked, so the note can be
        // flagged later when one of those files changes.
        self.store.link_files(name, &self.files_root.clone(), &[], text)?;
        self.sync()?;
        Ok(stored)
    }

    /// Store a file as a document: a PDF's text page by page, anything else as
    /// plain text. A path that is not absolute is looked up in the project
    /// folder. A file inside that folder is linked to the document, so the
    /// document is flagged when the file later changes.
    pub fn store_file(&mut self, name: &str, path: &str, opts: StoreOptions<'_>) -> Result<(Stored, FileText)> {
        let full = if Path::new(path).is_absolute() { PathBuf::from(path) } else { self.files_root.join(path) };
        let size = std::fs::metadata(&full).map_err(|e| format!("cannot read {path}: {e}"))?.len();
        if size > MAX_FILE_BYTES {
            return Err(format!("{path} is {} MB; files over {} MB are not read", size >> 20, MAX_FILE_BYTES >> 20).into());
        }
        let read = file_text(&std::fs::read(&full).map_err(|e| format!("cannot read {path}: {e}"))?).map_err(|e| format!("{path}: {e}"))?;
        let source = if opts.source.is_empty() { format!("file {path}") } else { opts.source.to_string() };
        let stored = self.store.store_item_with(name, &read.text, StoreOptions { source: &source, ..opts })?;
        let inside = full.canonicalize().ok().zip(self.files_root.canonicalize().ok()).and_then(|(f, root)| Some(f.strip_prefix(root).ok()?.to_string_lossy().into_owned()));
        let named: Vec<&str> = inside.iter().map(String::as_str).collect();
        self.store.link_files(name, &self.files_root.clone(), &named, "")?;
        self.sync()?;
        Ok((stored, read))
    }

    /// Link a note to the files it describes, besides those its text names.
    /// Returns every file it is now linked to.
    pub fn link_files(&mut self, name: &str, files: &[&str]) -> Result<Vec<String>> {
        let text = self.store.read_item(name)?.ok_or_else(|| format!("no note named '{name}'"))?;
        Ok(self.store.link_files(name, &self.files_root.clone(), files, &text)?)
    }

    /// Re-read every fact that has a probe and whose file changed, recording
    /// any new value. Call it before answering; it is cheap when nothing changed.
    pub fn recheck(&mut self, now: i64) -> Result<Vec<keptdb_core::ProbeResult>> {
        Ok(self.store.check_probes(&self.files_root.clone(), now)?)
    }

    /// Why a passage may be out of date: the files it is linked to that
    /// changed or are gone since it was written or confirmed.
    pub fn stale(&self, hit: &PassageHit) -> Result<Vec<keptdb_core::Stale>> {
        Ok(self.store.stale_files(&hit.item, Some(&hit.text), &self.files_root)?)
    }

    /// Attributes already in the catalogue that may mean the same as a
    /// proposed one, closest first.
    pub fn similar_attributes(&self, name: &str, definition: &str) -> Result<Vec<(String, f32)>> {
        let Some((_, embedder)) = &self.meaning else { return Ok(vec![]) };
        let existing: Vec<(String, String)> = self.store.attributes()?.into_iter().map(|(n, _, d)| (n, d)).collect();
        Ok(similar_attributes(embedder.as_ref(), &existing, name, definition))
    }

    /// The name of the embedder in use; "none" when there is none.
    pub fn embedder_name(&self) -> String {
        self.meaning.as_ref().map_or_else(|| "none".to_string(), |(_, e)| e.name())
    }

    pub fn vector_count(&self) -> usize {
        self.meaning.as_ref().map_or(0, |(v, _)| v.len())
    }

    fn semantic(&self, query: &str, limit: usize) -> Result<Vec<PassageHit>> {
        let Some((vectors, embedder)) = &self.meaning else { return Ok(vec![]) };
        let Some(vector) = embedder.embed(&[query.to_string()]).pop() else { return Ok(vec![]) };
        let mut hits = Vec::new();
        // Ask for extra: some vectors belong to passages that are no longer current.
        for (id, score) in vectors.search(&vector, limit * 4, (limit * 40).max(200)) {
            for mut hit in self.store.locate_passage(id)? {
                hit.score = score as f64;
                hits.push(hit);
            }
            if hits.len() >= limit {
                break;
            }
        }
        Ok(hits)
    }

    /// Search the current version of every stored document.
    pub fn search(&self, query: &str, opts: &SearchOptions) -> Result<SearchResult> {
        let start = Instant::now();
        let wide = opts.limit * 3;
        let exact = match opts.mode {
            Mode::Auto | Mode::Keyword => self.store.search_passages(query, Match::All, wide)?,
            _ => vec![],
        };
        let (path, mut hits, mut weak) = if opts.mode == Mode::Keyword || (opts.mode == Mode::Auto && !exact.is_empty()) {
            (Path_::Keyword, exact, false)
        } else if self.meaning.is_none() {
            // No embedder: passages holding only some of the words are leads, not answers.
            (Path_::Keyword, self.store.search_passages(query, Match::Any, wide)?, true)
        } else if opts.mode == Mode::Semantic {
            let hits = self.semantic(query, wide)?;
            let weak = hits.first().is_some_and(|h| h.score < opts.weak_below as f64);
            (Path_::Semantic, hits, weak)
        } else {
            let by_meaning = self.semantic(query, wide)?;
            let by_words = self.store.search_passages(query, Match::Any, wide)?;
            // No passage holds every word. Unless the ranking by meaning is sure of its
            // best passage, the results are leads, not answers, even when a passage
            // shares a word or two with the question. (Putting those passages first
            // in that case was tried: it lost one right answer in tests/quality.rs.)
            let unsure = by_meaning.first().is_none_or(|h| h.score < opts.weak_below as f64);
            (Path_::Hybrid, merge(by_words, by_meaning), unsure)
        };
        if hits.is_empty() {
            weak = false;
        }
        let found = hits.len();
        let mut used = 0;
        hits.truncate(opts.limit);
        hits.retain(|h| {
            let fits = used == 0 || used + h.text.len() <= opts.budget_chars;
            used += if fits { h.text.len() } else { 0 };
            fits
        });
        let status = match (hits.is_empty(), weak) {
            (true, _) => SearchStatus::NotRecorded,
            (false, true) => SearchStatus::WeakMatch,
            (false, false) => SearchStatus::Found,
        };
        Ok(SearchResult { status, path, truncated: hits.len() < found, hits, took: start.elapsed() })
    }
}

/// Combine the two result lists by taking turns, meaning first. When no
/// passage contains every query word, the ranking by meaning is the better
/// guide to the best answer, while a partial keyword match is still worth
/// showing near the top, because it may hold a rare exact term such as a name
/// or a code. Rank-fusing the two lists instead put the right passage first
/// less often in our own check (see tests/quality.rs).
fn merge(by_words: Vec<PassageHit>, by_meaning: Vec<PassageHit>) -> Vec<PassageHit> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let (mut meaning, mut words) = (by_meaning.into_iter(), by_words.into_iter());
    loop {
        let (a, b) = (meaning.next(), words.next());
        if a.is_none() && b.is_none() {
            return out;
        }
        for hit in [a, b].into_iter().flatten() {
            if seen.insert((hit.item.clone(), hit.position)) {
                out.push(hit);
            }
        }
    }
}
