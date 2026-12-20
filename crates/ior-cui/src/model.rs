//! Declarative panel models, audio energy inputs, and pointer hit targets
//! shared across Linux and macOS CUI frontends.

use crate::theme::{SiriPalette, SiriPhase, ThemeMode};

/// Real-time audio telemetry (`0.0..=1.0`) driving the Siri fluid orb & silk wave.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AudioEnergy {
    pub rms: f32,
    pub peak: f32,
    pub bands: [f32; 4],
    pub voiced: bool,
    pub is_tts: bool,
}

/// Unpacks the lock-free `u64` telemetry format produced by `voice::level::pack_level_u64`.
pub fn unpack_audio_energy(bits: u64) -> AudioEnergy {
    if bits == 0 {
        return AudioEnergy::default();
    }
    let u = |shift: u32| -> f32 { (((bits >> shift) & 0x0FFF) as f32) / 4095.0 };
    let rms = u(0);
    let bands = [u(12), u(24), u(36), u(48)];
    let peak = rms.max(bands[0]).max(bands[1]).max(bands[2]).max(bands[3]);
    AudioEnergy {
        rms,
        peak,
        bands,
        voiced: ((bits >> 60) & 1) != 0,
        is_tts: ((bits >> 61) & 1) != 0,
    }
}

/// Pinyin / candidate composition overlay state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CandidateModel {
    pub preedit: String,
    pub aux: String,
    pub candidates: Vec<String>,
    pub page_current: u32,
    pub page_total: u32,
    pub delete_mode: bool,
    pub pin_mode: bool,
    pub full_width: bool,
    pub ascii_mode: bool,
}

/// One structured text block inside a Voice or OpenCoder glass overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceBlock {
    pub label: String,
    pub body: String,
    pub max_lines: usize,
    pub keep_tail: bool,
    pub primary: bool,
}

/// Unified floating voice overlay model (covers both `Ctrl+\`` dictation and
/// `Ctrl+K` OpenCoder full-duplex voice control).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceCardModel {
    pub phase: SiriPhase,
    pub badge: String,
    pub hints: Vec<String>,
    pub blocks: Vec<VoiceBlock>,
    pub siri_orb: bool,
    pub is_error: bool,
}

/// Top-level CUI panel state rendered to the floating transparent surface.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CuiPanelModel {
    #[default]
    Hidden,
    Candidate(CandidateModel),
    Voice(VoiceCardModel),
}

/// Hoverable pagination arrow button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageButton {
    Prev,
    Next,
}

/// Pure geometric hit-test target returned when pointer moves or clicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HitTarget {
    #[default]
    None,
    Candidate(u32),
    PagePrev,
    PageNext,
}

/// Per-frame rendering parameters passed into layout + rasterizer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CuiFrameInput {
    pub theme: ThemeMode,
    pub opacity: f32,
    pub scale: f32,
    pub time_sec: f32,
    pub energy: AudioEnergy,
    pub hovered: HitTarget,
    pub fade_alpha: f32,
    /// Optional pre-blended Siri palette from [`crate::anim`] for smooth phase crossfades.
    pub siri_palette_override: Option<SiriPalette>,
}

impl Default for CuiFrameInput {
    fn default() -> Self {
        CuiFrameInput {
            theme: ThemeMode::Dark,
            opacity: 0.90,
            scale: 1.0,
            time_sec: 0.0,
            energy: AudioEnergy::default(),
            hovered: HitTarget::None,
            fade_alpha: 1.0,
            siri_palette_override: None,
        }
    }
}
