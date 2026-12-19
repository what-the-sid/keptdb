//! The extraction model: proposes relations and entity types. Rules decide
//! what to do with them.

use std::collections::HashMap;

/// A relation the model proposes: `head --attribute--> tail`.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// Confidence of the head span times confidence of the tail span.
    pub score: f32,
    /// The lower of the two span confidences.
    pub floor: f32,
    pub head: String,
    pub attribute: String,
    pub tail: String,
}

pub trait Model {
    /// Relations found in `text` among the attributes, each given as
    /// (name, definition), best first.
    fn relations(&self, text: &str, attributes: &[(String, String)], threshold: f32) -> Result<Vec<Hit>, String>;
    /// Entities found in `text` as (span, type), in order of appearance.
    /// `types` are (name, description).
    fn entities(&self, text: &str, types: &[(String, String)]) -> Result<Vec<(String, String)>, String>;
}

/// A model with fixed answers per sentence, for tests that must not depend on
/// a download. Relations below the asked threshold are left out.
#[derive(Default)]
pub struct Scripted {
    relations: HashMap<String, Vec<Hit>>,
    entities: HashMap<String, Vec<(String, String)>>,
}

impl Scripted {
    pub fn new() -> Scripted {
        Scripted::default()
    }

    pub fn sentence(mut self, text: &str, hits: &[(f32, &str, &str, &str)], entities: &[(&str, &str)]) -> Scripted {
        let hits = hits
            .iter()
            .map(|(score, head, attribute, tail)| Hit { score: *score, floor: *score, head: head.to_string(), attribute: attribute.to_string(), tail: tail.to_string() })
            .collect();
        self.relations.insert(text.to_string(), hits);
        self.entities.insert(text.to_string(), entities.iter().map(|(s, t)| (s.to_string(), t.to_string())).collect());
        self
    }
}

impl Model for Scripted {
    fn relations(&self, text: &str, _attributes: &[(String, String)], threshold: f32) -> Result<Vec<Hit>, String> {
        let mut hits: Vec<Hit> = self.relations.get(text).cloned().unwrap_or_default();
        hits.retain(|h| h.floor >= threshold);
        Ok(hits)
    }

    fn entities(&self, text: &str, _types: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
        Ok(self.entities.get(text).cloned().unwrap_or_default())
    }
}

/// GLiNER2 running in pure Rust on the CPU. The weights (about 830 MB for the
/// base model) are downloaded from the Hugging Face hub on first use.
#[cfg(feature = "gliner")]
pub struct Gliner {
    extractor: gliner2::CandleExtractor,
    transformer: gliner2::SchemaTransformer,
    /// How many attribute definitions are sent to the model in one pass.
    pub attributes_per_pass: usize,
}

#[cfg(feature = "gliner")]
impl Gliner {
    pub const DEFAULT_MODEL: &'static str = "fastino/gliner2-base-v1";

    pub fn load(repo: &str) -> Result<Gliner, String> {
        let load = || -> anyhow::Result<Gliner> {
            let files = gliner2::config::download_model(repo)?;
            let tokenizer = files.tokenizer.to_str().ok_or_else(|| anyhow::anyhow!("tokenizer path is not text"))?;
            let transformer = gliner2::SchemaTransformer::new(tokenizer)?;
            let config: gliner2::ExtractorConfig = serde_json::from_str(&std::fs::read_to_string(&files.config)?)?;
            let vocab = transformer.tokenizer.get_vocab_size(true);
            let extractor = gliner2::CandleExtractor::load_cpu(&files, config, vocab)?;
            let attributes_per_pass = std::env::var("KEPTDB_ATTRIBUTES_PER_PASS").ok().and_then(|v| v.parse().ok()).unwrap_or(13);
            Ok(Gliner { extractor, transformer, attributes_per_pass })
        };
        load().map_err(|e| format!("could not load the extraction model '{repo}': {e}"))
    }

    fn run(&self, text: &str, schema: &mut gliner2::schema::Schema, threshold: f32) -> Result<serde_json::Value, String> {
        let (schema, meta) = schema.build();
        let opts = gliner2::ExtractOptions { threshold, include_confidence: true, ..Default::default() };
        let out = self.extractor.extract(&self.transformer, text, &schema, &meta, &opts).map_err(|e| e.to_string())?;
        serde_json::to_value(&out).map_err(|e| e.to_string())
    }
}

#[cfg(feature = "gliner")]
impl Model for Gliner {
    fn relations(&self, text: &str, attributes: &[(String, String)], threshold: f32) -> Result<Vec<Hit>, String> {
        let mut hits = Vec::new();
        // This engine reads at most 512 tokens at once, and the attribute
        // definitions share that space with the text, so they go in groups.
        for group in attributes.chunks(self.attributes_per_pass.max(1)) {
            // The model was trained with the definition inside the relation's
            // prompt, as "name: definition". The library has no field for it,
            // so it travels in the name and is cut off again below.
            let prompts = group
                .iter()
                .map(|(name, definition)| if definition.is_empty() { name.clone() } else { format!("{name}: {definition}") })
                .collect();
            let mut schema = gliner2::schema::Schema::new();
            schema.relations(gliner2::schema::RelationTypesInput::Many(prompts));
            let out = self.run(text, &mut schema, threshold)?;
            if let Some(found) = out["relation_extraction"].as_object() {
                for (attribute, rows) in found {
                    for row in rows.as_array().into_iter().flatten() {
                        let side = |name: &str| (row[name]["text"].as_str().unwrap_or("").to_string(), row[name]["confidence"].as_f64().unwrap_or(0.0) as f32);
                        let ((head, hc), (tail, tc)) = (side("head"), side("tail"));
                        if !head.is_empty() && !tail.is_empty() {
                            let attribute = attribute.split(':').next().unwrap_or(attribute).trim().to_string();
                            hits.push(Hit { score: hc * tc, floor: hc.min(tc), head, attribute, tail });
                        }
                    }
                }
            }
        }
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        Ok(hits)
    }

    fn entities(&self, text: &str, types: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
        let described = types
            .iter()
            .map(|(name, description)| (name.clone(), gliner2::schema::EntityTypeConfigInput::DescriptionOnly(description.clone())))
            .collect();
        let mut schema = gliner2::schema::Schema::new();
        schema.entities(gliner2::schema::EntityTypesInput::WithMeta(described));
        let out = self.run(text, &mut schema, 0.5)?;
        let mut found = Vec::new();
        if let Some(by_type) = out["entities"].as_object() {
            for (kind, spans) in by_type {
                for span in spans.as_array().into_iter().flatten() {
                    if let Some(span) = span["text"].as_str().or(span.as_str()) {
                        found.push((span.to_string(), kind.clone()));
                    }
                }
            }
        }
        found.sort_by_key(|(span, _)| text.find(span.as_str()).unwrap_or(usize::MAX));
        Ok(found)
    }
}
