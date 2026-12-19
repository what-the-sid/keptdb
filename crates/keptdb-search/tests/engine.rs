//! Vector segments and adaptive search, using the model-free embedder.

use keptdb_core::{Store, StoreOptions};
use keptdb_search::{vector_dir, Embedder, Engine, HashEmbedder, Mode, Path_, SearchOptions, SearchStatus, VectorIndex};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// A fresh database path, removed with its vector files when dropped.
struct Temp(PathBuf);
impl Temp {
    fn new(name: &str) -> Temp {
        let t = Temp(std::env::temp_dir().join(format!("keptdb-search-{name}-{}.db", std::process::id())));
        t.clean();
        t
    }
    fn clean(&self) {
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", self.0.display()));
        }
        let _ = std::fs::remove_dir_all(format!("{}.vectors", self.0.display()));
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        self.clean();
    }
}

/// Counts how many texts were embedded, to show when the embedder runs.
struct Counting(HashEmbedder, Arc<AtomicUsize>);
impl Embedder for Counting {
    fn name(&self) -> String {
        self.0.name()
    }
    fn dim(&self) -> usize {
        self.0.dim()
    }
    fn embed(&self, texts: &[String]) -> Vec<Vec<f32>> {
        self.1.fetch_add(texts.len(), Ordering::SeqCst);
        self.0.embed(texts)
    }
}

fn engine(t: &Temp) -> (Engine, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let mut e = Engine::open(&t.0, Box::new(Counting(HashEmbedder::default(), count.clone()))).unwrap();
    let o = StoreOptions::default;
    e.store_item("handbook", "# Handbook\n\nOffice hours are 9 to 5 on weekdays.\n\nLunch is served at noon in the canteen.", o()).unwrap();
    e.store_item("travel", "Flights must be booked two weeks ahead.\n\nThe travel budget is $2,000 per trip.", o()).unwrap();
    e.store_item("security", "Laptops must be encrypted.\n\nReport a lost badge to the front desk immediately.", o()).unwrap();
    (e, count)
}

fn opts(mode: Mode) -> SearchOptions {
    SearchOptions { mode, ..Default::default() }
}

#[test]
fn nearest_vector_is_found_and_survives_reopen() {
    let dir = std::env::temp_dir().join(format!("keptdb-vectors-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let e = HashEmbedder::new(128);
    let texts: Vec<String> = ["red apples and pears", "blue whales in the ocean", "encrypting a laptop disk"].iter().map(|s| s.to_string()).collect();
    {
        let mut index = VectorIndex::open(&dir, "hash-128", 128).unwrap();
        index.append(&e.embed(&texts).into_iter().enumerate().map(|(i, v)| (i as i64 + 10, v)).collect::<Vec<_>>()).unwrap();
        assert_eq!((index.len(), index.last_id()), (3, 12));
    }
    let index = VectorIndex::open(&dir, "hash-128", 128).unwrap();
    let hits = index.search(&e.embed(&["whales of the ocean".to_string()])[0], 2, 10);
    assert_eq!(hits[0].0, 11);
    assert!(hits[0].1 > hits[1].1 && hits[0].1 <= 1.001);
    assert!(VectorIndex::open(&dir, "another-model", 128).is_err(), "vectors of another model are refused");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_half_written_record_is_cut_off_on_open() {
    let dir = std::env::temp_dir().join(format!("keptdb-vectors-torn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let e = HashEmbedder::new(64);
    let v = e.embed(&["one".to_string(), "two".to_string()]);
    {
        let mut index = VectorIndex::open(&dir, "hash-64", 64).unwrap();
        index.append(&[(1, v[0].clone()), (2, v[1].clone())]).unwrap();
    }
    // Simulate a crash after the rescore and scan files grew but before the id was written.
    for (name, extra) in [("rescore.bin", 64), ("scan.bin", 5)] {
        use std::io::Write;
        std::fs::OpenOptions::new().append(true).open(dir.join(name)).unwrap().write_all(&vec![7u8; extra]).unwrap();
    }
    let mut index = VectorIndex::open(&dir, "hash-64", 64).unwrap();
    assert_eq!((index.len(), index.last_id()), (2, 2));
    index.append(&[(3, v[0].clone())]).unwrap();
    assert_eq!(index.search(&v[1], 1, 10)[0].0, 2, "records still line up after the repair");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn keyword_matches_do_not_run_the_embedder() {
    let t = Temp::new("fast");
    let (e, count) = engine(&t);
    let embedded = count.load(Ordering::SeqCst);
    let r = e.search("what are the office hours", &opts(Mode::Auto)).unwrap();
    assert_eq!((r.status, r.path), (SearchStatus::Found, Path_::Keyword));
    assert_eq!(r.hits[0].item, "handbook");
    assert_eq!(count.load(Ordering::SeqCst), embedded, "the query was answered without embedding it");
}

#[test]
fn vectors_take_over_when_the_words_do_not_match() {
    let t = Temp::new("fallback");
    let (e, count) = engine(&t);
    let embedded = count.load(Ordering::SeqCst);
    // "encryption" and "laptop" are not words in the text; "encrypted" and "Laptops" are.
    let r = e.search("laptop encryption", &opts(Mode::Auto)).unwrap();
    assert_eq!(r.path, Path_::Hybrid);
    assert_eq!(r.hits[0].item, "security");
    assert_eq!(count.load(Ordering::SeqCst), embedded + 1);
    assert!(e.search("laptop encryption", &opts(Mode::Keyword)).unwrap().hits.is_empty());
    assert_eq!(e.search("laptop encryption", &opts(Mode::Semantic)).unwrap().hits[0].item, "security");
}

#[test]
fn sharing_a_word_or_two_is_a_lead_not_an_answer() {
    let t = Temp::new("partial");
    let (mut e, _) = engine(&t);
    e.store_item("network", "The wifi password is changed on the first Monday of each month.", StoreOptions::default()).unwrap();
    // No passage holds every word, and matching by spelling is not sure of any.
    let r = e.search("how do I get online at the office", &opts(Mode::Auto)).unwrap();
    assert_eq!((r.path, r.status), (Path_::Hybrid, SearchStatus::WeakMatch), "best score {:?}", r.hits.first().map(|h| h.score));
    assert!(!r.hits.is_empty());
    // Every word present is still an answer, and so is a close match on spelling.
    assert_eq!(e.search("wifi password", &opts(Mode::Auto)).unwrap().status, SearchStatus::Found);
    assert_eq!(e.search("laptop encryption", &opts(Mode::Auto)).unwrap().status, SearchStatus::Found);
}

#[test]
fn nothing_stored_and_nothing_relevant_are_told_apart() {
    let empty = Temp::new("empty");
    let e = Engine::open(&empty.0, Box::new(HashEmbedder::default())).unwrap();
    assert_eq!(e.search("anything", &opts(Mode::Auto)).unwrap().status, SearchStatus::NotRecorded);

    let t = Temp::new("weak");
    let (e, _) = engine(&t);
    let r = e.search("zxqv wjkp", &opts(Mode::Auto)).unwrap();
    assert_eq!(r.status, SearchStatus::WeakMatch, "best score {:?}", r.hits.first().map(|h| h.score));
}

#[test]
fn semantic_search_follows_edits_rollbacks_and_forgetting() {
    let t = Temp::new("current");
    let (mut e, _) = engine(&t);
    let find = |e: &Engine, q: &str| e.search(q, &opts(Mode::Semantic)).unwrap().hits.into_iter().map(|h| h.text).collect::<Vec<_>>();

    e.store_item("travel", "Flights must be booked two weeks ahead.\n\nThe travel allowance is $3,500 per trip.", StoreOptions::default()).unwrap();
    assert!(find(&e, "travel budget per trip").iter().all(|t| !t.contains("$2,000")), "the old passage is not current");
    assert!(find(&e, "travel allowance per trip")[0].contains("$3,500"));

    e.store.rollback_item("travel", 1).unwrap();
    assert!(find(&e, "travel budget per trip")[0].contains("$2,000"), "its vector was kept, so no re-embedding is needed");

    e.store.forget_item("security").unwrap();
    assert!(find(&e, "encrypted laptops").iter().all(|t| !t.contains("encrypted")), "forgotten text never comes back");
}

#[test]
fn the_index_catches_up_with_writes_made_without_it() {
    let t = Temp::new("catchup");
    {
        let mut s = Store::open(&t.0).unwrap();
        s.store_item("notes", "The server room code is 4471.\n\nBackups run every night at two.").unwrap();
    }
    let e = Engine::open(&t.0, Box::new(HashEmbedder::default())).unwrap();
    assert_eq!(e.vector_count(), 2);
    assert_eq!(e.search("nightly backup", &opts(Mode::Semantic)).unwrap().hits[0].position, 1);
    assert!(vector_dir(&t.0, "hash-256").join("scan.bin").exists());
}

#[test]
fn results_respect_the_limit_and_the_budget() {
    let t = Temp::new("budget");
    let (e, _) = engine(&t);
    let all = e.search("the", &SearchOptions { mode: Mode::Semantic, limit: 4, ..Default::default() }).unwrap();
    assert_eq!(all.hits.len(), 4);
    let tight = e.search("the", &SearchOptions { mode: Mode::Semantic, limit: 4, budget_chars: 60, ..Default::default() }).unwrap();
    assert!(tight.hits.len() < 4 && tight.truncated);
    assert!(!tight.hits.is_empty(), "the first result is always returned");
}

/// Speed of the bit scan. Run with:
/// cargo test --release -p keptdb-search scan_speed -- --ignored --nocapture
#[test]
#[ignore]
fn scan_speed() {
    for (dim, count) in [(256usize, 1_000_000usize), (768, 1_000_000)] {
        let dir = std::env::temp_dir().join(format!("keptdb-vectors-bench-{dim}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut index = VectorIndex::open(&dir, "bench", dim).unwrap();
        let mut seed = 1u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        };
        let mut id = 0;
        while id < count as i64 {
            let batch: Vec<(i64, Vec<f32>)> = (0..10_000).map(|_| { id += 1; (id, (0..dim).map(|_| next()).collect()) }).collect();
            index.append(&batch).unwrap();
        }
        let query: Vec<f32> = (0..dim).map(|_| next()).collect();
        index.search(&query, 10, 200); // warm the page cache
        let start = std::time::Instant::now();
        let runs = 20;
        for _ in 0..runs {
            assert_eq!(index.search(&query, 10, 200).len(), 10);
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 / runs as f64;
        let mb = (dim / 8 + dim + 8) * count / 1_000_000;
        println!("{count} vectors, {dim} dimensions: {ms:.1} ms per query (scan + rescore of 200), {mb} MB on disk");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn an_engine_without_an_embedder_searches_by_keyword_and_catches_up_when_one_is_attached() {
    let t = Temp::new("detached");
    let mut e = Engine::open_keyword_only(&t.0).unwrap();
    e.store_item("handbook", "Office hours are nine to five.\n\nLunch is served at noon.", StoreOptions::default()).unwrap();
    assert!(!e.has_embedder());
    assert_eq!(e.vector_count(), 0);

    // Every word present: found. Only some words present: a lead, not an answer.
    let exact = e.search("office hours", &SearchOptions::default()).unwrap();
    assert_eq!((exact.status, exact.path), (SearchStatus::Found, Path_::Keyword));
    let partial = e.search("office parking", &SearchOptions::default()).unwrap();
    assert_eq!((partial.status, partial.hits.len()), (SearchStatus::WeakMatch, 1));
    assert_eq!(e.search("quarterly revenue", &SearchOptions::default()).unwrap().status, SearchStatus::NotRecorded);

    // Attaching embeds what was stored meanwhile; detaching keeps the files.
    assert_eq!(e.attach(Box::new(HashEmbedder::default())).unwrap(), 2);
    assert_eq!(e.vector_count(), 2);
    assert!(e.detach());
    e.store_item("menu", "Soup of the day is tomato.", StoreOptions::default()).unwrap();
    assert_eq!(e.attach(Box::new(HashEmbedder::default())).unwrap(), 1);
    assert_eq!(e.vector_count(), 3);
}
