//! Shared panel ViewModel, voice polling, candidate click/delete, mode
//! toggles, focus-loss reset, and timer callbacks for Linux and macOS.

use std::time::{Duration, Instant};

use engine_core::annotator;
use engine_core::lexicon::{self, default_scope, LexiconEntry, DEFAULT_PRIORITY};
use engine_core::session;
use engine_core::width;

use crate::engine_state::{self, IorEngine};
use crate::host_keys::{stop_opencoder_host_capture, stop_voice_host_capture};
use crate::host_state::{
    self, ACT_DELETE_CHANGED, ACT_ERROR_TIMER, ACT_HINT_TIMER, ACT_PIN_CHANGED, ACT_SAVE_USERDB,
    ACT_UPDATE_UI, ACT_WIDTH_CHANGED, MODE_HINT_MS, VOICE_ERROR_MS, VOICE_STREAM_PAINT_MS,
};
use crate::opencoder;
use crate::voice::{self, STATE_ERROR, STATE_IDLE, STATE_RECORDING};

/// Recomputes `panel_preedit_buf`, `panel_aux_buf`, `panel_visible`, and
/// `candidates_visible` from live engine + voice + host state. Returns
/// `ACT_ERROR_TIMER` on the first paint of a new voice error.
pub fn refresh_panel(engine: &mut IorEngine) -> u32 {
    let oc_state = opencoder::phase(&engine.opencoder);
    let mut actions = 0u32;

    if oc_state != opencoder::STATE_IDLE {
        let (line, aux) = opencoder_panel_lines(engine, oc_state);
        engine.host.panel_preedit_buf = engine_state::to_cstring(&line);
        engine.host.panel_aux_buf = engine_state::to_cstring(&aux);
        engine.host.panel_visible = true;
        engine.host.candidates_visible = false;
        let fatal_error =
            oc_state == opencoder::STATE_ERROR && !opencoder::is_session_open(&engine.opencoder);
        if fatal_error && engine.host.opencoder_state_seen != opencoder::STATE_ERROR {
            engine.host.hint_duration_ms = VOICE_ERROR_MS;
            actions |= ACT_ERROR_TIMER;
        }
        engine.host.opencoder_state_seen = oc_state;
        engine.host.last_opencoder_paint_at = Some(Instant::now());
        return actions;
    }

    engine.host.opencoder_state_seen = opencoder::STATE_IDLE;
    engine.host.last_opencoder_paint_at = None;

    let voice_state = voice::phase(&engine.voice);

    if voice_state != STATE_IDLE {
        let (line, aux) = voice_panel_lines(engine, voice_state);
        engine.host.panel_preedit_buf = engine_state::to_cstring(&line);
        engine.host.panel_aux_buf = engine_state::to_cstring(&aux);
        engine.host.panel_visible = true;
        engine.host.candidates_visible = false;
        if voice_state == STATE_ERROR && engine.host.voice_state_seen != STATE_ERROR {
            engine.host.hint_duration_ms = VOICE_ERROR_MS;
            actions |= ACT_ERROR_TIMER;
        }
        engine.host.voice_state_seen = voice_state;
        engine.host.last_voice_paint_at = Some(Instant::now());
        return actions;
    }

    engine.host.voice_state_seen = STATE_IDLE;
    engine.host.last_voice_paint_at = None;
    let preedit = engine.preedit_buf.to_str().unwrap_or("").to_string();
    let aux = if engine.host.delete_mode {
        "Click a candidate to delete it from the user dictionary (Esc exits)".to_string()
    } else if engine.host.pin_mode {
        "Click a candidate to pin to personal lexicon (Esc exits)".to_string()
    } else {
        engine.host.transient_hint.clone()
    };
    let has_cands = !engine.candidates_buf.is_empty();
    engine.host.panel_preedit_buf = engine_state::to_cstring(&preedit);
    engine.host.panel_aux_buf = engine_state::to_cstring(&aux);
    engine.host.candidates_visible = has_cands;
    engine.host.panel_visible = !preedit.is_empty() || !aux.is_empty() || has_cands;
    actions
}

fn opencoder_panel_lines(engine: &IorEngine, oc_state: u32) -> (String, String) {
    let hk = opencoder::hotkey_label(&engine.opencoder);
    let hk = if hk.is_empty() { "ctrl+k" } else { hk };
    if oc_state == opencoder::STATE_ERROR {
        let err = opencoder::last_error(&engine.opencoder);
        let line = if err.is_empty() {
            "[opencoder] failed".to_string()
        } else {
            format!("[opencoder] {err}")
        };
        let aux = if opencoder::is_session_open(&engine.opencoder) {
            format!("OpenCoder 出错 · 继续说话重试 · {hk} 退出")
        } else {
            format!("OpenCoder 失败 · 再按 {hk} 重试 · Esc 关闭")
        };
        return (line, aux);
    }
    let live = opencoder::live_transcript(&engine.opencoder);
    let cmd = opencoder::command_text(&engine.opencoder);
    let out = opencoder::output_text(&engine.opencoder);
    let tts = opencoder::tts_text(&engine.opencoder);
    let line = if !live.is_empty() {
        live.to_string()
    } else if !tts.is_empty() {
        tts.to_string()
    } else if !out.is_empty() {
        out.to_string()
    } else {
        cmd.to_string()
    };
    let duplex = opencoder::is_duplex_enabled(&engine.opencoder);
    let aux = match oc_state {
        opencoder::STATE_TRANSCRIBING => format!("OpenCoder 识别中… · Esc 中断 · {hk} 退出"),
        opencoder::STATE_RUNNING if opencoder::is_tts_playing(&engine.opencoder) => {
            format!("OpenCoder 执行/播报中… · 说话即打断 · Esc 中断 · {hk} 退出")
        }
        opencoder::STATE_RUNNING => format!("OpenCoder 执行中… · Esc 中断 · {hk} 退出"),
        opencoder::STATE_SPEAKING if opencoder::is_speaking(&engine.opencoder) => {
            format!("OpenCoder 打断听写中 · Enter 立即发送 · Esc 中断 · {hk} 退出")
        }
        opencoder::STATE_SPEAKING => {
            format!("OpenCoder 播报中(全双工) · 说话即打断 · Esc 静音 · {hk} 退出")
        }
        _ if opencoder::is_speaking(&engine.opencoder) => {
            format!("OpenCoder 说话中 · Enter 立即发送 · Esc 中断 · {hk} 退出")
        }
        _ if duplex => format!("OpenCoder 全双工监听 · 说话自动对话 · {hk} 退出"),
        _ => format!("OpenCoder 监听中 · 说话自动执行 · {hk} 退出"),
    };
    (line, aux)
}

fn voice_panel_lines(engine: &IorEngine, voice_state: u32) -> (String, String) {
    if voice_state == STATE_ERROR {
        let err = voice::last_error(&engine.voice);
        let line = if err.is_empty() {
            "[voice] failed".to_string()
        } else {
            format!("[voice] {err}")
        };
        return (line, String::new());
    }
    let answer = voice::answer_text(&engine.voice);
    let transcript = voice::transcript_text(&engine.voice);
    if voice_state == STATE_RECORDING {
        let line = if !answer.is_empty() {
            answer.to_string()
        } else {
            transcript.to_string()
        };
        let mut aux = recording_hint(engine);
        if !answer.is_empty() && !transcript.is_empty() {
            aux = format!("{transcript} · {aux}");
        }
        return (line, aux);
    }
    // Finalizing: keep last preview visible while final ASR (+ polish) runs.
    let line = if !answer.is_empty() {
        answer.to_string()
    } else {
        "整理中…".to_string()
    };
    (line, "整理中…".to_string())
}

fn recording_hint(engine: &IorEngine) -> String {
    let hotkey = engine
        .voice
        .settings
        .hotkey_label
        .to_str()
        .unwrap_or("ctrl+`");
    let polish_usable = voice::polish_hotkey(&engine.voice).0 != 0;
    let mut hint = format!("再按 {hotkey} 上屏");
    if polish_usable {
        let polish = engine
            .voice
            .settings
            .polish_hotkey_label
            .to_str()
            .unwrap_or("");
        if !polish.is_empty() {
            let label = if voice::polish_armed(&engine.voice) != 0 {
                format!(" · {polish} 取消润色")
            } else {
                format!(" · {polish} 润色")
            };
            hint.push_str(&label);
        }
    }
    hint.push_str(" · Esc 取消");
    hint
}

/// Drains voice and OpenCoder workers, translating transitions into host actions.
pub fn poll_voice(engine: &mut IorEngine) -> u32 {
    let mut actions = poll_opencoder(engine);

    let before = voice::phase(&engine.voice);
    let polled = voice::poll(&mut engine.voice);
    let after = voice::phase(&engine.voice);
    if before != after {
        eprintln!("ior: voice: poll (state {before} -> {after})");
    }
    if before == STATE_RECORDING && after != STATE_RECORDING {
        actions |= stop_voice_host_capture(engine);
    }
    if polled != 1 {
        let answer = voice::answer_text(&engine.voice).to_string();
        let transcript = voice::transcript_text(&engine.voice).to_string();
        let state_changed = before != after;
        let transcript_changed = transcript != engine.host.last_voice_transcript;
        let answer_changed = answer != engine.host.last_voice_answer;
        if after == STATE_IDLE {
            engine.host.last_voice_answer.clear();
            engine.host.last_voice_transcript.clear();
            engine.host.last_voice_paint_at = None;
            if state_changed || answer_changed || transcript_changed {
                actions |= ACT_UPDATE_UI | refresh_panel(engine);
            }
            return actions;
        }
        // State changes, new transcripts, and the first/cleared answer paint
        // immediately; steady-state token deltas coalesce to 100ms (leaving
        // `last_voice_answer` untouched when throttled so trailing tokens
        // always paint on the next tick once the window elapses).
        let immediate = state_changed
            || transcript_changed
            || (engine.host.last_voice_answer.is_empty() != answer.is_empty());
        let should_paint = immediate
            || (answer_changed
                && engine
                    .host
                    .last_voice_paint_at
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(VOICE_STREAM_PAINT_MS)));
        if should_paint {
            engine.host.last_voice_answer = answer;
            engine.host.last_voice_transcript = transcript;
            actions |= ACT_UPDATE_UI | refresh_panel(engine);
        }
        return actions;
    }

    engine.host.last_voice_answer.clear();
    engine.host.last_voice_transcript.clear();
    engine.host.last_voice_paint_at = None;
    actions |= stop_voice_host_capture(engine);
    let text = voice::take_text(&mut engine.voice).to_string();
    if text.is_empty() {
        return actions | ACT_UPDATE_UI | refresh_panel(engine);
    }
    if !engine.session.raw.is_empty() {
        engine_state::reset(engine);
    }
    actions |= host_state::stage_commit(&mut engine.host, &text);
    actions | ACT_UPDATE_UI | refresh_panel(engine)
}

fn poll_opencoder(engine: &mut IorEngine) -> u32 {
    let before_phase = opencoder::phase(&engine.opencoder);
    let was_open = opencoder::is_session_open(&engine.opencoder);
    let changed = opencoder::poll(&mut engine.opencoder);
    let after_phase = opencoder::phase(&engine.opencoder);
    let is_open = opencoder::is_session_open(&engine.opencoder);
    if before_phase != after_phase {
        eprintln!("ior: opencoder: poll (state {before_phase} -> {after_phase})");
    }
    let mut actions = 0u32;
    if was_open && !is_open {
        actions |= stop_opencoder_host_capture(engine);
    }
    if !changed && before_phase == after_phase {
        return actions;
    }
    let immediate = before_phase != after_phase
        || after_phase != opencoder::STATE_RUNNING
        || engine
            .host
            .last_opencoder_paint_at
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(VOICE_STREAM_PAINT_MS));
    if immediate {
        actions |= ACT_UPDATE_UI | refresh_panel(engine);
    }
    actions
}

/// Candidate click at `page_local_index`: either deletes the learned entry
/// (when in delete mode) or commits the candidate (with learning + userdb save).
pub fn select_candidate(engine: &mut IorEngine, page_local_index: u32) -> u32 {
    if engine.host.delete_mode {
        engine.host.delete_mode = false;
        let word = engine
            .candidates_buf
            .get(page_local_index as usize)
            .and_then(|c| c.to_str().ok())
            .unwrap_or("")
            .to_string();
        let result = engine_state::delete_page_local(engine, page_local_index);
        let mut actions = ACT_DELETE_CHANGED | ACT_UPDATE_UI | ACT_HINT_TIMER;
        engine.host.hint_duration_ms = MODE_HINT_MS;
        if result == 0 {
            engine.host.transient_hint = format!("Deleted learned word {word}");
            actions |= ACT_SAVE_USERDB;
        } else {
            engine.host.transient_hint = format!("{word} is not a learned word (result {result})");
        }
        return actions | refresh_panel(engine);
    }
    if engine.host.pin_mode {
        engine.host.pin_mode = false;
        return pin_candidate(engine, page_local_index) | ACT_PIN_CHANGED;
    }

    let mut actions = ACT_UPDATE_UI;
    if engine_state::select_page_local(engine, page_local_index) {
        engine_state::take_commit(engine);
        let text = engine.commit_buf.to_str().unwrap_or("").to_string();
        let commit_bit = host_state::stage_commit(&mut engine.host, &text);
        if commit_bit != 0 {
            actions |= commit_bit | ACT_SAVE_USERDB;
        }
    }
    engine.host.transient_hint.clear();
    actions | refresh_panel(engine)
}

/// Toggles full-width mode from the menu/status area and sets the 1s hint.
pub fn toggle_full_width(engine: &mut IorEngine) -> u32 {
    let target = !engine.session.full_width;
    let next = width::set_full_width(&mut engine.session, target);
    engine.host.transient_hint = if next { "Full-width" } else { "Half-width" }.to_string();
    engine.host.hint_duration_ms = MODE_HINT_MS;
    ACT_WIDTH_CHANGED | ACT_UPDATE_UI | ACT_HINT_TIMER | refresh_panel(engine)
}

/// Toggles one-shot delete-learned-word mode from the menu/status area.
pub fn toggle_delete_mode(engine: &mut IorEngine) -> u32 {
    let mut actions = ACT_DELETE_CHANGED | ACT_UPDATE_UI | ACT_HINT_TIMER;
    if engine.host.pin_mode {
        engine.host.pin_mode = false;
        actions |= ACT_PIN_CHANGED;
    }
    engine.host.delete_mode = !engine.host.delete_mode;
    engine.host.transient_hint = if engine.host.delete_mode {
        "Click a candidate to delete it (Esc exits)".to_string()
    } else {
        "Delete mode off".to_string()
    };
    engine.host.hint_duration_ms = MODE_HINT_MS;
    actions | refresh_panel(engine)
}

/// Toggles one-shot "Pin candidate to personal lexicon" mode from the menu.
pub fn toggle_pin_mode(engine: &mut IorEngine) -> u32 {
    let mut actions = ACT_PIN_CHANGED | ACT_UPDATE_UI | ACT_HINT_TIMER;
    if engine.host.delete_mode {
        engine.host.delete_mode = false;
        actions |= ACT_DELETE_CHANGED;
    }
    engine.host.pin_mode = !engine.host.pin_mode;
    engine.host.transient_hint = if engine.host.pin_mode {
        "Click a candidate to pin to personal lexicon (Esc exits)".to_string()
    } else {
        "Pin mode off".to_string()
    };
    engine.host.hint_duration_ms = MODE_HINT_MS;
    actions | refresh_panel(engine)
}

/// Promotes the candidate at `page_local_index` into the non-decaying personal
/// lexicon (pinned, active for both pinyin and voice ASR/LLM) and persists
/// `lexicon.tsv` atomically (`0600`).
pub fn pin_candidate(engine: &mut IorEngine, page_local_index: u32) -> u32 {
    let word = engine
        .candidates_buf
        .get(page_local_index as usize)
        .and_then(|c| c.to_str().ok())
        .unwrap_or("")
        .trim()
        .to_string();
    engine.host.hint_duration_ms = MODE_HINT_MS;
    if word.is_empty() {
        engine.host.transient_hint = "No candidate to pin".to_string();
        return ACT_UPDATE_UI | ACT_HINT_TIMER | refresh_panel(engine);
    }

    let mut pinyins = resolve_candidate_pinyins(engine, &word);
    if pinyins.is_empty() {
        engine.host.transient_hint = format!("Cannot annotate '{word}' for personal lexicon");
        return ACT_UPDATE_UI | ACT_HINT_TIMER | refresh_panel(engine);
    }

    let entry = if let Some(mut existing) = lexicon::get(&engine.session.lexicon, &word).cloned() {
        for py in pinyins.drain(..) {
            if !existing.pinyins.contains(&py) {
                existing.pinyins.push(py);
            }
        }
        existing.pinned = true;
        existing.enabled = true;
        existing.scope = default_scope();
        existing
    } else {
        LexiconEntry {
            term: word.clone(),
            pinyins,
            aliases: Vec::new(),
            tags: vec!["pinned".to_string()],
            description: String::new(),
            priority: DEFAULT_PRIORITY,
            pinned: true,
            always_llm: false,
            scope: default_scope(),
            enabled: true,
        }
    };

    match lexicon::upsert(&mut engine.session.lexicon, entry)
        .map_err(crate::lexicon_store::LexiconSaveError::Invalid)
        .and_then(|_| crate::lexicon_store::persist_engine_lexicon(engine))
    {
        Ok(()) => {
            engine.host.transient_hint = format!("Pinned {word} to personal lexicon");
        }
        Err(_) => {
            engine.host.transient_hint = format!("Failed to pin {word}");
        }
    }
    ACT_UPDATE_UI | ACT_HINT_TIMER | refresh_panel(engine)
}

fn resolve_candidate_pinyins(engine: &mut IorEngine, word: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let typed_key = session::normalized_key(&engine.session.raw).unwrap_or_default();
    if !typed_key.is_empty() {
        let word_chars = word.chars().count();
        let key_syls = typed_key.split('\'').count();
        if word_chars == key_syls {
            if let Ok(canon) = lexicon::normalize_pinyin_key(&typed_key) {
                keys.push(canon);
            }
        }
    }
    if keys.is_empty() {
        let ann = engine.lexicon_annotator.get_or_insert_with(|| {
            std::sync::Arc::new(annotator::build_annotator(&engine.session.dict))
        });
        let auto = annotator::annotate_term(ann, word, 1);
        if let Some(primary) = auto.primary {
            keys.push(primary);
        }
    }
    if keys.is_empty() && !typed_key.is_empty() {
        if let Ok(canon) = lexicon::normalize_pinyin_key(&typed_key) {
            keys.push(canon);
        }
    }
    keys
}

/// Focus loss / client switch reset: cancels dictation and clears composition
/// while deliberately keeping `voice_hotkey_down` / `opencoder_hotkey_down` AND
/// keeping an active `Ctrl+K` OpenCoder voice-control session alive across
/// window switches (e.g. when OpenCoder opens a Linux desktop app).
pub fn reset(engine: &mut IorEngine) -> u32 {
    let mut actions = ACT_UPDATE_UI;
    if engine.host.delete_mode {
        engine.host.delete_mode = false;
        actions |= ACT_DELETE_CHANGED;
    }
    if engine.host.pin_mode {
        engine.host.pin_mode = false;
        actions |= ACT_PIN_CHANGED;
    }
    engine.host.voice_polish_down = false;
    engine.host.voice_hotkey_released_at = None;
    engine.host.voice_polish_released_at = None;
    engine.host.opencoder_hotkey_released_at = None;
    engine.host.suppress_repeat_syms.clear();
    engine.host.last_voice_answer.clear();
    engine.host.last_voice_transcript.clear();
    engine.host.last_voice_paint_at = None;
    engine.host.transient_hint.clear();
    actions |= stop_voice_host_capture(engine);
    voice::cancel(&mut engine.voice);
    voice::clear_last_committed(&mut engine.voice);
    engine_state::reset(engine);
    actions | refresh_panel(engine)
}

/// One-shot mode-hint timer expiry: clears transient hint unless a voice or
/// OpenCoder session currently owns the auxiliary line.
pub fn clear_hint(engine: &mut IorEngine) -> u32 {
    if voice::phase(&engine.voice) != STATE_IDLE
        || opencoder::phase(&engine.opencoder) != opencoder::STATE_IDLE
    {
        return 0;
    }
    if engine.host.transient_hint.is_empty() {
        return 0;
    }
    engine.host.transient_hint.clear();
    ACT_UPDATE_UI | refresh_panel(engine)
}

/// One-shot 8s voice-error timer expiry: dismisses a voice error or a fatal
/// closed-session OpenCoder error only if no new session replaced it.
pub fn dismiss_voice_error(engine: &mut IorEngine) -> u32 {
    let mut changed = false;
    if voice::phase(&engine.voice) == STATE_ERROR {
        voice::cancel(&mut engine.voice);
        changed = true;
    }
    if opencoder::phase(&engine.opencoder) == opencoder::STATE_ERROR
        && !opencoder::is_session_open(&engine.opencoder)
    {
        opencoder::cancel_turn(&mut engine.opencoder);
        changed = true;
    }
    if !changed {
        return 0;
    }
    ACT_UPDATE_UI | refresh_panel(engine)
}
