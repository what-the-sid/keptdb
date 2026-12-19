//! The model download manager, against a small local server that can drop a
//! connection half-way and can serve the wrong bytes.
#![cfg(feature = "download")]

use keptdb_search::download::{download, remove, state, verify, DownloadError, ModelFile, ModelSpec, ModelState};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("keptdb-download-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Behaviour {
    /// Close the connection after this many body bytes, once.
    cut_after: Option<usize>,
    /// The `Range` header of each request, in order.
    ranges: Vec<Option<String>>,
}

/// Serve `files` under `/<repo>/resolve/<revision>/<path>`, honouring `Range`.
fn serve(files: HashMap<String, Vec<u8>>) -> (String, Arc<Mutex<Behaviour>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let behaviour = Arc::new(Mutex::new(Behaviour::default()));
    let shared = behaviour.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut request_line, mut range) = (String::new(), None);
            reader.read_line(&mut request_line).unwrap();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                    range = Some(value.trim().to_string());
                }
            }
            let path = request_line.split(' ').nth(1).unwrap_or("").to_string();
            let cut = {
                let mut b = shared.lock().unwrap();
                b.ranges.push(range.clone());
                b.cut_after.take()
            };
            let Some(body) = files.iter().find(|(name, _)| path.ends_with(name.as_str())).map(|(_, b)| b) else {
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            };
            let start = range.and_then(|r| r.trim_end_matches('-').parse::<usize>().ok()).unwrap_or(0);
            let rest = &body[start.min(body.len())..];
            let head = if start > 0 {
                format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{}\r\n", body.len() - 1, body.len())
            } else {
                "HTTP/1.1 200 OK\r\n".to_string()
            };
            let _ = stream.write_all(format!("{head}Content-Length: {}\r\nConnection: close\r\n\r\n", rest.len()).as_bytes());
            let _ = stream.write_all(&rest[..cut.unwrap_or(rest.len()).min(rest.len())]);
        }
    });
    (endpoint, behaviour)
}

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn spec(files: &[(&str, &[u8])]) -> ModelSpec {
    ModelSpec {
        name: "tiny".into(),
        repo: "someone/tiny".into(),
        revision: "abc123".into(),
        files: files.iter().map(|(p, b)| ModelFile { path: p.to_string(), size: b.len() as u64, sha256: sha(b) }).collect(),
        dim: 8,
    }
}

fn bytes(n: usize, seed: u8) -> Vec<u8> {
    (0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

#[test]
fn a_model_is_downloaded_checked_and_removed() {
    let t = Temp::new("whole");
    let (config, weights) = (b"{\"dim\": 8}".to_vec(), bytes(300_000, 1));
    let spec = spec(&[("config.json", &config), ("model.safetensors", &weights)]);
    let (endpoint, _) = serve(HashMap::from([("config.json".into(), config.clone()), ("model.safetensors".into(), weights.clone())]));

    assert_eq!(state(&t.0, &spec), ModelState::Missing);
    let mut last = (0, 0);
    let dir = download(&t.0, &spec, &endpoint, &mut |done, total| {
        assert!(done >= last.0 && done <= total, "progress only moves forward");
        last = (done, total);
        true
    })
    .unwrap();
    assert_eq!(last, (spec.bytes(), spec.bytes()));
    assert_eq!(std::fs::read(dir.join("model.safetensors")).unwrap(), weights);
    assert_eq!(state(&t.0, &spec), ModelState::Ready);
    assert!(verify(&t.0, &spec).unwrap());

    // A second call has nothing to fetch.
    let mut called = false;
    download(&t.0, &spec, &endpoint, &mut |_, _| { called = true; true }).unwrap();
    assert!(!called);

    assert_eq!(remove(&t.0, &spec).unwrap(), spec.bytes());
    assert_eq!(state(&t.0, &spec), ModelState::Missing);
}

#[test]
fn a_dropped_connection_is_continued_from_where_it_stopped() {
    let t = Temp::new("resume");
    let weights = bytes(400_000, 2);
    let spec = spec(&[("model.safetensors", &weights)]);
    let (endpoint, behaviour) = serve(HashMap::from([("model.safetensors".into(), weights.clone())]));

    behaviour.lock().unwrap().cut_after = Some(150_000);
    let first = download(&t.0, &spec, &endpoint, &mut |_, _| true);
    assert!(matches!(first, Err(DownloadError::Network(_))), "{first:?}");
    let ModelState::Partial { bytes_present } = state(&t.0, &spec) else { panic!("expected a partial download") };
    assert!(bytes_present > 0 && bytes_present <= 150_000, "{bytes_present}");

    let dir = download(&t.0, &spec, &endpoint, &mut |_, _| true).unwrap();
    assert_eq!(std::fs::read(dir.join("model.safetensors")).unwrap(), weights);
    // The second request asked only for what was missing.
    let ranges = behaviour.lock().unwrap().ranges.clone();
    assert_eq!(ranges, vec![None, Some(format!("{bytes_present}-"))]);
}

#[test]
fn the_caller_can_stop_and_continue_later() {
    let t = Temp::new("cancel");
    let weights = bytes(500_000, 3);
    let spec = spec(&[("model.safetensors", &weights)]);
    let (endpoint, _) = serve(HashMap::from([("model.safetensors".into(), weights.clone())]));

    let stopped = download(&t.0, &spec, &endpoint, &mut |done, _| done < 200_000);
    assert!(matches!(stopped, Err(DownloadError::Cancelled)), "{stopped:?}");
    assert!(matches!(state(&t.0, &spec), ModelState::Partial { bytes_present } if bytes_present >= 200_000));

    let mut first_report = None;
    let dir = download(&t.0, &spec, &endpoint, &mut |done, _| { first_report.get_or_insert(done); true }).unwrap();
    assert!(first_report.unwrap() > 200_000, "progress continues from what was kept");
    assert_eq!(std::fs::read(dir.join("model.safetensors")).unwrap(), weights);
}

#[test]
fn a_file_with_the_wrong_contents_is_refused_and_deleted() {
    let t = Temp::new("corrupt");
    let weights = bytes(100_000, 4);
    let spec = spec(&[("model.safetensors", &weights)]);
    let mut tampered = weights.clone();
    tampered[50_000] ^= 1;
    let (endpoint, _) = serve(HashMap::from([("model.safetensors".into(), tampered)]));

    let result = download(&t.0, &spec, &endpoint, &mut |_, _| true);
    assert!(matches!(result, Err(DownloadError::Corrupt(ref f)) if f == "model.safetensors"), "{result:?}");
    assert_eq!(state(&t.0, &spec), ModelState::Missing);
}

#[test]
fn a_missing_file_on_the_host_is_a_network_error() {
    let t = Temp::new("missing");
    let spec = spec(&[("model.safetensors", &bytes(10, 5))]);
    let (endpoint, _) = serve(HashMap::new());
    let result = download(&t.0, &spec, &endpoint, &mut |_, _| true);
    assert!(matches!(result, Err(DownloadError::Network(ref m)) if m.contains("404")), "{result:?}");
}

/// The real model from its real host: 31 MB. Run with
/// `cargo test -p keptdb-search --features download,model2vec --test download -- --ignored`.
#[test]
#[ignore]
#[cfg(any(feature = "model2vec", feature = "model2vec-local"))]
fn the_real_model_downloads_and_loads() {
    use keptdb_search::{download::HUGGING_FACE, Embedder, Model2Vec};
    let t = Temp::new("real");
    let spec = ModelSpec::potion_base_8m();
    let start = std::time::Instant::now();
    let dir = download(&t.0, &spec, HUGGING_FACE, &mut |_, _| true).unwrap();
    println!("downloaded {} bytes in {:.1} s", spec.bytes(), start.elapsed().as_secs_f32());
    assert!(verify(&t.0, &spec).unwrap());
    let model = Model2Vec::load_named(dir.to_str().unwrap(), &spec.name).unwrap();
    assert_eq!((model.dim(), model.name()), (spec.dim, "potion-base-8M".to_string()));

    // Loading with the table mapped from the file gives the same vectors.
    let mapped = Model2Vec::load_mapped(dir.to_str().unwrap(), &spec.name).unwrap();
    let texts: Vec<String> = ["hello world", "Remote working policy for employees?", "naïve café, 3.5kg of flour", ""].iter().map(|t| t.to_string()).collect();
    assert_eq!(model.embed(&texts), mapped.embed(&texts));
}
