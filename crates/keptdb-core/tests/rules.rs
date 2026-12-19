//! The correctness rules. The first 13 tests are ported one for one from the
//! Python prototype (experiment/test_toy_store.py).

use keptdb_core::{Cardinality, NewFact, Status, Store, Trust};

fn new() -> Store {
    let s = Store::open_in_memory().unwrap();
    for a in ["lives_in", "works_at", "email"] {
        s.define_attribute(a, Cardinality::One, "").unwrap();
    }
    s.define_attribute("speaks_language", Cardinality::Many, "").unwrap();
    s
}

fn put_as(s: &mut Store, subject: &str, attribute: &str, value: &str, at: i64, trust: Trust, source: &str) -> i64 {
    s.put_with(NewFact { subject, attribute, value, valid_from: at, trust, source }).unwrap().id
}

fn sorted(mut v: Vec<&str>) -> Vec<&str> {
    v.sort();
    v
}

#[test]
fn single_value_replaced() {
    let mut s = new();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha", "lives_in", "Bengaluru", 2).unwrap();
    let r = s.fact("Asha", "lives_in").unwrap();
    assert_eq!((r.status, r.values()), (Status::Found, vec!["Bengaluru"]));
}

#[test]
fn past_is_kept() {
    let mut s = new();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha", "lives_in", "Bengaluru", 5).unwrap();
    assert_eq!(s.fact_at("Asha", "lives_in", 3).unwrap().values(), vec!["Kochi"]);
    assert_eq!(s.fact_at("Asha", "lives_in", 5).unwrap().values(), vec!["Bengaluru"]);
    assert_eq!(s.fact_at("Asha", "lives_in", 0).unwrap().status, Status::NotRecorded);
}

#[test]
fn late_arrival_does_not_override() {
    let mut s = new();
    s.put("Asha", "lives_in", "Bengaluru", 5).unwrap();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap(); // older fact learned later
    assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), vec!["Bengaluru"]);
    assert_eq!(s.fact_at("Asha", "lives_in", 3).unwrap().values(), vec!["Kochi"]);
}

#[test]
fn many_value_adds() {
    let mut s = new();
    s.put("Pablo", "speaks_language", "Spanish", 1).unwrap();
    s.put("Pablo", "speaks_language", "Portuguese", 2).unwrap();
    assert_eq!(sorted(s.fact("Pablo", "speaks_language").unwrap().values()), vec!["Portuguese", "Spanish"]);
}

#[test]
fn many_value_retract() {
    let mut s = new();
    s.put("Pablo", "speaks_language", "Spanish", 1).unwrap();
    s.put("Pablo", "speaks_language", "French", 2).unwrap();
    assert_eq!(s.retract("Pablo", "speaks_language", "French", 3).unwrap(), 1);
    assert_eq!(s.fact("Pablo", "speaks_language").unwrap().values(), vec!["Spanish"]);
    assert_eq!(sorted(s.fact_at("Pablo", "speaks_language", 2).unwrap().values()), vec!["French", "Spanish"]);
}

#[test]
fn restating_changes_nothing() {
    let mut s = new();
    s.put("Ravi", "works_at", "Infosys", 1).unwrap();
    s.put("Ravi", "works_at", "infosys ", 2).unwrap();
    assert_eq!(s.all_facts().unwrap().len(), 1);
    assert_eq!(s.fact("Ravi", "works_at").unwrap().values(), vec!["Infosys"]);
}

#[test]
fn lower_trust_cannot_replace() {
    let mut s = new();
    put_as(&mut s, "Tom", "email", "tom@example.com", 1, Trust::User, "");
    put_as(&mut s, "Tom", "email", "attacker@evil.example", 2, Trust::Web, "");
    let r = s.fact("Tom", "email").unwrap();
    assert_eq!((r.status, r.values()), (Status::Conflicting, vec!["tom@example.com"]));
    assert_eq!(s.conflicts().unwrap().len(), 1);
}

#[test]
fn equal_or_higher_trust_replaces() {
    let mut s = new();
    put_as(&mut s, "Tom", "email", "old@example.com", 1, Trust::Web, "");
    put_as(&mut s, "Tom", "email", "new@example.com", 2, Trust::User, "");
    let r = s.fact("Tom", "email").unwrap();
    assert_eq!((r.status, r.values()), (Status::Found, vec!["new@example.com"]));
}

#[test]
fn absence_is_knowable() {
    let mut s = new();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap();
    assert_eq!(s.fact("Asha", "works_at").unwrap().status, Status::NotRecorded);
    assert_eq!(s.fact("Nobody", "lives_in").unwrap().status, Status::NotRecorded);
}

#[test]
fn different_keys_do_not_interact() {
    let mut s = new();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha's sister", "lives_in", "Mumbai", 2).unwrap();
    s.put("Asha", "works_at", "TidePool", 3).unwrap();
    assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), vec!["Kochi"]);
    assert_eq!(s.keys().unwrap().len(), 3);
}

#[test]
fn believed_at() {
    let mut s = new();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha", "lives_in", "Bengaluru", 2).unwrap();
    assert_eq!(s.believed_at(1, "Asha", "lives_in").unwrap().values(), vec!["Kochi"]);
    assert_eq!(s.believed_at(2, "Asha", "lives_in").unwrap().values(), vec!["Bengaluru"]);
}

#[test]
fn why_names_the_rule_and_what_it_ended() {
    let mut s = new();
    put_as(&mut s, "Asha", "lives_in", "Kochi", 1, Trust::User, "chat 1");
    let id = put_as(&mut s, "Asha", "lives_in", "Bengaluru", 2, Trust::User, "chat 2");
    let text = s.why(id).unwrap().join("\n");
    assert!(text.contains("replaced the previous value") && text.contains("Kochi") && text.contains("chat 2"), "{text}");
}

#[test]
fn three_updates_keep_full_history() {
    let mut s = new();
    for (t, city) in ["Kochi", "Pune", "Delhi"].iter().enumerate() {
        s.put("Asha", "lives_in", city, t as i64 + 1).unwrap();
    }
    assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), vec!["Delhi"]);
    for (t, city) in [(1, "Kochi"), (2, "Pune"), (3, "Delhi")] {
        assert_eq!(s.fact_at("Asha", "lives_in", t).unwrap().values(), vec![city]);
    }
}

// ---- beyond the prototype -------------------------------------------------

#[test]
fn late_arrival_between_two_facts_splits_the_timeline() {
    let mut s = new();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha", "lives_in", "Delhi", 9).unwrap();
    s.put("Asha", "lives_in", "Pune", 5).unwrap(); // learned last, true in the middle
    for (t, city) in [(1, "Kochi"), (4, "Kochi"), (5, "Pune"), (8, "Pune"), (9, "Delhi")] {
        assert_eq!(s.fact_at("Asha", "lives_in", t).unwrap().values(), vec![city], "at {t}");
    }
    assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), vec!["Delhi"]);
}

#[test]
fn believed_at_sees_retractions_and_conflicts_only_after_they_happen() {
    let mut s = new();
    s.put("Pablo", "speaks_language", "French", 1).unwrap(); // write 1
    s.retract("Pablo", "speaks_language", "French", 2).unwrap(); // write 2
    assert_eq!(s.believed_at(1, "Pablo", "speaks_language").unwrap().values(), vec!["French"]);
    assert_eq!(s.believed_at(2, "Pablo", "speaks_language").unwrap().status, Status::NotRecorded);

    put_as(&mut s, "Tom", "email", "tom@example.com", 1, Trust::User, ""); // write 3
    put_as(&mut s, "Tom", "email", "x@evil.example", 2, Trust::Web, ""); // write 4
    assert_eq!(s.believed_at(3, "Tom", "email").unwrap().status, Status::Found);
    assert_eq!(s.believed_at(4, "Tom", "email").unwrap().status, Status::Conflicting);
}

#[test]
fn unknown_attribute_is_refused() {
    let mut s = new();
    assert!(s.put("Asha", "shoe_size", "38", 1).is_err());
    assert_eq!(s.last_seq().unwrap(), 0, "a refused write must leave no trace in the log");
}

#[test]
fn cardinality_cannot_be_changed() {
    let s = new();
    assert!(s.define_attribute("lives_in", Cardinality::Many, "").is_err());
    assert!(s.define_attribute("lives_in", Cardinality::One, "new wording").is_ok());
}

#[test]
fn keyword_search_finds_current_facts_only() {
    let mut s = new();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha", "lives_in", "Bengaluru", 2).unwrap();
    s.put("Ravi", "works_at", "Infosys", 1).unwrap();
    assert_eq!(s.search("bengaluru").unwrap().len(), 1);
    assert!(s.search("kochi").unwrap().is_empty(), "ended facts are not current");
    assert_eq!(s.search("ravi infosys").unwrap()[0].value, "Infosys");
}

#[test]
fn state_survives_close_and_reopen() {
    let path = std::env::temp_dir().join(format!("keptdb-reopen-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    {
        let mut s = Store::open(&path).unwrap();
        s.define_attribute("lives_in", Cardinality::One, "").unwrap();
        s.put("Asha", "lives_in", "Kochi", 1).unwrap();
        s.put("Asha", "lives_in", "Pune", 2).unwrap();
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), vec!["Pune"]);
    assert_eq!(s.fact_at("Asha", "lives_in", 1).unwrap().values(), vec!["Kochi"]);
    assert!(s.check().unwrap());
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
    }
}
