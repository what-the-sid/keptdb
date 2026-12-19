//! Storing extracted facts: subject linking, trust, and the queue that follows the log.

use keptdb_core::{NewFact, Status, Store, StoreOptions, Trust};
use keptdb_extract::{find_subject, ingest_text, pending, run_pending, store_extracted, Catalogue, Extracted, IngestOptions, Linking, Scripted};

fn store() -> Store {
    let s = Store::open_in_memory().unwrap();
    Catalogue::defaults().install(&s).unwrap();
    s
}

fn fact(subject: &str, attribute: &str, value: &str, score: f32) -> Extracted {
    Extracted { subject: subject.into(), attribute: attribute.into(), value: value.into(), score, sentence: String::new() }
}

fn at(t: i64) -> IngestOptions<'static> {
    // Same trust as the facts written directly in these tests, so that updates are allowed.
    IngestOptions { valid_from: t, source: "test", trust: Trust::User, ..Default::default() }
}

fn value(s: &Store, subject: &str, attribute: &str) -> Vec<String> {
    s.fact(subject, attribute).unwrap().values().iter().map(|v| v.to_string()).collect()
}

#[test]
fn a_shorter_name_is_filed_under_the_one_subject_it_fits_and_can_be_separated_again() {
    let mut s = store();
    s.put("Asha Rao", "lives_in", "Kochi", 1).unwrap();
    let r = store_extracted(&mut s, vec![fact("Asha", "lives_in", "Pune", 0.9)], &at(2)).unwrap();
    assert_eq!(r.links.len(), 1);
    let link = r.links[0].seq;
    assert_eq!((r.links[0].name.as_str(), r.links[0].subject.as_str()), ("Asha", "asha rao"));
    assert_eq!(value(&s, "Asha Rao", "lives_in"), ["Pune"], "the new fact updated the existing person");
    assert_eq!(s.history("Asha Rao", "lives_in").unwrap().len(), 2);

    // A second mention needs no new link.
    let r = store_extracted(&mut s, vec![fact("Asha", "works_at", "Infosys", 0.9)], &at(3)).unwrap();
    assert!(r.links.is_empty());
    assert_eq!(value(&s, "Asha Rao", "works_at"), ["Infosys"]);

    // The link was wrong after all: undo it, and the two are separate people.
    s.undo(link).unwrap();
    assert_eq!(value(&s, "Asha Rao", "lives_in"), ["Kochi"]);
    assert_eq!(value(&s, "Asha", "lives_in"), ["Pune"]);
    assert!(s.check().unwrap());
}

#[test]
fn a_name_that_fits_two_subjects_is_left_alone() {
    let mut s = store();
    s.put("Asha Rao", "lives_in", "Kochi", 1).unwrap();
    s.put("Asha Menon", "lives_in", "Delhi", 1).unwrap();
    let r = store_extracted(&mut s, vec![fact("Asha", "lives_in", "Pune", 0.9)], &at(2)).unwrap();
    assert!(r.links.is_empty());
    assert_eq!(r.ambiguous, ["Asha"]);
    assert_eq!(value(&s, "Asha Rao", "lives_in"), ["Kochi"]);
    assert_eq!(value(&s, "Asha", "lives_in"), ["Pune"]);
}

#[test]
fn different_people_and_indirect_names_are_not_linked() {
    let mut s = store();
    s.put("Asha Rao", "lives_in", "Kochi", 1).unwrap();
    s.put("Project Orion", "status", "active", 1).unwrap();
    assert!(matches!(find_subject(&s, "Asha Menon").unwrap(), Linking::New));
    assert!(matches!(find_subject(&s, "Asha's manager").unwrap(), Linking::New));
    assert!(matches!(find_subject(&s, "asha rao").unwrap(), Linking::Known));
    assert!(matches!(find_subject(&s, "Orion").unwrap(), Linking::One(subject) if subject == "project orion"));
    assert!(matches!(find_subject(&s, "Dr. Rao").unwrap(), Linking::One(_)));

    // Once "Asha" is known to be Asha Rao, an Asha Menon is someone else.
    store_extracted(&mut s, vec![fact("Asha", "works_at", "Infosys", 0.9)], &at(2)).unwrap();
    assert!(matches!(find_subject(&s, "Asha Menon").unwrap(), Linking::New));
}

#[test]
fn trust_restatement_and_the_confidence_gate_are_reported() {
    let mut s = store();
    s.put_with(NewFact { subject: "Asha", attribute: "lives_in", value: "Pune", valid_from: 1, trust: Trust::User, source: "she said so" }).unwrap();
    let facts = vec![
        fact("Asha", "lives_in", "Paris", 0.9),   // an agent cannot overrule the user
        fact("Asha", "lives_in", "pune", 0.9),    // already known
        fact("Asha", "works_at", "Infosys", 0.9), // new
        fact("Asha", "spouse", "Infosys", 0.2),   // below the gate
        fact("Asha", "shoe_size", "38", 0.9),     // not in the catalogue
    ];
    let r = store_extracted(&mut s, facts, &IngestOptions { valid_from: 2, min_score: 0.5, ..Default::default() }).unwrap();
    assert_eq!((r.recorded.len(), r.restated, r.held.len(), r.uncertain.len()), (1, 1, 1, 1));
    assert_eq!(s.fact("Asha", "lives_in").unwrap().status, Status::Conflicting);
    assert_eq!(value(&s, "Asha", "lives_in"), ["Pune"]);
    assert_eq!(s.fact("Asha", "spouse").unwrap().status, Status::NotRecorded);
}

fn scripted() -> Scripted {
    Scripted::new()
        .sentence("Asha lives in Kochi.", &[(0.9, "Asha", "lives_in", "Kochi")], &[("Asha", "person")])
        .sentence("Asha lives in Pune.", &[(0.9, "Asha", "lives_in", "Pune")], &[("Asha", "person")])
        .sentence("Asha works at Infosys.", &[(0.9, "Asha", "works_at", "Infosys")], &[("Asha", "person")])
        .sentence("The marketing budget is $40,000.", &[(0.9, "the marketing budget", "budget", "$40,000")], &[])
}

#[test]
fn the_queue_reads_stored_documents_in_order_and_resumes() {
    let mut s = store();
    let model = scripted();
    let doc = || StoreOptions { trust: Trust::Document, source: "hr.pdf", note: "" };
    s.store_item_with("people", "Asha lives in Kochi.\n\nAsha works at Infosys.", doc()).unwrap();
    s.store_item("finance", "The marketing budget is $40,000.").unwrap();
    assert_eq!(pending(&s).unwrap(), 2);

    let r = run_pending(&mut s, &model, 1, 0.0).unwrap();
    assert_eq!((r.versions, r.passages, r.recorded), (1, 2, 2));
    assert_eq!(pending(&s).unwrap(), 1);
    assert_eq!(s.fact("marketing", "budget").unwrap().status, Status::NotRecorded, "not read yet");

    let r = run_pending(&mut s, &model, 10, 0.0).unwrap();
    assert_eq!((r.versions, r.recorded), (1, 1));
    assert_eq!(value(&s, "marketing", "budget"), ["$40,000"]);
    let f = &s.fact("Asha", "lives_in").unwrap().facts[0];
    assert_eq!((f.source.as_str(), f.trust), ("people@v1", Trust::Document), "a fact carries its document's version and trust");
    assert_eq!(run_pending(&mut s, &model, 10, 0.0).unwrap().versions, 0, "nothing left");

    // An edit: only the changed passage is read, and it updates the fact.
    s.store_item_with("people", "Asha lives in Pune.\n\nAsha works at Infosys.", doc()).unwrap();
    let r = run_pending(&mut s, &model, 10, 0.0).unwrap();
    assert_eq!((r.versions, r.passages, r.recorded), (1, 1, 1));
    assert_eq!(value(&s, "Asha", "lives_in"), ["Pune"]);
    assert_eq!(s.history("Asha", "lives_in").unwrap().len(), 2);
}

#[test]
fn reading_a_version_twice_after_a_crash_adds_nothing() {
    let mut s = store();
    let model = scripted();
    s.store_item("people", "Asha lives in Kochi.\n\nAsha works at Infosys.").unwrap();
    run_pending(&mut s, &model, 10, 0.0).unwrap();
    let before = s.all_facts().unwrap();

    // As if the process died before the position was saved.
    s.set_meta("extract.cursor", "0").unwrap();
    let r = run_pending(&mut s, &model, 10, 0.0).unwrap();
    assert_eq!((r.recorded, r.restated), (0, 2));
    assert_eq!(s.all_facts().unwrap(), before);
}

#[test]
fn a_message_is_read_and_stored_in_one_call() {
    let mut s = store();
    let r = ingest_text(&mut s, &scripted(), "Asha lives in Kochi. The marketing budget is $40,000.", &at(5)).unwrap();
    assert_eq!(r.recorded.len(), 2);
    assert_eq!(value(&s, "marketing", "budget"), ["$40,000"]);
}
