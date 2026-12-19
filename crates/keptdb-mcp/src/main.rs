//! keptdb-mcp: serve the KeptDB agent tools over standard input and output.
//!
//! usage: keptdb-mcp <database-file> [--model <model2vec repo or folder>] [--extract]
//!
//! `--model`   use an embedding model for search by meaning (needs the `model2vec` build feature)
//! `--extract` read stored documents for facts in the background (needs the `gliner` build feature)
//!
//! One JSON-RPC message per line in, one per line out.

use keptdb_mcp::Tools;
use keptdb_search::{Embedder, Engine, HashEmbedder};
use std::io::{BufRead, Write};

fn embedder(model: Option<String>) -> Result<Box<dyn Embedder>, String> {
    match model {
        None => Ok(Box::new(HashEmbedder::default())),
        #[cfg(feature = "model2vec")]
        Some(m) => Ok(Box::new(keptdb_search::Model2Vec::load(&m)?)),
        #[cfg(not(feature = "model2vec"))]
        Some(_) => Err("this build has no embedding model support; rebuild with --features model2vec".into()),
    }
}

#[cfg(feature = "gliner")]
fn with_reader(engine: Engine, path: &str) -> Result<(Tools, Option<std::thread::JoinHandle<()>>), String> {
    use keptdb_extract::{Catalogue, Gliner, Model};
    // The extractor only proposes attributes that are in the catalogue.
    Catalogue::defaults().install(&engine.store).map_err(|e| e.to_string())?;
    let (wake, handle) = keptdb_mcp::spawn_reader(path.into(), || Gliner::load(Gliner::DEFAULT_MODEL).map(|m| Box::new(m) as Box<dyn Model>));
    Ok((Tools::new(engine).with_reader(wake), Some(handle)))
}

#[cfg(not(feature = "gliner"))]
fn with_reader(_engine: Engine, _path: &str) -> Result<(Tools, Option<std::thread::JoinHandle<()>>), String> {
    Err("this build cannot read documents for facts; rebuild with --features gliner".into())
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let model = args.iter().position(|a| a == "--model").filter(|i| i + 1 < args.len()).map(|i| {
        args.remove(i);
        args.remove(i)
    });
    let extract = args.iter().position(|a| a == "--extract").map(|i| args.remove(i)).is_some();
    let Some(path) = args.first() else {
        eprintln!("usage: keptdb-mcp <database-file> [--model <model2vec repo or folder>] [--extract]");
        std::process::exit(1);
    };
    let started = embedder(model)
        .and_then(|e| Engine::open(path, e).map_err(|e| e.to_string()))
        .and_then(|engine| if extract { with_reader(engine, path) } else { Ok((Tools::new(engine), None)) });
    let (mut tools, reader) = match started {
        Ok(started) => started,
        Err(e) => {
            eprintln!("keptdb-mcp: {e}");
            std::process::exit(1);
        }
    };
    let stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str(&line) {
            Ok(request) => tools.handle(&request),
            Err(e) => Some(serde_json::json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } })),
        };
        if let Some(reply) = reply {
            let mut out = stdout.lock();
            let _ = writeln!(out, "{reply}");
            let _ = out.flush();
        }
    }
    // Input closed: let the reader finish the documents already stored.
    drop(tools);
    if let Some(reader) = reader {
        let _ = reader.join();
    }
}
