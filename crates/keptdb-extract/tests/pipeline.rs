//! The steps between the model and the store, with a scripted model.

use keptdb_extract::{normalize_subject, resolve_pronouns, sentences, Catalogue, Extractor, Scripted};

fn nouns(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn text_is_split_into_sentences() {
    assert_eq!(sentences("Dr. Rao moved to Pune. She likes it! Budget: $1.5 million"), ["Dr. Rao moved to Pune.", "She likes it!", "Budget: $1.5 million"]);
    assert!(sentences("  ").is_empty());
}

#[test]
fn pronouns_take_the_last_subject() {
    let s = resolve_pronouns("She moved to Pune, and her manager is Meena.", Some("Asha"), Some("Asha"));
    assert_eq!(s, "Asha moved to Pune, and Asha's manager is Meena.");
    let s = resolve_pronouns("Its deadline is 10 March and it is active.", Some("Greta"), Some("Project Falcon"));
    assert_eq!(s, "Project Falcon's deadline is 10 March and Project Falcon is active.");
    assert_eq!(resolve_pronouns("She left.", None, None), "She left.", "nothing to replace it with");
}

#[test]
fn the_attribute_noun_is_trimmed_from_the_subject() {
    assert_eq!(normalize_subject("the marketing budget", &nouns(&["budget"])), "marketing");
    assert_eq!(normalize_subject("status of Project Orion", &nouns(&["status"])), "Project Orion");
    assert_eq!(normalize_subject("design team's office", &nouns(&["office", "headquarters"])), "design team");
    assert_eq!(normalize_subject("Lena's", &[]), "Lena");
    assert_eq!(normalize_subject("Nora's manager", &[]), "Nora's manager", "a different person from Nora");
}

#[test]
fn a_message_becomes_facts_under_the_right_subject() {
    let cat = Catalogue::defaults();
    let model = Scripted::new()
        .sentence("Asha lives in Kochi.", &[(0.95, "Asha", "lives_in", "Kochi")], &[("Asha", "person"), ("Kochi", "place")])
        .sentence("Asha works at Infosys, and Asha's manager is Deepak.",
            &[(0.9, "Asha", "works_at", "Infosys"), (0.8, "Asha", "manager", "Deepak")],
            &[("Asha", "person"), ("Infosys", "organization"), ("Deepak", "person")]);
    let facts = Extractor::new(&model, &cat).extract("Asha lives in Kochi. She works at Infosys, and her manager is Deepak.").unwrap();
    let got: Vec<(&str, &str, &str)> = facts.iter().map(|f| (f.subject.as_str(), f.attribute.as_str(), f.value.as_str())).collect();
    assert_eq!(got, [("Asha", "lives_in", "Kochi"), ("Asha", "works_at", "Infosys"), ("Asha", "manager", "Deepak")]);
}

#[test]
fn types_correct_a_reversed_relation_and_replace_an_impossible_attribute() {
    let cat = Catalogue::defaults();
    let model = Scripted::new()
        // The model put the company first.
        .sentence("Infosys employs Ravi.", &[(0.9, "Infosys", "works_at", "Ravi")], &[("Infosys", "organization"), ("Ravi", "person")])
        // A person cannot be a spouse of a company; the weaker reading fits.
        .sentence("Ravi joined Wipro.", &[(0.9, "Ravi", "spouse", "Wipro"), (0.6, "Ravi", "works_at", "Wipro")], &[("Ravi", "person"), ("Wipro", "organization")]);
    let e = Extractor::new(&model, &cat);
    let f = &e.extract("Infosys employs Ravi.").unwrap()[0];
    assert_eq!((f.subject.as_str(), f.attribute.as_str(), f.value.as_str()), ("Ravi", "works_at", "Infosys"));
    let f = &e.extract("Ravi joined Wipro.").unwrap()[0];
    assert_eq!((f.subject.as_str(), f.attribute.as_str(), f.value.as_str()), ("Ravi", "works_at", "Wipro"));
}

#[test]
fn a_single_value_attribute_gets_one_value_per_sentence() {
    let cat = Catalogue::defaults();
    let model = Scripted::new().sentence(
        "Asha lives in Kochi, India and speaks Hindi and Tamil.",
        &[(0.9, "Asha", "lives_in", "Kochi"), (0.6, "Asha", "lives_in", "India"), (0.8, "Asha", "speaks_language", "Hindi"), (0.7, "Asha", "speaks_language", "Tamil")],
        &[("Asha", "person")],
    );
    let facts = Extractor::new(&model, &cat).extract("Asha lives in Kochi, India and speaks Hindi and Tamil.").unwrap();
    let values: Vec<&str> = facts.iter().map(|f| f.value.as_str()).collect();
    assert_eq!(values, ["Kochi", "Hindi", "Tamil"]);
}

#[test]
fn weak_proposals_are_used_only_when_there_is_nothing_stronger() {
    let cat = Catalogue::defaults();
    let model = Scripted::new()
        .sentence("Asha is in Pune now.", &[(0.4, "Asha", "lives_in", "Pune")], &[("Asha", "person")])
        .sentence("Asha is in Pune for work at Infosys.", &[(0.9, "Asha", "works_at", "Infosys"), (0.4, "Asha", "lives_in", "Pune")], &[("Asha", "person")]);
    let e = Extractor::new(&model, &cat);
    assert_eq!(e.extract("Asha is in Pune now.").unwrap().len(), 1);
    let facts = e.extract("Asha is in Pune for work at Infosys.").unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].attribute, "works_at");
}
