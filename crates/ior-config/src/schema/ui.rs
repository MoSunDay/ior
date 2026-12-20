//! Schema extraction for the `[ui]` section.

use crate::model::{UiConfig, UiRenderer, UiTheme, VoiceDock};
use crate::value::Value;

use super::{expect_bool, expect_int_in, expect_table, parse_enum};

pub(super) fn parse_ui(value: &Value, warnings: &mut Vec<String>) -> Result<UiConfig, String> {
    let table = expect_table(value, "ui")?;
    let mut ui = UiConfig::default();
    for (key, value) in table.iter() {
        match key {
            "renderer" => {
                ui.renderer =
                    parse_enum(value, "ui.renderer", &["cui", "native"], UiRenderer::parse)?
            }
            "theme" => {
                ui.theme = parse_enum(
                    value,
                    "ui.theme",
                    &["auto", "dark", "light"],
                    UiTheme::parse,
                )?
            }
            "opacity" => ui.opacity = expect_int_in(value, "ui.opacity", 50, 100)? as u32,
            "siri_orb" => ui.siri_orb = expect_bool(value, "ui.siri_orb")?,
            "animation_fps" => {
                ui.animation_fps = expect_int_in(value, "ui.animation_fps", 15, 120)? as u32
            }
            "scale_percent" => {
                ui.scale_percent = expect_int_in(value, "ui.scale_percent", 75, 250)? as u32
            }
            "voice_dock" => {
                ui.voice_dock = parse_enum(
                    value,
                    "ui.voice_dock",
                    &["bottom_center", "caret"],
                    VoiceDock::parse,
                )?
            }
            other => warnings.push(format!("unknown key 'ui.{other}'")),
        }
    }
    Ok(ui)
}

#[cfg(test)]
mod tests {
    use crate::model::{default_table, Config, UiConfig, UiRenderer, UiTheme, VoiceDock};
    use crate::parser::parse;
    use crate::patch::{apply, apply_with_warnings, serialize_config};

    #[test]
    fn defaults_and_valid_ui_patch_roundtrip() {
        let def = UiConfig::default();
        assert_eq!(def.renderer, UiRenderer::Cui);
        assert_eq!(def.theme, UiTheme::Auto);
        assert_eq!(def.opacity, 90);
        assert!(def.siri_orb);
        assert_eq!(def.animation_fps, 60);
        assert_eq!(def.scale_percent, 100);
        assert_eq!(def.voice_dock, VoiceDock::BottomCenter);

        let user = parse(
            "[ui]\n\
             renderer = \"native\"\n\
             theme = \"dark\"\n\
             opacity = 82\n\
             siri_orb = false\n\
             animation_fps = 30\n\
             scale_percent = 125\n\
             voice_dock = \"caret\"\n",
        )
        .expect("parse");
        let cfg = apply(&default_table(), &user).expect("apply");
        assert_eq!(cfg.ui.renderer, UiRenderer::Native);
        assert_eq!(cfg.ui.theme, UiTheme::Dark);
        assert_eq!(cfg.ui.opacity, 82);
        assert!(!cfg.ui.siri_orb);
        assert_eq!(cfg.ui.animation_fps, 30);
        assert_eq!(cfg.ui.scale_percent, 125);
        assert_eq!(cfg.ui.voice_dock, VoiceDock::Caret);

        let toml = serialize_config(&cfg);
        let reparsed = parse(&toml).expect("reparse serialized");
        let roundtrip = apply(&default_table(), &reparsed).expect("roundtrip");
        assert_eq!(roundtrip.ui, cfg.ui);
    }

    #[test]
    fn legacy_config_without_ui_section_loads_zero_warnings() {
        let legacy = parse("[engine]\npage_size = 7\n").expect("parse");
        let loaded = apply_with_warnings(&default_table(), &legacy).expect("apply");
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        assert_eq!(loaded.config.ui, UiConfig::default());
        assert_eq!(loaded.config.engine.page_size, 7);
    }

    #[test]
    fn ui_rejects_invalid_values_and_warns_unknown_keys() {
        let bad_renderer = parse("[ui]\nrenderer = \"gtk\"\n").expect("parse");
        let err = apply(&default_table(), &bad_renderer).unwrap_err();
        assert!(err.starts_with("ui.renderer:"), "{err}");

        let bad_theme = parse("[ui]\ntheme = \"neon\"\n").expect("parse");
        let err = apply(&default_table(), &bad_theme).unwrap_err();
        assert!(err.starts_with("ui.theme:"), "{err}");

        let bad_opacity = parse("[ui]\nopacity = 40\n").expect("parse");
        let err = apply(&default_table(), &bad_opacity).unwrap_err();
        assert!(err.starts_with("ui.opacity:"), "{err}");

        let bad_fps = parse("[ui]\nanimation_fps = 240\n").expect("parse");
        let err = apply(&default_table(), &bad_fps).unwrap_err();
        assert!(err.starts_with("ui.animation_fps:"), "{err}");

        let bad_scale = parse("[ui]\nscale_percent = 50\n").expect("parse");
        let err = apply(&default_table(), &bad_scale).unwrap_err();
        assert!(err.starts_with("ui.scale_percent:"), "{err}");

        let bad_dock = parse("[ui]\nvoice_dock = \"top\"\n").expect("parse");
        let err = apply(&default_table(), &bad_dock).unwrap_err();
        assert!(err.starts_with("ui.voice_dock:"), "{err}");

        let unknown = parse("[ui]\nfuture_knob = true\n").expect("parse");
        let loaded = apply_with_warnings(&default_table(), &unknown).expect("warn");
        assert_eq!(loaded.config, Config::default());
        assert!(loaded.warnings.iter().any(|w| w.contains("ui.future_knob")));
    }
}
