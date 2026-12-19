//! Define-and-match: before a new attribute joins the catalogue, check
//! whether one that means the same is already there. Without this step an
//! agent files the same kind of fact under `lives_in`, `resides_in` and
//! `home_city`, and no rule can connect them afterwards.

use crate::Embedder;

fn phrase(name: &str, definition: &str) -> String {
    let name = name.replace(['_', '-'], " ");
    if definition.trim().is_empty() { name } else { format!("{name}: {definition}") }
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let len = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
    dot / (len(a) * len(b))
}

/// Existing attributes ranked by how close they are in meaning to a proposed
/// one, closest first, with a cosine similarity each.
pub fn similar_attributes(embedder: &dyn Embedder, existing: &[(String, String)], name: &str, definition: &str) -> Vec<(String, f32)> {
    if existing.is_empty() {
        return vec![];
    }
    let mut texts: Vec<String> = existing.iter().map(|(n, d)| phrase(n, d)).collect();
    texts.push(phrase(name, definition));
    let vectors = embedder.embed(&texts);
    let Some((proposed, known)) = vectors.split_last() else { return vec![] };
    let mut ranked: Vec<(String, f32)> = existing.iter().zip(known).map(|((n, _), v)| (n.clone(), cosine(proposed, v))).collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked
}
