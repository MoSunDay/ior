//! Schema extraction & validation for the top-level `[tts]` section.

use crate::model::{Tts, TtsAudioFormat, TtsEngineMode};
use crate::value::Value;

use super::{
    expect_bool, expect_int_in, expect_nonempty_str, expect_str, expect_table, expect_url,
    parse_enum,
};

pub(super) fn parse_tts(value: &Value, warnings: &mut Vec<String>) -> Result<Tts, String> {
    let table = expect_table(value, "tts")?;
    let mut tts = Tts::default();
    for (key, value) in table.iter() {
        match key {
            "enabled" => tts.enabled = expect_bool(value, "tts.enabled")?,
            "engine" => {
                tts.engine = parse_enum(
                    value,
                    "tts.engine",
                    &[
                        "auto", "remote", "sherpa", "piper", "espeak", "say", "custom",
                    ],
                    TtsEngineMode::parse,
                )?;
            }
            "fallback" => tts.fallback = expect_bool(value, "tts.fallback")?,
            "endpoint" => {
                let raw = expect_str(value, "tts.endpoint")?.trim();
                if raw.is_empty() {
                    tts.endpoint.clear();
                } else {
                    tts.endpoint = expect_url(value, "tts.endpoint")?.trim().to_string();
                }
            }
            "model" => tts.model = expect_nonempty_str(value, "tts.model")?.trim().to_string(),
            "voice" => tts.voice = expect_str(value, "tts.voice")?.trim().to_string(),
            "api_key" => tts.api_key = expect_str(value, "tts.api_key")?.trim().to_string(),
            "api_key_env" => {
                tts.api_key_env = expect_str(value, "tts.api_key_env")?.trim().to_string();
            }
            "response_format" => {
                tts.response_format = parse_enum(
                    value,
                    "tts.response_format",
                    &["wav", "pcm"],
                    TtsAudioFormat::parse,
                )?;
            }
            "speed_percent" => {
                tts.speed_percent =
                    u32::try_from(expect_int_in(value, "tts.speed_percent", 50, 200)?)
                        .expect("range checked");
            }
            "sample_rate" => {
                tts.sample_rate =
                    u32::try_from(expect_int_in(value, "tts.sample_rate", 8_000, 48_000)?)
                        .expect("range checked");
            }
            "timeout_ms" => {
                tts.timeout_ms =
                    u32::try_from(expect_int_in(value, "tts.timeout_ms", 1_000, 120_000)?)
                        .expect("range checked");
            }
            "playback_command" => {
                tts.playback_command = expect_nonempty_str(value, "tts.playback_command")?
                    .trim()
                    .to_string();
            }
            "local_command" => {
                tts.local_command = expect_nonempty_str(value, "tts.local_command")?
                    .trim()
                    .to_string();
            }
            "sherpa_model_dir" => {
                tts.sherpa_model_dir = expect_nonempty_str(value, "tts.sherpa_model_dir")?
                    .trim()
                    .to_string();
            }
            "piper_model" => {
                tts.piper_model = expect_nonempty_str(value, "tts.piper_model")?
                    .trim()
                    .to_string();
            }
            other => warnings.push(format!("unknown key 'tts.{other}'")),
        }
    }
    Ok(tts)
}

#[cfg(test)]
mod tests {
    use crate::model::{default_table, Config, Tts, TtsAudioFormat, TtsEngineMode};
    use crate::parser::parse;
    use crate::patch::{apply, apply_with_warnings, serialize_config};

    #[test]
    fn tts_defaults_and_full_patch_roundtrip() {
        let def = Tts::default();
        assert!(def.enabled);
        assert_eq!(def.engine, TtsEngineMode::Auto);
        assert!(def.fallback);
        assert!(def.endpoint.is_empty());
        assert_eq!(def.response_format, TtsAudioFormat::Wav);
        assert_eq!(def.speed_percent, 100);
        assert_eq!(def.sample_rate, 24_000);

        let user = parse(
            "[tts]\n\
             enabled = true\n\
             engine = \"remote\"\n\
             fallback = false\n\
             endpoint = \"http://node02:8880/v1/audio/speech\"\n\
             model = \"kokoro\"\n\
             voice = \"zf_xiaoxiao\"\n\
             api_key = \"sk-tts-secret\"\n\
             api_key_env = \"MY_TTS_KEY\"\n\
             response_format = \"pcm\"\n\
             speed_percent = 120\n\
             sample_rate = 16000\n\
             timeout_ms = 8000\n\
             playback_command = \"pw-play --raw -\"\n\
             local_command = \"piper\"\n\
             sherpa_model_dir = \"/opt/sherpa-tts\"\n\
             piper_model = \"/opt/zh.onnx\"\n",
        )
        .expect("parse");
        let cfg = apply(&default_table(), &user).expect("apply");
        assert_eq!(cfg.tts.engine, TtsEngineMode::Remote);
        assert!(!cfg.tts.fallback);
        assert_eq!(cfg.tts.endpoint, "http://node02:8880/v1/audio/speech");
        assert_eq!(cfg.tts.model, "kokoro");
        assert_eq!(cfg.tts.voice, "zf_xiaoxiao");
        assert_eq!(cfg.tts.response_format, TtsAudioFormat::Pcm);
        assert_eq!(cfg.tts.speed_percent, 120);
        assert_eq!(cfg.tts.sample_rate, 16_000);
        assert_eq!(cfg.tts.timeout_ms, 8_000);
        assert!(!format!("{:?}", cfg.tts).contains("sk-tts-secret"));
        assert!(format!("{:?}", cfg.tts).contains("<set>"));

        let text = serialize_config(&cfg);
        let reparsed = apply(&default_table(), &parse(&text).expect("reparse")).expect("reapply");
        assert_eq!(reparsed, cfg);
    }

    #[test]
    fn tts_rejects_bad_values_and_warns_unknown() {
        for (toml, prefix) in [
            ("[tts]\nengine = \"bogus\"\n", "tts.engine:"),
            ("[tts]\nendpoint = \"ftp://bad\"\n", "tts.endpoint:"),
            ("[tts]\nresponse_format = \"mp3\"\n", "tts.response_format:"),
            ("[tts]\nspeed_percent = 30\n", "tts.speed_percent:"),
            ("[tts]\nsample_rate = 4000\n", "tts.sample_rate:"),
            ("[tts]\ntimeout_ms = 200\n", "tts.timeout_ms:"),
            (
                "[tts]\nplayback_command = \"  \"\n",
                "tts.playback_command:",
            ),
        ] {
            let err = apply(&default_table(), &parse(toml).expect("parse")).unwrap_err();
            assert!(err.starts_with(prefix), "{toml} -> {err}");
        }

        let loaded = apply_with_warnings(
            &default_table(),
            &parse("[tts]\nfuture_knob = true\n").expect("parse"),
        )
        .expect("warn");
        assert_eq!(loaded.config, Config::default());
        assert!(loaded
            .warnings
            .iter()
            .any(|w| w.contains("tts.future_knob")));
    }
}
