//! Zero-dependency energy-based Voice Activity Detector (VAD) and utterance
//! segmenter over raw s16le mono PCM streams.
//!
//! Pure data structs + free functions (no classes or trait objects). Used by
//! the continuous OpenCoder voice-control mode (`ctrl+k`) to split an open
//! microphone stream into clean spoken commands on trailing silence, while
//! preserving a 300 ms pre-roll so initial syllables are never clipped.

use std::collections::VecDeque;

/// Fixed analysis frame duration in milliseconds.
pub const FRAME_MS: u32 = 20;
/// Number of 20 ms pre-roll frames kept ahead of speech onset (300 ms).
const PREROLL_FRAMES: usize = 15;
/// Consecutive voiced frames required to open an utterance (40 ms).
const ONSET_FRAMES: u32 = 2;
/// Trailing silence frames kept after an utterance ends (260 ms).
const KEEP_TAIL_SILENCE_FRAMES: usize = 13;
/// Slow EMA smoothing factor for tracking ambient noise floor when idle.
const NOISE_EMA_ALPHA: f32 = 0.05;
const NOISE_FLOOR_MIN: f32 = 50.0;
const NOISE_FLOOR_MAX: f32 = 3_500.0;

/// Tuning parameters for [`VadState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VadConfig {
    /// Capture sample rate in Hz (s16le mono).
    pub sample_rate: u32,
    /// Trailing silence (ms) that closes an active utterance.
    pub silence_ms: u32,
    /// Minimum voiced speech duration (ms) for an utterance to emit.
    pub min_speech_ms: u32,
    /// Maximum utterance duration (ms) before force-flushing.
    pub max_utterance_ms: u32,
    /// Minimum RMS speech threshold (s16le amplitude scale).
    pub threshold: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        VadConfig {
            sample_rate: 16_000,
            silence_ms: 1_500,
            min_speech_ms: 300,
            max_utterance_ms: 30_000,
            threshold: 450,
        }
    }
}

/// Incremental utterance segmentation state.
#[derive(Debug, Clone)]
pub struct VadState {
    config: VadConfig,
    frame_bytes: usize,
    max_utterance_bytes: usize,
    pending: Vec<u8>,
    preroll: VecDeque<Vec<u8>>,
    utterance: Vec<u8>,
    noise_floor: f32,
    in_speech: bool,
    onset_frames: u32,
    speech_ms: u32,
    trailing_silence_ms: u32,
}

/// Output of pushing one PCM chunk into [`push_pcm`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VadStep {
    /// Zero or more completed raw s16le mono PCM utterances ready for ASR.
    pub utterances: Vec<Vec<u8>>,
    /// True when the detector is currently inside an active spoken utterance.
    pub speaking: bool,
    /// Byte length of the currently buffered utterance (0 while idle).
    pub speech_pcm_len: usize,
}

/// Initializes a clean [`VadState`] for `config`.
pub fn new(config: VadConfig) -> VadState {
    let rate = config.sample_rate.max(8_000);
    let samples_per_frame = (u64::from(rate) * u64::from(FRAME_MS) / 1_000).max(1) as usize;
    let frame_bytes = samples_per_frame * 2;
    let max_bytes =
        (u64::from(rate) * 2 * u64::from(config.max_utterance_ms.max(1_000)) / 1_000) as usize & !1;
    let init_noise = (config.threshold as f32 * 0.5).clamp(NOISE_FLOOR_MIN, 1_500.0);
    VadState {
        config: VadConfig {
            sample_rate: rate,
            ..config
        },
        frame_bytes,
        max_utterance_bytes: max_bytes.max(frame_bytes),
        pending: Vec::with_capacity(frame_bytes * 2),
        preroll: VecDeque::with_capacity(PREROLL_FRAMES + 1),
        utterance: Vec::new(),
        noise_floor: init_noise,
        in_speech: false,
        onset_frames: 0,
        speech_ms: 0,
        trailing_silence_ms: 0,
    }
}

/// Computes the RMS amplitude (`0.0..=32768.0`) of an s16le mono PCM slice.
pub fn frame_rms_s16le(frame: &[u8]) -> f32 {
    let pairs = frame.as_chunks::<2>().0;
    if pairs.is_empty() {
        return 0.0;
    }
    let mut sum_sq = 0.0f64;
    for pair in pairs {
        let sample = i16::from_le_bytes(*pair) as f64;
        sum_sq += sample * sample;
    }
    (sum_sq / pairs.len() as f64).sqrt() as f32
}

/// Feeds raw s16le mono PCM bytes (WAV header already stripped) into `state`.
pub fn push_pcm(state: &mut VadState, pcm: &[u8]) -> VadStep {
    state.pending.extend_from_slice(pcm);
    let mut utterances = Vec::new();
    let frame_bytes = state.frame_bytes;
    let mut consumed = 0usize;
    while state.pending.len().saturating_sub(consumed) >= frame_bytes {
        let frame = state.pending[consumed..consumed + frame_bytes].to_vec();
        consumed += frame_bytes;
        if let Some(done) = process_frame(state, &frame) {
            utterances.push(done);
        }
    }
    if consumed > 0 {
        state.pending.drain(..consumed);
    }
    VadStep {
        utterances,
        speaking: state.in_speech,
        speech_pcm_len: state.utterance.len(),
    }
}

/// Flushes any currently buffered speech immediately (e.g. `Enter` or EOF).
/// When `require_min_speech` is true, utterances shorter than `min_speech_ms`
/// are discarded; when false (explicit user `Enter`), any active speech emits.
pub fn flush(state: &mut VadState, require_min_speech: bool) -> Option<Vec<u8>> {
    if !state.in_speech || state.utterance.is_empty() {
        discard(state);
        return None;
    }
    let enough = !require_min_speech || state.speech_ms >= state.config.min_speech_ms;
    let out = enough.then(|| take_trimmed_utterance(state));
    reset_utterance(state);
    out
}

/// Discards any in-progress utterance (e.g. `Esc`) while keeping the adaptive
/// ambient noise floor intact.
pub fn discard(state: &mut VadState) {
    reset_utterance(state);
    state.preroll.clear();
}

/// Returns the currently buffered speech PCM for live ASR preview.
pub fn current_speech(state: &VadState) -> &[u8] {
    if state.in_speech {
        &state.utterance
    } else {
        &[]
    }
}

/// True while inside an active spoken utterance.
pub fn is_speaking(state: &VadState) -> bool {
    state.in_speech
}

fn process_frame(state: &mut VadState, frame: &[u8]) -> Option<Vec<u8>> {
    let rms = frame_rms_s16le(frame);
    let start_thresh = (state.config.threshold as f32).max(state.noise_floor * 2.5);
    let keep_thresh = (state.config.threshold as f32 * 0.65).max(state.noise_floor * 1.7);

    if !state.in_speech {
        if rms >= start_thresh {
            state.onset_frames = state.onset_frames.saturating_add(1);
            if state.onset_frames >= ONSET_FRAMES {
                state.in_speech = true;
                state.speech_ms = state.onset_frames.saturating_mul(FRAME_MS);
                state.trailing_silence_ms = 0;
                state.utterance.clear();
                for pre in state.preroll.drain(..) {
                    state.utterance.extend_from_slice(&pre);
                }
                state.utterance.extend_from_slice(frame);
                return None;
            }
            push_preroll(&mut state.preroll, frame);
            return None;
        }
        state.onset_frames = 0;
        let target = rms.clamp(NOISE_FLOOR_MIN, NOISE_FLOOR_MAX);
        state.noise_floor = state.noise_floor * (1.0 - NOISE_EMA_ALPHA) + target * NOISE_EMA_ALPHA;
        push_preroll(&mut state.preroll, frame);
        return None;
    }

    state.utterance.extend_from_slice(frame);
    if rms >= keep_thresh {
        state.speech_ms = state.speech_ms.saturating_add(FRAME_MS);
        state.trailing_silence_ms = 0;
    } else {
        state.trailing_silence_ms = state.trailing_silence_ms.saturating_add(FRAME_MS);
    }

    if state.utterance.len() >= state.max_utterance_bytes {
        let out =
            (state.speech_ms >= state.config.min_speech_ms).then(|| take_trimmed_utterance(state));
        reset_utterance(state);
        return out;
    }

    if state.trailing_silence_ms >= state.config.silence_ms {
        let out =
            (state.speech_ms >= state.config.min_speech_ms).then(|| take_trimmed_utterance(state));
        reset_utterance(state);
        return out;
    }
    None
}

fn push_preroll(preroll: &mut VecDeque<Vec<u8>>, frame: &[u8]) {
    if preroll.len() >= PREROLL_FRAMES {
        preroll.pop_front();
    }
    preroll.push_back(frame.to_vec());
}

fn take_trimmed_utterance(state: &mut VadState) -> Vec<u8> {
    let mut pcm = std::mem::take(&mut state.utterance);
    let trailing_frames = (state.trailing_silence_ms / FRAME_MS) as usize;
    if trailing_frames > KEEP_TAIL_SILENCE_FRAMES {
        let drop_bytes = (trailing_frames - KEEP_TAIL_SILENCE_FRAMES) * state.frame_bytes;
        let keep = pcm.len().saturating_sub(drop_bytes) & !1;
        pcm.truncate(keep);
    }
    pcm
}

fn reset_utterance(state: &mut VadState) {
    state.in_speech = false;
    state.onset_frames = 0;
    state.speech_ms = 0;
    state.trailing_silence_ms = 0;
    state.utterance.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm_constant(sample_rate: u32, duration_ms: u32, amplitude: i16) -> Vec<u8> {
        let count = (u64::from(sample_rate) * u64::from(duration_ms) / 1_000) as usize;
        let mut out = Vec::with_capacity(count * 2);
        for i in 0..count {
            let val = if i % 2 == 0 { amplitude } else { -amplitude };
            out.extend_from_slice(&val.to_le_bytes());
        }
        out
    }

    #[test]
    fn segments_two_utterances_with_preroll_and_silence_trim() {
        let cfg = VadConfig {
            sample_rate: 16_000,
            silence_ms: 400,
            min_speech_ms: 200,
            max_utterance_ms: 10_000,
            threshold: 400,
        };
        let mut vad = new(cfg);

        // Ambient silence, then first speech (300ms), then 500ms silence.
        let s1 = push_pcm(&mut vad, &pcm_constant(16_000, 400, 30));
        assert!(!s1.speaking && s1.utterances.is_empty());

        let s2 = push_pcm(&mut vad, &pcm_constant(16_000, 300, 3_000));
        assert!(s2.speaking && s2.utterances.is_empty());
        assert!(!current_speech(&vad).is_empty());

        let s3 = push_pcm(&mut vad, &pcm_constant(16_000, 500, 20));
        assert!(!s3.speaking);
        assert_eq!(s3.utterances.len(), 1);
        // Must include pre-roll + speech (~300ms + 300ms + trimmed tail).
        assert!(s3.utterances[0].len() >= 16_000 * 2 * 500 / 1_000);

        // Second utterance in the same continuous stream.
        let _ = push_pcm(&mut vad, &pcm_constant(16_000, 260, 2_800));
        let s4 = push_pcm(&mut vad, &pcm_constant(16_000, 440, 20));
        assert_eq!(s4.utterances.len(), 1);
    }

    #[test]
    fn ignores_short_transient_clicks() {
        let mut vad = new(VadConfig {
            silence_ms: 300,
            min_speech_ms: 240,
            ..VadConfig::default()
        });
        let _ = push_pcm(&mut vad, &pcm_constant(16_000, 80, 5_000));
        let step = push_pcm(&mut vad, &pcm_constant(16_000, 400, 10));
        assert!(!step.speaking);
        assert!(step.utterances.is_empty(), "short click must not emit");
    }

    #[test]
    fn manual_flush_emits_immediately_and_discard_drops() {
        let mut vad = new(VadConfig {
            silence_ms: 2_000,
            min_speech_ms: 300,
            ..VadConfig::default()
        });
        let _ = push_pcm(&mut vad, &pcm_constant(16_000, 160, 2_500));
        assert!(is_speaking(&vad));
        // Manual Enter flush works even before min_speech_ms or silence_ms.
        let emitted = flush(&mut vad, false);
        assert!(emitted.is_some());
        assert!(!is_speaking(&vad));

        // Esc discard drops buffered speech cleanly.
        let _ = push_pcm(&mut vad, &pcm_constant(16_000, 400, 2_500));
        assert!(is_speaking(&vad));
        discard(&mut vad);
        assert!(!is_speaking(&vad));
        assert!(flush(&mut vad, false).is_none());
    }

    #[test]
    fn force_flushes_at_max_utterance_ms() {
        let mut vad = new(VadConfig {
            silence_ms: 2_000,
            min_speech_ms: 200,
            max_utterance_ms: 1_000,
            threshold: 400,
            sample_rate: 16_000,
        });
        let step = push_pcm(&mut vad, &pcm_constant(16_000, 1_300, 2_500));
        assert_eq!(step.utterances.len(), 1);
    }
}
