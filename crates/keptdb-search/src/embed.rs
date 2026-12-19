//! Embedders turn text into vectors. The engine works with any of them.

/// A text embedder. Vectors from one embedder are only comparable with each
/// other; the name identifies the vector files that belong to it.
pub trait Embedder: Send {
    fn name(&self) -> String;
    fn dim(&self) -> usize;
    fn embed(&self, texts: &[String]) -> Vec<Vec<f32>>;
}

/// A model-free embedder: words and character trigrams hashed into a fixed
/// number of dimensions. It matches spelling, not meaning, so it catches
/// typos and word forms but not paraphrase. It needs no download, which makes
/// it the fallback and the embedder the tests use.
pub struct HashEmbedder {
    dim: usize,
}

impl HashEmbedder {
    pub fn new(dim: usize) -> HashEmbedder {
        HashEmbedder { dim: dim.max(8) }
    }
}

impl Default for HashEmbedder {
    fn default() -> Self {
        HashEmbedder::new(256)
    }
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))
}

impl Embedder for HashEmbedder {
    fn name(&self) -> String {
        format!("hash-{}", self.dim)
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn embed(&self, texts: &[String]) -> Vec<Vec<f32>> {
        texts
            .iter()
            .map(|text| {
                let mut v = vec![0f32; self.dim];
                let mut add = |feature: &[u8], weight: f32| {
                    let h = fnv(feature);
                    let sign = if (h >> 63) == 0 { 1.0 } else { -1.0 };
                    v[(h % self.dim as u64) as usize] += sign * weight;
                };
                for word in text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
                    add(word.as_bytes(), 1.0);
                    let padded: Vec<char> = format!(" {word} ").chars().collect();
                    for gram in padded.windows(3) {
                        add(gram.iter().collect::<String>().as_bytes(), 0.5);
                    }
                }
                let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                if norm > 0.0 {
                    v.iter_mut().for_each(|x| *x /= norm);
                }
                v
            })
            .collect()
    }
}

/// Static embeddings from a Model2Vec model: a lookup table and an average,
/// with no neural network to run. Loads from a local folder or downloads from
/// the Hugging Face hub on first use.
#[cfg(any(feature = "model2vec", feature = "model2vec-local"))]
pub struct Model2Vec {
    name: String,
    model: model2vec_rs::model::StaticModel,
}

#[cfg(any(feature = "model2vec", feature = "model2vec-local"))]
impl Model2Vec {
    pub fn load(repo_or_path: &str) -> Result<Model2Vec, String> {
        Model2Vec::load_named(repo_or_path, repo_or_path)
    }

    /// Load from a folder whose location may change, under a fixed name. The
    /// name decides which vector files belong to the model, so it must stay
    /// the same when an app's storage folder moves.
    pub fn load_named(repo_or_path: &str, name: &str) -> Result<Model2Vec, String> {
        let model = model2vec_rs::model::StaticModel::from_pretrained(repo_or_path, None, Some(true), None)
            .map_err(|e| format!("could not load the Model2Vec model '{repo_or_path}': {e}"))?;
        Ok(Model2Vec { name: file_name(name), model })
    }

    /// Load from a local folder with the embedding table mapped from its
    /// file instead of copied into memory.
    ///
    /// This is the way to load on a phone. The table is most of the model,
    /// and mapped pages belong to the file: the system can drop them under
    /// pressure and read them back, and dropping the model unmaps them at
    /// once. Memory that was allocated and freed is often kept by the
    /// process, so a model loaded with [`Model2Vec::load_named`] may not give
    /// its memory back when dropped.
    ///
    /// Falls back to an ordinary load for models stored in a form that
    /// cannot be used in place (16-bit or 8-bit tables, or extra tensors).
    pub fn load_mapped(dir: &str, name: &str) -> Result<Model2Vec, String> {
        match mapped::load(std::path::Path::new(dir)) {
            Ok(Some(model)) => Ok(Model2Vec { name: file_name(name), model }),
            Ok(None) => Model2Vec::load_named(dir, name),
            Err(e) => Err(format!("could not load the Model2Vec model in '{dir}': {e}")),
        }
    }
}

#[cfg(any(feature = "model2vec", feature = "model2vec-local"))]
fn file_name(name: &str) -> String {
    name.replace(|c: char| !c.is_alphanumeric() && c != '-' && c != '.', "_")
}

#[cfg(any(feature = "model2vec", feature = "model2vec-local"))]
mod mapped {
    use memmap2::Mmap;
    use model2vec_rs::model::StaticModel;
    use std::fs::{self, File};
    use std::path::Path;
    use std::sync::Arc;

    /// The embedding table inside a mapped `model.safetensors` file.
    struct Table {
        map: Mmap,
        start: usize,
        values: usize,
    }

    impl AsRef<[f32]> for Table {
        fn as_ref(&self) -> &[f32] {
            // Safety: `load` checked that the range lies inside the map, that
            // it starts on a 4-byte boundary, and that the file stores
            // little-endian 32-bit floats on a little-endian machine. The
            // map is read-only and lives as long as `self`.
            unsafe { std::slice::from_raw_parts(self.map.as_ptr().add(self.start).cast::<f32>(), self.values) }
        }
    }

    /// `Ok(None)` means the file is sound but cannot be used in place.
    pub fn load(dir: &Path) -> Result<Option<StaticModel>, String> {
        let text = |e: &dyn std::fmt::Display| e.to_string();
        let file = File::open(dir.join("model.safetensors")).map_err(|e| text(&e))?;
        // Safety: the file is opened read-only and the model files are not
        // modified while in use; the download manager writes under another
        // name and renames.
        let map = unsafe { Mmap::map(&file) }.map_err(|e| text(&e))?;
        if map.len() < 8 {
            return Err("model.safetensors is too short".into());
        }
        let header_len = u64::from_le_bytes(map[..8].try_into().unwrap()) as usize;
        let data = 8usize.checked_add(header_len).filter(|end| *end <= map.len()).ok_or("model.safetensors has a bad header")?;
        let header: serde_json::Value = serde_json::from_slice(&map[8..data]).map_err(|e| text(&e))?;
        let tensors: Vec<&String> = header.as_object().ok_or("model.safetensors has a bad header")?.keys().filter(|k| *k != "__metadata__").collect();
        let Some(name) = ["embeddings", "0", "embedding.weight"].into_iter().find(|n| header.get(*n).is_some()) else {
            return Err("model.safetensors has no embedding table".into());
        };
        let tensor = &header[name];
        let shape: Vec<usize> = tensor["shape"].as_array().map(|a| a.iter().filter_map(|v| v.as_u64()).map(|v| v as usize).collect()).unwrap_or_default();
        let offsets: Vec<usize> = tensor["data_offsets"].as_array().map(|a| a.iter().filter_map(|v| v.as_u64()).map(|v| v as usize).collect()).unwrap_or_default();
        let (&[rows, cols], &[from, to]) = (shape.as_slice(), offsets.as_slice()) else {
            return Err("model.safetensors has a bad embedding table".into());
        };
        let start = data + from;
        let in_place = tensors.len() == 1
            && tensor["dtype"] == "F32"
            && cfg!(target_endian = "little")
            && (map.as_ptr() as usize + start).is_multiple_of(std::mem::align_of::<f32>());
        if !in_place {
            return Ok(None);
        }
        if to < from || to - from != rows * cols * 4 || data + to > map.len() {
            return Err("model.safetensors has a bad embedding table".into());
        }
        let config: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("config.json")).map_err(|e| text(&e))?).map_err(|e| text(&e))?;
        let normalize = config.get("normalize").and_then(|v| v.as_bool()).unwrap_or(true);
        let tokenizer = tokenizers::Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| text(&e))?;
        let table: Arc<dyn AsRef<[f32]> + Send + Sync> = Arc::new(Table { map, start, values: rows * cols });
        StaticModel::from_shared(tokenizer, table, rows, cols, normalize, None, None).map(Some).map_err(|e| text(&e))
    }
}

#[cfg(any(feature = "model2vec", feature = "model2vec-local"))]
impl Embedder for Model2Vec {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn dim(&self) -> usize {
        self.model.dim()
    }

    fn embed(&self, texts: &[String]) -> Vec<Vec<f32>> {
        self.model.encode(texts)
    }
}
