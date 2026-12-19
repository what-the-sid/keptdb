//! The milestone 0 message test, run through the Rust pipeline and the store.
//! Needs the extraction model (about 830 MB, downloaded on first use):
//! cargo test --release -p keptdb-extract --features gliner --test passages -- --ignored --nocapture
#![cfg(feature = "gliner")]

use keptdb_core::{norm, Cardinality, Match, Status, Store};
use keptdb_extract::{store_extracted, strict, Catalogue, Extracted, Extractor, Gliner, IngestOptions};
use std::collections::{BTreeMap, HashSet};

type Gold = (String, String, String);

fn gold(v: &serde_json::Value) -> Vec<Gold> {
    v.as_array().unwrap().iter().map(|f| (f[0].as_str().unwrap().into(), f[1].as_str().unwrap().into(), f[2].as_str().unwrap().into())).collect()
}

fn value_ok(got: &str, want: &str) -> bool {
    let (g, w) = (norm(got), norm(want));
    !g.is_empty() && (g.contains(&w) || w.contains(&g))
}

fn key(subject: &str, attribute: &str) -> (String, String) {
    (strict(subject), attribute.to_string())
}

fn pct(a: usize, b: usize) -> String {
    format!("{:.1}% ({a}/{b})", 100.0 * a as f64 / b.max(1) as f64)
}

/// Later value wins for single-value attributes: the toy store of milestone 0.
fn final_state(cat: &Catalogue, lists: &[Vec<Gold>]) -> BTreeMap<(String, String), Vec<String>> {
    let mut state: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for (s, a, v) in lists.iter().flatten() {
        if cat.specs[a].cardinality == Cardinality::One {
            state.insert(key(s, a), vec![v.clone()]);
        } else {
            state.entry(key(s, a)).or_default().push(v.clone());
        }
    }
    state
}

#[test]
#[ignore]
fn messages_through_the_rust_pipeline() {
    let data: serde_json::Value = serde_json::from_str(include_str!("../data/passages.json")).unwrap();
    let cat = Catalogue::defaults();
    let start = std::time::Instant::now();
    let model = Gliner::load(Gliner::DEFAULT_MODEL).unwrap();
    println!("model loaded in {:.1} s", start.elapsed().as_secs_f64());
    let extractor = Extractor::new(&model, &cat);

    let start = std::time::Instant::now();
    let mut runs: Vec<(Vec<Gold>, Vec<Extracted>, Vec<Gold>, Vec<Extracted>, String, String)> = Vec::new();
    for pair in data.as_array().unwrap() {
        let (a, b) = (pair["first"].as_str().unwrap(), pair["second"].as_str().unwrap());
        runs.push((gold(&pair["first_facts"]), extractor.extract(a).unwrap(), gold(&pair["second_facts"]), extractor.extract(b).unwrap(), a.into(), b.into()));
    }
    println!("{:.0} ms per message", start.elapsed().as_secs_f64() * 1000.0 / (2 * runs.len()) as f64);

    if let Ok(path) = std::env::var("KEPTDB_DUMP") {
        let mut out = String::new();
        for (_, ea, _, eb, ta, tb) in &runs {
            for (t, e) in [(ta, ea), (tb, eb)] {
                let got: Vec<String> = e.iter().map(|f| format!("({}|{}|{}|{:.2})", f.subject, f.attribute, f.value, f.score)).collect();
                out.push_str(&format!("{t}\n   got: {}\n", got.join(" ")));
            }
        }
        std::fs::write(path, out).unwrap();
    }
    // Controls: results that must be bad if the measurement means anything.
    {
        let found = |pairs: Vec<(&Vec<Gold>, &Vec<Extracted>)>| {
            let (mut n, mut hit) = (0, 0);
            for (g, e) in pairs {
                n += g.len();
                hit += g.iter().filter(|g| e.iter().any(|f| key(&f.subject, &f.attribute) == key(&g.0, &g.1) && value_ok(&f.value, &g.2))).count();
            }
            pct(hit, n)
        };
        // 1. Score each message against the expected facts of a different message.
        let n = runs.len();
        let shuffled = (0..n).flat_map(|i| [(&runs[(i + 7) % n].0, &runs[i].1), (&runs[(i + 7) % n].2, &runs[i].3)]).collect();
        println!("control, expected facts taken from another message: facts found {}", found(shuffled));
        // 2. Leave out the pronoun step, which the design says is essential.
        let mut plain = Extractor::new(&model, &cat);
        plain.carry_subject = false;
        let outputs: Vec<(Vec<Extracted>, Vec<Extracted>)> = runs.iter().map(|r| (plain.extract(&r.4).unwrap(), plain.extract(&r.5).unwrap())).collect();
        let no_pronouns = runs.iter().zip(&outputs).flat_map(|(r, o)| [(&r.0, &o.0), (&r.2, &o.1)]).collect();
        println!("control, pronoun step left out: facts found {}", found(no_pronouns));
    }
    for gate in [0.0f32, 0.3, 0.5, 0.7, 0.9] {
        let (mut n_gold, mut found, mut out, mut out_ok, mut clobber, mut linked, mut linked_ok, mut fin, mut fin_ok, mut store_ok, mut fts_ok) =
            (0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
        for (ga, ea, gb, eb, ta, tb) in &runs {
            let keep = |e: &Vec<Extracted>| e.iter().filter(|f| f.score >= gate).cloned().collect::<Vec<_>>();
            let (ea, eb) = (keep(ea), keep(eb));
            for (g, e) in [(ga, &ea), (gb, &eb)] {
                n_gold += g.len();
                out += e.len();
                found += g.iter().filter(|g| e.iter().any(|f| key(&f.subject, &f.attribute) == key(&g.0, &g.1) && value_ok(&f.value, &g.2))).count();
                for f in e {
                    let right: Vec<&Gold> = g.iter().filter(|g| key(&g.0, &g.1) == key(&f.subject, &f.attribute)).collect();
                    let ok = right.iter().any(|g| value_ok(&f.value, &g.2));
                    out_ok += ok as usize;
                    clobber += (!right.is_empty() && !ok) as usize;
                }
            }
            let keys = |g: &Vec<Gold>| g.iter().map(|g| key(&g.0, &g.1)).collect::<HashSet<_>>();
            let got_keys = |e: &Vec<Extracted>| e.iter().map(|f| key(&f.subject, &f.attribute)).collect::<HashSet<_>>();
            let shared: Vec<_> = keys(ga).intersection(&keys(gb)).cloned().collect();
            linked += shared.len();
            linked_ok += shared.iter().filter(|k| got_keys(&ea).contains(*k) && got_keys(&eb).contains(*k)).count();

            // The same two messages through the real store, and as plain documents.
            let mut store = Store::open_in_memory().unwrap();
            cat.install(&store).unwrap();
            let opts = |t| IngestOptions { valid_from: t, min_score: gate, link_subjects: false, ..Default::default() };
            store_extracted(&mut store, ea.clone(), &opts(1)).unwrap();
            store_extracted(&mut store, eb.clone(), &opts(2)).unwrap();
            store.store_item("first", ta).unwrap();
            store.store_item("second", tb).unwrap();

            let as_gold = |e: &Vec<Extracted>| e.iter().map(|f| (f.subject.clone(), f.attribute.clone(), f.value.clone())).collect::<Vec<Gold>>();
            let have = final_state(&cat, &[as_gold(&ea), as_gold(&eb)]);
            for ((subject, attribute), values) in final_state(&cat, &[ga.clone(), gb.clone()]) {
                fin += 1;
                let single = cat.specs[&attribute].cardinality == Cardinality::One;
                let covers = |got: &[String]| values.iter().all(|v| got.iter().any(|h| value_ok(h, v))) && (!single || value_ok(&got[0], &values[0]));
                fin_ok += have.get(&(subject.clone(), attribute.clone())).is_some_and(|h| covers(h)) as usize;
                let answer = store.fact(&subject, &attribute).unwrap();
                let got: Vec<String> = answer.values().iter().map(|v| v.to_string()).collect();
                store_ok += (answer.status == Status::Found && covers(&got)) as usize;
                // Baseline: search the two messages for the subject and the attribute's words;
                // right when the best passage holds the current value(s).
                let query = format!("{subject} {}", attribute.replace('_', " "));
                let hits = store.search_passages(&query, Match::Any, 1).unwrap();
                fts_ok += hits.first().is_some_and(|h| values.iter().all(|v| norm(&h.text).contains(&norm(v)))) as usize;
            }
        }
        println!(
            "gate {gate:.1}: facts found {} | extracted correct {} | same key {} | final (toy rules) {} | final (store) {} | search baseline {} | wrong value on a real key {clobber}",
            pct(found, n_gold), pct(out_ok, out), pct(linked_ok, linked), pct(fin_ok, fin), pct(store_ok, fin), pct(fts_ok, fin)
        );
    }
}
