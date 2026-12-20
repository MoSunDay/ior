//! Smooth animation state interpolator and on-demand 60fps frame scheduler.
//!
//! Guarantees silky attack/release audio-level smoothing, 280 ms phase color
//! cross-fading across Listening/Speaking/Thinking/TTS transitions, and strict
//! 0% idle CPU when displaying static pinyin candidates or when hidden.

use crate::model::{AudioEnergy, CuiPanelModel};
use crate::theme::{lerp_siri_palette, siri_palette_for, SiriPalette, SiriPhase};

const ATTACK_TAU_SEC: f32 = 0.045;
const RELEASE_TAU_SEC: f32 = 0.180;
const PHASE_MORPH_SEC: f32 = 0.280;
const VOICE_FADE_IN_SEC: f32 = 0.140;
const MAX_DT_SEC: f32 = 0.100;
const TIME_WRAP_SEC: f32 = 3600.0;

/// Smooth animation clock & interpolation memory owned by a CUI session.
#[derive(Debug, Clone)]
pub struct AnimState {
    pub last_ms: Option<u64>,
    pub time_sec: f32,
    pub energy: AudioEnergy,
    pub from_phase: SiriPhase,
    pub to_phase: SiriPhase,
    pub phase_blend: f32,
    pub fade_alpha: f32,
    pub was_voice: bool,
}

/// Output values for one stepped animation frame.
#[derive(Debug, Clone, Copy)]
pub struct AnimStep {
    pub time_sec: f32,
    pub energy: AudioEnergy,
    pub fade_alpha: f32,
    pub palette_override: Option<SiriPalette>,
}

/// Initializes a clean idle [`AnimState`].
pub fn new_anim_state() -> AnimState {
    AnimState {
        last_ms: None,
        time_sec: 0.0,
        energy: AudioEnergy::default(),
        from_phase: SiriPhase::Idle,
        to_phase: SiriPhase::Idle,
        phase_blend: 1.0,
        fade_alpha: 1.0,
        was_voice: false,
    }
}

/// Resets transient motion state when the floating panel hides.
pub fn reset_anim(state: &mut AnimState) {
    state.last_ms = None;
    state.energy = AudioEnergy::default();
    state.from_phase = SiriPhase::Idle;
    state.to_phase = SiriPhase::Idle;
    state.phase_blend = 1.0;
    state.fade_alpha = 1.0;
    state.was_voice = false;
}

/// Advances animation state using monotonic timestamp `now_ms`.
pub fn step_anim(
    state: &mut AnimState,
    model: &CuiPanelModel,
    raw_energy: AudioEnergy,
    now_ms: u64,
    dark: bool,
) -> AnimStep {
    let dt = match state.last_ms {
        Some(prev) if now_ms > prev => ((now_ms - prev) as f32 * 0.001).clamp(0.0, MAX_DT_SEC),
        Some(_) => 0.0,
        None => 1.0 / 60.0,
    };
    state.last_ms = Some(now_ms);
    state.time_sec = (state.time_sec + dt) % TIME_WRAP_SEC;

    match model {
        CuiPanelModel::Hidden => {
            reset_anim(state);
            AnimStep {
                time_sec: state.time_sec,
                energy: AudioEnergy::default(),
                fade_alpha: 0.0,
                palette_override: None,
            }
        }
        CuiPanelModel::Candidate(_) => {
            // Instant responsiveness for typing: full opacity immediately and 0% idle timer.
            state.was_voice = false;
            state.fade_alpha = 1.0;
            state.energy = AudioEnergy::default();
            state.phase_blend = 1.0;
            AnimStep {
                time_sec: state.time_sec,
                energy: AudioEnergy::default(),
                fade_alpha: 1.0,
                palette_override: None,
            }
        }
        CuiPanelModel::Voice(voice) => {
            if !state.was_voice {
                state.was_voice = true;
                state.from_phase = voice.phase;
                state.to_phase = voice.phase;
                state.phase_blend = 1.0;
                state.fade_alpha = 0.25;
            } else if voice.phase != state.to_phase {
                state.from_phase = state.to_phase;
                state.to_phase = voice.phase;
                state.phase_blend = 0.0;
            }

            if state.phase_blend < 1.0 {
                state.phase_blend = (state.phase_blend + dt / PHASE_MORPH_SEC).min(1.0);
            }
            if state.fade_alpha < 1.0 {
                state.fade_alpha = (state.fade_alpha + dt / VOICE_FADE_IN_SEC).min(1.0);
            }

            let attack = exp_alpha(dt, ATTACK_TAU_SEC);
            let release = exp_alpha(dt, RELEASE_TAU_SEC);
            state.energy.rms =
                smooth_val(state.energy.rms, sanitize(raw_energy.rms), attack, release);
            state.energy.peak = smooth_val(
                state.energy.peak,
                sanitize(raw_energy.peak),
                attack,
                release,
            );
            for i in 0..4 {
                state.energy.bands[i] = smooth_val(
                    state.energy.bands[i],
                    sanitize(raw_energy.bands[i]),
                    attack,
                    release,
                );
            }
            state.energy.voiced = raw_energy.voiced || state.energy.rms >= 0.08;
            state.energy.is_tts = raw_energy.is_tts;

            let palette_override =
                if state.phase_blend < 0.999 && state.from_phase != state.to_phase {
                    let eased = smoothstep(state.phase_blend);
                    let a = siri_palette_for(state.from_phase, dark);
                    let b = siri_palette_for(state.to_phase, dark);
                    Some(lerp_siri_palette(a, b, eased))
                } else {
                    None
                };

            AnimStep {
                time_sec: state.time_sec,
                energy: state.energy,
                fade_alpha: smoothstep(state.fade_alpha),
                palette_override,
            }
        }
    }
}

/// True ONLY when the host shell should keep a 60fps animation timer armed.
/// Strictly returns `false` for hidden overlays and settled pinyin candidate
/// panels so normal typing and idle desktop use 0% animation CPU.
pub fn needs_animation(model: &CuiPanelModel, state: &AnimState) -> bool {
    match model {
        CuiPanelModel::Hidden => false,
        CuiPanelModel::Candidate(_) => state.fade_alpha < 0.995,
        CuiPanelModel::Voice(voice) => {
            voice.siri_orb || state.fade_alpha < 0.995 || state.phase_blend < 0.995
        }
    }
}

fn sanitize(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn exp_alpha(dt: f32, tau: f32) -> f32 {
    if dt <= 0.0 || tau <= 0.0 {
        return 0.0;
    }
    (1.0 - (-dt / tau).exp()).clamp(0.0, 1.0)
}

fn smooth_val(prev: f32, target: f32, attack: f32, release: f32) -> f32 {
    let a = if target >= prev { attack } else { release };
    let next = prev + (target - prev) * a;
    if !next.is_finite() || next < 0.001 {
        0.0
    } else {
        next.clamp(0.0, 1.0)
    }
}

fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CandidateModel, VoiceCardModel};

    fn voice_model(phase: SiriPhase, siri_orb: bool) -> CuiPanelModel {
        CuiPanelModel::Voice(VoiceCardModel {
            phase,
            badge: "录音中".into(),
            hints: vec![],
            blocks: vec![],
            siri_orb,
            is_error: phase == SiriPhase::Error,
        })
    }

    #[test]
    fn static_candidates_and_hidden_require_zero_animation_timer() {
        let mut st = new_anim_state();
        let cand = CuiPanelModel::Candidate(CandidateModel {
            preedit: "ni".into(),
            candidates: vec!["你".into()],
            ..CandidateModel::default()
        });
        let step = step_anim(&mut st, &cand, AudioEnergy::default(), 1000, true);
        assert_eq!(step.fade_alpha, 1.0);
        assert!(!needs_animation(&cand, &st));

        let hidden = CuiPanelModel::Hidden;
        let _ = step_anim(&mut st, &hidden, AudioEnergy::default(), 1016, true);
        assert!(!needs_animation(&hidden, &st));
    }

    #[test]
    fn phase_morph_and_energy_smoothing_tolerate_extreme_timestamps() {
        let mut st = new_anim_state();
        let m_rec = voice_model(SiriPhase::VoiceRecording, true);
        let hot = AudioEnergy {
            rms: 0.9,
            peak: 1.0,
            bands: [0.8, 0.9, 0.7, 0.6],
            voiced: true,
            is_tts: false,
        };
        let s0 = step_anim(&mut st, &m_rec, hot, 1_000, true);
        assert!(needs_animation(&m_rec, &st));
        assert!(s0.energy.rms > 0.1 && s0.energy.rms < 0.9);

        // NaN & backward timestamp never produce NaN/Inf.
        let nan_e = AudioEnergy {
            rms: f32::NAN,
            peak: f32::INFINITY,
            bands: [f32::NAN; 4],
            voiced: false,
            is_tts: false,
        };
        let s_bad = step_anim(&mut st, &m_rec, nan_e, 900, true);
        assert!(s_bad.energy.rms.is_finite() && s_bad.fade_alpha.is_finite());

        // Switching phase triggers smooth palette override until 280ms elapses.
        let m_tts = voice_model(SiriPhase::OcTts, true);
        let s_mid = step_anim(&mut st, &m_tts, AudioEnergy::default(), 1_080, true);
        assert!(s_mid.palette_override.is_some());

        let mut now = 1_080u64;
        let mut last = s_mid;
        for _ in 0..30 {
            now += 50;
            last = step_anim(&mut st, &m_tts, AudioEnergy::default(), now, true);
        }
        assert!(last.palette_override.is_none());
        assert_eq!(last.fade_alpha, 1.0);
        assert!(last.energy.rms < 0.01);
    }
}
