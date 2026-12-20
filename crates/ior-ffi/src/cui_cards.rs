//! Pure ViewModel constructors mapping live [`IorEngine`] pinyin, voice
//! dictation, and OpenCoder full-duplex states into [`ior_cui::model::CuiPanelModel`].

use ior_cui::model::{CandidateModel, CuiPanelModel, VoiceBlock, VoiceCardModel};
use ior_cui::theme::SiriPhase;

use crate::engine_state::{self, IorEngine};
use crate::opencoder;
use crate::voice;

/// Converts live `IorEngine` state into the cross-platform [`CuiPanelModel`].
pub fn build_panel_model(engine: &IorEngine) -> CuiPanelModel {
    if !engine.host.panel_visible {
        return CuiPanelModel::Hidden;
    }
    let siri_orb = engine.user_config.ui.siri_orb;

    let oc_state = opencoder::phase(&engine.opencoder);
    if oc_state != opencoder::STATE_IDLE {
        return CuiPanelModel::Voice(build_opencoder_card(engine, oc_state, siri_orb));
    }

    let voice_state = voice::phase(&engine.voice);
    if voice_state != voice::STATE_IDLE {
        return CuiPanelModel::Voice(build_voice_card(engine, voice_state, siri_orb));
    }

    let preedit = engine
        .host
        .panel_preedit_buf
        .to_str()
        .unwrap_or("")
        .to_string();
    let aux = engine.host.panel_aux_buf.to_str().unwrap_or("").to_string();
    let candidates = if engine.host.candidates_visible {
        engine
            .candidates_buf
            .iter()
            .filter_map(|c| c.to_str().ok().map(String::from))
            .collect()
    } else {
        Vec::new()
    };
    if preedit.is_empty() && aux.is_empty() && candidates.is_empty() {
        return CuiPanelModel::Hidden;
    }
    let packed_page = engine_state::page_info(engine);
    CuiPanelModel::Candidate(CandidateModel {
        preedit,
        aux,
        candidates,
        page_current: packed_page >> 16,
        page_total: packed_page & 0xFFFF,
        delete_mode: engine.host.delete_mode,
        pin_mode: engine.host.pin_mode,
        full_width: engine.session.full_width,
        ascii_mode: engine.session.ascii_mode,
    })
}

fn build_voice_card(engine: &IorEngine, state: u32, siri_orb: bool) -> VoiceCardModel {
    let hk = engine
        .voice
        .settings
        .hotkey_label
        .to_str()
        .unwrap_or("ctrl+`");
    let polish_hk = if voice::polish_hotkey(&engine.voice).0 != 0 {
        engine
            .voice
            .settings
            .polish_hotkey_label
            .to_str()
            .unwrap_or("")
    } else {
        ""
    };
    let armed = voice::polish_armed(&engine.voice) != 0;
    let answer = voice::answer_text(&engine.voice).trim();
    let transcript = voice::transcript_text(&engine.voice).trim();
    let err = voice::last_error(&engine.voice).trim();

    let mut hints = Vec::new();
    let mut blocks = Vec::new();
    let (phase, badge, is_error) = match state {
        voice::STATE_RECORDING => {
            if !hk.is_empty() {
                hints.push(format!("{hk} 上屏"));
            }
            if !polish_hk.is_empty() {
                hints.push(if armed {
                    format!("{polish_hk} 取消润色")
                } else {
                    format!("{polish_hk} 润色")
                });
            }
            hints.push("Esc 取消".into());
            push_voice_preview_blocks(&mut blocks, answer, transcript, armed);
            if armed {
                (SiriPhase::VoicePolish, "录音中 · 润色已武装".into(), false)
            } else {
                (SiriPhase::VoiceRecording, "录音中".into(), false)
            }
        }
        voice::STATE_FINALIZING => {
            hints.push("Esc 取消".into());
            push_voice_preview_blocks(&mut blocks, answer, transcript, armed);
            (SiriPhase::VoiceFinalizing, "整理中…".into(), false)
        }
        _ => {
            if !hk.is_empty() {
                hints.push(format!("{hk} 重试"));
            }
            hints.push("Esc 关闭".into());
            blocks.push(VoiceBlock {
                label: "错误：".into(),
                body: if err.is_empty() { "failed" } else { err }.into(),
                max_lines: 3,
                keep_tail: false,
                primary: true,
            });
            (SiriPhase::Error, "语音失败".into(), true)
        }
    };

    VoiceCardModel {
        phase,
        badge,
        hints,
        blocks,
        siri_orb,
        is_error,
    }
}

fn push_voice_preview_blocks(
    blocks: &mut Vec<VoiceBlock>,
    answer: &str,
    transcript: &str,
    armed: bool,
) {
    if !answer.is_empty() {
        blocks.push(VoiceBlock {
            label: "润色：".into(),
            body: answer.into(),
            max_lines: 4,
            keep_tail: true,
            primary: true,
        });
        if !transcript.is_empty() && transcript != answer {
            blocks.push(VoiceBlock {
                label: "原文：".into(),
                body: transcript.into(),
                max_lines: 2,
                keep_tail: true,
                primary: false,
            });
        }
    } else if !transcript.is_empty() {
        blocks.push(VoiceBlock {
            label: if armed { "原文：" } else { "" }.into(),
            body: transcript.into(),
            max_lines: 4,
            keep_tail: true,
            primary: true,
        });
    }
}

fn build_opencoder_card(engine: &IorEngine, state: u32, siri_orb: bool) -> VoiceCardModel {
    let oc = &engine.opencoder;
    let hk_raw = opencoder::hotkey_label(oc);
    let hk = if hk_raw.is_empty() { "ctrl+k" } else { hk_raw };
    let open = opencoder::is_session_open(oc);
    let speaking = opencoder::is_speaking(oc);
    let duplex = opencoder::is_duplex_enabled(oc);
    let tts_playing = opencoder::is_tts_playing(oc);
    let turns = opencoder::turn_count(oc);
    let queued = opencoder::queued_count(oc);

    let (phase, badge, hints, is_error) = match state {
        opencoder::STATE_LISTENING if speaking => (
            SiriPhase::OcSpeaking,
            "OpenCoder · 说话中".into(),
            vec![
                "Enter 立即发送".into(),
                "Esc 中断".into(),
                format!("{hk} 退出"),
            ],
            false,
        ),
        opencoder::STATE_LISTENING => {
            let tag = if duplex {
                "全双工监听"
            } else {
                "监听中"
            };
            let badge = if turns > 0 {
                format!("OpenCoder #{turns} · {tag}")
            } else {
                format!("OpenCoder · {tag}")
            };
            let lead = if duplex {
                "说话自动对话"
            } else {
                "说话自动执行"
            };
            (
                SiriPhase::OcListening,
                badge,
                vec![lead.into(), format!("{hk} 退出")],
                false,
            )
        }
        opencoder::STATE_SPEAKING if speaking => (
            SiriPhase::OcBargeIn,
            "OpenCoder · 打断听写中".into(),
            vec![
                "Enter 立即发送".into(),
                "Esc 中断".into(),
                format!("{hk} 退出"),
            ],
            false,
        ),
        opencoder::STATE_SPEAKING => (
            SiriPhase::OcTts,
            "OpenCoder · 播报中(全双工)".into(),
            vec!["说话即打断".into(), "Esc 静音".into(), format!("{hk} 退出")],
            false,
        ),
        opencoder::STATE_TRANSCRIBING => (
            SiriPhase::OcThinking,
            "OpenCoder · 识别中…".into(),
            vec!["Esc 中断".into(), format!("{hk} 退出")],
            false,
        ),
        opencoder::STATE_RUNNING => {
            let badge = if tts_playing {
                "OpenCoder · 执行/播报中…".into()
            } else if queued > 0 {
                format!("OpenCoder · 执行中(+{queued})…")
            } else {
                "OpenCoder · 执行中…".into()
            };
            let mut h = Vec::new();
            if tts_playing {
                h.push("说话即打断".into());
            }
            h.push("Esc 中断".into());
            h.push(format!("{hk} 退出"));
            (
                if tts_playing {
                    SiriPhase::OcTts
                } else {
                    SiriPhase::OcThinking
                },
                badge,
                h,
                false,
            )
        }
        _ => {
            let (badge, h) = if open {
                (
                    "OpenCoder · 出错".into(),
                    vec![
                        "继续说话重试".into(),
                        "Esc 清除".into(),
                        format!("{hk} 退出"),
                    ],
                )
            } else {
                (
                    "OpenCoder 失败".into(),
                    vec![format!("{hk} 重试"), "Esc 关闭".into()],
                )
            };
            (SiriPhase::Error, badge, h, true)
        }
    };

    let mut blocks = Vec::new();
    let live = opencoder::live_transcript(oc).trim();
    let cmd = opencoder::command_text(oc).trim();
    let tts = opencoder::tts_text(oc).trim();
    let out = opencoder::output_text(oc).trim();
    let err = opencoder::last_error(oc).trim();

    if !live.is_empty() {
        blocks.push(VoiceBlock {
            label: "听写：".into(),
            body: live.into(),
            max_lines: 2,
            keep_tail: true,
            primary: true,
        });
    }
    if !cmd.is_empty() {
        blocks.push(VoiceBlock {
            label: "指令：".into(),
            body: cmd.into(),
            max_lines: 2,
            keep_tail: true,
            primary: live.is_empty(),
        });
    }
    if !tts.is_empty() && !is_error {
        blocks.push(VoiceBlock {
            label: "播报：".into(),
            body: tts.into(),
            max_lines: 2,
            keep_tail: true,
            primary: true,
        });
    }
    if is_error {
        blocks.push(VoiceBlock {
            label: "错误：".into(),
            body: if err.is_empty() { "failed" } else { err }.into(),
            max_lines: 3,
            keep_tail: false,
            primary: true,
        });
    } else if !out.is_empty() && out != tts {
        blocks.push(VoiceBlock {
            label: if state == opencoder::STATE_RUNNING {
                "执行："
            } else {
                "回复："
            }
            .into(),
            body: out.into(),
            max_lines: 4,
            keep_tail: true,
            primary: true,
        });
    }

    VoiceCardModel {
        phase,
        badge,
        hints,
        blocks,
        siri_orb,
        is_error,
    }
}
