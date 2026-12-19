//! What the extractor knows about each attribute beyond its name: which kind
//! of thing sits on each side, and which nouns name the attribute itself.

use keptdb_core::{Cardinality, Store};
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct Spec {
    pub cardinality: Cardinality,
    pub definition: String,
    /// Entity types allowed as the subject. Empty means unchecked.
    pub subject: Vec<String>,
    /// Entity types allowed as the value. "other" is a plain value and is never checked.
    pub value: Vec<String>,
    /// Nouns that name the attribute and are not part of the subject:
    /// "the marketing budget" is filed under "marketing".
    pub nouns: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Catalogue {
    pub specs: BTreeMap<String, Spec>,
    /// Entity types with a one-line description each.
    pub entity_types: Vec<(String, String)>,
}

const DEFAULTS: &str = include_str!("../data/catalogue.json");

fn strings(v: &serde_json::Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

impl Catalogue {
    /// The 25 everyday attributes the extractor was tested on.
    pub fn defaults() -> Catalogue {
        let data: serde_json::Value = serde_json::from_str(DEFAULTS).expect("built-in catalogue is valid");
        let specs = data["attributes"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, a)| {
                let cardinality = if a["cardinality"] == "one" { Cardinality::One } else { Cardinality::Many };
                (name.clone(), Spec {
                    cardinality,
                    definition: a["definition"].as_str().unwrap_or("").to_string(),
                    subject: strings(&a["subject"]),
                    value: strings(&a["value"]),
                    nouns: strings(&a["nouns"]),
                })
            })
            .collect();
        let mut entity_types: Vec<(String, String)> =
            data["entity_types"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect();
        entity_types.sort();
        Catalogue { specs, entity_types }
    }

    /// Add every default attribute to a store's catalogue.
    pub fn install(&self, store: &Store) -> keptdb_core::Result<()> {
        for (name, spec) in &self.specs {
            store.define_attribute(name, spec.cardinality, &spec.definition)?;
        }
        Ok(())
    }

    /// The store's own catalogue. Attributes that are also defaults keep the
    /// defaults' type and noun hints; others are extracted without type checks.
    pub fn for_store(store: &Store) -> keptdb_core::Result<Catalogue> {
        let defaults = Catalogue::defaults();
        let specs = store
            .attributes()?
            .into_iter()
            .map(|(name, cardinality, definition)| {
                let hint = defaults.specs.get(&name);
                let spec = Spec {
                    cardinality,
                    definition,
                    subject: hint.map(|h| h.subject.clone()).unwrap_or_default(),
                    value: hint.map(|h| h.value.clone()).unwrap_or_default(),
                    nouns: hint.map(|h| h.nouns.clone()).unwrap_or_default(),
                };
                (name, spec)
            })
            .collect();
        Ok(Catalogue { specs, entity_types: defaults.entity_types })
    }

    /// Every attribute with its definition, as the model is asked for them.
    pub fn definitions(&self) -> Vec<(String, String)> {
        self.specs.iter().map(|(name, spec)| (name.clone(), spec.definition.clone())).collect()
    }
}
