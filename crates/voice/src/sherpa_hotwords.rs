//! Local `sherpa-onnx-offline` hotwords export & capability detection (pure functions).
//!
//! Upstream `k2-fsa/sherpa-onnx` support boundary:
//! - **Transducer / Zipformer** models (`encoder*.onnx` + `decoder*.onnx` +
//!   `joiner*.onnx`) natively support `--decoding-method=modified_beam_search`
//!   with `--hotwords-file`, `--hotwords-score`, and `--modeling-unit`
//!   (`cjkchar` or `cjkchar+bpe` + `--bpe-vocab`).
//! - **SenseVoice-Small** (`--sense-voice-model=model.int8.onnx`) is a
//!   non-autoregressive CTC-like encoder that uses greedy decoding and does NOT
//!   support `--hotwords-file` in upstream `sherpa-onnx-offline`.
//!
//! Therefore local hotwords CLI flags are attached ONLY when the resolved model
//! directory supports them; unsupported models (such as SenseVoice) skip the
//! flags cleanly with a single startup journal note and rely on post-ASR
//! correction (`voice_corrector`, `04-3`).

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::temp_wav;

/// Default global `--hotwords-score` passed to `sherpa-onnx-offline`.
pub const DEFAULT_HOTWORDS_SCORE: f32 = 1.5;

/// Default cap on hotword lines exported into a `sherpa-onnx` hotwords file.
pub const DEFAULT_LOCAL_HOTWORDS_MAX: usize = 100;

/// One weighted personal-lexicon term for `sherpa-onnx` hotword boosting.
#[derive(Debug, Clone, PartialEq)]
pub struct SherpaHotwordEntry {
    /// Phrase text (Chinese characters or mixed term).
    pub term: String,
    /// Per-phrase boost score written as `:<score>` (typically `1.0..=3.0`).
    pub score: f32,
}

/// Whether a local `sherpa-onnx-offline` model directory natively accepts
/// decoding-time `--hotwords-file` biasing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotwordSupport {
    /// Transducer model supporting `modified_beam_search` + `--hotwords-file`.
    Supported {
        /// `"cjkchar"` or `"cjkchar+bpe"`.
        modeling_unit: String,
        /// Optional `bpe.vocab` path required for `"cjkchar+bpe"`.
        bpe_vocab: Option<PathBuf>,
    },
    /// Model architecture does not support decoding-time hotwords.
    Unsupported {
        /// Human-readable reason logged once at startup.
        reason: &'static str,
    },
}

impl HotwordSupport {
    /// Returns `true` when decoding-time `--hotwords-file` flags may be passed.
    pub fn is_supported(&self) -> bool {
        matches!(self, HotwordSupport::Supported { .. })
    }

    /// Startup journal reason when unsupported; `None` when supported.
    pub fn unsupported_reason(&self) -> Option<&'static str> {
        match self {
            HotwordSupport::Supported { .. } => None,
            HotwordSupport::Unsupported { reason } => Some(*reason),
        }
    }
}

/// Maps a personal-lexicon `(priority, pinned)` pair to a bounded `sherpa-onnx`
/// hotword score in `1.0..=3.0`.
pub fn score_from_priority(priority: u32, pinned: bool) -> f32 {
    let base = 1.0 + (priority.min(400) as f32 / 200.0); // 0 -> 1.0, 100 -> 1.5, 400 -> 3.0
    let boosted = if pinned { base + 0.5 } else { base };
    (boosted.clamp(1.0, 3.0) * 10.0).round() / 10.0
}

/// Converts plain hotword strings into weighted entries with `default_score`.
pub fn entries_from_terms(terms: &[String], default_score: f32) -> Vec<SherpaHotwordEntry> {
    let score = (default_score.clamp(0.5, 5.0) * 10.0).round() / 10.0;
    terms
        .iter()
        .map(|term| SherpaHotwordEntry {
            term: term.clone(),
            score,
        })
        .collect()
}

/// Inspects `model_dir` to determine whether the local `sherpa-onnx` model
/// natively supports `--hotwords-file` decoding bias.
pub fn detect_model_support(model_dir: &Path) -> HotwordSupport {
    let mut has_encoder = false;
    let mut has_decoder = false;
    let mut has_joiner = false;
    let mut bpe_vocab: Option<PathBuf> = None;

    if let Ok(read_dir) = fs::read_dir(model_dir) {
        for entry in read_dir.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".onnx") {
                if name.starts_with("encoder") {
                    has_encoder = true;
                } else if name.starts_with("decoder") {
                    has_decoder = true;
                } else if name.starts_with("joiner") {
                    has_joiner = true;
                }
            } else if name == "bpe.vocab" {
                bpe_vocab = Some(entry.path());
            }
        }
    }

    if has_encoder && has_decoder && has_joiner {
        let modeling_unit = if bpe_vocab.is_some() {
            "cjkchar+bpe".to_string()
        } else {
            "cjkchar".to_string()
        };
        return HotwordSupport::Supported {
            modeling_unit,
            bpe_vocab,
        };
    }

    HotwordSupport::Unsupported {
        reason: "SenseVoice CTC models do not support sherpa-onnx --hotwords-file; \
                 personal lexicon biasing falls back to post-ASR correction",
    }
}

/// Pure check on `sherpa-onnx-offline --help` text for hotword flag support.
pub fn help_text_supports_hotwords(help_output: &str) -> bool {
    help_output.contains("--hotwords-file") && help_output.contains("--hotwords-score")
}

/// Formats personal-lexicon entries into `sherpa-onnx` `cjkchar` hotwords file
/// format (`<term> :<score>` per line), deduplicated and sorted deterministically.
pub fn format_hotwords_file(entries: &[SherpaHotwordEntry], max_entries: usize) -> String {
    if max_entries == 0 || entries.is_empty() {
        return String::new();
    }
    let mut cleaned: Vec<(String, f32)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for entry in entries {
        let term: String = entry
            .term
            .chars()
            .filter(|c| !c.is_control() && *c != ':' && *c != '\t')
            .collect::<String>()
            .trim()
            .to_string();
        if term.is_empty() {
            continue;
        }
        let key = term.to_ascii_lowercase();
        if seen.insert(key) {
            let score = (entry.score.clamp(0.5, 5.0) * 10.0).round() / 10.0;
            cleaned.push((term, score));
        }
    }
    cleaned.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    cleaned.truncate(max_entries);

    let mut out = String::new();
    for (term, score) in cleaned {
        out.push_str(&format!("{term} :{score:.1}\n"));
    }
    out
}

/// Writes `content` to a mode-0600, process-unique temp file for one CLI run.
pub fn write_private_hotwords_file(content: &str) -> io::Result<PathBuf> {
    temp_wav::write_named("ior-hotwords", "txt", content.as_bytes())
}

/// Appends `sherpa-onnx-offline` hotwords flags to `argv` when `support` is
/// [`HotwordSupport::Supported`]. Returns `true` iff flags were appended.
pub fn append_hotwords_argv(
    argv: &mut Vec<String>,
    support: &HotwordSupport,
    hotwords_path: &Path,
    default_score: f32,
) -> bool {
    let HotwordSupport::Supported {
        modeling_unit,
        bpe_vocab,
    } = support
    else {
        return false;
    };
    let score = (default_score.clamp(0.5, 5.0) * 10.0).round() / 10.0;
    argv.push("--decoding-method=modified_beam_search".to_string());
    argv.push(format!("--modeling-unit={modeling_unit}"));
    if let Some(vocab) = bpe_vocab {
        argv.push(format!("--bpe-vocab={}", vocab.display()));
    }
    argv.push(format!("--hotwords-file={}", hotwords_path.display()));
    argv.push(format!("--hotwords-score={score:.1}"));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("ior-sherpa-hw-{tag}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn score_from_priority_maps_monotonically_with_pin_boost() {
        assert_eq!(score_from_priority(0, false), 1.0);
        assert_eq!(score_from_priority(100, false), 1.5);
        assert_eq!(score_from_priority(100, true), 2.0);
        assert_eq!(score_from_priority(500, true), 3.0);
    }

    #[test]
    fn format_hotwords_file_sorts_dedups_sanitizes_and_truncates() {
        let entries = vec![
            SherpaHotwordEntry {
                term: "  Opencoder\n".to_string(),
                score: 1.5,
            },
            SherpaHotwordEntry {
                term: "opencoder".to_string(),
                score: 2.5,
            },
            SherpaHotwordEntry {
                term: "仙盟:问道".to_string(),
                score: 2.5,
            },
            SherpaHotwordEntry {
                term: "量子计算".to_string(),
                score: 1.2,
            },
        ];
        assert_eq!(
            format_hotwords_file(&entries, 2),
            "仙盟问道 :2.5\nOpencoder :1.5\n"
        );
        assert_eq!(format_hotwords_file(&entries, 0), "");
    }

    #[test]
    fn detect_model_support_distinguishes_sensevoice_from_transducer() {
        let sv = temp_dir("sv");
        fs::write(sv.join("model.int8.onnx"), b"sv").expect("sv");
        fs::write(sv.join("tokens.txt"), b"tok").expect("tok");
        let sv_support = detect_model_support(&sv);
        assert!(!sv_support.is_supported());
        assert!(sv_support
            .unsupported_reason()
            .unwrap()
            .contains("SenseVoice"));

        let tr = temp_dir("tr");
        fs::write(tr.join("encoder-epoch-99.int8.onnx"), b"e").expect("e");
        fs::write(tr.join("decoder-epoch-99.int8.onnx"), b"d").expect("d");
        fs::write(tr.join("joiner-epoch-99.int8.onnx"), b"j").expect("j");
        assert_eq!(
            detect_model_support(&tr),
            HotwordSupport::Supported {
                modeling_unit: "cjkchar".to_string(),
                bpe_vocab: None,
            }
        );

        let bpe = tr.join("bpe.vocab");
        fs::write(&bpe, b"vocab").expect("bpe");
        assert_eq!(
            detect_model_support(&tr),
            HotwordSupport::Supported {
                modeling_unit: "cjkchar+bpe".to_string(),
                bpe_vocab: Some(bpe.clone()),
            }
        );

        let mut argv = vec!["sherpa-onnx-offline".to_string()];
        assert!(!append_hotwords_argv(
            &mut argv,
            &sv_support,
            Path::new("/tmp/hw.txt"),
            1.5
        ));
        assert_eq!(argv, vec!["sherpa-onnx-offline"]);

        assert!(append_hotwords_argv(
            &mut argv,
            &detect_model_support(&tr),
            Path::new("/tmp/hw.txt"),
            2.0
        ));
        assert_eq!(
            argv,
            vec![
                "sherpa-onnx-offline",
                "--decoding-method=modified_beam_search",
                "--modeling-unit=cjkchar+bpe",
                &format!("--bpe-vocab={}", bpe.display()),
                "--hotwords-file=/tmp/hw.txt",
                "--hotwords-score=2.0",
            ]
        );

        let _ = fs::remove_dir_all(&sv);
        let _ = fs::remove_dir_all(&tr);
    }

    #[test]
    fn private_hotwords_file_is_mode_0600_and_removable() {
        let path = write_private_hotwords_file("仙盟问道 :2.0\n").expect("write");
        assert_eq!(fs::read_to_string(&path).expect("read"), "仙盟问道 :2.0\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::remove_file(&path).expect("rm");
    }

    #[test]
    fn help_text_check_requires_both_hotwords_flags() {
        assert!(help_text_supports_hotwords(
            "--hotwords-file (string)\n--hotwords-score (float)"
        ));
        assert!(!help_text_supports_hotwords("--sense-voice-model (string)"));
    }
}
