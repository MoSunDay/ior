//! Pure ViewModel constructors mapping live [`IorEngine`] pinyin, voice
//! dictation, and OpenCoder full-duplex states into [`ior_cui::model::CuiPanelModel`].

use ior_cui::model::{CandidateModel, CuiPanelModel, VoiceBlock, VoiceCardModel};
use ior_cui::theme::SiriPhase;

use crate::engine_state::{self, IorEngine};
use crate::voice;

/// Converts live `IorEngine` state into the cross-platform [`CuiPanelModel`].
pub fn build_panel_model(engine: &IorEngine) -> CuiPanelModel {
    if !engine.host.panel_visible {
        return CuiPanelModel::Hidden;
    }
    let siri_orb = engine.user_config.ui.siri_orb;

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
