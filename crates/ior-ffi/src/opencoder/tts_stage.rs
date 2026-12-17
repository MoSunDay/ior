//! Full-duplex TTS synthesis & interruptible playback worker (`ior-oc-tts`).
//!
//! Consumes incremental spoken sentences produced by `ior-oc-exec` in real
//! time, synthesizes them through the frozen [`voice::tts_engine`] fallback
//! chain, records them into [`super::echo_guard::RecentSpokenLog`], and plays
//! 20 ms chunks via [`voice::playback::play_pcm_chunked`] while feeding the
//! shared [`voice::echo_ref::EchoRefBuffer`] so `ior-oc-capture`'s AEC cancels
//! speaker echo and allows sub-20 ms human barge-in.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use voice::echo_ref::EchoRefBuffer;
use voice::playback::{self, PlaybackControls, PlaybackOutcome};
use voice::tts_engine;

use super::echo_guard::{self, RecentSpokenLog};
use super::settings::OpencoderSettings;
use super::signals::{self, OcEvent, OcSignals, TtsJob};

const RECV_POLL: Duration = Duration::from_millis(30);

/// Entry point for the `ior-oc-tts` worker thread.
pub fn run(
    oc: &OpencoderSettings,
    signals: &Arc<OcSignals>,
    event_tx: &Sender<OcEvent>,
    job_rx: Receiver<TtsJob>,
    echo_ref: Arc<EchoRefBuffer>,
    spoken_log: Arc<RecentSpokenLog>,
) {
    let mut speaking_announced = false;

    loop {
        if signals::is_exited(signals) {
            break;
        }
        let job = match job_rx.recv_timeout(RECV_POLL) {
            Ok(j) => j,
            Err(RecvTimeoutError::Timeout) => {
                if speaking_announced {
                    finish_speaking(signals, event_tx, &mut speaking_announced);
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };

        if is_stale(signals, job.gen, job.epoch) || job.text.trim().is_empty() {
            if speaking_announced && signals::tts_epoch(signals) != job.epoch {
                finish_speaking(signals, event_tx, &mut speaking_announced);
            }
            continue;
        }

        let synth = tts_engine::synthesize_best_with_cancel(&oc.tts_chain, &job.text, &|| {
            is_stale(signals, job.gen, job.epoch)
        });

        let tts_res = match synth {
            Ok(res) => res,
            Err(err) if err == "cancelled" => {
                if speaking_announced {
                    finish_speaking(signals, event_tx, &mut speaking_announced);
                }
                continue;
            }
            Err(err) => {
                eprintln!("ior: opencoder tts synth failed: {err}");
                if speaking_announced {
                    finish_speaking(signals, event_tx, &mut speaking_announced);
                }
                continue;
            }
        };

        for line in &tts_res.journal {
            eprintln!("ior: opencoder tts: {line}");
        }
        if is_stale(signals, job.gen, job.epoch) {
            if speaking_announced {
                finish_speaking(signals, event_tx, &mut speaking_announced);
            }
            continue;
        }

        echo_guard::record_spoken(&spoken_log, &job.text);
        signals::set_tts_playing(signals, true);
        speaking_announced = true;
        let _ = event_tx.send(OcEvent::TtsSpeaking {
            active: true,
            text: job.text.clone(),
        });

        let target_sink = signals::playback_target(signals);
        let controls = PlaybackControls {
            should_stop: &|| is_stale(signals, job.gen, job.epoch),
            is_ducked: &|| signals::is_tts_ducked(signals),
        };
        match playback::play_pcm_chunked(
            &tts_res.audio,
            &oc.tts_playback_command,
            target_sink.as_deref(),
            &echo_ref,
            &controls,
        ) {
            Ok(PlaybackOutcome::Interrupted) => {
                finish_speaking(signals, event_tx, &mut speaking_announced);
            }
            Ok(PlaybackOutcome::Completed) => {
                // Keep speaking badge smooth across adjacent sentences; timeout
                // or disconnect clears it cleanly once the queue drains.
            }
            Err(err) => {
                eprintln!("ior: opencoder tts playback failed: {err}");
                finish_speaking(signals, event_tx, &mut speaking_announced);
            }
        }
    }

    if speaking_announced || signals::is_tts_playing(signals) {
        finish_speaking(signals, event_tx, &mut speaking_announced);
    }
    voice::echo_ref::clear_echo_ref(&echo_ref);
    echo_guard::clear_spoken(&spoken_log);
}

fn is_stale(signals: &OcSignals, gen: u64, epoch: u64) -> bool {
    signals::is_exited(signals)
        || signals::turn_gen(signals) != gen
        || signals::tts_epoch(signals) != epoch
}

fn finish_speaking(signals: &OcSignals, event_tx: &Sender<OcEvent>, speaking_announced: &mut bool) {
    signals::set_tts_playing(signals, false);
    if *speaking_announced {
        *speaking_announced = false;
        let _ = event_tx.send(OcEvent::TtsSpeaking {
            active: false,
            text: String::new(),
        });
    }
}
