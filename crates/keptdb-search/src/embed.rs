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
#[cfg(feature = "model2vec")]
pub struct Model2Vec {
    name: String,
    model: model2vec_rs::model::StaticModel,
}

#[cfg(feature = "model2vec")]
impl Model2Vec {
    pub fn load(repo_or_path: &str) -> Result<Model2Vec, String> {
        let model = model2vec_rs::model::StaticModel::from_pretrained(repo_or_path, None, Some(true), None)
            .map_err(|e| format!("could not load the Model2Vec model '{repo_or_path}': {e}"))?;
        let name = repo_or_path.replace(|c: char| !c.is_alphanumeric() && c != '-' && c != '.', "_");
        Ok(Model2Vec { name, model })
    }
}

#[cfg(feature = "model2vec")]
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
