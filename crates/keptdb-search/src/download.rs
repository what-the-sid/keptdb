//! Fetch a model's files into a folder the app chooses.
//!
//! Phones give an app no shared model cache, a connection that drops, and a
//! user who may leave half-way. So each file is downloaded to a `.part` file
//! that a later call continues from, checked against a known SHA-256 before
//! it is given its real name, and the caller can stop at any point.
//!
//! A [`ModelSpec`] pins the exact revision and the checksum of every file, so
//! what is loaded is what was tested, whatever the host serves later.

use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The Hugging Face hub, where the models are published.
pub const HUGGING_FACE: &str = "https://huggingface.co";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFile {
    pub path: String,
    pub size: u64,
    /// Lower-case hexadecimal SHA-256 of the file.
    pub sha256: String,
}

/// One model at one exact revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSpec {
    /// A fixed name. It names the folder and the vector files, so it must
    /// not change between versions of an app.
    pub name: String,
    pub repo: String,
    pub revision: String,
    pub files: Vec<ModelFile>,
    pub dim: usize,
}

impl ModelSpec {
    /// `minishlab/potion-base-8M`: static embeddings, 256 dimensions, MIT licence.
    pub fn potion_base_8m() -> ModelSpec {
        let file = |path: &str, size, sha256: &str| ModelFile { path: path.into(), size, sha256: sha256.into() };
        ModelSpec {
            name: "potion-base-8M".into(),
            repo: "minishlab/potion-base-8M".into(),
            revision: "bf8b056651a2c21b8d2565580b8569da283cab23".into(),
            files: vec![
                file("config.json", 202, "2a6ac0e9aaa356a68a5688070db78fc3a464fefe85d2f06a1905ce3718687553"),
                file("tokenizer.json", 683_666, "e67e803f624fb4d67dea1c730d06e1067e1b14d830e2c2202569e3ef0f70bb50"),
                file("model.safetensors", 30_236_760, "f65d0f325faadc1e121c319e2faa41170d3fa07d8c89abd48ca5358d9a223de2"),
            ],
            dim: 256,
        }
    }

    /// Total size of the files, in bytes.
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// The folder this model's files live in, under `root`.
    pub fn dir(&self, root: &Path) -> PathBuf {
        root.join(&self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelState {
    /// Nothing has been downloaded.
    Missing,
    /// A download was started and can be continued.
    Partial { bytes_present: u64 },
    /// Every file is present and was checked when it was downloaded.
    Ready,
}

#[derive(Debug)]
pub enum DownloadError {
    /// The caller asked to stop. What was fetched is kept for next time.
    Cancelled,
    /// The connection failed or the host refused. Calling again continues.
    Network(String),
    /// A file did not match its checksum. It was deleted.
    Corrupt(String),
    Storage(io::Error),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::Cancelled => write!(f, "the download was cancelled; calling again continues it"),
            DownloadError::Network(m) => write!(f, "network error: {m}; calling again continues the download"),
            DownloadError::Corrupt(file) => write!(f, "{file} did not match its checksum and was deleted"),
            DownloadError::Storage(e) => write!(f, "storage error: {e}"),
        }
    }
}

impl std::error::Error for DownloadError {}

impl From<io::Error> for DownloadError {
    fn from(e: io::Error) -> Self {
        DownloadError::Storage(e)
    }
}

fn part(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

fn size_of(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// A file counts as present when it has its real name and the right size.
/// It only gets its real name after its checksum matched.
fn present(dir: &Path, file: &ModelFile) -> bool {
    let path = dir.join(&file.path);
    path.is_file() && size_of(&path) == file.size
}

/// What is on disk for this model, without reading the files.
pub fn state(root: &Path, spec: &ModelSpec) -> ModelState {
    let dir = spec.dir(root);
    if spec.files.iter().all(|f| present(&dir, f)) {
        return ModelState::Ready;
    }
    let bytes: u64 = spec.files.iter().map(|f| if present(&dir, f) { f.size } else { size_of(&part(&dir.join(&f.path))) }).sum();
    if bytes == 0 { ModelState::Missing } else { ModelState::Partial { bytes_present: bytes } }
}

fn sha256_of(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Read every file again and compare it with its checksum. Slow; the normal
/// check happens once, when a file is downloaded.
pub fn verify(root: &Path, spec: &ModelSpec) -> io::Result<bool> {
    let dir = spec.dir(root);
    for file in &spec.files {
        if !present(&dir, file) || sha256_of(&dir.join(&file.path))? != file.sha256 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Delete the model's files, finished or not. Returns the bytes freed.
pub fn remove(root: &Path, spec: &ModelSpec) -> io::Result<u64> {
    let dir = spec.dir(root);
    let mut freed = 0;
    for file in &spec.files {
        for path in [dir.join(&file.path), part(&dir.join(&file.path))] {
            if path.is_file() {
                freed += size_of(&path);
                fs::remove_file(path)?;
            }
        }
    }
    let _ = fs::remove_dir(&dir);
    Ok(freed)
}

/// Download whatever is missing, continuing any earlier attempt.
///
/// `endpoint` is the host, normally [`HUGGING_FACE`]. `progress` is called
/// with the bytes present and the total as data arrives; return `false` from
/// it to stop. Returns the folder to load the model from.
pub fn download(
    root: &Path,
    spec: &ModelSpec,
    endpoint: &str,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> Result<PathBuf, DownloadError> {
    let dir = spec.dir(root);
    fs::create_dir_all(&dir)?;
    // `ring` is marked deprecated upstream for lacking post-quantum key exchange.
    // It is used here because it builds for iOS and Android with no extra tools,
    // and every file is checked against a pinned SHA-256 after it arrives.
    #[allow(deprecated)]
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .build()
        .into();
    let total = spec.bytes();
    let mut done: u64 = spec.files.iter().filter(|f| present(&dir, f)).map(|f| f.size).sum();
    for file in &spec.files {
        if present(&dir, file) {
            continue;
        }
        let target = dir.join(&file.path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let partial = part(&target);
        if size_of(&partial) > file.size {
            fs::remove_file(&partial)?;
        }
        let url = format!("{}/{}/resolve/{}/{}", endpoint.trim_end_matches('/'), spec.repo, spec.revision, file.path);
        let mut have = size_of(&partial);
        // One retry covers a host that refuses the range we ask for.
        for attempt in 0..2 {
            if have == file.size {
                break;
            }
            let mut request = agent.get(&url);
            if have > 0 {
                request = request.header("Range", format!("bytes={have}-"));
            }
            let mut response = request.call().map_err(|e| DownloadError::Network(e.to_string()))?;
            let status = response.status().as_u16();
            let mut out = match status {
                206 => OpenOptions::new().append(true).open(&partial)?,
                // The host sent the whole file: start this one again.
                200 => {
                    have = 0;
                    File::create(&partial)?
                }
                416 if attempt == 0 => {
                    fs::remove_file(&partial)?;
                    have = 0;
                    continue;
                }
                other => return Err(DownloadError::Network(format!("{url} answered {other}"))),
            };
            let mut reader = response.body_mut().as_reader();
            let mut buffer = vec![0u8; 1 << 16];
            loop {
                let n = match reader.read(&mut buffer) {
                    Ok(n) => n,
                    Err(e) => {
                        out.flush()?;
                        return Err(DownloadError::Network(e.to_string()));
                    }
                };
                if n == 0 {
                    break;
                }
                out.write_all(&buffer[..n])?;
                have += n as u64;
                if !progress(done + have, total) {
                    out.flush()?;
                    return Err(DownloadError::Cancelled);
                }
            }
            out.sync_all()?;
            break;
        }
        if have < file.size {
            return Err(DownloadError::Network(format!("{} ended early at {have} of {} bytes", file.path, file.size)));
        }
        if have != file.size || sha256_of(&partial)? != file.sha256 {
            fs::remove_file(&partial)?;
            return Err(DownloadError::Corrupt(file.path.clone()));
        }
        fs::rename(&partial, &target)?;
        done += file.size;
    }
    Ok(dir)
}
