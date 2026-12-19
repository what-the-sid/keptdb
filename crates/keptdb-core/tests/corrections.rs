//! Aliases, undo, conflict resolution and the durability setting.

use keptdb_core::{Cardinality, Durability, NewFact, Resolution, Status, Store, Trust};

fn new() -> Store {
    let s = Store::open_in_memory().unwrap();
    for a in ["lives_in", "email"] {
        s.define_attribute(a, Cardinality::One, "").unwrap();
    }
    s.define_attribute("speaks_language", Cardinality::Many, "").unwrap();
    s
}

fn web(s: &mut Store, subject: &str, attribute: &str, value: &str, at: i64) -> i64 {
    s.put_with(NewFact { subject, attribute, value, valid_from: at, trust: Trust::Web, source: "a web page" }).unwrap().id
}

// ---- aliases ----------------------------------------------------------------

#[test]
fn an_alias_merges_two_names_into_one_timeline() {
    let mut s = new();
    s.put("Asha Menon", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha", "lives_in", "Pune", 5).unwrap();
    assert_eq!(s.keys().unwrap().len(), 2, "two names, two keys, before the alias");

    s.alias("Asha Menon", "Asha").unwrap();
    assert_eq!(s.keys().unwrap().len(), 1);
    for name in ["Asha", "Asha Menon", "asha  menon"] {
        assert_eq!(s.fact(name, "lives_in").unwrap().values(), vec!["Pune"], "{name}");
        assert_eq!(s.fact_at(name, "lives_in", 3).unwrap().values(), vec!["Kochi"], "{name}");
    }
    assert_eq!(s.aliases_of("Asha").unwrap(), vec!["asha menon"]);
}

#[test]
fn writes_after_an_alias_use_the_shared_key() {
    let mut s = new();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap();
    s.alias("A. Menon", "Asha").unwrap();
    s.put("A. Menon", "lives_in", "Delhi", 2).unwrap();
    assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), vec!["Delhi"]);
    assert_eq!(s.history("Asha", "lives_in").unwrap().len(), 2);
}

#[test]
fn merging_applies_the_rules_not_the_order_of_names() {
    let mut s = new();
    s.put("Asha", "lives_in", "Pune", 5).unwrap(); // newer in the world, written first
    s.put("Asha Menon", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha Menon", "speaks_language", "Malayalam", 1).unwrap();
    s.put("Asha", "speaks_language", "malayalam", 2).unwrap(); // the same language, restated
    s.alias("Asha Menon", "Asha").unwrap();
    assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), vec!["Pune"]);
    assert_eq!(s.fact("Asha", "speaks_language").unwrap().values(), vec!["Malayalam"]);
}

#[test]
fn alias_chains_and_bad_aliases() {
    let mut s = new();
    s.put("Ash", "lives_in", "Kochi", 1).unwrap();
    s.alias("Ash", "Asha").unwrap();
    s.alias("Asha", "Asha Menon").unwrap(); // the target itself becomes an alias
    assert_eq!(s.fact("Asha Menon", "lives_in").unwrap().values(), vec!["Kochi"]);
    assert_eq!(s.fact("Ash", "lives_in").unwrap().values(), vec!["Kochi"]);
    assert!(s.alias("Asha Menon", "Ash").is_err(), "a name cannot be an alias of itself");
    assert!(s.alias("", "Asha").is_err());
}

#[test]
fn repointing_an_alias_moves_its_facts() {
    let mut s = new();
    s.alias("Ash", "Asha").unwrap();
    s.put("Ash", "lives_in", "Kochi", 1).unwrap();
    s.put("Ashok", "lives_in", "Delhi", 1).unwrap();
    s.alias("Ash", "Ashok").unwrap(); // it was the wrong person
    assert_eq!(s.fact("Asha", "lives_in").unwrap().status, Status::NotRecorded);
    assert_eq!(s.fact_at("Ashok", "lives_in", 1).unwrap().values().len(), 1);
    assert_eq!(s.keys().unwrap().len(), 1, "nothing is left behind under the old subject");
}

// ---- undo -------------------------------------------------------------------

#[test]
fn undo_takes_back_a_replacement() {
    let mut s = new();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha", "lives_in", "Pune", 5).unwrap();
    s.undo(2).unwrap();
    let r = s.fact("Asha", "lives_in").unwrap();
    assert_eq!((r.values(), r.facts[0].valid_to), (vec!["Kochi"], None));
    assert_eq!(s.history("Asha", "lives_in").unwrap().len(), 1);
    assert!(s.log().unwrap()[1].undone, "the log keeps the undone write");
}

#[test]
fn undo_takes_back_a_retraction() {
    let mut s = new();
    s.put("Pablo", "speaks_language", "French", 1).unwrap();
    s.retract("Pablo", "speaks_language", "French", 3).unwrap();
    assert_eq!(s.fact("Pablo", "speaks_language").unwrap().status, Status::NotRecorded);
    s.undo(2).unwrap();
    assert_eq!(s.fact("Pablo", "speaks_language").unwrap().values(), vec!["French"]);
}

#[test]
fn undo_leaves_other_subjects_alone_and_refuses_nonsense() {
    let mut s = new();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap();
    s.put("Ravi", "lives_in", "Delhi", 1).unwrap();
    let ravi = s.all_facts().unwrap().into_iter().find(|f| f.subject == "Ravi").unwrap();
    s.undo(1).unwrap();
    assert_eq!(s.fact("Asha", "lives_in").unwrap().status, Status::NotRecorded);
    assert_eq!(s.get(ravi.id).unwrap(), ravi, "an unrelated fact keeps its id and state");
    assert!(s.undo(1).is_err(), "already undone");
    assert!(s.undo(3).is_err(), "an undo cannot be undone");
    assert!(s.undo(99).is_err(), "no such write");
}

#[test]
fn undoing_an_early_write_keeps_later_ones() {
    let mut s = new();
    for (t, city) in [(1, "Kochi"), (2, "Pune"), (3, "Delhi")] {
        s.put("Asha", "lives_in", city, t).unwrap();
    }
    s.undo(2).unwrap(); // Pune never happened
    assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), vec!["Delhi"]);
    assert_eq!(s.fact_at("Asha", "lives_in", 2).unwrap().values(), vec!["Kochi"]);
}

// ---- conflicts ----------------------------------------------------------------

#[test]
fn accepting_the_held_statement_makes_it_current() {
    let mut s = new();
    s.put("Tom", "email", "tom@example.com", 1).unwrap();
    let held = web(&mut s, "Tom", "email", "tom@new.example", 2);
    assert_eq!(s.fact("Tom", "email").unwrap().status, Status::Conflicting);

    let r = s.resolve_conflict(held, Resolution::AcceptHeld).unwrap();
    assert_eq!((r.status, r.values()), (Status::Found, vec!["tom@new.example"]));
    assert_eq!(r.facts[0].trust, Trust::User, "the accepted value carries the user's trust");
    assert!(s.conflicts().unwrap().is_empty());
    assert_eq!(s.fact_at("Tom", "email", 1).unwrap().values(), vec!["tom@example.com"]);
    assert!(s.resolve_conflict(held, Resolution::AcceptHeld).is_err(), "already settled");
}

#[test]
fn keeping_the_current_fact_closes_the_conflict() {
    let mut s = new();
    s.put("Tom", "email", "tom@example.com", 1).unwrap();
    let held = web(&mut s, "Tom", "email", "attacker@evil.example", 2);
    let r = s.resolve_conflict(held, Resolution::KeepCurrent).unwrap();
    assert_eq!((r.status, r.values()), (Status::Found, vec!["tom@example.com"]));
    assert!(s.conflicts().unwrap().is_empty());
    let rejected = s.get(held).unwrap();
    assert!(rejected.held && rejected.rule.contains("rejected"), "the rejected statement stays on record");
}

#[test]
fn only_held_facts_can_be_resolved() {
    let mut s = new();
    let id = s.put("Tom", "email", "tom@example.com", 1).unwrap().id;
    assert!(s.resolve_conflict(id, Resolution::KeepCurrent).is_err());
}

// ---- everything together ------------------------------------------------------

#[test]
fn corrections_replay_from_the_log() {
    let mut s = new();
    s.put("Asha Menon", "lives_in", "Kochi", 1).unwrap(); // 1
    s.put("Asha", "lives_in", "Pune", 5).unwrap(); // 2
    s.put("Tom", "email", "tom@example.com", 1).unwrap(); // 3
    let held = web(&mut s, "Tom", "email", "tom@new.example", 2); // 4
    s.put("Asha", "lives_in", "Delhi", 9).unwrap(); // 5
    s.alias("Asha Menon", "Asha").unwrap(); // 6
    s.undo(5).unwrap(); // 7
    s.resolve_conflict(held, Resolution::AcceptHeld).unwrap(); // 8
    s.put("Asha Menon", "lives_in", "Goa", 12).unwrap(); // 9
    s.undo(1).unwrap(); // 10

    assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), vec!["Goa"]);
    assert_eq!(s.fact_at("Asha", "lives_in", 3).unwrap().status, Status::NotRecorded);
    assert_eq!(s.fact("Tom", "email").unwrap().values(), vec!["tom@new.example"]);

    let (facts, conflicts, aliases) = (s.all_facts().unwrap(), s.conflicts().unwrap(), s.aliases_of("Asha").unwrap());
    s.rebuild().unwrap();
    assert_eq!(facts, s.all_facts().unwrap());
    assert_eq!(conflicts, s.conflicts().unwrap());
    assert_eq!(aliases, s.aliases_of("Asha").unwrap());
}

#[test]
fn both_durability_modes_work_on_disk() {
    for (i, mode) in [Durability::Full, Durability::Fast].into_iter().enumerate() {
        let path = std::env::temp_dir().join(format!("keptdb-durability-{}-{i}.db", std::process::id()));
        {
            let mut s = Store::open_with(&path, mode).unwrap();
            s.define_attribute("lives_in", Cardinality::One, "").unwrap();
            s.put("Asha", "lives_in", "Kochi", 1).unwrap();
        }
        let s = Store::open_with(&path, mode).unwrap();
        assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), vec!["Kochi"]);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
    }
}

#[test]
fn undoing_an_alias_separates_the_two_subjects_again() {
    let mut s = Store::open_in_memory().unwrap();
    s.define_attribute("lives_in", Cardinality::One, "").unwrap();
    s.put("Asha Rao", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha", "lives_in", "Pune", 2).unwrap();
    s.alias("Asha", "Asha Rao").unwrap();
    let merge = s.last_seq().unwrap();
    s.put("Asha", "lives_in", "Delhi", 3).unwrap();
    assert_eq!(s.fact("Asha Rao", "lives_in").unwrap().values(), ["Delhi"]);
    assert_eq!(s.history("Asha Rao", "lives_in").unwrap().len(), 3);

    s.undo(merge).unwrap();
    assert_eq!(s.fact("Asha Rao", "lives_in").unwrap().values(), ["Kochi"]);
    assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), ["Delhi"], "writes made under the alias go back with it");
    assert_eq!(s.history("Asha", "lives_in").unwrap().len(), 2);
    assert!(s.aliases_of("Asha Rao").unwrap().is_empty());
    assert!(s.check().unwrap(), "a full replay of the log gives the same state");
    assert!(s.undo(merge).is_err(), "it cannot be undone twice");
}

#[test]
fn undoing_one_alias_keeps_the_others() {
    let mut s = Store::open_in_memory().unwrap();
    s.define_attribute("lives_in", Cardinality::One, "").unwrap();
    s.put("A. Rao", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha", "lives_in", "Pune", 2).unwrap();
    s.alias("A. Rao", "Asha Rao").unwrap();
    s.alias("Asha", "Asha Rao").unwrap();
    let second = s.last_seq().unwrap();
    assert_eq!(s.fact("Asha Rao", "lives_in").unwrap().values(), ["Pune"]);
    s.undo(second).unwrap();
    assert_eq!(s.fact("Asha Rao", "lives_in").unwrap().values(), ["Kochi"]);
    assert_eq!(s.fact("A. Rao", "lives_in").unwrap().values(), ["Kochi"]);
    assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), ["Pune"]);
    assert!(s.check().unwrap());
}
