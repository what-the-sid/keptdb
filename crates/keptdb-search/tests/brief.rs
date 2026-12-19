//! The two calls made for hooks: `brief` at the start of a session and
//! `recall` on each message. What matters most is when they stay silent.

use keptdb_core::{Cardinality, NewFact, Trust};
use keptdb_search::{Engine, HashEmbedder, RECALL_CHARS};

struct Folder(std::path::PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn engine(name: &str) -> (Folder, Engine) {
    let dir = std::env::temp_dir().join(format!("keptdb-brief-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let engine = Engine::open(dir.join("m.db"), Box::new(HashEmbedder::default())).unwrap();
    (Folder(dir), engine)
}

fn put(engine: &mut Engine, subject: &str, attribute: &str, value: &str, at: i64, trust: Trust, source: &str) {
    engine.store.put_with(NewFact { subject, attribute, value, valid_from: at, trust, source }).unwrap();
}

fn project(engine: &mut Engine) {
    for (name, definition) in [("api_port", "the port the API server listens on"), ("test_runner", "the tool that runs the tests"), ("database", "the database the app stores data in")] {
        engine.store.define_attribute(name, Cardinality::One, definition).unwrap();
    }
    put(engine, "orion", "api_port", "8080", 10, Trust::User, "user");
    put(engine, "orion", "test_runner", "Jest", 10, Trust::User, "user");
    put(engine, "orion", "test_runner", "Vitest", 20, Trust::User, "user");
    put(engine, "orion", "database", "Postgres", 10, Trust::User, "user");
    put(engine, "orion", "database", "MySQL", 30, Trust::Agent, "a guess");
    let note = "We tried Redis for the job queue and dropped it: jobs were lost on restart.\n\nThe CSV export times out above 50,000 rows.";
    engine.store.store_item("notes/decisions", note).unwrap();
    engine.sync().unwrap();
}

#[test]
fn an_empty_store_says_nothing() {
    let (_dir, engine) = engine("empty");
    assert_eq!(engine.brief(1_600).unwrap(), "");
    assert_eq!(engine.recall("what port is the orion api on?", 100).unwrap(), None);
}

#[test]
fn the_brief_holds_what_is_true_now_and_what_is_disputed() {
    let (_dir, mut engine) = engine("brief");
    project(&mut engine);
    let brief = engine.brief(1_600).unwrap();
    assert!(brief.contains("orion: api_port = 8080; database = Postgres; test_runner = Vitest"), "{brief}");
    assert!(brief.contains("Disputed: orion database is Postgres (user), but a guess says MySQL."), "{brief}");
    assert!(brief.contains("Notes: notes/decisions"), "{brief}");
    // The replaced value and the guess are not listed as true.
    assert!(!brief.contains("Jest") && !brief.contains("database = MySQL"), "{brief}");
}

#[test]
fn the_brief_stays_within_its_size_and_drops_the_oldest() {
    let (_dir, mut engine) = engine("budget");
    engine.store.define_attribute("owner", Cardinality::One, "who is responsible").unwrap();
    for i in 0..200 {
        put(&mut engine, &format!("service-{i:03}"), "owner", "the platform team", 10, Trust::User, "user");
    }
    let brief = engine.brief(800).unwrap();
    assert!(brief.len() <= 800, "{} characters", brief.len());
    assert!(brief.contains("service-199") && !brief.contains("service-000:"), "{brief}");
    assert!(brief.contains("more subjects are stored"), "{brief}");
}

#[test]
fn recall_speaks_only_about_what_is_stored() {
    let (_dir, mut engine) = engine("recall");
    project(&mut engine);
    // Not questions, but they name a stored subject and something recorded about it.
    let said = engine.recall("bump the orion test runner config to run in parallel", 100).unwrap().unwrap();
    assert!(said.contains("orion's test runner is Vitest"), "{said}");
    let said = engine.recall("switch orion to a different database driver", 100).unwrap().unwrap();
    assert!(said.contains("orion's database is Postgres") && said.contains("On hold, not believed: MySQL"), "{said}");
    // A yes or no is not carried into a message that asked nothing.
    assert!(!engine.recall("is the orion api port 8080 still", 100).unwrap().unwrap().contains("Yes."));
    // Silence: nothing stored, small talk, a subject with nothing asked, pasted code.
    for message in ["rename the variable foo to bar in utils.ts", "write a haiku about spring", "thanks", "looks good", "open the orion repo", "```\nthe orion api port\n```"] {
        assert_eq!(engine.recall(message, 100).unwrap(), None, "{message}");
    }
    // A long message is cut, and the output has a ceiling.
    let long = format!("what is the orion api port? {}", "and more words ".repeat(400));
    assert!(engine.recall(&long, 100).unwrap().is_none_or(|s| s.len() <= RECALL_CHARS));
}

#[test]
fn context_gathers_everything_about_the_subject_a_request_names() {
    let (_folder, mut engine) = engine("context");
    project(&mut engine);
    let text = engine.context("help me move orion to a faster test setup", 1600, 100).unwrap();
    println!("{text}");
    assert!(text.starts_with("Known about orion:\n"), "{text}");
    for line in ["- database: Postgres", "- test runner: Vitest", "- Unconfirmed, do not rely on it: database MySQL"] {
        assert!(text.contains(line), "{line} missing from:\n{text}");
    }
    // A request about nothing stored gets nothing, and a small budget is kept.
    assert_eq!(engine.context("help me plan a holiday for Priya", 1600, 100).unwrap(), "");
    assert!(engine.context("help me move orion to a faster test setup", 80, 100).unwrap().chars().count() <= 80);
}
