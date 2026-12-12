//! The `[dict]` configuration section: multi-layer `.ior` dictionary packs,
//! extra search directories, personal lexicon toggle, and auto-learning knobs.

use crate::value::{Table, Value};

/// The `[dict]` section controlling dictionary overlays and lexicon activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dict {
    /// Ordered `.ior` filenames or absolute paths overlaid at startup via
    /// `Dictionary::from_ior_layers` (default `["core.ior"]`).
    pub layers: Vec<String>,
    /// Additional directories searched ahead of default platform data dirs
    /// when resolving relative `.ior` filenames in [`Dict::layers`].
    pub extra_dirs: Vec<String>,
    /// Whether personal `lexicon.tsv` entries participate in decoding & voice.
    pub personal_lexicon: bool,
    /// Whether multi-span sentence compositions auto-learn phrases into userdb.
    pub auto_learn_sentence: bool,
    /// Optional hotkey launching the quick-add personal-lexicon bar (e.g.
    /// `"ctrl+alt+w"`; `"none"` or `""` disables it).
    pub quick_add_hotkey: String,
}

impl Default for Dict {
    fn default() -> Self {
        Dict {
            layers: vec!["core.ior".to_string()],
            extra_dirs: Vec::new(),
            personal_lexicon: true,
            auto_learn_sentence: true,
            quick_add_hotkey: "ctrl+alt+w".to_string(),
        }
    }
}

/// Renders `[dict]` into a Value table with canonical key order.
pub(crate) fn dict_table(dict: &Dict) -> Table {
    let mut table = Table::new();
    table.insert(
        "layers".into(),
        Value::Array(dict.layers.iter().cloned().map(Value::Str).collect()),
    );
    table.insert(
        "extra_dirs".into(),
        Value::Array(dict.extra_dirs.iter().cloned().map(Value::Str).collect()),
    );
    table.insert(
        "personal_lexicon".into(),
        Value::Bool(dict.personal_lexicon),
    );
    table.insert(
        "auto_learn_sentence".into(),
        Value::Bool(dict.auto_learn_sentence),
    );
    table.insert(
        "quick_add_hotkey".into(),
        Value::Str(dict.quick_add_hotkey.clone()),
    );
    table
}
