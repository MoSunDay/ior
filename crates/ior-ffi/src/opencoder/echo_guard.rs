//! Secondary semantic/text self-echo guard for full-duplex voice mode.
//!
//! Acoustic AEC (PipeWire WebRTC + software NLMS) cancels speaker echo before
//! VAD. In extreme high-volume or nonlinear speaker setups, if a fragment of
//! the AI's own spoken sentence still leaks into ASR, this module detects
//! high lexical overlap with sentences spoken within the recent acoustic
//! window and drops the self-echo while ALWAYS allowing explicit human
//! barge-in control phrases (`"停"`, `"等等"`, `"取消"`, `"不对"`, etc.).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Maximum recent TTS sentences tracked for echo matching.
const MAX_SPOKEN_HISTORY: usize = 16;

/// Short explicit human barge-in / stop / redirect phrases that must NEVER be
/// filtered even if the AI happened to contain the same word.
const PROTECTED_BARGE_IN_PHRASES: &[&str] = &[
    "停",
    "停下",
    "停止",
    "别说了",
    "闭嘴",
    "安静",
    "静音",
    "等等",
    "等一下",
    "稍等",
    "暂停",
    "取消",
    "中断",
    "不对",
    "不是",
    "换一个",
    "重写",
    "重新来",
    "stop",
    "wait",
    "cancel",
    "pause",
    "quiet",
    "shut up",
    "no",
];

/// Thread-safe ring buffer of recently spoken TTS sentences.
pub struct RecentSpokenLog {
    entries: Mutex<VecDeque<(Instant, String)>>,
}

/// Initializes an empty [`RecentSpokenLog`].
pub fn new_spoken_log() -> RecentSpokenLog {
    RecentSpokenLog {
        entries: Mutex::new(VecDeque::with_capacity(MAX_SPOKEN_HISTORY + 1)),
    }
}

/// Records a sentence about to be spoken aloud by TTS.
pub fn record_spoken(log: &RecentSpokenLog, text: &str) {
    let norm = normalize_text(text);
    if norm.is_empty() {
        return;
    }
    let mut guard = log.entries.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= MAX_SPOKEN_HISTORY {
        guard.pop_front();
    }
    guard.push_back((Instant::now(), norm));
}

/// Clears stored spoken history (e.g. on session stop).
pub fn clear_spoken(log: &RecentSpokenLog) {
    log.entries
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

/// True if any TTS sentence was spoken within `window_ms`.
pub fn has_recent_spoken(log: &RecentSpokenLog, window_ms: u32) -> bool {
    let cutoff = Duration::from_millis(u64::from(window_ms));
    let guard = log.entries.lock().unwrap_or_else(|e| e.into_inner());
    guard.iter().any(|(at, _)| at.elapsed() <= cutoff)
}

/// Returns `true` when `asr_text` is almost certainly a leaked acoustic echo
/// of a sentence spoken by TTS within `window_ms` (or while `tts_playing`).
pub fn is_likely_self_echo(
    asr_text: &str,
    log: &RecentSpokenLog,
    tts_playing: bool,
    window_ms: u32,
) -> bool {
    let norm = normalize_text(asr_text);
    if norm.chars().count() < 2 {
        return false;
    }
    if is_protected_barge_in(&norm) {
        return false;
    }
    let cutoff = Duration::from_millis(u64::from(window_ms));
    let guard = log.entries.lock().unwrap_or_else(|e| e.into_inner());
    let recent: Vec<&str> = guard
        .iter()
        .filter(|(at, _)| tts_playing || at.elapsed() <= cutoff)
        .map(|(_, s)| s.as_str())
        .collect();
    if recent.is_empty() {
        return false;
    }
    matches_any_spoken(&norm, &recent)
}

fn is_protected_barge_in(norm: &str) -> bool {
    PROTECTED_BARGE_IN_PHRASES
        .iter()
        .any(|p| norm == normalize_text(p))
}

fn matches_any_spoken(asr_norm: &str, spoken: &[&str]) -> bool {
    let asr_chars: Vec<char> = asr_norm.chars().collect();
    for &s in spoken {
        if s.contains(asr_norm) {
            return true;
        }
        if asr_chars.len() >= 3 && bigram_containment(&asr_chars, s) >= 0.72 {
            return true;
        }
    }
    false
}

/// Fraction of `asr_chars` 2-grams present in `spoken_norm`.
fn bigram_containment(asr_chars: &[char], spoken_norm: &str) -> f32 {
    if asr_chars.len() < 2 {
        return 0.0;
    }
    let spoken_chars: Vec<char> = spoken_norm.chars().collect();
    if spoken_chars.len() < 2 {
        return 0.0;
    }
    let total = asr_chars.len() - 1;
    let mut hits = 0usize;
    for w in asr_chars.windows(2) {
        if spoken_chars.windows(2).any(|sw| sw == w) {
            hits += 1;
        }
    }
    hits as f32 / total as f32
}

/// Strips whitespace and punctuation, lowercasing ASCII for robust matching.
pub fn normalize_text(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric() || ('\u{4E00}'..='\u{9FFF}').contains(c))
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_exact_and_partial_self_echo_while_passing_real_commands() {
        let log = new_spoken_log();
        record_spoken(&log, "我已经打开了火狐浏览器，正在加载 GitHub 页面。");

        // Exact or partial echo leaked from speaker -> blocked.
        assert!(is_likely_self_echo("打开了火狐浏览器", &log, true, 3_000));
        assert!(is_likely_self_echo(
            "我已经打开了火狐浏览器正在加载",
            &log,
            false,
            3_000
        ));

        // Real user barge-in instructions -> allowed.
        assert!(!is_likely_self_echo("停", &log, true, 3_000));
        assert!(!is_likely_self_echo("别说了", &log, true, 3_000));
        assert!(!is_likely_self_echo(
            "不对，帮我改开终端",
            &log,
            true,
            3_000
        ));
        assert!(!is_likely_self_echo("查一下磁盘空间", &log, true, 3_000));
    }

    #[test]
    fn protected_barge_in_phrases_never_blocked_even_if_present_in_tts() {
        let log = new_spoken_log();
        record_spoken(&log, "请稍等，正在暂停并取消当前下载任务。");
        assert!(!is_likely_self_echo("暂停", &log, true, 3_000));
        assert!(!is_likely_self_echo("取消", &log, true, 3_000));
        assert!(!is_likely_self_echo("等等", &log, true, 3_000));
    }
}
