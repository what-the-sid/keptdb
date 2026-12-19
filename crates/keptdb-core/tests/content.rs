//! Versioned content: storing, reading back, history, diff, snapshots, rollback.

use keptdb_core::{split_passages, Cardinality, Change, Store, StoreOptions, Trust};

const V1: &str = "# Handbook\n\nOffice hours are 9 to 5.\n\nLunch is at noon.\n";
const V2: &str = "# Handbook\n\nOffice hours are 10 to 6.\n\nLunch is at noon.\n";

fn new() -> Store {
    Store::open_in_memory().unwrap()
}

#[test]
fn text_reads_back_exactly() {
    let mut s = new();
    for text in [V1, "", "one line", "\n\n\nleading blank lines", "trailing\n\n\n\n", "a\nb\n\nc\r\n\r\nd", "naïve — ünïcödé\n\n日本語"] {
        s.store_item("doc", text).unwrap();
        assert_eq!(s.read_item("doc").unwrap().as_deref(), Some(text));
    }
}

#[test]
fn missing_item_is_none() {
    assert_eq!(new().read_item("nothing").unwrap(), None);
}

#[test]
fn same_text_adds_no_version() {
    let mut s = new();
    assert!(s.store_item("doc", V1).unwrap().changed);
    let again = s.store_item("doc", V1).unwrap();
    assert!(!again.changed);
    assert_eq!((again.version.number, s.item_history("doc").unwrap().len()), (1, 1));
}

#[test]
fn an_edit_stores_only_the_changed_passage() {
    let mut s = new();
    assert_eq!(s.store_item("doc", V1).unwrap().new_passages, 3);
    let second = s.store_item("doc", V2).unwrap();
    assert_eq!((second.version.number, second.new_passages), (2, 1));
    assert_eq!(s.passage_count().unwrap(), 4);
}

#[test]
fn passages_shared_between_items_are_stored_once() {
    let mut s = new();
    s.store_item("a", V1).unwrap();
    assert_eq!(s.store_item("b", V1).unwrap().new_passages, 0);
    assert_eq!(s.passage_count().unwrap(), 3);
}

#[test]
fn old_versions_stay_readable() {
    let mut s = new();
    s.store_item("doc", V1).unwrap();
    s.store_item("doc", V2).unwrap();
    assert_eq!(s.read_version("doc", 1).unwrap(), V1);
    assert_eq!(s.read_version("doc", 2).unwrap(), V2);
    assert!(s.read_version("doc", 3).is_err());
}

#[test]
fn history_records_who_and_why() {
    let mut s = new();
    s.store_item("doc", V1).unwrap();
    s.store_item_with("doc", V2, StoreOptions { trust: Trust::Document, source: "hr.pdf", note: "new hours" }).unwrap();
    let h = s.item_history("doc").unwrap();
    assert_eq!(h.len(), 2);
    assert_eq!((h[1].trust, h[1].source.as_str(), h[1].note.as_str(), h[1].passages), (Trust::Document, "hr.pdf", "new hours", 3));
    assert!(h[0].recorded_at < h[1].recorded_at);
}

#[test]
fn diff_shows_what_changed() {
    let mut s = new();
    s.store_item("doc", V1).unwrap();
    s.store_item("doc", V2).unwrap();
    assert_eq!(
        s.diff("doc", 1, 2).unwrap(),
        vec![
            Change::Same("# Handbook".into()),
            Change::Removed("Office hours are 9 to 5.".into()),
            Change::Added("Office hours are 10 to 6.".into()),
            Change::Same("Lunch is at noon.\n".into()),
        ]
    );
    assert!(s.diff("doc", 1, 1).unwrap().iter().all(|c| matches!(c, Change::Same(_))));
}

#[test]
fn rollback_adds_a_version_and_keeps_history() {
    let mut s = new();
    s.store_item("doc", V1).unwrap();
    s.store_item("doc", V2).unwrap();
    let back = s.rollback_item("doc", 1).unwrap();
    assert_eq!(back.number, 3);
    assert!(back.note.contains("rollback to version 1"));
    assert_eq!(s.read_item("doc").unwrap().as_deref(), Some(V1));
    assert_eq!(s.read_version("doc", 2).unwrap(), V2, "the rolled-back version is still there");
    assert_eq!(s.passage_count().unwrap(), 4, "a rollback stores no new passages");
    assert!(s.rollback_item("doc", 9).is_err());
}

#[test]
fn a_snapshot_reads_items_and_facts_as_they_were() {
    let mut s = new();
    s.define_attribute("lives_in", Cardinality::One, "").unwrap();
    s.store_item("doc", V1).unwrap();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap();
    let before = s.snapshot("before the move").unwrap();

    s.store_item("doc", V2).unwrap();
    s.put("Asha", "lives_in", "Pune", 2).unwrap();
    s.store_item("later", "written after the snapshot").unwrap();

    assert_eq!(s.snapshot_seq("before the move").unwrap(), before);
    assert_eq!(s.read_item_at("doc", before).unwrap().as_deref(), Some(V1));
    assert_eq!(s.read_item_at("later", before).unwrap(), None);
    assert_eq!(s.believed_at(before, "Asha", "lives_in").unwrap().values(), vec!["Kochi"]);
    assert_eq!(s.read_item("doc").unwrap().as_deref(), Some(V2));
    assert_eq!(s.fact("Asha", "lives_in").unwrap().values(), vec!["Pune"]);
    assert!(s.snapshot("before the move").is_err(), "snapshot names are not reused");
}

#[test]
fn content_writes_do_not_disturb_fact_replay() {
    let mut s = new();
    s.define_attribute("lives_in", Cardinality::One, "").unwrap();
    s.put("Asha", "lives_in", "Kochi", 1).unwrap();
    s.store_item("doc", V1).unwrap();
    s.put("Asha", "lives_in", "Pune", 2).unwrap();
    let facts = s.all_facts().unwrap();
    s.rebuild().unwrap();
    assert_eq!(facts, s.all_facts().unwrap());
    assert_eq!(s.read_item("doc").unwrap().as_deref(), Some(V1));
}

/// Random edits to a document: every version reads back exactly, the store
/// verifies, and storage grows with the edits, not with the document.
#[test]
fn random_edits_round_trip() {
    let mut seed = 7u64;
    let mut next = |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let mut s = new();
    let mut paragraphs: Vec<String> = (0..40).map(|i| format!("Paragraph {i} of the original text.")).collect();
    let mut texts = Vec::new();
    s.store_item("doc", &paragraphs.join("\n\n")).unwrap();
    for step in 0..60 {
        let i = next(paragraphs.len() as u64) as usize;
        match next(4) {
            0 => paragraphs.insert(i, format!("Inserted at step {step}.")),
            1 if paragraphs.len() > 2 => {
                paragraphs.remove(i);
            }
            2 => {
                let j = next(paragraphs.len() as u64) as usize;
                paragraphs.swap(i, j);
            }
            _ => paragraphs[i] = format!("Edited at step {step}."),
        }
        let text = paragraphs.join(if step % 2 == 0 { "\n\n" } else { "\n\n\n" });
        assert_eq!(split_passages(&text).iter().flat_map(|(p, sep)| [*p, *sep]).collect::<String>(), text);
        let stored = s.store_item("doc", &text).unwrap();
        assert!(stored.new_passages <= 1, "step {step}: an edit of one paragraph stored {} passages", stored.new_passages);
        texts.push((stored.version.number, text));
    }
    for (number, text) in &texts {
        assert_eq!(&s.read_version("doc", *number).unwrap(), text);
    }
    assert!(s.verify_content().unwrap());
    assert!(s.passage_count().unwrap() <= 40 + 60);
}
