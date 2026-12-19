//! What the app allows, and what that buys.
//!
//! The decision is made once, from fixed figures, when the file is opened.
//! The same limits give the same level on every device, so an app's
//! behaviour does not depend on which phone it happens to run on.

/// Memory the embedding model occupies once loaded, in megabytes. Measured
/// with `examples/footprint.rs`; see docs/MOBILE.md.
pub const MODEL_MEMORY_MB: u32 = 25;

/// The app's limits. `None` means no limit.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct Limits {
    /// The most the library may download, in megabytes.
    pub max_download_mb: Option<u32>,
    /// The most memory a loaded model may take, in megabytes.
    pub max_model_memory_mb: Option<u32>,
    /// How long a search may take, in milliseconds, not counting the first
    /// load of the model. Checked against measured searches while running.
    pub max_search_ms: Option<u32>,
}

/// How search works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Level {
    /// Keywords only. No download, no model in memory.
    Keyword,
    /// Keywords first, then meaning with a small embedding model.
    Meaning,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub level: Level,
    /// One sentence for each thing the limits ruled out.
    pub notes: Vec<String>,
    pub max_search_ms: Option<u32>,
}

/// Megabytes, rounded up, so a limit of 30 does not admit 30.9.
fn megabytes(bytes: u64) -> u32 {
    bytes.div_ceil(1_000_000) as u32
}

/// Pick the highest level the limits allow.
pub fn plan(limits: &Limits, model_bytes: u64) -> Plan {
    let mut notes = Vec::new();
    let download = megabytes(model_bytes);
    if limits.max_download_mb.is_some_and(|max| download > max) {
        notes.push(format!(
            "Search by meaning is off: the model is a {download} MB download and the limit is {} MB.",
            limits.max_download_mb.unwrap_or(0)
        ));
    }
    if limits.max_model_memory_mb.is_some_and(|max| MODEL_MEMORY_MB > max) {
        notes.push(format!(
            "Search by meaning is off: the model needs about {MODEL_MEMORY_MB} MB of memory and the limit is {} MB.",
            limits.max_model_memory_mb.unwrap_or(0)
        ));
    }
    let level = if notes.is_empty() { Level::Meaning } else { Level::Keyword };
    Plan { level, notes, max_search_ms: limits.max_search_ms }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: u64 = 30_920_628;

    #[test]
    fn no_limits_allow_the_model() {
        let p = plan(&Limits::default(), MODEL);
        assert_eq!((p.level, p.notes.len()), (Level::Meaning, 0));
    }

    #[test]
    fn a_download_limit_below_the_model_rules_it_out_and_says_so() {
        let p = plan(&Limits { max_download_mb: Some(30), ..Limits::default() }, MODEL);
        assert_eq!(p.level, Level::Keyword);
        assert!(p.notes[0].contains("31 MB") && p.notes[0].contains("30 MB"), "{:?}", p.notes);
        assert_eq!(plan(&Limits { max_download_mb: Some(31), ..Limits::default() }, MODEL).level, Level::Meaning);
    }

    #[test]
    fn a_memory_limit_below_the_model_rules_it_out_and_says_so() {
        let p = plan(&Limits { max_model_memory_mb: Some(MODEL_MEMORY_MB - 1), ..Limits::default() }, MODEL);
        assert_eq!(p.level, Level::Keyword);
        assert!(p.notes[0].contains("memory"), "{:?}", p.notes);
    }

    #[test]
    fn both_limits_give_both_reasons() {
        let p = plan(&Limits { max_download_mb: Some(1), max_model_memory_mb: Some(1), max_search_ms: Some(50) }, MODEL);
        assert_eq!((p.level, p.notes.len(), p.max_search_ms), (Level::Keyword, 2, Some(50)));
    }
}
