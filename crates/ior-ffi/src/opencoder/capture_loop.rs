//! Continuous microphone capture loop for OpenCoder voice-control mode.
//!
//! Reads raw s16le mono PCM continuously (stripping an initial RIFF/WAVE
//! header once for `pw-record`), feeds frames through [`voice::vad`], triggers
//! optional live ASR previews while speaking, and queues completed utterances
//! for the OpenCoder executor thread.

use std::io::Read;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use voice::capture::{self, Recorder};
use voice::pcm_stream::{self, PcmReader};
use voice::vad::{self, VadConfig, VadState};

use crate::voice::VoiceSettings;

use super::live_preview::{self, LivePreview};
use super::settings::OpencoderSettings;
use super::signals::{self, OcEvent, OcSignals, Utterance};

/// Read slice (~40 ms at 16 kHz s16le mono) so Enter/Esc/Ctrl+K react promptly.
const READ_CHUNK_BYTES: usize = 1280;
/// Long session watchdog bound (24 h); normal stop goes via `signals::is_exited`.
const SESSION_CAPTURE_HOURS: u64 = 24;

struct HeaderStripper {
    done: bool,
    buf: Vec<u8>,
}

fn new_header_stripper() -> HeaderStripper {
    HeaderStripper {
        done: false,
        buf: Vec::with_capacity(44),
    }
}

fn strip_stream_header(stripper: &mut HeaderStripper, chunk: &[u8]) -> Vec<u8> {
    if stripper.done {
        return chunk.to_vec();
    }
    stripper.buf.extend_from_slice(chunk);
    if stripper.buf.len() < 4 {
        return Vec::new();
    }
    if &stripper.buf[0..4] != b"RIFF" {
        stripper.done = true;
        return std::mem::take(&mut stripper.buf);
    }
    if stripper.buf.len() < 44 {
        return Vec::new();
    }
    stripper.done = true;
    let raw = std::mem::take(&mut stripper.buf);
    if &raw[8..12] == b"WAVE" && &raw[36..40] == b"data" {
        raw[44..].to_vec()
    } else {
        raw
    }
}

enum CaptureSource {
    Subprocess(Recorder),
    HostStream(PcmReader),
}

/// Entry point for the `ior-oc-capture` worker thread.
pub fn run(
    oc: &OpencoderSettings,
    voice: &VoiceSettings,
    signals: &Arc<OcSignals>,
    event_tx: &Sender<OcEvent>,
    utterance_tx: Sender<Utterance>,
    host_reader: Option<PcmReader>,
) {
    let is_auto_subproc = host_reader.is_none() && voice.capture_command.trim() == "auto";
    let mut source = match open_source(voice, signals, host_reader) {
        Ok(src) => src,
        Err(err) => {
            let _ = event_tx.send(OcEvent::FatalError(err));
            return;
        }
    };

    let mut vad = vad::new(VadConfig {
        sample_rate: voice.sample_rate,
        silence_ms: oc.silence_ms,
        min_speech_ms: oc.min_speech_ms,
        max_utterance_ms: oc.max_utterance_ms,
        threshold: oc.vad_threshold,
    });
    let mut live = live_preview::new_live_preview(voice);
    let mut stripper = new_header_stripper();
    let mut saw_any_audio = false;
    let mut restarted_once = false;
    let mut was_speaking = false;
    let mut seen_gen = signals::turn_gen(signals);
    let mut buf = [0u8; READ_CHUNK_BYTES];

    loop {
        if signals::is_exited(signals) {
            break;
        }
        sync_control_flags(
            signals,
            &mut seen_gen,
            &mut vad,
            &mut live,
            &mut was_speaking,
            event_tx,
            &utterance_tx,
        );

        match read_next_chunk(&mut source, &mut buf, signals) {
            Ok(Some(bytes)) => {
                // Re-sync generation before feeding freshly read audio so an Esc
                // that fired while blocked in read discards ONLY prior speech.
                sync_turn_gen(
                    signals,
                    &mut seen_gen,
                    &mut vad,
                    &mut live,
                    &mut was_speaking,
                    event_tx,
                );
                if bytes.is_empty() {
                    continue;
                }
                saw_any_audio = true;
                let pcm = strip_stream_header(&mut stripper, &bytes);
                if pcm.is_empty() {
                    continue;
                }
                let step = vad::push_pcm(&mut vad, &pcm);
                if step.speaking != was_speaking {
                    was_speaking = step.speaking;
                    live_preview::set_speaking(&mut live, step.speaking);
                    let _ = event_tx.send(OcEvent::Speaking(step.speaking));
                }
                for utt in step.utterances {
                    dispatch_utterance(signals, event_tx, &utterance_tx, utt);
                }
                if step.speaking {
                    live_preview::maybe_trigger(
                        &mut live,
                        voice,
                        &vad,
                        step.speech_pcm_len,
                        signals,
                        event_tx,
                    );
                }
            }
            Ok(None) => {
                if signals::is_exited(signals) {
                    break;
                }
                if let Some(utt) = vad::flush(&mut vad, true) {
                    live_preview::set_speaking(&mut live, false);
                    was_speaking = false;
                    let _ = event_tx.send(OcEvent::Speaking(false));
                    dispatch_utterance(signals, event_tx, &utterance_tx, utt);
                }
                if !saw_any_audio {
                    let _ = event_tx.send(OcEvent::FatalError(
                        "captured no audio (silent recorder?)".to_string(),
                    ));
                    break;
                }
                if is_auto_subproc && !restarted_once {
                    restarted_once = true;
                    std::thread::sleep(Duration::from_millis(200));
                    if signals::is_exited(signals) {
                        break;
                    }
                    match open_source(voice, signals, None) {
                        Ok(next) => {
                            source = next;
                            stripper = new_header_stripper();
                            continue;
                        }
                        Err(err) => {
                            let _ = event_tx.send(OcEvent::FatalError(err));
                            break;
                        }
                    }
                }
                wait_until_exit(signals);
                break;
            }
            Err(err) => {
                if !signals::is_exited(signals) {
                    let _ = event_tx.send(OcEvent::FatalError(err));
                }
                break;
            }
        }
    }

    live_preview::finish(&mut live);
    drop(source);
    drop(utterance_tx);
}

fn sync_turn_gen(
    signals: &Arc<OcSignals>,
    seen_gen: &mut u64,
    vad: &mut VadState,
    live: &mut LivePreview,
    was_speaking: &mut bool,
    event_tx: &Sender<OcEvent>,
) {
    let cur = signals::turn_gen(signals);
    if cur == *seen_gen {
        return;
    }
    *seen_gen = cur;
    vad::discard(vad);
    live_preview::set_speaking(live, false);
    if *was_speaking {
        *was_speaking = false;
        let _ = event_tx.send(OcEvent::Speaking(false));
    }
    let _ = event_tx.send(OcEvent::LiveTranscript(String::new()));
}

fn sync_control_flags(
    signals: &Arc<OcSignals>,
    seen_gen: &mut u64,
    vad: &mut VadState,
    live: &mut LivePreview,
    was_speaking: &mut bool,
    event_tx: &Sender<OcEvent>,
    utterance_tx: &Sender<Utterance>,
) {
    sync_turn_gen(signals, seen_gen, vad, live, was_speaking, event_tx);
    if signals::take_flush(signals) {
        if let Some(utt) = vad::flush(vad, false) {
            live_preview::set_speaking(live, false);
            if *was_speaking {
                *was_speaking = false;
                let _ = event_tx.send(OcEvent::Speaking(false));
            }
            dispatch_utterance(signals, event_tx, utterance_tx, utt);
        }
    }
}

fn dispatch_utterance(
    signals: &Arc<OcSignals>,
    event_tx: &Sender<OcEvent>,
    utterance_tx: &Sender<Utterance>,
    pcm: Vec<u8>,
) {
    if pcm.is_empty() || signals::is_exited(signals) {
        return;
    }
    let gen = signals::turn_gen(signals);
    let queued = signals::inc_queued(signals);
    let _ = event_tx.send(OcEvent::QueuedChanged(queued));
    let _ = utterance_tx.send(Utterance { gen, pcm });
}

fn open_source(
    voice: &VoiceSettings,
    signals: &Arc<OcSignals>,
    host_reader: Option<PcmReader>,
) -> Result<CaptureSource, String> {
    if let Some(reader) = host_reader {
        return Ok(CaptureSource::HostStream(reader));
    }
    let argv = capture::resolve_capture_command(&voice.capture_command, voice.sample_rate)
        .ok_or_else(|| {
            "no recorder: install pipewire/pulseaudio-utils/alsa-utils or set voice.capture_command"
                .to_string()
        })?;
    let sig = Arc::clone(signals);
    let should_kill: Arc<dyn Fn() -> bool + Send + Sync> =
        Arc::new(move || signals::is_exited(&sig));
    let deadline = Instant::now() + Duration::from_secs(SESSION_CAPTURE_HOURS * 3600);
    capture::start_guarded(&argv, deadline, should_kill)
        .map(CaptureSource::Subprocess)
        .map_err(|err| format!("capture spawn {}: {err}", argv[0]))
}

fn read_next_chunk(
    source: &mut CaptureSource,
    buf: &mut [u8],
    signals: &Arc<OcSignals>,
) -> Result<Option<Vec<u8>>, String> {
    match source {
        CaptureSource::Subprocess(rec) => loop {
            if signals::is_exited(signals) {
                capture::stop(rec);
                return Ok(None);
            }
            match rec.stdout.read(buf) {
                Ok(0) => return Ok(None),
                Ok(n) => return Ok(Some(buf[..n].to_vec())),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("capture read: {e}")),
            }
        },
        CaptureSource::HostStream(reader) => pcm_stream::read_chunk(
            reader,
            Duration::from_millis(40),
            Some(&|| signals::is_exited(signals)),
        ),
    }
}

fn wait_until_exit(signals: &Arc<OcSignals>) {
    while !signals::is_exited(signals) {
        std::thread::sleep(Duration::from_millis(50));
    }
}
