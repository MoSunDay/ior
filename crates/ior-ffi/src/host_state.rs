//! Shared platform-independent host controller state and action flags.
//!
//! Both the Linux fcitx5 C++ shell and the macOS IMK Swift shell drive
//! the same state machine (`host_keys` + `host_panel`) and execute the
//! returned [`ACT_*`] bitmask. This guarantees identical behavior across
//! Linux and macOS (Shift toggle, voice toggle/polish/repeat guard,
//! delete-learned-word mode, panel preedit/aux formatting, and 30-day
//! userdb decay).

use std::ffi::CString;
use std::fs;
use std::time::{Instant, SystemTime};

use crate::engine_state::{self, IorEngine};

/// Action bitmask returned by `ior_host_*` entry points (mirrored in `ior_engine.h`).
pub const ACT_CONSUMED: u32 = 1 << 0;
pub const ACT_FILTER_ONLY: u32 = 1 << 1;
pub const ACT_COMMIT: u32 = 1 << 2;
pub const ACT_UPDATE_UI: u32 = 1 << 3;
pub const ACT_SAVE_USERDB: u32 = 1 << 4;
pub const ACT_HINT_TIMER: u32 = 1 << 5;
pub const ACT_ERROR_TIMER: u32 = 1 << 6;
pub const ACT_CAPTURE_START: u32 = 1 << 7;
pub const ACT_CAPTURE_STOP: u32 = 1 << 8;
pub const ACT_WIDTH_CHANGED: u32 = 1 << 9;
pub const ACT_DELETE_CHANGED: u32 = 1 << 10;
pub const ACT_QUICK_ADD: u32 = 1 << 11;
pub const ACT_PIN_CHANGED: u32 = 1 << 12;

/// Default transient hint duration (1s for mode toggles / delete feedback).
pub const MODE_HINT_MS: u32 = 1_000;
/// Voice error auto-dismiss duration (8s).
pub const VOICE_ERROR_MS: u32 = 8_000;
/// Minimum interval between steady-state streaming answer repaints (10 Hz).
pub const VOICE_STREAM_PAINT_MS: u64 = 100;
/// Learned user dictionary half-life (30 days in seconds).
pub const USERDB_HALF_LIFE_SECS: u32 = 30 * 24 * 3600;

/// Which voice pipeline currently owns the host-side microphone stream (macOS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostCaptureOwner {
    None,
    Voice,
    Opencoder,
}

/// Host-controller runtime state embedded in [`IorEngine`].
pub struct HostState {
    /// Unified one-shot commit mailbox (pinyin + candidate click + voice).
    pub commit_buf: CString,
    pub commit_taken: bool,
    /// Rendered panel preedit (pinyin or voice answer/transcript/error).
    pub panel_preedit_buf: CString,
    /// Rendered panel auxiliary line (voice hint / delete prompt / mode hint).
    pub panel_aux_buf: CString,
    /// Whether the input panel should be visible.
    pub panel_visible: bool,
    /// Whether candidate rows should be displayed (false during voice states).
    pub candidates_visible: bool,
    /// Transient mode/status hint shown on aux until cleared or typing resumes.
    pub transient_hint: String,
    pub hint_duration_ms: u32,
    /// One-shot "delete learned word" mode.
    pub delete_mode: bool,
    /// One-shot "pin candidate to personal lexicon" mode (exempt from decay).
    pub pin_mode: bool,
    /// Resolved `[dict].quick_add_hotkey` as `(keysym, mods)`; `(0, 0)` = disabled.
    pub quick_add_hotkey: (u32, u32),
    /// Single-tap Shift toggle tracking.
    pub shift_down: bool,
    pub shift_used: bool,
    /// Voice hotkey & polish key physical hold + X11 50ms repeat windows.
    pub voice_hotkey_down: bool,
    pub voice_polish_down: bool,
    pub voice_hotkey_released_at: Option<Instant>,
    pub voice_polish_released_at: Option<Instant>,
    /// OpenCoder hotkey (`ctrl+k`) physical hold + 50ms repeat guard.
    pub opencoder_hotkey_down: bool,
    pub opencoder_hotkey_released_at: Option<Instant>,
    /// Last OpenCoder state painted by `refresh_panel` and stream throttle.
    pub opencoder_state_seen: u32,
    pub last_opencoder_paint_at: Option<Instant>,
    /// Last live answer/transcript painted by `poll_voice` (diff check).
    pub last_voice_answer: String,
    pub last_voice_transcript: String,
    /// Monotonic timestamp of the last voice panel paint (coalesces rapid
    /// mid-stream token deltas so X11/macOS panels do not repaint at 20 Hz).
    pub last_voice_paint_at: Option<Instant>,
    /// Last voice state painted by `refresh_panel` (arms 8s timer once).
    pub voice_state_seen: u32,
    /// Which runtime currently owns native host microphone capture (macOS).
    pub host_capture_owner: HostCaptureOwner,
    /// Keysyms whose initial non-repeat press performed a non-repeatable IME
    /// action (commit, candidate selection, pinyin letter, or cancel); repeats
    /// of these keys are swallowed until physical release or reset so high-load
    /// auto-repeat never duplicates commits or leaks selection keys to the app.
    pub suppress_repeat_syms: Vec<u32>,
}

/// Initializes a clean idle [`HostState`].
pub fn new_host_state() -> HostState {
    HostState {
        commit_buf: empty_cstring(),
        commit_taken: true,
        panel_preedit_buf: empty_cstring(),
        panel_aux_buf: empty_cstring(),
        panel_visible: false,
        candidates_visible: false,
        transient_hint: String::new(),
        hint_duration_ms: 0,
        delete_mode: false,
        pin_mode: false,
        quick_add_hotkey: (0, 0),
        shift_down: false,
        shift_used: false,
        voice_hotkey_down: false,
        voice_polish_down: false,
        voice_hotkey_released_at: None,
        voice_polish_released_at: None,
        opencoder_hotkey_down: false,
        opencoder_hotkey_released_at: None,
        opencoder_state_seen: 0,
        last_opencoder_paint_at: None,
        last_voice_answer: String::new(),
        last_voice_transcript: String::new(),
        last_voice_paint_at: None,
        voice_state_seen: 0,
        host_capture_owner: HostCaptureOwner::None,
        suppress_repeat_syms: Vec::new(),
    }
}

/// Stores UTF-8 text in the unified host commit mailbox and returns `ACT_COMMIT`
/// (or `0` when `text` is empty).
pub fn stage_commit(host: &mut HostState, text: &str) -> u32 {
    if text.is_empty() {
        return 0;
    }
    host.commit_buf = engine_state::to_cstring(text);
    host.commit_taken = false;
    ACT_COMMIT
}

/// Consumes the unified host commit mailbox once.
pub fn take_commit(host: &mut HostState) -> &str {
    if host.commit_taken || host.commit_buf.as_bytes().is_empty() {
        host.commit_taken = true;
        return "";
    }
    host.commit_taken = true;
    host.commit_buf.to_str().unwrap_or("")
}

/// Loads `engine.paths.userdb_path` (if configured and present) and decays
/// frequencies by whole 30-day halvings since the file's mtime.
/// Returns `0` = loaded, `1` = missing/no path, `2` = IO error, `3` = format error.
pub fn load_default_userdb(engine: &mut IorEngine) -> i32 {
    let Some(path) = engine.paths.userdb_path.clone() else {
        return 1;
    };
    let status = engine_state::load_userdb(engine, &path);
    if status != 0 {
        return status;
    }
    if let Ok(meta) = fs::metadata(&path) {
        if let Ok(mtime) = meta.modified() {
            if let Ok(elapsed) = SystemTime::now().duration_since(mtime) {
                let secs = elapsed.as_secs().min(u64::from(u32::MAX)) as u32;
                engine_state::decay_userdb(engine, secs, USERDB_HALF_LIFE_SECS);
            }
        }
    }
    0
}

/// Persists the learned dictionary to `engine.paths.userdb_path`, creating
/// parent directories on first use. Failures never block typing.
/// Returns `0` = written, `1` = no path configured, `2` = IO error.
pub fn save_default_userdb(engine: &IorEngine) -> i32 {
    let Some(path) = engine.paths.userdb_path.as_ref() else {
        return 1;
    };
    if let Some(parent) = path.parent() {
        if fs::create_dir_all(parent).is_err() {
            return 2;
        }
    }
    engine_state::save_userdb(engine, path)
}

pub(crate) fn empty_cstring() -> CString {
    CString::new("").expect("empty CString")
}

/// Resolves `[dict].quick_add_hotkey` into `(keysym, mods)` while enforcing
/// conflict invariants: requires a non-Shift modifier (`Ctrl`/`Alt`/`Super`)
/// and must not collide with `voice_hk` or `polish_hk`. Returns `(0, 0)` when
/// disabled (`""` / `"none"`) or invalid/conflicting.
pub fn resolve_quick_add_hotkey(
    spec: &str,
    voice_hk: (u32, u32),
    polish_hk: (u32, u32),
) -> (u32, u32) {
    let trimmed = spec.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return (0, 0);
    }
    let Some(parsed) = ::voice::hotkey::parse_hotkey(trimmed) else {
        eprintln!("ior: dict.quick_add_hotkey: invalid hotkey '{trimmed}', disabled");
        return (0, 0);
    };
    let non_shift_mods =
        ::voice::hotkey::MOD_CTRL | ::voice::hotkey::MOD_ALT | ::voice::hotkey::MOD_SUPER;
    if (parsed.mods & non_shift_mods) == 0 {
        eprintln!(
            "ior: dict.quick_add_hotkey: '{trimmed}' must include ctrl/alt/super to avoid typing conflict, disabled"
        );
        return (0, 0);
    }
    let pair = (parsed.keysym, parsed.mods);
    if (voice_hk.0 != 0 && pair == voice_hk) || (polish_hk.0 != 0 && pair == polish_hk) {
        eprintln!("ior: dict.quick_add_hotkey: '{trimmed}' conflicts with voice hotkey, disabled");
        return (0, 0);
    }
    pair
}
