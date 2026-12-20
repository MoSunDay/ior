//! The ior configuration data model: field names and defaults mirror
//! `engine_core::config::EngineConfig` so addon wiring stays a
//! field-by-field copy.

use crate::value::{Table, Value};

mod dict;
mod llm;
mod opencoder;
mod tts;
mod ui;

pub use dict::Dict;
pub use llm::{ApiProtocol, Asr, HotwordsMode, Llm};
pub use opencoder::{AecMode, Opencoder};
pub use tts::{Tts, TtsAudioFormat, TtsEngineMode};
pub use ui::{UiConfig, UiRenderer, UiTheme, VoiceDock};

/// `engine.enter_action`: what Enter does to the un-committed preedit.
/// Mirrors engine-core's `EnterAction`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnterAction {
    /// `"raw"`: commit the typed letters verbatim
    /// (engine-core `EnterAction::CommitRaw`).
    #[default]
    Raw,
    /// `"candidate"`: commit the top candidate, the Space path
    /// (engine-core `EnterAction::CommitBest`).
    Candidate,
}

impl EnterAction {
    /// Canonical TOML string.
    pub fn as_str(self) -> &'static str {
        match self {
            EnterAction::Raw => "raw",
            EnterAction::Candidate => "candidate",
        }
    }

    /// Parses one of `"raw"` | `"candidate"`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "raw" => Some(EnterAction::Raw),
            "candidate" => Some(EnterAction::Candidate),
            _ => None,
        }
    }
}

/// `engine.double_pinyin`: mirrors engine-core's `DoublePinyin`. The
/// builtin schemes decode through the tables converted from the rime
/// schema algebra (`data/double-pinyin/*.tsv`); `custom` decodes via a
/// host-installed table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DoublePinyin {
    /// `"off"`: full pinyin, typed letters segmented as-is.
    #[default]
    Off,
    /// `"natural"`: 自然碼雙拼.
    Natural,
    /// `"xiaohe"`: 小鶴雙拼.
    Xiaohe,
    /// `"mspy"`: 微軟雙拼.
    Mspy,
    /// `"custom"`: decode via the host-installed `DpTable`.
    Custom,
}

impl DoublePinyin {
    /// Canonical TOML string.
    pub fn as_str(self) -> &'static str {
        match self {
            DoublePinyin::Off => "off",
            DoublePinyin::Natural => "natural",
            DoublePinyin::Xiaohe => "xiaohe",
            DoublePinyin::Mspy => "mspy",
            DoublePinyin::Custom => "custom",
        }
    }

    /// Parses one of `"off"` | `"natural"` | `"xiaohe"` | `"mspy"` |
    /// `"custom"`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "off" => Some(DoublePinyin::Off),
            "natural" => Some(DoublePinyin::Natural),
            // rime names the scheme file `flypy`; accept it as an alias
            "xiaohe" | "flypy" => Some(DoublePinyin::Xiaohe),
            "mspy" => Some(DoublePinyin::Mspy),
            "custom" => Some(DoublePinyin::Custom),
            _ => None,
        }
    }
}

/// `voice.asr.engine`: ASR engine selection policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AsrEngineMode {
    /// `"auto"`: probe local SenseVoice, then fall back to remote.
    #[default]
    Auto,
    /// `"sensevoice"`: prefer the local sherpa-onnx CLI.
    SenseVoice,
    /// `"remote"`: only `[asr]`.
    Remote,
}

impl AsrEngineMode {
    /// Canonical TOML string.
    pub fn as_str(self) -> &'static str {
        match self {
            AsrEngineMode::Auto => "auto",
            AsrEngineMode::SenseVoice => "sensevoice",
            AsrEngineMode::Remote => "remote",
        }
    }

    /// Parses one of `"auto"` | `"sensevoice"` | `"remote"`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "auto" => Some(AsrEngineMode::Auto),
            "sensevoice" => Some(AsrEngineMode::SenseVoice),
            "remote" => Some(AsrEngineMode::Remote),
            _ => None,
        }
    }
}

/// `engine.fuzzy.*`: query-side fuzzy-pinyin toggles, same field names as
/// engine-core `FuzzyConfig` (all off by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fuzzy {
    /// `zh` initial collapses to `z`.
    pub z_zh: bool,
    /// `ch` initial collapses to `c`.
    pub c_ch: bool,
    /// `sh` initial collapses to `s`.
    pub s_sh: bool,
    /// initial `l` collapses to `n`.
    pub n_l: bool,
    /// initial `h` collapses to `f`.
    pub f_h: bool,
    /// final `ang` collapses to `an`.
    pub an_ang: bool,
    /// final `eng` collapses to `en`.
    pub en_eng: bool,
    /// final `ing` collapses to `in`.
    pub in_ing: bool,
}

/// The `[engine]` section (mirrors `engine_core::config::EngineConfig`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Engine {
    /// Enter behavior on the un-committed preedit (`raw` | `candidate`).
    pub enter_action: EnterAction,
    /// Double-pinyin mode (`off` | `custom`).
    pub double_pinyin: DoublePinyin,
    /// Chinese punctuation mapping enabled.
    pub chinese_punct: bool,
    /// Full-width (全角) input on/off (half-width by default).
    pub full_width: bool,
    /// Commits feed the user dictionary.
    pub user_learning: bool,
    /// Candidate page size.
    pub page_size: usize,
    /// Hard cap on candidates per request.
    pub max_candidates: usize,
    /// Keysym names that page candidates backwards while composing.
    pub prev_page_keys: Vec<String>,
    /// Keysym names that page candidates forwards while composing.
    pub next_page_keys: Vec<String>,
    /// `[engine.fuzzy]` toggles.
    pub fuzzy: Fuzzy,
}

impl Default for Engine {
    /// Same defaults as `engine_core::config::EngineConfig::default()`.
    fn default() -> Self {
        Engine {
            enter_action: EnterAction::default(),
            double_pinyin: DoublePinyin::default(),
            chinese_punct: false,
            full_width: false,
            user_learning: true,
            page_size: 5,
            max_candidates: 50,
            prev_page_keys: vec!["Page_Up".into(), "minus".into()],
            next_page_keys: vec!["Page_Down".into(), "equal".into()],
            fuzzy: Fuzzy::default(),
        }
    }
}

/// The `[voice]` section: voice-input capture controls. Recording and
/// ASR live in the `voice` crate; this only carries user settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voice {
    /// Voice input on/off (the hotkey is dead while false).
    pub enabled: bool,
    /// Hotkey spec, e.g. `"ctrl+grave"` (alias `"ctrl+\`"`); `"none"`
    /// (or any unparsable spec) leaves the hotkey dead. Parsed by
    /// `voice::hotkey::parse_hotkey` in the addon. Toggle interaction:
    /// the first press starts a recording, the second ends it and commits.
    pub hotkey: String,
    /// Polish toggle hotkey spec (`"ctrl+1"`), pressed while recording
    /// to switch LLM polish on/off; `"none"` (or unparsable) disables it.
    pub polish_hotkey: String,
    /// Reserved remote ASR `prompt` char budget (default 0; live
    /// re-transcription never self-feeds overlapping partial hypotheses
    /// back into Qwen3-ASR because prompt-echo causes repetition loops).
    pub context_chars: u32,
    /// Capture command: `"auto"` probes pw-record / parec / arecord, any
    /// other value is an argv split on spaces (test stubs use `cat`).
    pub capture_command: String,
    /// Capture sample rate in Hz (s16le mono).
    pub sample_rate: u32,
    /// Hard cap on one utterance; auto-stop transcribes afterwards.
    pub max_duration_ms: u32,
    /// `voice.live`: show provisional transcripts while recording
    /// (default on). The ASR service is batch-only, so partials are
    /// trailing-window re-transcriptions by the first remote engine;
    /// the final full decode still happens on stop. Chains without a
    /// remote engine degrade to the plain listening hint.
    pub live: bool,
    /// `voice.live_interval_ms`: audio interval between live partial
    /// transcriptions (500..=10000; other values are a schema error).
    pub live_interval_ms: u32,
    /// `voice.lexicon_correction`: run deterministic personal-lexicon alias &
    /// phonetic/fuzzy correction after ASR (default true).
    pub lexicon_correction: bool,
    /// `[voice.asr]`: engine selection and local SenseVoice knobs.
    pub asr: VoiceAsr,
}

impl Default for Voice {
    fn default() -> Self {
        Voice {
            enabled: true,
            hotkey: "ctrl+grave".to_string(),
            polish_hotkey: "ctrl+1".to_string(),
            context_chars: 0,
            capture_command: "auto".to_string(),
            sample_rate: 16_000,
            max_duration_ms: 60_000,
            live: true,
            live_interval_ms: 2_000,
            lexicon_correction: true,
            asr: VoiceAsr::default(),
        }
    }
}

/// The `[voice.asr]` section: engine chain selection. The remote
/// endpoint's own settings live in the top-level `[asr]` section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceAsr {
    /// `auto` (local first, remote fallback) | `sensevoice` | `remote`.
    pub engine: AsrEngineMode,
    /// Degrade to the next engine when the preferred one fails.
    pub fallback: bool,
    /// `"auto"` probes `sherpa-onnx-offline`; otherwise argv on spaces.
    pub sensevoice_command: String,
    /// `"auto"` probes the XDG data dir; otherwise an explicit path.
    pub sensevoice_model_dir: String,
    /// `--num-threads` for the CPU int8 model.
    pub sensevoice_threads: u32,
    /// Wall-clock timeout for one local CLI invocation.
    pub timeout_ms: u32,
}

impl Default for VoiceAsr {
    fn default() -> Self {
        VoiceAsr {
            engine: AsrEngineMode::default(),
            fallback: true,
            sensevoice_command: "auto".to_string(),
            sensevoice_model_dir: "auto".to_string(),
            sensevoice_threads: 2,
            timeout_ms: 20_000,
        }
    }
}

/// One `punct.<name>` entry: a single character, or an ordered list of
/// alternatives (placeholder until the P5 punct system reads it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PunctValue {
    /// `punct.<name> = "，"`
    Char(String),
    /// `punct.<name> = ["—", "～"]`
    Alternatives(Vec<String>),
}

/// The whole `ior.toml` model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The `[engine]` section.
    pub engine: Engine,
    /// The `[dict]` section: multi-layer `.ior` overlays and personal lexicon.
    pub dict: Dict,
    /// `[switches]`: dynamic bool switch table (any name accepted; the
    /// addon maps the ones it knows, e.g. ascii_mode/full_shape).
    pub switches: Vec<(String, bool)>,
    /// `[punct]`: character mapping placeholder (any name accepted).
    pub punct: Vec<(String, PunctValue)>,
    /// `[voice]`: voice-input controls.
    pub voice: Voice,
    /// `[asr]`: the remote transcription service.
    pub asr: Asr,
    /// `[llm]`: the optional polish chat endpoint.
    pub llm: Llm,
    /// `[tts]`: voice synthesis and playback engine chain for full-duplex speech.
    pub tts: Tts,
    /// `[opencoder]`: hands-free voice-to-OpenCoder CLI execution controls.
    pub opencoder: Opencoder,
    /// `[ui]`: cross-platform CUI rendering, glass style, and Siri motion.
    pub ui: UiConfig,
}

impl Default for Config {
    /// Full defaults; `switches` seeds the switch names the roadmap P4
    /// lists (ascii_mode / full_shape / ascii_punct / simplification).
    fn default() -> Self {
        Config {
            engine: Engine::default(),
            dict: Dict::default(),
            switches: default_switches(),
            punct: Vec::new(),
            voice: Voice::default(),
            asr: Asr::default(),
            llm: Llm::default(),
            tts: Tts::default(),
            opencoder: Opencoder::default(),
            ui: UiConfig::default(),
        }
    }
}

/// The default switch table (shared by `Config::default` and
/// [`crate::schema::from_table`] when no `[switches]` section exists).
pub fn default_switches() -> Vec<(String, bool)> {
    vec![
        ("ascii_mode".to_string(), false),
        ("full_shape".to_string(), false),
        ("ascii_punct".to_string(), false),
        ("simplification".to_string(), false),
    ]
}

/// Renders a [`Config`] back into a Value tree with canonical key order
/// (engine scalars, then engine.fuzzy, switches, punct).
pub fn to_table(config: &Config) -> Table {
    let mut engine = Table::new();
    engine.insert(
        "enter_action".into(),
        Value::Str(config.engine.enter_action.as_str().to_string()),
    );
    engine.insert(
        "double_pinyin".into(),
        Value::Str(config.engine.double_pinyin.as_str().to_string()),
    );
    engine.insert(
        "chinese_punct".into(),
        Value::Bool(config.engine.chinese_punct),
    );
    engine.insert("full_width".into(), Value::Bool(config.engine.full_width));
    engine.insert(
        "user_learning".into(),
        Value::Bool(config.engine.user_learning),
    );
    engine.insert(
        "page_size".into(),
        Value::Int(config.engine.page_size as i64),
    );
    engine.insert(
        "max_candidates".into(),
        Value::Int(config.engine.max_candidates as i64),
    );
    engine.insert(
        "prev_page_keys".into(),
        Value::Array(
            config
                .engine
                .prev_page_keys
                .iter()
                .cloned()
                .map(Value::Str)
                .collect(),
        ),
    );
    engine.insert(
        "next_page_keys".into(),
        Value::Array(
            config
                .engine
                .next_page_keys
                .iter()
                .cloned()
                .map(Value::Str)
                .collect(),
        ),
    );
    let mut fuzzy = Table::new();
    for (name, on) in [
        ("z_zh", config.engine.fuzzy.z_zh),
        ("c_ch", config.engine.fuzzy.c_ch),
        ("s_sh", config.engine.fuzzy.s_sh),
        ("n_l", config.engine.fuzzy.n_l),
        ("f_h", config.engine.fuzzy.f_h),
        ("an_ang", config.engine.fuzzy.an_ang),
        ("en_eng", config.engine.fuzzy.en_eng),
        ("in_ing", config.engine.fuzzy.in_ing),
    ] {
        fuzzy.insert(name.into(), Value::Bool(on));
    }
    engine.insert("fuzzy".into(), Value::Table(fuzzy));

    let mut switches = Table::new();
    for (name, on) in &config.switches {
        switches.insert(name.clone(), Value::Bool(*on));
    }
    let mut punct = Table::new();
    for (name, value) in &config.punct {
        let rendered = match value {
            PunctValue::Char(s) => Value::Str(s.clone()),
            PunctValue::Alternatives(items) => {
                Value::Array(items.iter().cloned().map(Value::Str).collect())
            }
        };
        punct.insert(name.clone(), rendered);
    }

    let mut voice = Table::new();
    voice.insert("enabled".into(), Value::Bool(config.voice.enabled));
    voice.insert("hotkey".into(), Value::Str(config.voice.hotkey.clone()));
    voice.insert(
        "polish_hotkey".into(),
        Value::Str(config.voice.polish_hotkey.clone()),
    );
    voice.insert(
        "context_chars".into(),
        Value::Int(i64::from(config.voice.context_chars)),
    );
    voice.insert(
        "capture_command".into(),
        Value::Str(config.voice.capture_command.clone()),
    );
    voice.insert(
        "sample_rate".into(),
        Value::Int(i64::from(config.voice.sample_rate)),
    );
    voice.insert(
        "max_duration_ms".into(),
        Value::Int(i64::from(config.voice.max_duration_ms)),
    );
    voice.insert("live".into(), Value::Bool(config.voice.live));
    voice.insert(
        "live_interval_ms".into(),
        Value::Int(i64::from(config.voice.live_interval_ms)),
    );
    voice.insert(
        "lexicon_correction".into(),
        Value::Bool(config.voice.lexicon_correction),
    );
    let mut voice_asr = Table::new();
    voice_asr.insert(
        "engine".into(),
        Value::Str(config.voice.asr.engine.as_str().to_string()),
    );
    voice_asr.insert("fallback".into(), Value::Bool(config.voice.asr.fallback));
    voice_asr.insert(
        "sensevoice_command".into(),
        Value::Str(config.voice.asr.sensevoice_command.clone()),
    );
    voice_asr.insert(
        "sensevoice_model_dir".into(),
        Value::Str(config.voice.asr.sensevoice_model_dir.clone()),
    );
    voice_asr.insert(
        "sensevoice_threads".into(),
        Value::Int(i64::from(config.voice.asr.sensevoice_threads)),
    );
    voice_asr.insert(
        "timeout_ms".into(),
        Value::Int(i64::from(config.voice.asr.timeout_ms)),
    );
    voice.insert("asr".into(), Value::Table(voice_asr));

    let llm = llm::llm_table(&config.llm);

    let mut root = Table::new();
    root.insert("engine".into(), Value::Table(engine));
    root.insert("dict".into(), Value::Table(dict::dict_table(&config.dict)));
    root.insert("switches".into(), Value::Table(switches));
    root.insert("punct".into(), Value::Table(punct));
    root.insert("voice".into(), Value::Table(voice));
    root.insert("asr".into(), Value::Table(llm::asr_table(&config.asr)));
    root.insert("llm".into(), Value::Table(llm));
    root.insert("tts".into(), Value::Table(tts::tts_table(&config.tts)));
    root.insert(
        "opencoder".into(),
        Value::Table(opencoder::opencoder_table(&config.opencoder)),
    );
    root.insert("ui".into(), Value::Table(ui::ui_table(&config.ui)));
    root
}

/// The full default configuration as a Value tree (the merge base and the
/// text a deployer writes out).
pub fn default_table() -> Table {
    to_table(&Config::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_mirror_engine_core() {
        let c = Config::default();
        assert_eq!(c.engine.page_size, 5);
        assert_eq!(c.engine.max_candidates, 50);
        assert!(c.engine.user_learning);
        assert!(!c.engine.chinese_punct); // half-width symbols by default
        assert_eq!(c.engine.double_pinyin, DoublePinyin::Off);
        assert_eq!(c.engine.prev_page_keys, ["Page_Up", "minus"]);
        assert_eq!(c.engine.next_page_keys, ["Page_Down", "equal"]);
        assert_eq!(c.engine.fuzzy, Fuzzy::default());
        assert_eq!(c.switches, default_switches());
        assert!(c.punct.is_empty());
        assert_eq!(c.voice, Voice::default());
        assert_eq!(c.asr, Asr::default());
        assert_eq!(c.llm, Llm::default());
        assert_eq!(c.tts, Tts::default());
        assert_eq!(c.opencoder, Opencoder::default());
        assert_eq!(c.ui, UiConfig::default());
    }

    #[test]
    fn enum_strings_roundtrip() {
        for (mode, text) in [
            (DoublePinyin::Off, "off"),
            (DoublePinyin::Natural, "natural"),
            (DoublePinyin::Xiaohe, "xiaohe"),
            (DoublePinyin::Mspy, "mspy"),
            (DoublePinyin::Custom, "custom"),
        ] {
            assert_eq!(DoublePinyin::parse(text), Some(mode));
            assert_eq!(mode.as_str(), text);
        }
        assert_eq!(DoublePinyin::parse("flypy"), Some(DoublePinyin::Xiaohe));
        assert_eq!(DoublePinyin::parse("shuangpin"), None);
    }

    #[test]
    fn to_table_covers_every_field() {
        let table = to_table(&Config::default());
        let engine = table.get_table("engine").expect("engine");
        assert_eq!(engine.len(), 10);
        for key in [
            "enter_action",
            "double_pinyin",
            "chinese_punct",
            "full_width",
            "user_learning",
            "page_size",
            "max_candidates",
            "prev_page_keys",
            "next_page_keys",
            "fuzzy",
        ] {
            assert!(engine.get(key).is_some(), "missing engine.{key}");
        }
        assert_eq!(engine.get_table("fuzzy").map(Table::len), Some(8));
        assert_eq!(table.get_table("switches").map(Table::len), Some(4));
        assert_eq!(table.get_table("punct").map(Table::len), Some(0));
    }

    #[test]
    fn to_table_covers_voice_and_llm() {
        let table = to_table(&Config::default());
        let voice = table.get_table("voice").expect("voice");
        assert_eq!(voice.len(), 11);
        assert_eq!(str_of(voice.get("hotkey")), Some("ctrl+grave"));
        assert_eq!(str_of(voice.get("polish_hotkey")), Some("ctrl+1"));
        assert!(
            voice.get("hotkey_mode").is_none(),
            "toggle semantics are gone"
        );
        assert!(voice.get("release_action").is_none());
        assert_eq!(int_of(voice.get("context_chars")), Some(0));
        assert_eq!(int_of(voice.get("sample_rate")), Some(16_000));
        assert_eq!(bool_of(voice.get("live")), Some(true));
        assert_eq!(int_of(voice.get("live_interval_ms")), Some(2_000));
        assert_eq!(bool_of(voice.get("lexicon_correction")), Some(true));
        let voice_asr = voice.get_table("asr").expect("voice.asr");
        assert_eq!(voice_asr.len(), 6);
        assert_eq!(str_of(voice_asr.get("engine")), Some("auto"));
        assert_eq!(bool_of(voice_asr.get("fallback")), Some(true));
        assert_eq!(int_of(voice_asr.get("sensevoice_threads")), Some(2));
        let llm = table.get_table("llm").expect("llm");
        assert_eq!(llm.len(), 12);
        assert_eq!(int_of(llm.get("lexicon_max_entries")), Some(24));
        assert_eq!(int_of(llm.get("lexicon_max_chars")), Some(1_200));
        assert!(llm.get("asr").is_none(), "ASR moved to the top level");
        assert!(llm.get("live").is_none(), "automatic live polish is gone");
        assert!(llm.get("surrounding_chars").is_none(), "no cursor context");
        assert_eq!(bool_of(llm.get("enabled")), Some(true));
        assert_eq!(str_of(llm.get("protocol")), Some("openai"));
        assert_eq!(str_of(llm.get("api_key")), Some(""));
        assert_eq!(
            str_of(llm.get("endpoint")),
            Some("http://node04:8081/v1/chat/completions")
        );
        assert_eq!(str_of(llm.get("model")), Some("Qwen3.8-27B"));
        assert_eq!(int_of(llm.get("timeout_ms")), Some(30_000));
        assert_eq!(int_of(llm.get("max_tokens")), Some(1_024));
        assert_eq!(str_of(llm.get("system_prompt")), Some(""));
        assert_eq!(bool_of(llm.get("disable_thinking")), Some(true));
        let asr = table.get_table("asr").expect("asr");
        assert_eq!(asr.len(), 9);
        assert_eq!(str_of(asr.get("protocol")), Some("openai"));
        assert_eq!(str_of(asr.get("model")), Some("auto"));
        assert_eq!(str_of(asr.get("api_key")), Some(""));
        assert_eq!(int_of(asr.get("timeout_ms")), Some(15_000));
        assert_eq!(str_of(asr.get("hotwords_mode")), Some("auto"));
        assert_eq!(int_of(asr.get("hotwords_max_count")), Some(50));
        assert_eq!(
            str_of(asr.get("endpoint")),
            Some("http://node02:8000/v1/audio/transcriptions")
        );
    }

    #[test]
    fn asr_engine_strings_roundtrip() {
        assert_eq!(AsrEngineMode::default(), AsrEngineMode::Auto);
        for (mode, text) in [
            (AsrEngineMode::Auto, "auto"),
            (AsrEngineMode::SenseVoice, "sensevoice"),
            (AsrEngineMode::Remote, "remote"),
        ] {
            assert_eq!(AsrEngineMode::parse(text), Some(mode));
            assert_eq!(mode.as_str(), text);
        }
        assert_eq!(AsrEngineMode::parse("gpu"), None);
        assert_eq!(VoiceAsr::default().sensevoice_threads, 2);
        assert!(VoiceAsr::default().fallback);
    }

    fn str_of(value: Option<&Value>) -> Option<&str> {
        match value {
            Some(Value::Str(s)) => Some(s),
            _ => None,
        }
    }

    fn int_of(value: Option<&Value>) -> Option<i64> {
        match value {
            Some(Value::Int(n)) => Some(*n),
            _ => None,
        }
    }

    fn bool_of(value: Option<&Value>) -> Option<bool> {
        match value {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        }
    }
}
