//! Keyword search, exact text search and forgetting.

use keptdb_core::{query_terms, Cardinality, Match, Status, Store};

fn new() -> Store {
    let mut s = Store::open_in_memory().unwrap();
    s.store_item("handbook", "# Handbook\n\nOffice hours are 9 to 5 on weekdays.\n\nLunch is served at noon in the canteen.").unwrap();
    s.store_item("travel", "Flights must be booked two weeks ahead.\n\nThe travel budget is $2,000 per trip.").unwrap();
    s
}

#[test]
fn stopwords_are_dropped_from_queries() {
    assert_eq!(query_terms("What are the office hours?"), vec!["office", "hours"]);
    assert_eq!(query_terms("who is it"), vec!["who", "is", "it"], "a query of only function words is kept whole");
}

#[test]
fn keyword_search_ranks_the_matching_passage_first() {
    let s = new();
    let hits = s.search_passages("what are the office hours", Match::All, 5).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].item.as_str(), hits[0].position), ("handbook", 1));
    assert!(s.search_passages("office budget", Match::All, 5).unwrap().is_empty(), "no passage has both words");
    assert_eq!(s.search_passages("office budget", Match::Any, 5).unwrap().len(), 2);
    assert!(s.search_passages("?!", Match::Any, 5).unwrap().is_empty());
}

#[test]
fn search_sees_only_current_versions() {
    let mut s = new();
    s.store_item("travel", "Flights must be booked two weeks ahead.\n\nThe travel budget is $3,500 per trip.").unwrap();
    assert!(s.search_passages("2,000", Match::All, 5).unwrap().is_empty(), "the old budget is no longer current");
    assert_eq!(s.search_passages("3,500", Match::All, 5).unwrap().len(), 1);
    assert!(s.read_version("travel", 1).unwrap().contains("$2,000"), "the old version is still readable");
    s.rollback_item("travel", 1).unwrap();
    assert_eq!(s.search_passages("2,000", Match::All, 5).unwrap().len(), 1, "a rollback makes it current again");
}

#[test]
fn grep_finds_exact_text_with_and_without_the_trigram_index() {
    let mut s = new();
    for round in 0..2 {
        let hits = s.grep("noon in the CANTEEN", 5).unwrap();
        assert_eq!(hits.len(), 1, "round {round}");
        assert_eq!(hits[0].item, "handbook");
        assert_eq!(s.grep("$2,0", 5).unwrap().len(), 1, "round {round}: punctuation and partial words");
        assert_eq!(s.grep("ee", 5).unwrap().len(), 3, "round {round}: shorter than a trigram");
        assert!(s.grep("no such text", 5).unwrap().is_empty());
        s.enable_trigram_index().unwrap();
    }
    s.store_item("later", "Written after the trigram index was enabled.").unwrap();
    assert_eq!(s.grep("trigram index", 5).unwrap().len(), 1);
}

#[test]
fn passages_can_be_followed_by_id() {
    let s = new();
    let all = s.passages_after(0, 100).unwrap();
    assert_eq!(all.len(), 5);
    assert_eq!(s.passages_after(all[2].0, 100).unwrap().len(), 2);
    assert_eq!(s.locate_passage(all[1].0).unwrap()[0].item, "handbook");
}

#[test]
fn forgetting_an_item_removes_its_text_everywhere() {
    let mut s = new();
    s.store_item("copy", "Lunch is served at noon in the canteen.").unwrap(); // shares a passage
    s.store_item("handbook", "# Handbook\n\nOffice hours are 10 to 6.").unwrap(); // version 2
    s.enable_trigram_index().unwrap();

    assert_eq!(s.forget_item("handbook").unwrap(), Some(3), "the shared passage survives; three others go");
    assert_eq!(s.read_item("handbook").unwrap(), None);
    assert!(s.grep("Office hours", 5).unwrap().is_empty());
    assert!(s.search_passages("weekdays", Match::Any, 5).unwrap().is_empty());
    assert_eq!(s.grep("canteen", 5).unwrap().len(), 1, "the other item keeps its text");
    assert!(s.log().unwrap().iter().all(|e| !e.summary.contains("handbook")), "the name is gone from the log");
    assert!(s.verify_content().unwrap());
    assert_eq!(s.forget_item("handbook").unwrap(), None);
}

#[test]
fn forgetting_a_subject_removes_its_facts_and_writes() {
    let mut s = Store::open_in_memory().unwrap();
    s.define_attribute("lives_in", Cardinality::One, "").unwrap();
    s.put("Asha Menon", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha", "lives_in", "Pune", 5).unwrap();
    s.put("Ravi", "lives_in", "Delhi", 1).unwrap();
    s.alias("Asha Menon", "Asha").unwrap();

    assert_eq!(s.forget_subject("Asha Menon").unwrap(), 3, "two facts and the alias");
    for name in ["Asha", "Asha Menon"] {
        assert_eq!(s.fact(name, "lives_in").unwrap().status, Status::NotRecorded);
        assert!(s.history(name, "lives_in").unwrap().is_empty());
    }
    assert!(s.log().unwrap().iter().all(|e| !e.summary.contains("Asha")));
    assert_eq!(s.fact("Ravi", "lives_in").unwrap().values(), vec!["Delhi"]);
    let facts = s.all_facts().unwrap();
    s.rebuild().unwrap();
    assert_eq!(facts, s.all_facts().unwrap());
}
