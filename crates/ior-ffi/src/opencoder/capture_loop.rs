//! Continuous microphone capture loop for OpenCoder full-duplex voice-control.
//!
//! Reads raw s16le mono PCM continuously (stripping an initial RIFF/WAVE
//! header once for `pw-record`), runs dual-layer AEC (PipeWire WebRTC session
//! and pure-Rust adaptive NLMS/DTD against shared `EchoRefBuffer`), performs
//! soft ducking and `barge_in_ms` hard interrupt on near-end human speech,
//! feeds cleaned frames through [`voice::vad`], triggers optional live ASR
//! previews, and dispatches completed utterances to `ior-oc-asr`.

use std::io::Read;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use voice::aec::{self, AecConfig, AecState};
use voice::capture::{self, Recorder};
use voice::echo_ref::EchoRefBuffer;
use voice::pcm_stream::{self, PcmReader};
use voice::pipewire_aec::{self, AecAudioSession, AecPreference};
use voice::vad::{self, VadConfig, VadState, FRAME_MS};

use crate::voice::VoiceSettings;

use super::live_preview::{self, LivePreview};
use super::settings::{self, OpencoderSettings};
use super::signals::{self, OcEvent, OcSignals, Utterance};

/// Read slice (~40 ms at 16 kHz s16le mono) so Enter/Esc/Ctrl+K/Barge-in react promptly.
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

struct DuplexGate {
    enabled: bool,
    barge_in_enabled: bool,
    barge_in_ms: u32,
    frame_bytes: usize,
    pending: Vec<u8>,
    barge_in_acc_ms: u32,
    barge_in_buf: Vec<u8>,
    aec: AecState,
}

fn new_duplex_gate(oc: &OpencoderSettings, sample_rate: u32, hardware_aec: bool) -> DuplexGate {
    let rate = sample_rate.max(8_000);
    let frame_bytes = ((u64::from(rate) * u64::from(FRAME_MS) / 1_000).max(1) as usize) * 2;
    let enabled = settings::duplex_active(oc);
    DuplexGate {
        enabled,
        barge_in_enabled: oc.barge_in,
        barge_in_ms: oc.barge_in_ms,
        frame_bytes,
        pending: Vec::with_capacity(frame_bytes * 2),
        barge_in_acc_ms: 0,
        barge_in_buf: Vec::new(),
        aec: aec::new_aec(AecConfig {
            sample_rate: rate,
            vad_threshold: oc.vad_threshold,
            barge_in_threshold_boost: oc.barge_in_threshold_boost,
            echo_tail_ms: oc.echo_tail_ms,
            hardware_aec,
            enabled: enabled && oc.aec_mode != AecPreference::Off,
        }),
    }
}

fn reset_duplex_barge(gate: &mut DuplexGate, signals: &OcSignals) {
    gate.barge_in_acc_ms = 0;
    gate.barge_in_buf.clear();
    signals::set_tts_ducked(signals, false);
    aec::reset_aec(&mut gate.aec);
}

/// Entry point for the `ior-oc-capture` worker thread.
pub fn run(
    oc: &OpencoderSettings,
    voice: &VoiceSettings,
    signals: &Arc<OcSignals>,
    event_tx: &Sender<OcEvent>,
    utterance_tx: Sender<Utterance>,
    host_reader: Option<PcmReader>,
    echo_ref: Arc<EchoRefBuffer>,
) {
    let is_auto_subproc = host_reader.is_none() && voice.capture_command.trim() == "auto";
    let duplex_on = settings::duplex_active(oc);
    let aec_session = if duplex_on && is_auto_subproc && oc.tts_playback_command.trim() == "auto" {
        pipewire_aec::start_aec_session(oc.aec_mode, voice.sample_rate)
    } else {
        AecAudioSession::software_only(duplex_on && oc.aec_mode != AecPreference::Off)
    };
    signals::set_playback_target(signals, aec_session.playback_target.clone());
    let _ = event_tx.send(OcEvent::AecReady(aec_session.mode_label.clone()));

    let mut source = match open_source(
        voice,
        signals,
        host_reader,
        aec_session.capture_target.as_deref(),
    ) {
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
    let mut gate = new_duplex_gate(oc, voice.sample_rate, aec_session.hardware_aec);
    let mut live = live_preview::new_live_preview(voice);
    let mut stripper = new_header_stripper();
    let mut meter = voice::level::new_meter(voice.sample_rate, false);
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
            &mut gate,
            &mut live,
            &mut was_speaking,
            event_tx,
            &utterance_tx,
        );

        match read_next_chunk(&mut source, &mut buf, signals) {
            Ok(Some(bytes)) => {
                sync_turn_gen(
                    signals,
                    &mut seen_gen,
                    &mut vad,
                    &mut gate,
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
                let level_frame = voice::level::ingest_pcm_bytes(&mut meter, &pcm);
                signals::set_audio_level(signals, voice::level::pack_level_u64(level_frame));
                ingest_pcm_through_duplex(
                    &pcm,
                    &mut gate,
                    &mut vad,
                    &mut live,
                    voice,
                    &echo_ref,
                    signals,
                    &mut was_speaking,
                    event_tx,
                    &utterance_tx,
                );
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
                    match open_source(voice, signals, None, aec_session.capture_target.as_deref()) {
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

    signals::set_audio_level(signals, 0);
    signals::set_tts_ducked(signals, false);
    signals::set_playback_target(signals, None);
    live_preview::finish(&mut live);
    drop(source);
    drop(aec_session);
    drop(utterance_tx);
}

#[allow(clippy::too_many_arguments)]
fn ingest_pcm_through_duplex(
    pcm: &[u8],
    gate: &mut DuplexGate,
    vad: &mut VadState,
    live: &mut LivePreview,
    voice: &VoiceSettings,
    echo_ref: &EchoRefBuffer,
    signals: &Arc<OcSignals>,
    was_speaking: &mut bool,
    event_tx: &Sender<OcEvent>,
    utterance_tx: &Sender<Utterance>,
) {
    if !gate.enabled {
        feed_vad_and_emit(
            pcm,
            vad,
            live,
            voice,
            signals,
            was_speaking,
            event_tx,
            utterance_tx,
        );
        return;
    }

    gate.pending.extend_from_slice(pcm);
    let fbytes = gate.frame_bytes;
    let mut consumed = 0usize;
    while gate.pending.len().saturating_sub(consumed) >= fbytes {
        let frame = gate.pending[consumed..consumed + fbytes].to_vec();
        consumed += fbytes;
        let out = aec::process_frame(&mut gate.aec, &frame, echo_ref);

        if !out.far_end_active {
            gate.barge_in_acc_ms = 0;
            if !gate.barge_in_buf.is_empty() {
                let queued = std::mem::take(&mut gate.barge_in_buf);
                feed_vad_and_emit(
                    &queued,
                    vad,
                    live,
                    voice,
                    signals,
                    was_speaking,
                    event_tx,
                    utterance_tx,
                );
            }
            signals::set_tts_ducked(signals, false);
            feed_vad_and_emit(
                &frame,
                vad,
                live,
                voice,
                signals,
                was_speaking,
                event_tx,
                utterance_tx,
            );
            continue;
        }

        if !gate.barge_in_enabled {
            continue;
        }

        if vad::is_speaking(vad) {
            feed_vad_and_emit(
                &out.cleaned_pcm,
                vad,
                live,
                voice,
                signals,
                was_speaking,
                event_tx,
                utterance_tx,
            );
            continue;
        }

        if out.near_end_speech_likely {
            gate.barge_in_acc_ms = gate.barge_in_acc_ms.saturating_add(FRAME_MS);
            gate.barge_in_buf.extend_from_slice(&out.cleaned_pcm);
            if gate.barge_in_acc_ms >= 40 {
                signals::set_tts_ducked(signals, true);
            }
            if gate.barge_in_acc_ms >= gate.barge_in_ms {
                if signals::is_tts_playing(signals) {
                    let count = signals::request_barge_in(signals);
                    eprintln!(
                        "ior: opencoder: barge-in #{count} (near_rms={:.0}, corr={:.2})",
                        out.residual_rms, out.echo_correlation
                    );
                    let _ = event_tx.send(OcEvent::BargeIn { count });
                }
                let buffered = std::mem::take(&mut gate.barge_in_buf);
                gate.barge_in_acc_ms = 0;
                feed_vad_and_emit(
                    &buffered,
                    vad,
                    live,
                    voice,
                    signals,
                    was_speaking,
                    event_tx,
                    utterance_tx,
                );
            }
        } else {
            gate.barge_in_acc_ms = 0;
            gate.barge_in_buf.clear();
            signals::set_tts_ducked(signals, false);
        }
    }
    if consumed > 0 {
        gate.pending.drain(..consumed);
    }
}

#[allow(clippy::too_many_arguments)]
fn feed_vad_and_emit(
    pcm: &[u8],
    vad: &mut VadState,
    live: &mut LivePreview,
    voice: &VoiceSettings,
    signals: &Arc<OcSignals>,
    was_speaking: &mut bool,
    event_tx: &Sender<OcEvent>,
    utterance_tx: &Sender<Utterance>,
) {
    let step = vad::push_pcm(vad, pcm);
    if step.speaking != *was_speaking {
        *was_speaking = step.speaking;
        live_preview::set_speaking(live, step.speaking);
        let _ = event_tx.send(OcEvent::Speaking(step.speaking));
    }
    for utt in step.utterances {
        dispatch_utterance(signals, event_tx, utterance_tx, utt);
    }
    if step.speaking {
        live_preview::maybe_trigger(live, voice, vad, step.speech_pcm_len, signals, event_tx);
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_turn_gen(
    signals: &Arc<OcSignals>,
    seen_gen: &mut u64,
    vad: &mut VadState,
    gate: &mut DuplexGate,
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
    reset_duplex_barge(gate, signals);
    live_preview::set_speaking(live, false);
    if *was_speaking {
        *was_speaking = false;
        let _ = event_tx.send(OcEvent::Speaking(false));
    }
    let _ = event_tx.send(OcEvent::LiveTranscript(String::new()));
}

#[allow(clippy::too_many_arguments)]
fn sync_control_flags(
    signals: &Arc<OcSignals>,
    seen_gen: &mut u64,
    vad: &mut VadState,
    gate: &mut DuplexGate,
    live: &mut LivePreview,
    was_speaking: &mut bool,
    event_tx: &Sender<OcEvent>,
    utterance_tx: &Sender<Utterance>,
) {
    sync_turn_gen(signals, seen_gen, vad, gate, live, was_speaking, event_tx);
    if signals::take_flush(signals) {
        if !gate.barge_in_buf.is_empty() {
            let buffered = std::mem::take(&mut gate.barge_in_buf);
            let _ = vad::push_pcm(vad, &buffered);
        }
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
    capture_target: Option<&str>,
) -> Result<CaptureSource, String> {
    if let Some(reader) = host_reader {
        return Ok(CaptureSource::HostStream(reader));
    }
    let argv = capture::resolve_capture_command_with_target(
        &voice.capture_command,
        voice.sample_rate,
        capture_target,
    )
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
