//! Optional live partial ASR preview while speaking in OpenCoder mode.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::JoinHandle;

use voice::asr::{self, AsrRequestOptions, AsrSettings};
use voice::capture;
use voice::engine::EngineConfig;
use voice::vad::{self, VadState};

use crate::voice::lexicon_snapshot;
use crate::voice::VoiceSettings;

use super::signals::{self, OcEvent, OcSignals};

/// Maximum trailing window sent to live partial ASR (30 s).
const MAX_LIVE_MS: u64 = 30_000;

/// Busy-gated live ASR preview controller owned by `capture_loop`.
pub struct LivePreview {
    remote: Option<AsrSettings>,
    interval_bytes: usize,
    next_bytes: usize,
    busy: Arc<AtomicBool>,
    speaking_now: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

/// Initializes live preview settings from `voice`.
pub fn new_live_preview(voice: &VoiceSettings) -> LivePreview {
    let remote = voice.live.then(|| {
        voice.asr.iter().find_map(|eng| match eng {
            EngineConfig::Remote(r) => {
                let mut cloned = r.clone();
                let budget = u64::from(voice.live_interval_ms)
                    .saturating_mul(3)
                    .max(2_000);
                cloned.timeout_ms = cloned.timeout_ms.min(budget);
                Some(cloned)
            }
            EngineConfig::SenseVoice(_) => None,
        })
    });
    let bytes_per_sec = u64::from(voice.sample_rate).saturating_mul(2);
    let interval_bytes =
        ((bytes_per_sec * u64::from(voice.live_interval_ms)) / 1_000).max(1) as usize;
    LivePreview {
        remote: remote.flatten(),
        interval_bytes,
        next_bytes: interval_bytes,
        busy: Arc::new(AtomicBool::new(false)),
        speaking_now: Arc::new(AtomicBool::new(false)),
        handle: None,
    }
}

/// Updates speech active state and resets the next-snapshot threshold on offset.
pub fn set_speaking(live: &mut LivePreview, speaking: bool) {
    live.speaking_now.store(speaking, Ordering::Release);
    if !speaking {
        live.next_bytes = live.interval_bytes;
    }
}

/// Triggers a busy-gated live partial ASR round when `speech_pcm_len` crosses
/// the next interval boundary.
pub fn maybe_trigger(
    live: &mut LivePreview,
    voice: &VoiceSettings,
    vad: &VadState,
    speech_pcm_len: usize,
    signals: &Arc<OcSignals>,
    event_tx: &Sender<OcEvent>,
) {
    if speech_pcm_len < live.next_bytes {
        return;
    }
    live.next_bytes = speech_pcm_len.saturating_add(live.interval_bytes);
    let Some(remote) = live.remote.clone() else {
        return;
    };
    if live.busy.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Some(prev) = live.handle.take() {
        if prev.is_finished() {
            let _ = prev.join();
        } else {
            live.handle = Some(prev);
            live.busy.store(false, Ordering::Release);
            return;
        }
    }
    let pcm = trailing_pcm(vad::current_speech(vad), voice.sample_rate);
    if pcm.is_empty() {
        live.busy.store(false, Ordering::Release);
        return;
    }
    let wav = capture::wav_bytes(pcm, voice.sample_rate);
    let lexicon = voice.lexicon.clone();
    let lex_corr = voice.lexicon_correction;
    let busy = Arc::clone(&live.busy);
    let speaking = Arc::clone(&live.speaking_now);
    let sig = Arc::clone(signals);
    let gen = signals::turn_gen(signals);
    let tx = event_tx.clone();
    let spawned = std::thread::Builder::new()
        .name("ior-oc-live".to_string())
        .spawn(move || {
            let hotwords = lexicon
                .as_deref()
                .map_or(&[][..], |s| s.hotwords.as_slice());
            let opts = AsrRequestOptions {
                prompt: "",
                hotwords,
            };
            let res = asr::transcribe_with_options_and_cancel(&remote, &wav, &opts, &|| {
                signals::is_exited(&sig)
                    || signals::turn_gen(&sig) != gen
                    || !speaking.load(Ordering::Acquire)
            });
            if let Ok(text) = res {
                if !signals::is_exited(&sig)
                    && signals::turn_gen(&sig) == gen
                    && speaking.load(Ordering::Acquire)
                {
                    let clean = lexicon_snapshot::postprocess_transcript_with(
                        lex_corr,
                        lexicon.as_deref(),
                        &text,
                        "live",
                    );
                    if !clean.is_empty() {
                        let _ = tx.send(OcEvent::LiveTranscript(clean));
                    }
                }
            }
            busy.store(false, Ordering::Release);
        });
    match spawned {
        Ok(handle) => live.handle = Some(handle),
        Err(_) => live.busy.store(false, Ordering::Release),
    }
}

/// Cancels any in-flight preview and joins its worker thread.
pub fn finish(live: &mut LivePreview) {
    live.speaking_now.store(false, Ordering::Release);
    if let Some(handle) = live.handle.take() {
        let _ = handle.join();
    }
}

fn trailing_pcm(pcm: &[u8], sample_rate: u32) -> &[u8] {
    let bytes_per_sec = u64::from(sample_rate).saturating_mul(2);
    let window = usize::try_from(bytes_per_sec * MAX_LIVE_MS / 1_000).unwrap_or(usize::MAX) & !1;
    let end = pcm.len() & !1;
    &pcm[end.saturating_sub(window)..end]
}
