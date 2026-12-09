//! Unit tests for the shared cross-platform host controller (`host_state`,
//! `host_keys`, `host_panel`), proving exact parity between Linux and macOS.

use std::io::{Read, Write};
use std::net::TcpListener;

use ::voice::hotkey::{KEY_GRAVE, MOD_CTRL, MOD_SHIFT, MOD_SUPER};
use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use ior_config::{AsrEngineMode, Config};

use crate::engine_state::{self, IorEngine};
use crate::host_keys::handle_key_event;
use crate::host_panel::{
    clear_hint, dismiss_voice_error, poll_voice, reset, select_candidate, toggle_delete_mode,
    toggle_full_width,
};
use crate::host_state::{
    self, ACT_CAPTURE_START, ACT_CAPTURE_STOP, ACT_COMMIT, ACT_CONSUMED, ACT_DELETE_CHANGED,
    ACT_ERROR_TIMER, ACT_FILTER_ONLY, ACT_HINT_TIMER, ACT_SAVE_USERDB, ACT_UPDATE_UI,
    ACT_WIDTH_CHANGED,
};
use crate::keysym::{XK_ESCAPE, XK_SHIFT_L};
use crate::voice::{
    self, settings::settings_from_config, STATE_ERROR, STATE_IDLE, STATE_RECORDING,
};

fn engine_with_voice(capture_cmd: &str, asr_endpoint: &str, llm_enabled: bool) -> IorEngine {
    let mut cfg = Config::default();
    cfg.voice.capture_command = capture_cmd.to_string();
    cfg.voice.live = false;
    cfg.asr.endpoint = asr_endpoint.to_string();
    cfg.asr.model = "stub".to_string();
    cfg.asr.timeout_ms = 1_500;
    cfg.voice.asr.engine = AsrEngineMode::Remote;
    cfg.llm.enabled = llm_enabled;
    engine_state::new_engine_with_voice(
        EngineConfig::default(),
        Dictionary::builtin(),
        None,
        settings_from_config(&cfg),
    )
}

fn panel_preedit(e: &IorEngine) -> &str {
    e.host.panel_preedit_buf.to_str().unwrap_or("")
}

fn panel_aux(e: &IorEngine) -> &str {
    e.host.panel_aux_buf.to_str().unwrap_or("")
}

#[test]
fn single_tap_shift_toggles_ascii_and_commits_pending_raw() {
    let mut e = engine_with_voice("cat /dev/null", "http://127.0.0.1:1/x", false);
    for ch in *b"ni" {
        assert_ne!(
            handle_key_event(&mut e, u32::from(ch), 0, false, false) & ACT_CONSUMED,
            0
        );
    }
    assert_eq!(panel_preedit(&e), "ni");
    assert_ne!(
        handle_key_event(&mut e, XK_SHIFT_L, 0, false, false) & ACT_CONSUMED,
        0
    );
    let acts = handle_key_event(&mut e, XK_SHIFT_L, 0, true, false);
    assert_ne!(
        acts & (ACT_CONSUMED | ACT_COMMIT | ACT_SAVE_USERDB | ACT_HINT_TIMER),
        0
    );
    assert_eq!(host_state::take_commit(&mut e.host), "ni");
    assert_eq!(panel_aux(&e), "English");
    assert!(engine_state::ascii_mode(&e));

    // Hint timer clears transient hint back to invisible panel.
    assert_ne!(clear_hint(&mut e) & ACT_UPDATE_UI, 0);
    assert!(!e.host.panel_visible);
}

#[test]
fn shift_used_as_modifier_does_not_toggle_mode() {
    let mut e = engine_with_voice("cat /dev/null", "http://127.0.0.1:1/x", false);
    handle_key_event(&mut e, XK_SHIFT_L, 0, false, false);
    handle_key_event(&mut e, b'A' as u32, MOD_SHIFT, false, false);
    let acts = handle_key_event(&mut e, XK_SHIFT_L, 0, true, false);
    assert_ne!(acts & ACT_FILTER_ONLY, 0);
    assert_eq!(acts & ACT_CONSUMED, 0);
    assert!(!engine_state::ascii_mode(&e));
}

#[test]
fn app_shortcuts_with_ctrl_or_cmd_are_forwarded_untouched() {
    let mut e = engine_with_voice("cat /dev/null", "http://127.0.0.1:1/x", false);
    assert_eq!(
        handle_key_event(&mut e, b'c' as u32, MOD_SUPER, false, false),
        0
    );
    assert_eq!(
        handle_key_event(&mut e, b'c' as u32, MOD_CTRL, false, false),
        0
    );
    assert_eq!(panel_preedit(&e), "");
}

#[test]
fn delete_mode_click_removes_learned_word_and_preserves_composition() {
    let mut e = engine_with_voice("cat /dev/null", "http://127.0.0.1:1/x", false);
    for ch in *b"ni" {
        handle_key_event(&mut e, u32::from(ch), 0, false, false);
    }
    let pick = select_candidate(&mut e, 0);
    assert_ne!(pick & (ACT_COMMIT | ACT_SAVE_USERDB), 0);
    let picked = host_state::take_commit(&mut e.host).to_string();
    assert!(!picked.is_empty());

    for ch in *b"ni" {
        handle_key_event(&mut e, u32::from(ch), 0, false, false);
    }
    let dm = toggle_delete_mode(&mut e);
    assert_ne!(dm & ACT_DELETE_CHANGED, 0);
    assert!(panel_aux(&e).contains("Click a candidate"));

    let del = select_candidate(&mut e, 0);
    assert_ne!(
        del & (ACT_SAVE_USERDB | ACT_DELETE_CHANGED | ACT_HINT_TIMER),
        0
    );
    assert!(panel_aux(&e).contains(&format!("Deleted learned word {picked}")));
    assert_eq!(panel_preedit(&e), "ni", "composition survives deletion");
}

#[test]
fn full_width_toggle_updates_flag_and_commits_wide_digits() {
    let mut e = engine_with_voice("cat /dev/null", "http://127.0.0.1:1/x", false);
    let acts = toggle_full_width(&mut e);
    assert_ne!(acts & (ACT_WIDTH_CHANGED | ACT_HINT_TIMER), 0);
    assert_eq!(panel_aux(&e), "Full-width");
    let digit = handle_key_event(&mut e, b'5' as u32, 0, false, false);
    assert_ne!(digit & (ACT_CONSUMED | ACT_COMMIT), 0);
    assert_eq!(host_state::take_commit(&mut e.host), "５");
}

#[test]
fn voice_hotkey_repeats_and_focus_loss_guard_match_e2e_invariants() {
    let mut e = engine_with_voice("sleep 10", "http://127.0.0.1:1/x", true);
    let start = handle_key_event(&mut e, KEY_GRAVE, MOD_CTRL, false, false);
    assert_ne!(start & ACT_CONSUMED, 0);
    assert_eq!(voice::phase(&e.voice), STATE_RECORDING);
    assert!(panel_aux(&e).contains("再按 ctrl+` 上屏"));
    assert!(panel_aux(&e).contains("ctrl+1 润色"));

    // Repeat while held (even if Ctrl rolled off) must stay in Recording.
    let rep = handle_key_event(&mut e, KEY_GRAVE, 0, false, true);
    assert_ne!(rep & ACT_CONSUMED, 0);
    assert_eq!(voice::phase(&e.voice), STATE_RECORDING);

    // Focus loss cancels voice, but keeps voice_hotkey_down so stray repeats
    // in the newly focused window cannot start a second recording.
    let rst = reset(&mut e);
    assert_ne!(rst & ACT_UPDATE_UI, 0);
    assert_eq!(voice::phase(&e.voice), STATE_IDLE);
    assert!(e.host.voice_hotkey_down);
    let stray = handle_key_event(&mut e, KEY_GRAVE, MOD_CTRL, false, false);
    assert_ne!(stray & ACT_CONSUMED, 0);
    assert_eq!(voice::phase(&e.voice), STATE_IDLE);
    // Releasing the key clears the guard.
    assert_ne!(
        handle_key_event(&mut e, KEY_GRAVE, 0, true, false) & ACT_CONSUMED,
        0
    );
    assert!(!e.host.voice_hotkey_down);
}

#[test]
fn host_capture_pcm_pipeline_commits_transcript_end_to_end() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let srv = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut buf = vec![0u8; 65_536];
        let _ = sock.read(&mut buf);
        let body = "測試原生麥克風";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(resp.as_bytes());
    });

    let mut e = engine_with_voice(
        "auto",
        &format!("http://127.0.0.1:{port}/v1/audio/transcriptions"),
        false,
    );
    voice::set_host_capture(&mut e.voice, true);
    assert!(voice::uses_host_capture(&e.voice));

    let start = handle_key_event(&mut e, KEY_GRAVE, MOD_CTRL, false, false);
    assert_ne!(start & ACT_CAPTURE_START, 0);
    handle_key_event(&mut e, KEY_GRAVE, MOD_CTRL, true, false);
    assert!(voice::push_pcm(&e.voice, &[0u8; 3200]));

    // Second tap finishes recording and tells host to stop AVAudioEngine.
    std::thread::sleep(std::time::Duration::from_millis(60));
    let fin = handle_key_event(&mut e, KEY_GRAVE, MOD_CTRL, false, false);
    assert_ne!(fin & ACT_CAPTURE_STOP, 0);
    assert_eq!(panel_aux(&e), "整理中…");

    let mut committed = String::new();
    for _ in 0..200 {
        let p = poll_voice(&mut e);
        if p & ACT_COMMIT != 0 {
            committed = host_state::take_commit(&mut e.host).to_string();
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    srv.join().expect("server");
    assert_eq!(
        committed, "测试原生麦克风",
        "t2s simplified native PCM result"
    );
}

#[test]
fn host_capture_error_arms_error_timer_and_dismisses_cleanly() {
    let mut e = engine_with_voice("auto", "http://127.0.0.1:1/x", false);
    voice::set_host_capture(&mut e.voice, true);
    handle_key_event(&mut e, KEY_GRAVE, MOD_CTRL, false, false);
    voice::host_capture_eof(&e.voice, Some("microphone permission denied"));

    let mut armed = false;
    for _ in 0..200 {
        let p = poll_voice(&mut e);
        if p & ACT_ERROR_TIMER != 0 {
            armed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        armed,
        "entering STATE_ERROR must arm the 8s error dismiss timer"
    );
    assert_eq!(voice::phase(&e.voice), STATE_ERROR);
    assert!(panel_preedit(&e).contains("microphone permission denied"));

    // Escape or 8s timer dismisses error back to idle.
    assert_ne!(dismiss_voice_error(&mut e) & ACT_UPDATE_UI, 0);
    assert_eq!(voice::phase(&e.voice), STATE_IDLE);
    assert!(!e.host.panel_visible);

    // Ensure Escape also cancels recording cleanly.
    handle_key_event(&mut e, KEY_GRAVE, 0, true, false);
    std::thread::sleep(std::time::Duration::from_millis(60));
    handle_key_event(&mut e, KEY_GRAVE, MOD_CTRL, false, false);
    assert_eq!(voice::phase(&e.voice), STATE_RECORDING);
    let esc = handle_key_event(&mut e, XK_ESCAPE, 0, false, false);
    assert_ne!(esc & (ACT_CONSUMED | ACT_CAPTURE_STOP), 0);
    assert_eq!(voice::phase(&e.voice), STATE_IDLE);
}

#[test]
fn poll_voice_coalesces_mid_stream_deltas_and_flushes_after_window() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let asr_port = listener.local_addr().unwrap().port();
    let llm_listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let llm_port = llm_listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((mut sock, _)) = listener.accept() {
            let mut buf = vec![0u8; 65_536];
            let _ = sock.read(&mut buf);
            let body = "今天天气很好";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes());
        }
    });
    std::thread::spawn(move || {
        if let Ok((mut sock, _)) = llm_listener.accept() {
            let mut buf = vec![0u8; 65_536];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n",
            );
            for (delta, delay_ms) in [("今", 0u64), ("天", 20), ("天气", 20), ("很好。", 130)]
            {
                if delay_ms > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                }
                let chunk = format!(
                    "data: {{\"choices\":[{{\"delta\":{{\"content\":\"{delta}\"}}}}]}}\n\n"
                );
                let frame = format!("{:x}\r\n{chunk}\r\n", chunk.len());
                let _ = sock.write_all(frame.as_bytes());
            }
            let done = "data: [DONE]\n\n";
            let _ = sock.write_all(format!("{:x}\r\n{done}\r\n0\r\n\r\n", done.len()).as_bytes());
        }
    });

    let mut cfg = Config::default();
    cfg.voice.capture_command = "auto".to_string();
    cfg.voice.live = false;
    cfg.asr.endpoint = format!("http://127.0.0.1:{asr_port}/v1/audio/transcriptions");
    cfg.asr.model = "stub".to_string();
    cfg.asr.timeout_ms = 2_000;
    cfg.voice.asr.engine = AsrEngineMode::Remote;
    cfg.llm.enabled = true;
    cfg.llm.endpoint = format!("http://127.0.0.1:{llm_port}/v1/chat/completions");
    cfg.llm.timeout_ms = 2_000;
    let mut e = engine_state::new_engine_with_voice(
        EngineConfig::default(),
        Dictionary::builtin(),
        None,
        settings_from_config(&cfg),
    );
    voice::set_host_capture(&mut e.voice, true);
    handle_key_event(&mut e, KEY_GRAVE, MOD_CTRL, false, false);
    handle_key_event(&mut e, KEY_GRAVE, MOD_CTRL, true, false);
    voice::polish(&mut e.voice);
    assert!(voice::push_pcm(&e.voice, &[0u8; 3200]));
    std::thread::sleep(std::time::Duration::from_millis(60));
    handle_key_event(&mut e, KEY_GRAVE, MOD_CTRL, false, false);

    let mut paints = Vec::new();
    let mut committed = String::new();
    for _ in 0..200 {
        let act = poll_voice(&mut e);
        if act & ACT_COMMIT != 0 {
            committed = host_state::take_commit(&mut e.host).to_string();
            break;
        }
        if act & ACT_UPDATE_UI != 0 {
            let text = panel_preedit(&e).to_string();
            if text != "整理中…" && !text.is_empty() {
                paints.push(text);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(committed, "今天天气很好。");
    assert_eq!(
        paints.first().map(String::as_str),
        Some("今"),
        "first streamed token paints immediately: {paints:?}"
    );
    assert!(
        paints.len() <= 3,
        "burst tokens within 100ms coalesce instead of painting every delta: {paints:?}"
    );
}
