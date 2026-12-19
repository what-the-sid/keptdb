//! Measure what the embedding model costs: memory once loaded, time to load,
//! and time per search. Prints one line per figure.
//!
//! usage: cargo run --release -p keptdb-ffi --example footprint -- <folder with the model in it> [passages]

use keptdb_ffi::{Config, Limits, Memory, Trust};
use std::time::Instant;

/// Memory charged to this process, in megabytes. On Apple systems this is
/// the "physical footprint", the figure iOS uses when it decides which app to
/// close; resident size is not used there because it still counts pages the
/// allocator has already handed back. Elsewhere it is the resident size.
fn resident_mb() -> f64 {
    let pid = std::process::id().to_string();
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("vmmap").args(["--summary", &pid]).output().expect("vmmap");
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(line) = text.lines().find(|l| l.starts_with("Physical footprint:")) {
            let value = line.split_whitespace().nth(2).unwrap_or("0");
            let number: f64 = value.trim_end_matches(|c: char| c.is_alphabetic()).parse().unwrap_or(0.0);
            return if value.ends_with('G') { number * 1024.0 } else if value.ends_with('K') { number / 1024.0 } else { number };
        }
    }
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &pid]).output().expect("ps");
    String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().unwrap_or(0.0) / 1024.0
}

fn main() {
    let mut args = std::env::args().skip(1);
    let models = args.next().expect("give the folder that holds the model");
    let passages: usize = args.next().and_then(|n| n.parse().ok()).unwrap_or(2000);
    let dir = std::env::temp_dir().join(format!("keptdb-footprint-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = Config { model_dir: Some(models), limits: Limits::default(), unload_after_seconds: 0, fast_writes: true };
    let memory = Memory::open(dir.join("memory.db").to_string_lossy().into_owned(), config).unwrap();
    memory.download_model(None).unwrap();

    let words = ["invoice", "holiday", "server", "garden", "meeting", "budget", "travel", "printer", "policy", "lunch", "contract", "window"];
    let text: Vec<String> = (0..passages)
        .map(|i| format!("Note {i}: the {} and the {} were discussed with the {} team.", words[i % 12], words[(i / 12) % 12], words[(i / 144) % 12]))
        .collect();
    let start = Instant::now();
    memory.store_document("notes".into(), text.join("\n\n"), Trust::Document, "footprint".into()).unwrap();
    println!("stored {passages} passages in {:.0} ms, model not loaded", start.elapsed().as_secs_f64() * 1000.0);

    let before = resident_mb();
    println!("memory before the model: {before:.0} MB");
    let first = memory.search("where is the paperwork for the supplier agreement".into(), 5).unwrap();
    assert!(first.used_model);
    let loaded = resident_mb();
    println!("model load and embedding {passages} waiting passages: {:.0} ms", first.model_load_millis);
    println!("memory with the model: {loaded:.0} MB (the model adds {:.0} MB)", loaded - before);

    let queries = ["time off over the summer", "the machine that makes paper copies", "money set aside for the year", "food at midday"];
    let mut times: Vec<f64> = (0..40).map(|i| memory.search(queries[i % 4].into(), 5).unwrap().millis).collect();
    times.sort_by(f64::total_cmp);
    println!("search with the model: median {:.2} ms, slowest {:.2} ms", times[20], times[39]);

    memory.release_memory();
    println!("memory after release: {:.0} MB", resident_mb());
    let start = Instant::now();
    let again = memory.search(queries[0].into(), 5).unwrap();
    println!("reload on the next search: {:.0} ms (whole call {:.0} ms)", again.model_load_millis, start.elapsed().as_secs_f64() * 1000.0);
    let _ = std::fs::remove_dir_all(dir);
}
