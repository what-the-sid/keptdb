//! Plain questions answered from facts.
//!
//! The first test needs no model. The second measures a set of 61 questions
//! with the real embedding model. The thresholds in `ask.rs` were chosen on
//! this same set, so it shows what they do, not how they generalize:
//! cargo test --release -p keptdb-search --features model2vec --test ask -- --ignored --nocapture

use keptdb_core::{date_to_ms, Cardinality, NewFact, Store, Trust};
use keptdb_search::{AskStatus, Embedder, Engine, HashEmbedder, Via};

const NOW: &str = "2026-12-19";

fn day(date: &str) -> i64 {
    date_to_ms(date).unwrap()
}

/// Four subjects with fifteen attributes, some described and some not.
fn fill(store: &mut Store) {
    let attributes = [
        ("diet", Cardinality::One, ""),
        ("city", Cardinality::One, "the city a person lives in"),
        ("allergy", Cardinality::Many, ""),
        ("employer", Cardinality::One, "the company a person works for"),
        ("job_title", Cardinality::One, ""),
        ("speaks", Cardinality::Many, "a language a person speaks"),
        ("manager", Cardinality::One, ""),
        ("status", Cardinality::One, ""),
        ("deadline", Cardinality::One, ""),
        ("owner", Cardinality::One, ""),
        ("database", Cardinality::One, ""),
        ("api_port", Cardinality::One, ""),
        ("plan", Cardinality::One, "the subscription plan a customer is on"),
        ("seats", Cardinality::One, ""),
        ("uses_integration", Cardinality::Many, ""),
    ];
    for (name, cardinality, definition) in attributes {
        store.define_attribute(name, cardinality, definition).unwrap();
    }
    let facts = [
        ("Maya", "diet", "vegetarian", "2026-01-10", Trust::User),
        ("Maya", "diet", "vegan", "2026-03-02", Trust::User),
        ("Maya", "diet", "pescatarian", "2026-02-01", Trust::User),
        ("Maya", "diet", "keto", "2026-04-01", Trust::Agent),
        ("Maya", "city", "Kochi", "2022-05-01", Trust::User),
        ("Maya", "city", "Bengaluru", "2024-02-01", Trust::User),
        ("Maya", "allergy", "peanuts", "2026-01-10", Trust::User),
        ("Maya", "allergy", "shellfish", "2026-03-02", Trust::User),
        ("Maya", "job_title", "designer", "2023-01-01", Trust::User),
        ("Arjun Rao", "employer", "Northwind", "2021-06-01", Trust::User),
        ("Arjun Rao", "city", "Pune", "2021-06-01", Trust::User),
        ("Arjun Rao", "speaks", "Hindi", "2021-06-01", Trust::User),
        ("Arjun Rao", "speaks", "English", "2021-06-01", Trust::User),
        ("Arjun Rao", "speaks", "Marathi", "2021-06-01", Trust::User),
        ("Arjun Rao", "manager", "Leela", "2025-01-01", Trust::User),
        ("Orion", "status", "in review", "2026-11-01", Trust::User),
        ("Orion", "deadline", "2026-12-30", "2026-10-01", Trust::User),
        ("Orion", "owner", "Arjun Rao", "2026-01-01", Trust::User),
        ("Orion", "database", "SQLite", "2026-01-01", Trust::User),
        ("Orion", "api_port", "8787", "2026-01-01", Trust::User),
        ("Acme", "plan", "Pro", "2025-03-01", Trust::Tool),
        ("Acme", "plan", "Enterprise", "2026-03-01", Trust::Tool),
        ("Acme", "seats", "40", "2026-03-01", Trust::Tool),
        ("Acme", "uses_integration", "Slack", "2025-03-01", Trust::Tool),
        ("Acme", "uses_integration", "Jira", "2026-03-10", Trust::Tool),
    ];
    store.store_item("maya/notes", "Maya cooks for four people on Sundays and likes meals that take under 40 minutes.\n\nShe is training for a half marathon in October and runs on Tuesday and Friday mornings.\n\nHer sister Priya visits in the first week of every month.").unwrap();
    store.store_item("handbook", "Employees may work from home two days a week.\n\nThe canteen serves lunch at noon.\n\nExports are limited to 50,000 rows on the Pro plan.").unwrap();
    for (subject, attribute, value, since, trust) in facts {
        store.put_with(NewFact { subject, attribute, value, valid_from: day(since), trust, source: "test" }).unwrap();
    }
}

enum Expect {
    /// These values, in any order.
    Values(&'static [&'static str]),
    Yes(bool),
    /// Nothing may be given as the answer: no fact, and no note presented as one.
    Missing,
    /// A note holding this text, given as the answer.
    Note(&'static str),
}
use Expect::*;

struct Folder(std::path::PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn engine(embedder: Box<dyn Embedder>) -> (Folder, Engine) {
    // Tests run side by side, so each gets a folder of its own.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("keptdb-ask-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut engine = Engine::open(dir.join("ask.db"), embedder).unwrap();
    let dir = Folder(dir);
    fill(&mut engine.store);
    engine.sync().unwrap();
    (dir, engine)
}

/// Returns (right, wrong answer given, answer withheld).
fn grade(engine: &Engine, cases: &[(&str, Expect)], show: bool) -> (usize, usize, usize) {
    let (mut right, mut wrong, mut withheld) = (0, 0, 0);
    for (question, expect) in cases {
        let got = engine.ask(question, day(NOW)).unwrap();
        let answered = !got.facts.is_empty() || (got.status == AskStatus::Found && !matches!(expect, Note(_)));
        let mut have: Vec<String> = got.values.iter().map(|v| v.to_lowercase()).collect();
        have.sort();
        let ok = match expect {
            Values(want) => {
                let mut want: Vec<String> = want.iter().map(|v| v.to_lowercase()).collect();
                want.sort();
                answered && have == want
            }
            Yes(want) => got.yes == Some(*want),
            Missing => !answered && got.status != AskStatus::Found,
            Note(text) => got.status == AskStatus::Found && got.answer.contains(text),
        };
        if ok {
            right += 1;
        } else if answered {
            wrong += 1;
        } else {
            withheld += 1;
        }
        if show && (!ok || got.via == Via::Meaning || got.via == Via::Search) {
            println!("  {} {question:48} -> {:?} {:?} {:.2} | {}", if ok { "ok  " } else { "MISS" }, got.via, got.attribute, got.score, got.answer);
        }
    }
    (right, wrong, withheld)
}

const BY_NAME: &[(&str, Expect)] = &[
    ("What is Maya's diet?", Values(&["vegan"])),
    ("maya city", Values(&["Bengaluru"])),
    ("What are Maya's allergies?", Values(&["peanuts", "shellfish"])),
    ("What is the status of Orion?", Values(&["in review"])),
    ("What is the deadline for Orion?", Values(&["2026-12-30"])),
    ("Which plan is Acme on?", Values(&["Enterprise"])),
    ("How many seats does Acme have?", Values(&["40"])),
    ("What database does Orion use?", Values(&["SQLite"])),
    ("Who is the owner of Orion?", Values(&["Arjun Rao"])),
    ("What is Arjun Rao's employer?", Values(&["Northwind"])),
    ("Who is Arjun's manager?", Values(&["Leela"])),
    ("What is Maya's job title?", Values(&["designer"])),
];

const BY_VALUE_AND_DATE: &[(&str, Expect)] = &[
    ("Is Maya vegan now?", Yes(true)),
    ("Is Maya vegetarian?", Yes(false)),
    ("Is Maya keto?", Yes(false)),
    ("Was Maya vegetarian in January 2026?", Yes(true)),
    ("Was Maya vegan on 2026-02-15?", Yes(false)),
    ("Does Arjun speak Marathi?", Yes(true)),
    ("Does Acme use Slack?", Yes(true)),
    ("Is Acme on the Pro plan?", Yes(false)),
    ("Was Acme on the Pro plan last year?", Yes(true)),
    ("Is Orion in review?", Yes(true)),
    ("What was Maya's diet on 15 January 2026?", Values(&["vegetarian"])),
    ("What was Maya's diet in February?", Values(&["pescatarian"])),
    ("What was Maya's diet in 2026?", Values(&["vegetarian", "pescatarian", "vegan"])),
    ("What was Maya's city in 2023?", Values(&["Kochi"])),
    ("What was Acme's plan last year?", Values(&["Pro"])),
];

const NOT_RECORDED: &[(&str, Expect)] = &[
    ("What is Arjun's diet?", Missing),
    ("Who is Maya's manager?", Missing),
    ("What is Maya's employer?", Missing),
    ("What is Acme's deadline?", Missing),
    ("Where does Priya live?", Missing),
    ("What is Maya's phone number?", Missing),
    ("What is Orion's budget?", Missing),
    ("When is Maya's birthday?", Missing),
    ("What car does Arjun drive?", Missing),
    ("What is Acme's revenue?", Missing),
    ("Where does Maya work?", Missing),
    ("What was Maya's diet in 2019?", Missing),
];

const NOTES: &[(&str, Expect)] = &[
    ("How long should a recipe for Maya take?", Note("under 40 minutes")),
    ("When does Maya run?", Note("Tuesday and Friday")),
    ("Who visits Maya every month?", Note("Priya")),
    ("How many rows can I export?", Note("50,000 rows")),
    ("When is lunch served?", Note("noon")),
    ("What is the remote working policy?", Note("work from home")),
    ("What race is Maya training for?", Note("half marathon")),
    ("How many people does Maya cook for?", Note("four people")),
];

const REWORDED: &[(&str, Expect)] = &[
    ("Where does Maya live?", Values(&["Bengaluru"])),
    ("What does Maya eat?", Values(&["vegan"])),
    ("What is Maya allergic to?", Values(&["peanuts", "shellfish"])),
    ("What does Maya do for a living?", Values(&["designer"])),
    ("Who does Arjun work for?", Values(&["Northwind"])),
    ("Which languages does Arjun know?", Values(&["Hindi", "English", "Marathi"])),
    ("Who is Arjun's boss?", Values(&["Leela"])),
    ("When is Orion due?", Values(&["2026-12-30"])),
    ("Who is responsible for Orion?", Values(&["Arjun Rao"])),
    ("What port does Orion's API listen on?", Values(&["8787"])),
    ("How many licences does Acme have?", Values(&["40"])),
    ("Which tools has Acme connected?", Values(&["Slack", "Jira"])),
    ("Where did Maya live in 2023?", Values(&["Kochi"])),
    ("What did Maya eat on 2026-02-15?", Values(&["pescatarian"])),
];

#[test]
fn questions_by_name_value_and_date_need_no_model() {
    let (_dir, engine) = engine(Box::new(HashEmbedder::default()));
    for (label, cases) in [("by name", BY_NAME), ("by value and date", BY_VALUE_AND_DATE)] {
        let (right, wrong, withheld) = grade(&engine, cases, true);
        assert_eq!((right, wrong, withheld), (cases.len(), 0, 0), "{label}");
    }
    // Without a model nothing may be answered wrongly: a question is answered or it is not.
    let (_, wrong, _) = grade(&engine, NOT_RECORDED, true);
    assert_eq!(wrong, 0, "a fact was given for something that is not recorded");
    let (_, wrong, _) = grade(&engine, REWORDED, false);
    assert_eq!(wrong, 0, "a reworded question got a wrong fact without a model");

    let now = engine.ask("Is Maya vegan now?", day(NOW)).unwrap();
    assert_eq!(now.status, AskStatus::Conflicting);
    assert_eq!(now.answer, "Yes. Maya's diet is vegan, since 2026-03-02 (test). On hold, not believed: keto (test).");
    let then = engine.ask("What was Maya's diet in January 2026?", day(NOW)).unwrap();
    assert_eq!(then.answer, "Maya's diet was vegetarian, from 2026-01-10 to 2026-02-01 (test).");
    assert_eq!(engine.ask("What is Arjun's diet?", day(NOW)).unwrap().answer, "Not recorded: Arjun Rao's diet.");
    // Priya is not a subject. A note mentions her, so it is offered as a lead, not as the answer.
    let priya = engine.ask("Where does Priya live?", day(NOW)).unwrap();
    assert_eq!(priya.status, AskStatus::WeakMatch);
    assert!(priya.answer.starts_with("Not recorded as a fact. The closest note: Her sister Priya visits"));
    assert_eq!(engine.ask("What is Orion's budget?", day(NOW)).unwrap().status, AskStatus::Unclear);
    // A note that holds the question's words is an answer, with or without a model.
    let (_, wrong, _) = grade(&engine, NOTES, false);
    assert_eq!(wrong, 0);
    assert_eq!(engine.ask("When is lunch served?", day(NOW)).unwrap().answer, "The canteen serves lunch at noon.");
}

/// A chain of follow-up questions, each carrying the subject and attribute of the answer before.
#[test]
fn follow_up_questions_keep_the_context() {
    let (_dir, engine) = engine(Box::new(HashEmbedder::default()));
    let steps: [(&str, &str, &[&str]); 9] = [
        ("What is Maya's diet?", "diet", &["vegan"]),
        ("and in February?", "diet", &["pescatarian"]),
        ("and on 2026-01-15?", "diet", &["vegetarian"]),
        ("What about her allergies?", "allergy", &["peanuts", "shellfish"]),
        ("and her city?", "city", &["Bengaluru"]),
        ("in 2023?", "city", &["Kochi"]),
        ("and Arjun?", "city", &["Pune"]),
        ("who is his manager?", "manager", &["Leela"]),
        ("What is the status of Orion?", "status", &["in review"]),
    ];
    let mut previous: Option<(String, Option<String>)> = None;
    for (question, attribute, values) in steps {
        let context = previous.as_ref().map(|(s, a)| (s.as_str(), a.as_deref()));
        let got = engine.ask_after(question, day(NOW), context).unwrap();
        assert_eq!((got.attribute.as_deref(), got.values.iter().map(String::as_str).collect::<Vec<_>>()), (Some(attribute), values.to_vec()), "{question} -> {}", got.answer);
        previous = Some((got.subject.clone().unwrap(), got.attribute.clone()));
    }
    // Is she vegan? A yes-or-no follow-up, by value.
    let yes = engine.ask_after("is she vegan?", day(NOW), Some(("Maya", Some("city")))).unwrap();
    assert_eq!((yes.yes, yes.attribute.as_deref()), (Some(true), Some("diet")));
    // A follow-up that asks something unknown is not answered with the old attribute.
    let unknown = engine.ask_after("and her phone number?", day(NOW), Some(("Maya", Some("diet")))).unwrap();
    assert!(unknown.facts.is_empty() && unknown.status == AskStatus::Unclear);
    // Without context the same words mean nothing.
    assert!(engine.ask("and in February?", day(NOW)).unwrap().facts.is_empty());
}

/// Rewordings taught once each. Teaching from a question about one subject
/// works for every subject.
#[test]
fn taught_wordings_are_understood_afterwards() {
    let (_dir, engine) = engine(Box::new(HashEmbedder::default()));
    let before = grade(&engine, REWORDED, false);
    let lessons = [
        ("What does Maya do for a living?", "job_title", "living"),
        ("boss", "manager", "boss"),
        ("When is Orion due?", "deadline", "due"),
        ("Who is responsible for Orion?", "owner", "responsible"),
        ("How many licences does Acme have?", "seats", "licences"),
        ("What does Maya eat?", "diet", "eat"),
        ("allergic", "allergy", "allergic"),
        ("languages", "speaks", "languages"),
        ("tools connected", "uses_integration", "tools connected"),
        ("What port does Orion's API listen on in 2026?", "api_port", "port api listen"),
        ("Who does Arjun work for?", "employer", "work"),
    ];
    for (wording, attribute, phrase) in lessons {
        assert_eq!(engine.teach(wording, attribute, "test", day(NOW)).unwrap(), phrase);
    }
    let after = grade(&engine, REWORDED, true);
    println!("reworded, no model: {} of {} before teaching, {} after", before.0, REWORDED.len(), after.0);
    assert_eq!(after, (REWORDED.len(), 0, 0));
    // Nothing else changed its answer.
    for cases in [BY_NAME, BY_VALUE_AND_DATE, NOT_RECORDED] {
        assert_eq!(grade(&engine, cases, true), (cases.len(), 0, 0));
    }
    // A wording taught on one subject works for another, including "not recorded".
    let maya = engine.ask("Who is Maya's boss?", day(NOW)).unwrap();
    assert_eq!((maya.via, maya.answer.as_str()), (Via::Taught, "Not recorded: Maya's manager."));
    assert_eq!(engine.ask("Is Leela Arjun's boss?", day(NOW)).unwrap().yes, Some(true));
    // It is an ordinary record: listed, moved, removed.
    assert!(engine.store.wordings().unwrap().contains(&("boss".to_string(), "manager".to_string(), "test".to_string())));
    assert_eq!(engine.store.learn_wording("boss", "owner", "test", 0).unwrap(), Some("manager".to_string()));
    assert!(engine.store.forget_wording("boss").unwrap());
    assert_eq!(engine.ask("Who is Arjun's boss?", day(NOW)).unwrap().via, Via::Nothing);
    assert!(engine.teach("Who is Maya?", "manager", "test", day(NOW)).is_err());
    assert!(engine.teach("boss", "no_such_attribute", "test", day(NOW)).is_err());
}

#[cfg(feature = "model2vec")]
#[test]
#[ignore]
fn measure_questions_with_the_embedding_model() {
    let model = keptdb_search::Model2Vec::load("minishlab/potion-base-8M").unwrap();
    let (_dir, engine) = engine(Box::new(model));
    let mut total = (0, 0, 0, 0);
    for (label, cases) in [("by name", BY_NAME), ("by value and date", BY_VALUE_AND_DATE), ("not recorded", NOT_RECORDED), ("reworded", REWORDED), ("from notes", NOTES)] {
        println!("{label}");
        let (right, wrong, withheld) = grade(&engine, cases, true);
        println!("{label}: {right} of {} right, {wrong} wrong, {withheld} not answered", cases.len());
        total = (total.0 + right, total.1 + wrong, total.2 + withheld, total.3 + cases.len());
    }
    println!("all: {} of {} right, {} wrong, {} not answered", total.0, total.3, total.1, total.2);
    let start = std::time::Instant::now();
    std::env::remove_var("KEPTDB_ASK_DEBUG");
    for _ in 0..200 {
        engine.ask("Where does Maya live?", day(NOW)).unwrap();
    }
    println!("time per question by meaning: {:.2} ms", start.elapsed().as_secs_f64() * 1000.0 / 200.0);
}
