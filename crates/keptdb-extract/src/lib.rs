//! The fact layer for KeptDB: read text, propose facts, and store the ones
//! that pass the checks.
//!
//! A small model labels spans and relations; fixed rules decide what becomes
//! a fact, which subject it belongs to and whether it replaces what was known.

mod catalogue;
mod ingest;
mod model;
mod pipeline;

pub use catalogue::{Catalogue, Spec};
pub use ingest::{find_subject, ingest_text, pending, run_pending, store_extracted, IngestOptions, IngestReport, Link, Linking, QueueReport};
#[cfg(feature = "gliner")]
pub use model::Gliner;
pub use model::{Hit, Model, Scripted};
pub use pipeline::{normalize_subject, resolve_pronouns, sentences, strict, type_of, Extracted, Extractor};
