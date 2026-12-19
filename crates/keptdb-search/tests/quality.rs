//! A small retrieval check with a real embedding model. It downloads the
//! model on first use, so it is ignored by default. Run with:
//! cargo test --release -p keptdb-search --features model2vec --test quality -- --ignored --nocapture
#![cfg(feature = "model2vec")]

use keptdb_core::StoreOptions;
use keptdb_search::{Embedder, Engine, HashEmbedder, Mode, Model2Vec, Path_, SearchOptions};

const PASSAGES: [&str; 24] = [
    "Office hours are 9 to 5 on weekdays.",
    "Lunch is served at noon in the canteen.",
    "Flights must be booked two weeks ahead.",
    "The travel budget is $2,000 per trip.",
    "Laptops must be encrypted before leaving the building.",
    "Report a lost badge to the front desk immediately.",
    "Employees receive 25 days of paid leave each year.",
    "Sick leave requires a doctor's note after three days.",
    "Salaries are paid on the last working day of the month.",
    "The gym in the basement is open to all staff from 6 am.",
    "Parking permits are issued by the facilities team.",
    "Expense claims need a receipt and a manager's approval.",
    "New starters get a laptop, a monitor and a headset.",
    "Passwords must be changed every ninety days.",
    "The fire assembly point is the car park behind the building.",
    "Visitors must sign in at reception and wear a guest pass.",
    "Remote work is allowed up to three days a week.",
    "Performance reviews take place in March and September.",
    "The company matches pension contributions up to five percent.",
    "Printers are on the second floor next to the kitchen.",
    "Customer data must never be copied to personal devices.",
    "Overtime is paid at one and a half times the normal rate.",
    "The quarterly all-hands meeting is held in the main auditorium.",
    "Dogs are welcome in the office on Fridays.",
];

/// (query, index of the right passage, whether it shares its key words with the passage)
const QUERIES: [(&str, usize, bool); 24] = [
    ("what are the office hours", 0, true),
    ("when is lunch served", 1, true),
    ("how far ahead must flights be booked", 2, true),
    ("what is the travel budget per trip", 3, true),
    ("who issues parking permits", 10, true),
    ("when are salaries paid", 8, true),
    ("how many days of remote work are allowed", 16, true),
    ("where are the printers", 19, true),
    ("when do performance reviews take place", 17, true),
    ("how is overtime paid", 21, true),
    ("are dogs welcome in the office", 23, true),
    ("where is the fire assembly point", 14, true),
    ("how much holiday do I get", 6, false),
    ("what if I am ill for a week", 7, false),
    ("can I bring my pet to work", 23, false),
    ("I can't find my ID card", 5, false),
    ("working from home policy", 16, false),
    ("how often should I update my login credentials", 13, false),
    ("where can I exercise", 9, false),
    ("what equipment will I be given on my first day", 12, false),
    ("retirement savings scheme", 18, false),
    ("how do I get reimbursed for a purchase", 11, false),
    ("where do we gather if there is an emergency evacuation", 14, false),
    ("disk security rules for portable computers", 4, false),
];

fn run(label: &str, embedder: Box<dyn Embedder>, mode: Mode) {
    let path = std::env::temp_dir().join(format!("keptdb-quality-{}-{}.db", label.replace(' ', "-"), std::process::id()));
    let clean = || {
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
        let _ = std::fs::remove_dir_all(format!("{}.vectors", path.display()));
    };
    clean();
    let mut engine = Engine::open(&path, embedder).unwrap();
    engine.store_item("handbook", &PASSAGES.join("\n\n"), StoreOptions::default()).unwrap();
    let opts = SearchOptions { mode, limit: 3, ..Default::default() };
    for wanted in [true, false] {
        let (mut top1, mut top3, mut total, mut embedded, mut micros) = (0, 0, 0, 0, 0u128);
        for (query, answer, shares_words) in QUERIES.iter().filter(|q| q.2 == wanted) {
            let _ = shares_words;
            let r = engine.search(query, &opts).unwrap();
            total += 1;
            micros += r.took.as_micros();
            embedded += (r.path != Path_::Keyword) as usize;
            top1 += r.hits.first().is_some_and(|h| h.position as usize == *answer) as usize;
            top3 += r.hits.iter().any(|h| h.position as usize == *answer) as usize;
        }
        println!(
            "{label:<28} {:<12} right answer first {top1:>2}/{total}  in top three {top3:>2}/{total}  used vectors {embedded:>2}/{total}  {:>5} µs per query",
            if wanted { "same words" } else { "paraphrase" },
            micros / total as u128
        );
    }
    clean();
}

#[test]
#[ignore]
fn retrieval_quality() {
    let model = std::env::var("KEPTDB_MODEL").unwrap_or_else(|_| "minishlab/potion-base-8M".to_string());
    let load = || Box::new(Model2Vec::load(&model).unwrap()) as Box<dyn Embedder>;
    println!("model: {model}, {} dimensions", load().dim());
    run("keyword only", Box::new(HashEmbedder::default()), Mode::Keyword);
    run("hash vectors only", Box::new(HashEmbedder::default()), Mode::Semantic);
    run("model vectors only", load(), Mode::Semantic);
    run("always both, merged", load(), Mode::Hybrid);
    run("adaptive (keyword first)", load(), Mode::Auto);
}
