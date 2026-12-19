//! Suggested questions are ones the store can answer.

use keptdb_core::{Cardinality, NewFact, Trust};
use keptdb_search::{AskStatus, Engine};

fn engine(name: &str) -> (Engine, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("keptdb-suggest-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut engine = Engine::open_keyword_only(dir.join("m.db")).unwrap();
    for (attribute, card) in [("diet", Cardinality::One), ("city", Cardinality::One), ("allergies", Cardinality::Many), ("api_port", Cardinality::One)] {
        engine.store.define_attribute(attribute, card, "").unwrap();
    }
    let facts = [("Maya", "diet", "vegetarian", 1), ("Maya", "diet", "vegan", 2), ("Maya", "city", "Pune", 3), ("Maya", "allergies", "peanuts", 4), ("Maya", "allergies", "shellfish", 5), ("orion", "api_port", "8080", 6)];
    for (subject, attribute, value, at) in facts {
        engine.store.put_with(NewFact { subject, attribute, value, valid_from: at, trust: Trust::User, source: "test" }).unwrap();
    }
    (engine, dir)
}

#[test]
fn every_suggestion_is_a_question_the_store_answers() {
    let (engine, dir) = engine("all");
    let all = engine.suggest("", 10, None, 100).unwrap();
    // Newest first, one per thing known, however many values or versions it has.
    assert_eq!(all, ["What is orion's api port?", "What are Maya's allergies?", "What is Maya's city?", "What is Maya's diet?"]);
    for question in &all {
        assert_eq!(engine.ask(question, 100).unwrap().status, AskStatus::Found, "{question}");
    }
    assert_eq!(engine.suggest("", 2, None, 100).unwrap().len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn suggestions_narrow_as_someone_types_and_follow_an_answer() {
    let (engine, dir) = engine("typed");
    assert_eq!(engine.suggest("maya", 10, None, 100).unwrap().len(), 3);
    assert_eq!(engine.suggest("what is may", 10, None, 100).unwrap(), ["What is Maya's city?", "What is Maya's diet?"]);
    assert_eq!(engine.suggest("Maya di", 10, None, 100).unwrap(), ["What is Maya's diet?"]);
    assert_eq!(engine.suggest("what is maya's d", 10, None, 100).unwrap(), ["What is Maya's diet?"]);
    assert_eq!(engine.suggest("port", 10, None, 100).unwrap(), ["What is orion's api port?"]);
    assert!(engine.suggest("arjun", 10, None, 100).unwrap().is_empty());
    // After "What is Maya's diet?": the other things known about Maya.
    assert_eq!(engine.suggest("Maya", 10, Some(("maya", "diet")), 100).unwrap(), ["What are Maya's allergies?", "What is Maya's city?"]);
    let _ = std::fs::remove_dir_all(dir);
}
