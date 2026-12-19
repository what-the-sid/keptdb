//! The mobile interface, called from Rust the way Swift and Kotlin call it.

use keptdb_ffi::{Cardinality, Config, DownloadListener, KeptError, Level, Limits, Memory, ModelFiles, Status, Trust};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("keptdb-ffi-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    fn db(&self) -> String {
        self.0.join("memory.db").to_string_lossy().into_owned()
    }

    fn models(&self) -> Option<String> {
        Some(self.0.join("models").to_string_lossy().into_owned())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn config(model_dir: Option<String>, limits: Limits) -> Config {
    Config { model_dir, limits, unload_after_seconds: 0, fast_writes: true }
}

const DAY: i64 = 86_400_000;

#[test]
fn facts_are_replaced_kept_in_history_and_guarded_by_trust() {
    let t = Temp::new("facts");
    let m = Memory::open(t.db(), config(None, Limits::default())).unwrap();

    let refused = m.put("Asha".into(), "lives_in".into(), "Kochi".into(), Some(DAY), Trust::User, "chat".into());
    assert!(matches!(refused, Err(KeptError::UnknownAttribute { ref attribute }) if attribute == "lives_in"), "{refused:?}");

    m.define_attribute("lives_in".into(), Cardinality::One, "the city a person lives in".into()).unwrap();
    m.put("Asha".into(), "lives_in".into(), "Kochi".into(), Some(DAY), Trust::User, "chat".into()).unwrap();
    let pune = m.put("Asha".into(), "lives_in".into(), "Pune".into(), Some(5 * DAY), Trust::User, "chat".into()).unwrap();
    assert_eq!(pune.rule, "replaced the previous value");

    let now = m.fact("Asha".into(), "lives_in".into()).unwrap();
    assert_eq!((now.status, now.facts[0].value.as_str()), (Status::Found, "Pune"));
    assert_eq!(m.fact_at("Asha".into(), "lives_in".into(), 3 * DAY).unwrap().facts[0].value, "Kochi");
    assert_eq!(m.fact("Asha".into(), "works_at".into()).unwrap().status, Status::NotRecorded);
    assert_eq!(m.history("Asha".into(), "lives_in".into()).unwrap().len(), 2);
    assert!(m.why(pune.id).unwrap().iter().any(|line| line.contains("Kochi")));

    // A weaker source is held, not believed.
    let paris = m.put("Asha".into(), "lives_in".into(), "Paris".into(), Some(9 * DAY), Trust::Web, "a blog".into()).unwrap();
    assert!(paris.held);
    assert_eq!(m.fact("Asha".into(), "lives_in".into()).unwrap().status, Status::Conflicting);
    let disputes = m.disputes().unwrap();
    assert_eq!((disputes[0].believed.value.as_str(), disputes[0].held.value.as_str()), ("Pune", "Paris"));
    assert_eq!(m.status().unwrap().open_disputes, 1);
    assert_eq!(m.resolve(paris.id, false).unwrap().status, Status::Found);

    // Undo takes back the move to Pune.
    assert_eq!(m.recent_writes(10).unwrap().iter().filter(|w| w.kind == "put").count(), 3);
    m.undo(pune.write).unwrap();
    assert_eq!(m.fact("Asha".into(), "lives_in".into()).unwrap().facts[0].value, "Kochi");

    assert!(m.forget_subject("Asha".into()).unwrap() > 0);
    assert_eq!(m.fact("Asha".into(), "lives_in".into()).unwrap().status, Status::NotRecorded);
}

#[test]
fn documents_are_versioned_and_searched_by_keyword_without_a_model() {
    let t = Temp::new("documents");
    let m = Memory::open(t.db(), config(None, Limits::default())).unwrap();
    m.store_document("handbook".into(), "Office hours are 9 to 5.\n\nLunch is at noon.".into(), Trust::Document, "test".into()).unwrap();
    let second = m.store_document("handbook".into(), "Office hours are 10 to 6.\n\nLunch is at noon.".into(), Trust::Document, "test".into()).unwrap();
    assert_eq!((second.version, second.passages, second.new_passages, second.changed), (2, 2, 1, true));

    assert!(m.read_document("handbook".into(), None).unwrap().unwrap().contains("10 to 6"));
    assert!(m.read_document("handbook".into(), Some(1)).unwrap().unwrap().contains("9 to 5"));
    assert_eq!(m.read_document("nothing".into(), None).unwrap(), None);

    let found = m.search("office hours".into(), 5).unwrap();
    assert_eq!((found.status, found.used_model, found.passages[0].text.as_str()), (Status::Found, false, "Office hours are 10 to 6."));
    // Some of the words: a lead. None of them: nothing.
    assert_eq!(m.search("office parking".into(), 5).unwrap().status, Status::WeakMatch);
    assert_eq!(m.search("quarterly revenue".into(), 5).unwrap().status, Status::NotRecorded);
    assert_eq!(m.grep("LUNCH".into(), 5).unwrap().len(), 1);

    let status = m.status().unwrap();
    assert_eq!((status.documents, status.passages, status.model_loaded), (1, 3, false));

    assert!(m.forget_document("handbook".into()).unwrap());
    assert!(!m.forget_document("handbook".into()).unwrap());
}

#[test]
fn the_status_says_what_the_limits_allow_and_why() {
    let t = Temp::new("limits");

    // No folder for models: keyword search, and the reason is given.
    let none = Memory::open(t.db(), config(None, Limits::default())).unwrap().status().unwrap();
    assert_eq!((none.allowed, none.active, none.model_download_bytes_left), (Level::Keyword, Level::Keyword, 0));
    assert!(none.notes[0].contains("no model folder"), "{:?}", none.notes);

    // A download limit below the model: the same, with the figures.
    let small = Limits { max_download_mb: Some(10), ..Limits::default() };
    let m = Memory::open(t.db(), config(t.models(), small)).unwrap();
    let limited = m.status().unwrap();
    assert_eq!(limited.allowed, Level::Keyword);
    assert!(limited.notes[0].contains("31 MB") && limited.notes[0].contains("10 MB"), "{:?}", limited.notes);
    let refused = m.download_model(None);
    assert!(matches!(refused, Err(KeptError::Invalid { .. })), "{refused:?}");

    // Room for the model: allowed, but not active until it is downloaded.
    let m = Memory::open(t.db(), config(t.models(), Limits::default())).unwrap();
    m.store_document("handbook".into(), "Office hours are 9 to 5.\n\nLunch is at noon.".into(), Trust::Document, "test".into()).unwrap();
    let waiting = m.status().unwrap();
    assert_eq!((waiting.allowed, waiting.active, waiting.model_files), (Level::Meaning, Level::Keyword, ModelFiles::Missing));
    assert_eq!((waiting.model_download_bytes_left, waiting.passages_waiting_for_model), (30_920_628, 2));
    assert!(waiting.notes.iter().any(|n| n.contains("download_model")), "{:?}", waiting.notes);
    // Search still answers, by keyword.
    assert_eq!(m.search("lunch".into(), 5).unwrap().status, Status::Found);
    assert!(!m.release_memory(), "no model was loaded");
}

struct Count(AtomicU64);

impl DownloadListener for Count {
    fn progress(&self, done: u64, _total: u64) -> bool {
        self.0.store(done, Ordering::Relaxed);
        true
    }
}

/// The whole path with the real model: 31 MB from its host. Run with
/// `cargo test --release -p keptdb-ffi -- --ignored --nocapture`.
#[test]
#[ignore]
fn with_the_model_search_finds_meaning_and_memory_is_given_back() {
    let t = Temp::new("model");
    let cfg = Config { model_dir: t.models(), limits: Limits::default(), unload_after_seconds: 1, fast_writes: true };
    let m = Memory::open(t.db(), cfg).unwrap();
    m.store_document(
        "handbook".into(),
        "Employees may work from home two days a week.\n\nThe canteen serves lunch at noon.\n\nExpenses are repaid within ten days.".into(),
        Trust::Document,
        "test".into(),
    )
    .unwrap();

    let progress = Arc::new(Count(AtomicU64::new(0)));
    m.download_model(Some(progress.clone())).unwrap();
    assert_eq!(progress.0.load(Ordering::Relaxed), 30_920_628);
    let ready = m.status().unwrap();
    assert_eq!((ready.active, ready.model_files, ready.model_loaded, ready.passages_waiting_for_model), (Level::Meaning, ModelFiles::Ready, false, 3));

    // Words that match never load the model.
    assert!(!m.search("canteen lunch".into(), 3).unwrap().used_model);
    assert!(!m.status().unwrap().model_loaded);

    // A paraphrase does, once.
    let first = m.search("remote working policy".into(), 3).unwrap();
    assert!(first.used_model && first.model_load_millis > 0.0);
    assert!(first.passages[0].text.contains("work from home"), "{first:?}");
    let second = m.search("when do I get my money back".into(), 3).unwrap();
    assert!(second.used_model && second.model_load_millis == 0.0);
    assert!(second.passages[0].text.contains("Expenses"), "{second:?}");
    println!("model load {:.0} ms; searches {:.2} ms and {:.2} ms", first.model_load_millis, first.millis, second.millis);
    let loaded = m.status().unwrap();
    assert!(loaded.model_loaded && loaded.passages_waiting_for_model == 0 && loaded.recent_model_search_millis.is_some());

    // After the quiet period the model is dropped by itself, and comes back when needed.
    std::thread::sleep(std::time::Duration::from_millis(2500));
    assert!(!m.status().unwrap().model_loaded, "unloaded after idling");
    assert!(m.search("remote working policy".into(), 3).unwrap().model_load_millis > 0.0);
    assert!(m.release_memory());
    assert!(!m.status().unwrap().model_loaded);

    // Deleting the model goes back to keywords, and says so.
    assert_eq!(m.delete_model().unwrap(), 30_920_628);
    let gone = m.status().unwrap();
    assert_eq!((gone.active, gone.model_files), (Level::Keyword, ModelFiles::Missing));
    assert!(!m.search("remote working policy".into(), 3).unwrap().used_model);
}

/// A search-time limit that cannot be met turns the model off and says why.
#[test]
#[ignore]
fn a_search_limit_that_is_not_met_turns_the_model_off() {
    let t = Temp::new("slow");
    let limits = Limits { max_search_ms: Some(0), ..Limits::default() };
    let m = Memory::open(t.db(), config(t.models(), limits)).unwrap();
    m.store_document("handbook".into(), "Employees may work from home two days a week.".into(), Trust::Document, "test".into()).unwrap();
    m.download_model(None).unwrap();
    for _ in 0..5 {
        m.search("remote working policy".into(), 3).unwrap();
    }
    let status = m.status().unwrap();
    assert_eq!((status.active, status.model_loaded), (Level::Keyword, false));
    assert!(status.notes.iter().any(|n| n.contains("turned off")), "{:?}", status.notes);
    assert!(!m.search("remote working policy".into(), 3).unwrap().used_model);
}
