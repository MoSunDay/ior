//! Schema extraction for the `[dict]` section.

use crate::model::Dict;
use crate::value::Value;

use super::{expect_bool, expect_str, expect_str_array, expect_table};

pub(super) fn parse_dict(value: &Value, warnings: &mut Vec<String>) -> Result<Dict, String> {
    let table = expect_table(value, "dict")?;
    let mut dict = Dict::default();
    for (key, value) in table.iter() {
        match key {
            "layers" => dict.layers = expect_str_array(value, "dict.layers")?,
            "extra_dirs" => dict.extra_dirs = expect_str_array(value, "dict.extra_dirs")?,
            "personal_lexicon" => {
                dict.personal_lexicon = expect_bool(value, "dict.personal_lexicon")?
            }
            "auto_learn_sentence" => {
                dict.auto_learn_sentence = expect_bool(value, "dict.auto_learn_sentence")?
            }
            "quick_add_hotkey" => {
                dict.quick_add_hotkey = expect_str(value, "dict.quick_add_hotkey")?
                    .trim()
                    .to_string();
            }
            other => warnings.push(format!("unknown key 'dict.{other}'")),
        }
    }
    Ok(dict)
}

#[cfg(test)]
mod tests {
    use crate::model::{default_table, Config, Dict};
    use crate::parser::parse;
    use crate::patch::{apply, apply_with_warnings};

    #[test]
    fn defaults_and_valid_dict_patch_roundtrip() {
        assert_eq!(
            Dict::default(),
            Dict {
                layers: vec!["core.ior".into()],
                extra_dirs: Vec::new(),
                personal_lexicon: true,
                auto_learn_sentence: true,
                quick_add_hotkey: "ctrl+alt+w".into(),
            }
        );

        let user = parse(
            "[dict]\n\
             layers = [\"core.ior\", \"domain-it.ior\"]\n\
             extra_dirs = [\"~/my-dicts\"]\n\
             personal_lexicon = false\n\
             auto_learn_sentence = false\n\
             quick_add_hotkey = \"none\"\n",
        )
        .expect("parse");
        let cfg = apply(&default_table(), &user).expect("apply");
        assert_eq!(cfg.dict.layers, vec!["core.ior", "domain-it.ior"]);
        assert_eq!(cfg.dict.extra_dirs, vec!["~/my-dicts"]);
        assert!(!cfg.dict.personal_lexicon);
        assert!(!cfg.dict.auto_learn_sentence);
        assert_eq!(cfg.dict.quick_add_hotkey, "none");
    }

    #[test]
    fn dict_rejects_bad_types_with_dotted_paths_and_warns_unknown() {
        let bad_layers = parse("[dict]\nlayers = [\"\"]\n").expect("parse");
        let err = apply(&default_table(), &bad_layers).unwrap_err();
        assert!(err.starts_with("dict.layers:"), "{err}");

        let bad_bool = parse("[dict]\npersonal_lexicon = \"yes\"\n").expect("parse");
        let err = apply(&default_table(), &bad_bool).unwrap_err();
        assert!(err.starts_with("dict.personal_lexicon:"), "{err}");

        let unknown = parse("[dict]\nextra_flag = true\n").expect("parse");
        let loaded = apply_with_warnings(&default_table(), &unknown).expect("warn");
        assert_eq!(loaded.config, Config::default());
        assert!(loaded
            .warnings
            .iter()
            .any(|w| w.contains("dict.extra_flag")));
    }
}
