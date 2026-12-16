//! OpenCoder session executor thread (`ior-oc-exec`): spawns the concurrent
//! ASR intake stage (`asr_stage`), maintains the persistent `opencoder`
//! session ID across turns until `Ctrl+K` exits, and forcibly steers an
//! in-flight turn immediately whenever supplementary voice input arrives.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use crate::voice::VoiceSettings;

use super::asr_stage::{self, TranscribedCommand};
use super::notify;
use super::runner::{self, CancelReason, TurnError, TurnRequest};
use super::settings::OpencoderSettings;
use super::signals::{self, OcEvent, OcSignals, Utterance};

const RECV_POLL: Duration = Duration::from_millis(50);

const FIRST_TURN_VOICE_PREAMBLE: &str = "\
[Linux Voice Control Context]\n\
You are being controlled via continuous voice input on a Linux desktop. \
The command below comes from ASR and may contain minor homophone typos — \
infer the user's intent and execute Linux tasks directly. \
When launching any GUI application, detach it completely from stdio and \
this session (e.g. `setsid <app> </dev/null >/dev/null 2>&1 &`) so the \
command finishes promptly without hanging. Reply concisely in Chinese.\n\n\
Voice command: ";

const STEER_PREFIX: &str = "[补充指令 / Steer] 请按用户最新强制补充立刻调整并执行：";

/// Private `0600` temporary `--prompt-file` removed automatically on session end.
struct TempPromptFile {
    path: PathBuf,
}

impl Drop for TempPromptFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Entry point for the `ior-oc-exec` worker thread.
pub fn run(
    oc: &OpencoderSettings,
    voice: &VoiceSettings,
    signals: &Arc<OcSignals>,
    event_tx: &Sender<OcEvent>,
    utterance_rx: Receiver<Utterance>,
) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<TranscribedCommand>();
    let asr_oc = oc.clone();
    let asr_voice = voice.clone();
    let asr_sig = Arc::clone(signals);
    let asr_ev = event_tx.clone();
    let asr_handle = std::thread::Builder::new()
        .name("ior-oc-asr".to_string())
        .spawn(move || asr_stage::run(&asr_oc, &asr_voice, &asr_sig, &asr_ev, utterance_rx, cmd_tx))
        .expect("spawn ior-oc-asr");

    let prompt_file = stage_prompt_file(&oc.system_prompt);
    let mut session_id: Option<String> = None;
    let mut turn_count: u32 = 0;
    let mut carry_unpersisted: Option<String> = None;

    loop {
        if signals::is_exited(signals) {
            break;
        }
        let first = match cmd_rx.recv_timeout(RECV_POLL) {
            Ok(cmd) => cmd,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if signals::is_exited(signals) {
            break;
        }
        let cur_gen = signals::turn_gen(signals);
        if first.gen != cur_gen {
            continue;
        }

        // Coalesce any additional pending supplements of the same generation.
        let mut combined = first.text;
        let mut is_steer = first.steered;
        while let Ok(extra) = cmd_rx.try_recv() {
            if extra.gen == cur_gen && !extra.text.is_empty() {
                combined.push('\n');
                combined.push_str(&extra.text);
                is_steer |= extra.steered;
            }
        }

        turn_count = turn_count.saturating_add(1);
        let queued_now = signals::queued(signals);
        let display_cmd = combined.clone();
        let prompt = format_turn_prompt(
            &combined,
            session_id.is_none() && prompt_file.is_none(),
            is_steer,
            carry_unpersisted.take().as_deref(),
        );
        eprintln!(
            "ior: opencoder: turn #{turn_count} {} (session={}) -> {display_cmd}",
            if is_steer { "steer" } else { "dispatch" },
            session_id.as_deref().unwrap_or("<new>")
        );
        let _ = event_tx.send(OcEvent::Running {
            turn: turn_count,
            command: display_cmd.clone(),
            queued: queued_now,
        });
        notify::send(
            oc.notify,
            &format!(
                "OpenCoder {} (#{turn_count})",
                if is_steer {
                    "强制补充执行中"
                } else {
                    "执行中"
                }
            ),
            &format!("指令：{display_cmd}"),
            5_000,
            false,
        );

        let req = TurnRequest {
            settings: oc,
            session_id: session_id.as_deref(),
            prompt: &prompt,
            prompt_file: prompt_file.as_ref().map(|f| f.path.as_path()),
        };

        let start_steer = signals::steer_seq(signals);
        signals::set_running(signals, true);
        let result = runner::run_turn(
            &req,
            |text| {
                let _ = event_tx.send(OcEvent::RunOutput(text.to_string()));
            },
            |prog| {
                let _ = event_tx.send(OcEvent::RunProgress(prog.to_string()));
            },
            || {
                if signals::is_exited(signals) {
                    Some(CancelReason::Exit)
                } else if signals::turn_gen(signals) != cur_gen {
                    Some(CancelReason::CancelTurn)
                } else if signals::steer_seq(signals) != start_steer {
                    Some(CancelReason::Steer)
                } else {
                    None
                }
            },
        );
        signals::set_running(signals, false);

        if signals::is_exited(signals) {
            break;
        }

        match result {
            Ok(done) => {
                if let Some(sid) = done.session_id {
                    session_id = Some(sid);
                }
                let sid_str = session_id.clone().unwrap_or_default();
                let reply = if done.output.is_empty() {
                    "已完成".to_string()
                } else {
                    done.output
                };
                eprintln!("ior: opencoder: turn #{turn_count} done (session={sid_str})");
                notify::send(
                    oc.notify,
                    &format!("OpenCoder 完成 (#{turn_count})"),
                    &reply,
                    5_000,
                    false,
                );
                let _ = event_tx.send(OcEvent::TurnDone {
                    turn: turn_count,
                    session_id: sid_str,
                    command: display_cmd,
                    reply,
                });
            }
            Err(TurnError::Steered { session_id: sid }) => {
                if let Some(s) = sid {
                    session_id = Some(s);
                }
                if session_id.is_none() {
                    // Interrupted before Turn 1 persisted a session ID: carry original
                    // intent forward so nothing is dropped when the steer turn runs.
                    carry_unpersisted = Some(display_cmd);
                }
                eprintln!(
                    "ior: opencoder: turn #{turn_count} steered (session={})",
                    session_id.as_deref().unwrap_or("<carry>")
                );
            }
            Err(TurnError::Cancelled { session_id: sid }) => {
                if let Some(s) = sid {
                    session_id = Some(s);
                }
                eprintln!("ior: opencoder: turn #{turn_count} cancelled (context kept)");
                notify::send(
                    oc.notify,
                    "OpenCoder 已中断当前指令",
                    "上下文保留，可继续说话",
                    3_000,
                    false,
                );
                let _ = event_tx.send(OcEvent::TurnCancelled);
            }
            Err(TurnError::TimedOut) => {
                let msg = format!("执行超时 ({}s)", oc.timeout_ms / 1_000);
                eprintln!("ior: opencoder: turn #{turn_count} {msg}");
                notify::send(oc.notify, "OpenCoder 执行超时", &msg, 5_000, true);
                let _ = event_tx.send(OcEvent::TurnError {
                    turn: turn_count,
                    command: display_cmd,
                    error: msg,
                });
            }
            Err(TurnError::SpawnFailed(msg)) => {
                eprintln!("ior: opencoder: {msg}");
                notify::send(oc.notify, "OpenCoder 启动失败", &msg, 5_000, true);
                let _ = event_tx.send(OcEvent::TurnError {
                    turn: turn_count,
                    command: display_cmd,
                    error: msg,
                });
            }
            Err(TurnError::NonZero {
                detail,
                session_id: err_sid,
                ..
            }) => {
                if let Some(sid) = err_sid {
                    session_id = Some(sid);
                }
                eprintln!("ior: opencoder: turn #{turn_count} failed: {detail}");
                notify::send(oc.notify, "OpenCoder 执行出错", &detail, 5_000, true);
                let _ = event_tx.send(OcEvent::TurnError {
                    turn: turn_count,
                    command: display_cmd,
                    error: detail,
                });
            }
        }
    }

    signals::set_running(signals, false);
    let _ = asr_handle.join();
}

/// Formats the prompt sent to `opencoder run` (voice preamble on turn 1,
/// explicit steer prefix on mid-run forcible supplements, plus carried original
/// intent if turn 1 was steered before persisting a session ID).
pub fn format_turn_prompt(
    transcript: &str,
    include_preamble: bool,
    is_steer: bool,
    carried_original: Option<&str>,
) -> String {
    let body = match (is_steer, carried_original) {
        (true, Some(orig)) => format!("原指令：{orig}\n{STEER_PREFIX}{transcript}"),
        (true, None) => format!("{STEER_PREFIX}{transcript}"),
        (false, _) => transcript.to_string(),
    };
    if include_preamble {
        format!("{FIRST_TURN_VOICE_PREAMBLE}{body}")
    } else {
        body
    }
}

fn stage_prompt_file(prompt: &str) -> Option<TempPromptFile> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return None;
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "ior-opencoder-prompt-{}-{seq}.txt",
        std::process::id()
    ));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&path).ok()?;
    if file.write_all(trimmed.as_bytes()).is_err() {
        let _ = fs::remove_file(&path);
        return None;
    }
    Some(TempPromptFile { path })
}
