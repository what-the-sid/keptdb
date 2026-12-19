//! Calibration of attribute matching with a real embedding model:
//! cargo test --release -p keptdb-search --features model2vec --test attributes -- --ignored --nocapture
#![cfg(feature = "model2vec")]

use keptdb_search::{similar_attributes, Embedder, HashEmbedder, Model2Vec};

const SAME: [(&str, &str, &str); 14] = [
    ("resides_in", "the town or city the person lives in", "lives_in"),
    ("home_city", "the city where someone has their home", "lives_in"),
    ("employer", "the organisation the person works for", "works_at"),
    ("reports_to", "the person's boss or line manager", "manager"),
    ("date_of_birth", "the day the person was born", "birthday"),
    ("married_to", "the person's husband or wife", "spouse"),
    ("dietary_preference", "what kind of diet the person keeps", "diet"),
    ("due_date", "when the project must be finished", "deadline"),
    ("pricing_tier", "the plan the customer pays for", "subscription_plan"),
    ("languages", "a language the person can speak", "speaks_language"),
    ("allergy", "a thing the person is allergic to", "allergic_to"),
    ("pets", "an animal the person keeps at home", "has_pet"),
    ("university", "a university the person went to", "studied_at"),
    ("position", "the person's role at work", "job_title"),
];

const NEW: [(&str, &str); 12] = [
    ("blood_type", "the person's blood group"),
    ("nationality", "the country the person is a citizen of"),
    ("salary", "how much the person is paid per year"),
    ("height", "how tall the person is"),
    ("programming_language", "a programming language the project is written in"),
    ("license", "the software licence a project is released under"),
    ("repository_url", "the web address of the project's source code"),
    ("favorite_color", "the colour the person likes best"),
    ("shoe_size", "the size of shoes the person wears"),
    ("timezone", "the time zone the person works in"),
    ("test_count", "how many automated tests the project has"),
    ("emergency_contact", "who to call if something happens to the person"),
];

#[test]
#[ignore]
fn matching_threshold() {
    let data: serde_json::Value = serde_json::from_str(include_str!("../../keptdb-extract/data/catalogue.json")).unwrap();
    let existing: Vec<(String, String)> =
        data["attributes"].as_object().unwrap().iter().map(|(n, a)| (n.clone(), a["definition"].as_str().unwrap().to_string())).collect();
    let model = std::env::var("KEPTDB_MODEL").unwrap_or_else(|_| "minishlab/potion-base-8M".to_string());
    for (label, embedder) in [(model.clone(), Box::new(Model2Vec::load(&model).unwrap()) as Box<dyn Embedder>), ("hash".into(), Box::new(HashEmbedder::default()))] {
        let (mut same, mut new) = (Vec::new(), Vec::new());
        let mut right = 0;
        for (name, definition, want) in SAME {
            let top = &similar_attributes(embedder.as_ref(), &existing, name, definition)[0];
            right += (top.0 == want) as usize;
            same.push(top.1);
            println!("  same {name:<20} -> {:<24} {:.2} {}", top.0, top.1, if top.0 == want { "" } else { "WRONG" });
        }
        for (name, definition) in NEW {
            let top = &similar_attributes(embedder.as_ref(), &existing, name, definition)[0];
            new.push(top.1);
            println!("  new  {name:<20} -> {:<24} {:.2}", top.0, top.1);
        }
        println!("{label}: closest is the right one for {right}/{}", SAME.len());
        for t in [0.45f32, 0.5, 0.55, 0.6, 0.65, 0.7] {
            println!("  threshold {t:.2}: duplicates caught {}/{}  new attributes wrongly blocked {}/{}",
                same.iter().filter(|s| **s >= t).count(), same.len(), new.iter().filter(|s| **s >= t).count(), new.len());
        }
    }
}
