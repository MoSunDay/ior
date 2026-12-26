//! Unit tests for the shared cross-platform host controller (`host_state`,
//! `host_keys`, `host_panel`), proving exact parity between Linux and macOS.

use std::io::{Read, Write};
use std::net::TcpListener;

use ::voice::hotkey::{KEY_GRAVE, MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};
use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use engine_core::lexicon;
use ior_config::{AsrEngineMode, Config};

use crate::engine_state::{self, IorEngine};
use crate::host_keys::handle_key_event;
use crate::host_panel::{
    clear_hint, dismiss_voice_error, poll_voice, reset, select_candidate, toggle_delete_mode,
    toggle_full_width, toggle_pin_mode,
};
use crate::host_state::{
    self, ACT_CAPTURE_START, ACT_CAPTURE_STOP, ACT_COMMIT, ACT_CONSUMED, ACT_DELETE_CHANGED,
    ACT_ERROR_TIMER, ACT_FILTER_ONLY, ACT_HINT_TIMER, ACT_PIN_CHANGED, ACT_QUICK_ADD,
    ACT_SAVE_USERDB, ACT_UPDATE_UI, ACT_WIDTH_CHANGED,
};
use crate::keysym::{XK_BACKSPACE, XK_ESCAPE, XK_RETURN, XK_SHIFT_L};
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

#[test]
fn quick_add_hotkey_respects_conflict_rules_and_preserves_shift_and_voice_invariants() {
    let voice_hk = (KEY_GRAVE, MOD_CTRL);
    let polish_hk = (KEY_GRAVE, MOD_CTRL | MOD_SHIFT);

    // Valid default resolves; "none"/empty disables; plain/conflicting rejected.
    assert_eq!(
        host_state::resolve_quick_add_hotkey("ctrl+alt+w", voice_hk, polish_hk),
        (b'w' as u32, MOD_CTRL | MOD_ALT)
    );
    assert_eq!(
        host_state::resolve_quick_add_hotkey("none", voice_hk, polish_hk),
        (0, 0)
    );
    assert_eq!(
        host_state::resolve_quick_add_hotkey("shift+w", voice_hk, polish_hk),
        (0, 0),
        "shift-only must be rejected to protect typing"
    );
    assert_eq!(
        host_state::resolve_quick_add_hotkey("ctrl+grave", voice_hk, polish_hk),
        (0, 0),
        "conflict with voice hotkey must be rejected"
    );
    assert_eq!(
        host_state::resolve_quick_add_hotkey("ctrl+shift+grave", voice_hk, polish_hk),
        (0, 0),
        "conflict with polish hotkey must be rejected"
    );

    // Shift-bearing quick-add hotkey triggers ACT_QUICK_ADD and does NOT flip ASCII mode.
    let mut e = engine_with_voice("cat /dev/null", "http://127.0.0.1:1/x", false);
    e.host.quick_add_hotkey = (b'w' as u32, MOD_CTRL | MOD_SHIFT);
    handle_key_event(&mut e, XK_SHIFT_L, 0, false, false);
    let press = handle_key_event(&mut e, b'W' as u32, MOD_CTRL | MOD_SHIFT, false, false);
    assert_eq!(press, ACT_CONSUMED | ACT_QUICK_ADD);
    let repeat = handle_key_event(&mut e, b'W' as u32, MOD_CTRL | MOD_SHIFT, false, true);
    assert_eq!(repeat, ACT_CONSUMED);
    let rel_shift = handle_key_event(&mut e, XK_SHIFT_L, 0, true, false);
    assert_ne!(rel_shift & ACT_FILTER_ONLY, 0);
    assert!(!engine_state::ascii_mode(&e));

    // Paging while composing still works untouched.
    for ch in *b"ni" {
        handle_key_event(&mut e, u32::from(ch), 0, false, false);
    }
    let page = handle_key_event(&mut e, b'=' as u32, 0, false, false);
    assert_ne!(page & ACT_CONSUMED, 0);
}

#[test]
fn pin_mode_promotes_candidate_to_non_decaying_personal_lexicon_and_voice() {
    let dir = std::env::temp_dir().join(format!("ior-host-pin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");

    let mut e = engine_state::new_engine_with_dirs(Some(dir.clone()), Some(dir.clone()), None);
    for ch in *b"nihao" {
        handle_key_event(&mut e, u32::from(ch), 0, false, false);
    }
    assert!(!e.candidates_buf.is_empty());

    // Pin mode and delete mode are mutually exclusive; Esc exits pin mode cleanly.
    let pm = toggle_pin_mode(&mut e);
    assert_ne!(pm & ACT_PIN_CHANGED, 0);
    assert!(e.host.pin_mode);
    let dm = toggle_delete_mode(&mut e);
    assert_ne!(dm & (ACT_DELETE_CHANGED | ACT_PIN_CHANGED), 0);
    assert!(!e.host.pin_mode);
    assert!(e.host.delete_mode);

    let pm2 = toggle_pin_mode(&mut e);
    assert_ne!(pm2 & (ACT_PIN_CHANGED | ACT_DELETE_CHANGED), 0);
    assert!(e.host.pin_mode);
    let esc = handle_key_event(&mut e, XK_ESCAPE, 0, false, false);
    assert_ne!(esc & (ACT_CONSUMED | ACT_PIN_CHANGED), 0);
    assert!(!e.host.pin_mode);

    // Pin candidate 0 -> persisted to lexicon.tsv and active across pinyin + voice.
    toggle_pin_mode(&mut e);
    let pinned_word = e.candidates_buf[0].to_str().unwrap().to_string();
    let res = select_candidate(&mut e, 0);
    assert_ne!(res & (ACT_PIN_CHANGED | ACT_UPDATE_UI | ACT_HINT_TIMER), 0);
    assert!(!e.host.pin_mode);

    let entry = lexicon::get(&e.session.lexicon, &pinned_word).expect("pinned in lexicon");
    assert!(entry.pinned);
    assert!(entry.enabled);
    assert!(entry.scope.pinyin && entry.scope.voice_asr && entry.scope.voice_llm);
    assert!(
        dir.join("lexicon.tsv").is_file(),
        "pin_candidate must persist lexicon.tsv atomically"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn staged_span_with_empty_raw_commits_on_space_and_clears_on_escape() {
    let mut e = engine_with_voice("cat /dev/null", "http://127.0.0.1:1/x", false);
    e.session.staged.push(("ni".to_string(), "你".to_string()));
    assert!(e.session.raw.is_empty());

    // Space must pass the idle gate and commit the staged hanzi instead of forwarding.
    let acts = handle_key_event(&mut e, b' ' as u32, 0, false, false);
    assert_ne!(acts & (ACT_CONSUMED | ACT_COMMIT), 0);
    assert_eq!(host_state::take_commit(&mut e.host), "你");
    assert!(e.session.staged.is_empty());

    // Escape must also pass the idle gate and clear staged hanzi cleanly.
    e.session.staged.push(("ni".to_string(), "你".to_string()));
    let esc = handle_key_event(&mut e, XK_ESCAPE, 0, false, false);
    assert_ne!(esc & (ACT_CONSUMED | ACT_UPDATE_UI), 0);
    assert!(e.session.staged.is_empty());
}

#[test]
fn chinese_composition_and_commit_repeats_never_duplicate_or_leak() {
    let mut e = engine_with_voice("cat /dev/null", "http://127.0.0.1:1/x", false);

    // 1. Pinyin letter repeat must NOT turn a single tap into "niii".
    assert_ne!(
        handle_key_event(&mut e, b'n' as u32, 0, false, false) & ACT_CONSUMED,
        0
    );
    assert_ne!(
        handle_key_event(&mut e, b'i' as u32, 0, false, false) & ACT_CONSUMED,
        0
    );
    for _ in 0..3 {
        let rep = handle_key_event(&mut e, b'i' as u32, 0, false, true);
        assert_eq!(rep, ACT_CONSUMED);
    }
    assert_eq!(panel_preedit(&e), "ni");
    handle_key_event(&mut e, b'i' as u32, 0, true, false);

    // 2. Selecting a candidate with '1' commits ONCE; repeats must be consumed
    //    (never forwarding "111" into the app after composition clears).
    let sel = handle_key_event(&mut e, b'1' as u32, 0, false, false);
    assert_ne!(sel & (ACT_CONSUMED | ACT_COMMIT), 0);
    let committed = host_state::take_commit(&mut e.host).to_string();
    assert!(!committed.is_empty());
    for _ in 0..3 {
        let rep = handle_key_event(&mut e, b'1' as u32, 0, false, true);
        assert_eq!(rep, ACT_CONSUMED, "post-commit digit repeat must not leak");
        assert_eq!(host_state::take_commit(&mut e.host), "");
    }
    handle_key_event(&mut e, b'1' as u32, 0, true, false);

    // 3. Space commit repeat must NOT leak trailing spaces.
    for ch in *b"ni" {
        handle_key_event(&mut e, u32::from(ch), 0, false, false);
    }
    let sp = handle_key_event(&mut e, b' ' as u32, 0, false, false);
    assert_ne!(sp & (ACT_CONSUMED | ACT_COMMIT), 0);
    assert!(!host_state::take_commit(&mut e.host).is_empty());
    assert_eq!(
        handle_key_event(&mut e, b' ' as u32, 0, false, true),
        ACT_CONSUMED
    );
    handle_key_event(&mut e, b' ' as u32, 0, true, false);

    // 4. Chinese punctuation repeat must NOT emit duplicate punctuation.
    e.session.config.chinese_punct = true;
    let comma = handle_key_event(&mut e, b',' as u32, 0, false, false);
    assert_ne!(comma & (ACT_CONSUMED | ACT_COMMIT), 0);
    assert_eq!(host_state::take_commit(&mut e.host), "，");
    let comma_rep = handle_key_event(&mut e, b',' as u32, 0, false, true);
    assert_eq!(comma_rep, ACT_CONSUMED);
    assert_eq!(host_state::take_commit(&mut e.host), "");
    handle_key_event(&mut e, b',' as u32, 0, true, false);
    // Fresh tap after release works normally.
    let comma2 = handle_key_event(&mut e, b',' as u32, 0, false, false);
    assert_ne!(comma2 & ACT_COMMIT, 0);
    assert_eq!(host_state::take_commit(&mut e.host), "，");

    // 5. Enter commit repeat and Escape cancel repeat must NOT leak.
    for ch in *b"ni" {
        handle_key_event(&mut e, u32::from(ch), 0, false, false);
    }
    let ent = handle_key_event(&mut e, XK_RETURN, 0, false, false);
    assert_ne!(ent & (ACT_CONSUMED | ACT_COMMIT), 0);
    assert_eq!(host_state::take_commit(&mut e.host), "ni");
    assert_eq!(
        handle_key_event(&mut e, XK_RETURN, 0, false, true),
        ACT_CONSUMED
    );
    handle_key_event(&mut e, XK_RETURN, 0, true, false);

    for ch in *b"ni" {
        handle_key_event(&mut e, u32::from(ch), 0, false, false);
    }
    assert_ne!(
        handle_key_event(&mut e, XK_ESCAPE, 0, false, false) & ACT_CONSUMED,
        0
    );
    assert_eq!(panel_preedit(&e), "");
    assert_eq!(
        handle_key_event(&mut e, XK_ESCAPE, 0, false, true),
        ACT_CONSUMED
    );
    handle_key_event(&mut e, XK_ESCAPE, 0, true, false);

    // 6. Backspace repeat stays repeatable while composing.
    for ch in *b"nihao" {
        handle_key_event(&mut e, u32::from(ch), 0, false, false);
    }
    assert_ne!(
        handle_key_event(&mut e, XK_BACKSPACE, 0, false, false) & ACT_CONSUMED,
        0
    );
    assert_ne!(
        handle_key_event(&mut e, XK_BACKSPACE, 0, false, true) & ACT_CONSUMED,
        0
    );
    assert_eq!(panel_preedit(&e), "nih");
    handle_key_event(&mut e, XK_ESCAPE, 0, false, false);
    handle_key_event(&mut e, XK_ESCAPE, 0, true, false);

    // 7. Shift repeat while holding Shift+A must NOT reset shift_used.
    handle_key_event(&mut e, XK_SHIFT_L, 0, false, false);
    handle_key_event(&mut e, b'A' as u32, MOD_SHIFT, false, false);
    assert_eq!(
        handle_key_event(&mut e, XK_SHIFT_L, MOD_SHIFT, false, true),
        ACT_CONSUMED
    );
    let rel_shift = handle_key_event(&mut e, XK_SHIFT_L, 0, true, false);
    assert_ne!(rel_shift & ACT_FILTER_ONLY, 0);
    assert!(!engine_state::ascii_mode(&e));

    // 8. English mode keys remain repeatable (forwarded) when genuinely held.
    handle_key_event(&mut e, XK_SHIFT_L, 0, false, false);
    handle_key_event(&mut e, XK_SHIFT_L, 0, true, false);
    assert!(engine_state::ascii_mode(&e));
    assert_eq!(handle_key_event(&mut e, b'a' as u32, 0, false, false), 0);
    assert_eq!(handle_key_event(&mut e, b'a' as u32, 0, false, true), 0);
}

#[test]
fn ctrl_digit_and_ctrl_shift_digit_reorder_candidates_while_composing() {
    let tsv = "xian\t现\t900\nxian\t先\t800\nxian\t显\t700\nxian\t线\t600\n";
    let dict = Dictionary::from_tsv(tsv).expect("dict");
    let mut e = engine_state::new_engine_with(EngineConfig::default(), dict);

    // Idle Ctrl+2 must still forward to applications untouched.
    assert_eq!(
        handle_key_event(&mut e, b'2' as u32, MOD_CTRL, false, false),
        0
    );

    for ch in *b"xian" {
        handle_key_event(&mut e, u32::from(ch), 0, false, false);
    }
    let cands = |e: &IorEngine| -> Vec<String> {
        e.candidates_buf
            .iter()
            .map(|c| c.to_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(cands(&e), vec!["现", "先", "显", "线"]);

    // Ctrl+3 promotes #3 ("显") directly to #1 and persists userdb.
    let prom = handle_key_event(&mut e, b'3' as u32, MOD_CTRL, false, false);
    assert_ne!(
        prom & (ACT_CONSUMED | ACT_UPDATE_UI | ACT_HINT_TIMER | ACT_SAVE_USERDB),
        0
    );
    assert_eq!(cands(&e), vec!["显", "现", "先", "线"]);
    assert_eq!(panel_aux(&e), "置顶: 显");

    // Ctrl+Shift+3 (XKB shifted '#') swaps #3 ("先") up one slot to #2.
    let up = handle_key_event(&mut e, b'#' as u32, MOD_CTRL | MOD_SHIFT, false, false);
    assert_ne!(up & (ACT_CONSUMED | ACT_SAVE_USERDB), 0);
    assert_eq!(cands(&e), vec!["显", "先", "现", "线"]);
    assert_eq!(panel_aux(&e), "前移: 先");

    // Ctrl+Shift+1 (XKB shifted '!') demotes #1 ("显") down one slot to #2.
    let down = handle_key_event(&mut e, b'!' as u32, MOD_CTRL | MOD_SHIFT, false, false);
    assert_ne!(down & (ACT_CONSUMED | ACT_SAVE_USERDB), 0);
    assert_eq!(cands(&e), vec!["先", "显", "现", "线"]);
    assert_eq!(panel_aux(&e), "后移: 显");

    // Space commits the newly #1 candidate ("先").
    let sp = handle_key_event(&mut e, b' ' as u32, 0, false, false);
    assert_ne!(sp & ACT_COMMIT, 0);
    assert_eq!(host_state::take_commit(&mut e.host), "先");
}
