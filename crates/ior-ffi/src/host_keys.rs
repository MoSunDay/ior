//! Shared keyboard event routing for Linux fcitx5 and macOS IMK.
//!
//! Every key press/release on either OS enters [`handle_key_event`] with
//! canonical `(keysym, mods, is_release, is_repeat)`. The full interaction
//! order mirrors the verified Linux V1.8 baseline:
//! 1. Track Shift-as-modifier before any early return.
//! 2. Voice toggle hotkey (with physical-hold + 50ms X11 repeat guard).
//! 3. Voice polish toggle hotkey (recording state only).
//! 4. Escape cancels active voice session.
//! 5. Any key exits one-shot delete-learned-word mode (Esc consumed).
//! 6. Single-tap Shift toggles Chinese/English on release + commits preedit.
//! 7. Ignore other releases; forward non-Shift modifier combos (`Ctrl`/`Alt`/`Cmd`).
//! 8. Configurable paging keys while composing.
//! 9. Idle gate (letters, Chinese punct, full-width digits/space) -> core session.

use std::time::{Duration, Instant};

use ::voice::hotkey::{MOD_ALT, MOD_CTRL, MOD_MASK, MOD_SUPER};

use crate::engine_state::{self, IorEngine};
use crate::ffi::keysym_to_char;
use crate::host_panel;
use crate::host_state::{
    self, HostCaptureOwner, ACT_CAPTURE_START, ACT_CAPTURE_STOP, ACT_CONSUMED, ACT_DELETE_CHANGED,
    ACT_FILTER_ONLY, ACT_HINT_TIMER, ACT_PIN_CHANGED, ACT_QUICK_ADD, ACT_SAVE_USERDB,
    ACT_UPDATE_UI, MODE_HINT_MS,
};
use crate::keysym::{XK_BACKSPACE, XK_ESCAPE, XK_KP_ENTER, XK_RETURN, XK_SHIFT_L, XK_SHIFT_R};
use crate::opencoder;
use crate::voice::{self, STATE_FINALIZING, STATE_IDLE, STATE_RECORDING};

/// X11 auto-repeat window after a consumed voice-key release (50 ms).
const REPEAT_WINDOW: Duration = Duration::from_millis(50);

/// Modifier bits that mark an application shortcut (`Ctrl`, `Alt/Option`, `Super/Cmd`).
const APP_SHORTCUT_MODS: u32 = MOD_CTRL | MOD_ALT | MOD_SUPER;

/// Processes one platform-translated key event and returns an [`ACT_*`] bitmask.
pub fn handle_key_event(
    engine: &mut IorEngine,
    keysym: u32,
    mods: u32,
    is_release: bool,
    is_repeat: bool,
) -> u32 {
    // Record Shift-as-modifier before voice hotkeys so Shift-bearing
    // hotkeys (e.g. shift+space) never also flip ASCII mode on release.
    if !is_release && engine.host.shift_down && !is_shift(keysym) {
        engine.host.shift_used = true;
    }

    if let Some(actions) = handle_opencoder_hotkey(engine, keysym, mods, is_release, is_repeat) {
        return actions;
    }
    if let Some(actions) = handle_voice_hotkey(engine, keysym, mods, is_release, is_repeat) {
        return actions;
    }
    if let Some(actions) = handle_voice_polish_key(engine, keysym, mods, is_release, is_repeat) {
        return actions;
    }
    if let Some(actions) = handle_quick_add_hotkey(engine, keysym, mods, is_release, is_repeat) {
        return actions;
    }

    // Enter while speaking in OpenCoder mode flushes the active utterance immediately.
    if (keysym == XK_RETURN || keysym == XK_KP_ENTER)
        && !is_release
        && (mods & APP_SHORTCUT_MODS) == 0
        && opencoder::is_session_open(&engine.opencoder)
    {
        if is_repeat {
            if engine.host.suppress_repeat_syms.contains(&keysym) {
                return ACT_CONSUMED;
            }
        } else if opencoder::flush_utterance(&mut engine.opencoder) {
            remember_suppressed_repeat(&mut engine.host, keysym);
            let mut actions = ACT_CONSUMED | ACT_UPDATE_UI;
            actions |= host_panel::poll_voice(engine);
            actions |= host_panel::refresh_panel(engine);
            return actions;
        }
    }

    // Escape in OpenCoder mode cancels only the current utterance/command while
    // preserving the Ctrl+K session context (or dismisses a fatal startup error).
    if keysym == XK_ESCAPE
        && !is_release
        && opencoder::phase(&engine.opencoder) != opencoder::STATE_IDLE
    {
        if is_repeat {
            return ACT_CONSUMED;
        }
        remember_suppressed_repeat(&mut engine.host, keysym);
        let mut actions = ACT_CONSUMED | ACT_UPDATE_UI;
        opencoder::cancel_turn(&mut engine.opencoder);
        actions |= host_panel::poll_voice(engine);
        actions |= host_panel::refresh_panel(engine);
        return actions;
    }

    // Escape aborts an active voice session (recording, finalizing, or error).
    if keysym == XK_ESCAPE && !is_release && voice::phase(&engine.voice) != 0 {
        if is_repeat {
            return ACT_CONSUMED;
        }
        remember_suppressed_repeat(&mut engine.host, keysym);
        let mut actions = ACT_CONSUMED | ACT_UPDATE_UI;
        actions |= stop_voice_host_capture(engine);
        voice::cancel(&mut engine.voice);
        actions |= host_panel::poll_voice(engine);
        actions |= host_panel::refresh_panel(engine);
        return actions;
    }

    // One-shot delete or pin mode ends on the first key press: Esc is consumed,
    // all other keys fall through to normal processing.
    let mut prefix_actions = 0u32;
    if (engine.host.delete_mode || engine.host.pin_mode) && !is_release {
        if engine.host.delete_mode {
            engine.host.delete_mode = false;
            prefix_actions |= ACT_DELETE_CHANGED | ACT_UPDATE_UI;
        }
        if engine.host.pin_mode {
            engine.host.pin_mode = false;
            prefix_actions |= ACT_PIN_CHANGED | ACT_UPDATE_UI;
        }
        if keysym == XK_ESCAPE {
            remember_suppressed_repeat(&mut engine.host, keysym);
            engine.host.transient_hint.clear();
            let ui = host_panel::refresh_panel(engine);
            return prefix_actions | ACT_CONSUMED | ui;
        }
    }

    // Single-tap Shift toggles Chinese/English on release.
    if is_shift(keysym) {
        return prefix_actions | handle_shift_key(engine, is_release, is_repeat);
    }
    if is_release {
        clear_suppressed_repeat(&mut engine.host, keysym);
        return prefix_actions;
    }

    // Application shortcuts (Ctrl/Alt/Cmd + key) pass straight through.
    if (mods & APP_SHORTCUT_MODS) != 0 {
        return if prefix_actions != 0 {
            prefix_actions | host_panel::refresh_panel(engine)
        } else {
            0
        };
    }

    if is_repeat {
        let suppressed = engine.host.suppress_repeat_syms.contains(&keysym)
            || (!engine_state::ascii_mode(engine) && is_lowercase_ascii_letter(keysym));
        if suppressed {
            return if prefix_actions != 0 {
                prefix_actions | ACT_CONSUMED | host_panel::refresh_panel(engine)
            } else {
                ACT_CONSUMED
            };
        }
    } else {
        clear_suppressed_repeat(&mut engine.host, keysym);
    }

    // Configurable paging keys act only while composing.
    if !engine.session.raw.is_empty() {
        let dir = engine_state::page_key_direction(engine, keysym);
        if dir != 0 {
            if dir < 0 {
                engine_state::page_prev(engine);
            } else {
                engine_state::page_next(engine);
            }
            engine.host.transient_hint.clear();
            return prefix_actions
                | ACT_CONSUMED
                | ACT_UPDATE_UI
                | host_panel::refresh_panel(engine);
        }
    }

    // Idle gate: letters start composition; Chinese punct and full-width
    // digits/space also reach the engine when idle; everything else forwards.
    if !passes_idle_gate(engine, keysym) {
        return if prefix_actions != 0 {
            prefix_actions | host_panel::refresh_panel(engine)
        } else {
            0
        };
    }

    let result = match keysym_to_char(keysym) {
        Some(ch) => engine_state::process_key(engine, ch),
        None => 0,
    };
    if result == 0 {
        let mut actions = prefix_actions;
        if !engine.session.raw.is_empty() || !engine.session.staged.is_empty() {
            engine_state::reset(engine);
            actions |= ACT_UPDATE_UI | host_panel::refresh_panel(engine);
        } else if actions != 0 {
            actions |= host_panel::refresh_panel(engine);
        }
        return actions;
    }

    if keysym != XK_BACKSPACE {
        remember_suppressed_repeat(&mut engine.host, keysym);
    }
    engine.host.transient_hint.clear();
    let mut actions = prefix_actions | ACT_CONSUMED | ACT_UPDATE_UI;
    if result == 2 && engine_state::take_commit(engine) {
        let text = engine.commit_buf.to_str().unwrap_or("").to_string();
        let commit_bit = host_state::stage_commit(&mut engine.host, &text);
        if commit_bit != 0 {
            actions |= commit_bit | ACT_SAVE_USERDB;
        }
    }
    actions | host_panel::refresh_panel(engine)
}

fn handle_opencoder_hotkey(
    engine: &mut IorEngine,
    sym: u32,
    mods: u32,
    is_release: bool,
    is_repeat: bool,
) -> Option<u32> {
    if sym == 0 {
        return None;
    }
    let (oc_sym, oc_mods) = opencoder::hotkey(&engine.opencoder);
    if oc_sym == 0 || normalize_ascii_letter(sym) != oc_sym {
        return None;
    }
    if is_release {
        let was_down = engine.host.opencoder_hotkey_down;
        engine.host.opencoder_hotkey_down = false;
        if !was_down {
            return None;
        }
        engine.host.opencoder_hotkey_released_at = Some(Instant::now());
        return Some(ACT_CONSUMED);
    }
    if is_repeat
        || engine.host.opencoder_hotkey_down
        || take_repeat_window(&mut engine.host.opencoder_hotkey_released_at)
    {
        engine.host.opencoder_hotkey_down = true;
        return Some(ACT_CONSUMED);
    }
    if (mods & MOD_MASK) != oc_mods {
        return None;
    }
    engine.host.opencoder_hotkey_down = true;
    let before = opencoder::phase(&engine.opencoder);
    let mut actions = ACT_CONSUMED | ACT_UPDATE_UI;
    if opencoder::is_session_open(&engine.opencoder) {
        actions |= stop_opencoder_host_capture(engine);
        opencoder::stop(&mut engine.opencoder);
    } else {
        // Ensure single microphone owner: abort any active dictation first.
        if voice::phase(&engine.voice) != STATE_IDLE {
            actions |= stop_voice_host_capture(engine);
            voice::cancel(&mut engine.voice);
        }
        if !engine.session.raw.is_empty() || !engine.session.staged.is_empty() {
            engine_state::reset(engine);
        }
        crate::lexicon_store::sync_engine_lexicon(engine, true);
        let next = opencoder::start(&mut engine.opencoder, &engine.voice.settings);
        if next == opencoder::STATE_LISTENING
            && opencoder::uses_host_capture(
                &engine.opencoder,
                &engine.voice.settings.capture_command,
            )
        {
            engine.host.host_capture_owner = HostCaptureOwner::Opencoder;
            actions |= ACT_CAPTURE_START;
        }
    }
    let after = opencoder::phase(&engine.opencoder);
    eprintln!("ior: opencoder: hotkey press (state {before} -> {after})");
    actions |= host_panel::poll_voice(engine);
    actions |= host_panel::refresh_panel(engine);
    Some(actions)
}

fn handle_voice_hotkey(
    engine: &mut IorEngine,
    sym: u32,
    mods: u32,
    is_release: bool,
    is_repeat: bool,
) -> Option<u32> {
    if sym == 0 {
        return None;
    }
    let (hk_sym, hk_mods) = voice::hotkey(&engine.voice);
    if normalize_ascii_letter(sym) != hk_sym {
        return None;
    }
    if is_release {
        let was_down = engine.host.voice_hotkey_down;
        engine.host.voice_hotkey_down = false;
        if !was_down {
            return None;
        }
        engine.host.voice_hotkey_released_at = Some(Instant::now());
        return Some(ACT_CONSUMED);
    }
    if is_repeat
        || engine.host.voice_hotkey_down
        || take_repeat_window(&mut engine.host.voice_hotkey_released_at)
    {
        engine.host.voice_hotkey_down = true;
        return Some(ACT_CONSUMED);
    }
    if (mods & MOD_MASK) != hk_mods {
        return None;
    }
    engine.host.voice_hotkey_down = true;
    let before = voice::phase(&engine.voice);
    let mut actions = ACT_CONSUMED | ACT_UPDATE_UI;
    if before == STATE_RECORDING {
        actions |= stop_voice_host_capture(engine);
        voice::finish(&mut engine.voice);
    } else if before == STATE_FINALIZING {
        actions |= stop_voice_host_capture(engine);
        voice::cancel(&mut engine.voice);
    } else {
        if opencoder::phase(&engine.opencoder) != opencoder::STATE_IDLE {
            actions |= stop_opencoder_host_capture(engine);
            opencoder::stop(&mut engine.opencoder);
        }
        crate::lexicon_store::sync_engine_lexicon(engine, true);
        let next = voice::start(&mut engine.voice, None, 0);
        if next == STATE_RECORDING && voice::uses_host_capture(&engine.voice) {
            engine.host.host_capture_owner = HostCaptureOwner::Voice;
            actions |= ACT_CAPTURE_START;
        }
    }
    let after = voice::phase(&engine.voice);
    // Log before poll_voice to preserve causal order (press then poll).
    eprintln!("ior: voice: hotkey press (state {before} -> {after})");
    actions |= host_panel::poll_voice(engine);
    actions |= host_panel::refresh_panel(engine);
    Some(actions)
}

fn handle_voice_polish_key(
    engine: &mut IorEngine,
    sym: u32,
    mods: u32,
    is_release: bool,
    is_repeat: bool,
) -> Option<u32> {
    if sym == 0 {
        return None;
    }
    let (pk_sym, pk_mods) = voice::polish_hotkey(&engine.voice);
    if sym != pk_sym {
        return None;
    }
    if is_release {
        let was_down = engine.host.voice_polish_down;
        engine.host.voice_polish_down = false;
        if !was_down {
            return None;
        }
        engine.host.voice_polish_released_at = Some(Instant::now());
        return Some(ACT_CONSUMED);
    }
    if is_repeat
        || engine.host.voice_polish_down
        || take_repeat_window(&mut engine.host.voice_polish_released_at)
    {
        engine.host.voice_polish_down = true;
        return Some(ACT_CONSUMED);
    }
    if voice::phase(&engine.voice) != STATE_RECORDING || (mods & MOD_MASK) != pk_mods {
        return None;
    }
    engine.host.voice_polish_down = true;
    voice::polish(&mut engine.voice);
    let mut actions = ACT_CONSUMED | ACT_UPDATE_UI;
    actions |= host_panel::poll_voice(engine);
    actions |= host_panel::refresh_panel(engine);
    Some(actions)
}

fn handle_quick_add_hotkey(
    engine: &mut IorEngine,
    sym: u32,
    mods: u32,
    is_release: bool,
    is_repeat: bool,
) -> Option<u32> {
    let (qa_sym, qa_mods) = engine.host.quick_add_hotkey;
    if qa_sym == 0 || sym == 0 {
        return None;
    }
    let norm_sym = if (b'A' as u32..=b'Z' as u32).contains(&sym) {
        sym + 32
    } else {
        sym
    };
    if norm_sym != qa_sym || (mods & MOD_MASK) != qa_mods {
        return None;
    }
    if is_release || is_repeat {
        return Some(ACT_CONSUMED);
    }
    Some(ACT_CONSUMED | ACT_QUICK_ADD)
}

fn handle_shift_key(engine: &mut IorEngine, is_release: bool, is_repeat: bool) -> u32 {
    if !is_release {
        if is_repeat {
            return ACT_CONSUMED;
        }
        engine.host.shift_down = true;
        engine.host.shift_used = false;
        return ACT_CONSUMED | ACT_UPDATE_UI | host_panel::refresh_panel(engine);
    }
    let should_toggle = engine.host.shift_down && !engine.host.shift_used;
    engine.host.shift_down = false;
    if !should_toggle {
        return ACT_FILTER_ONLY | ACT_UPDATE_UI | host_panel::refresh_panel(engine);
    }
    let next_ascii = !engine_state::ascii_mode(engine);
    engine_state::set_ascii_mode(engine, next_ascii);
    let mut actions = ACT_CONSUMED | ACT_UPDATE_UI | ACT_HINT_TIMER;
    if engine_state::take_commit(engine) {
        let text = engine.commit_buf.to_str().unwrap_or("").to_string();
        let commit_bit = host_state::stage_commit(&mut engine.host, &text);
        if commit_bit != 0 {
            actions |= commit_bit | ACT_SAVE_USERDB;
        }
    }
    engine.host.transient_hint = if next_ascii { "English" } else { "Chinese" }.to_string();
    engine.host.hint_duration_ms = MODE_HINT_MS;
    actions | host_panel::refresh_panel(engine)
}

pub(crate) fn stop_voice_host_capture(engine: &mut IorEngine) -> u32 {
    if engine.host.host_capture_owner == HostCaptureOwner::Voice {
        engine.host.host_capture_owner = HostCaptureOwner::None;
        ACT_CAPTURE_STOP
    } else {
        0
    }
}

pub(crate) fn stop_opencoder_host_capture(engine: &mut IorEngine) -> u32 {
    if engine.host.host_capture_owner == HostCaptureOwner::Opencoder {
        engine.host.host_capture_owner = HostCaptureOwner::None;
        ACT_CAPTURE_STOP
    } else {
        0
    }
}

fn normalize_ascii_letter(sym: u32) -> u32 {
    if (b'A' as u32..=b'Z' as u32).contains(&sym) {
        sym + 32
    } else {
        sym
    }
}

fn is_shift(sym: u32) -> bool {
    sym == XK_SHIFT_L || sym == XK_SHIFT_R
}

fn is_lowercase_ascii_letter(sym: u32) -> bool {
    (b'a' as u32..=b'z' as u32).contains(&sym)
}

fn remember_suppressed_repeat(host: &mut host_state::HostState, sym: u32) {
    if !host.suppress_repeat_syms.contains(&sym) {
        host.suppress_repeat_syms.push(sym);
    }
}

fn clear_suppressed_repeat(host: &mut host_state::HostState, sym: u32) {
    host.suppress_repeat_syms.retain(|&s| s != sym);
}

fn take_repeat_window(released_at: &mut Option<Instant>) -> bool {
    let Some(at) = released_at.take() else {
        return false;
    };
    at.elapsed() < REPEAT_WINDOW
}

fn passes_idle_gate(engine: &IorEngine, sym: u32) -> bool {
    if !engine.session.raw.is_empty() || !engine.session.staged.is_empty() {
        return true;
    }
    if may_start_composition(sym) {
        return true;
    }
    let chinese_mode = !engine_state::ascii_mode(engine);
    if chinese_mode && is_punct_key(sym) {
        return true;
    }
    let digit = (b'0' as u32..=b'9' as u32).contains(&sym);
    engine.session.full_width && (digit || sym == b' ' as u32)
}

fn may_start_composition(sym: u32) -> bool {
    (b'a' as u32..=b'z' as u32).contains(&sym) || (b'A' as u32..=b'Z' as u32).contains(&sym)
}

fn is_punct_key(sym: u32) -> bool {
    if !(0x21..=0x7E).contains(&sym) {
        return false;
    }
    let ch = sym as u8;
    !ch.is_ascii_alphanumeric()
}
