//! Cross-platform CUI text layout, CJK-aware wrapping, measurement, and
//! rendering dispatch (Linux PangoCairo via `dlopen`, macOS CoreText, and
//! built-in zero-dependency fallback).

use crate::canvas::Canvas;
use crate::color::Color;
use crate::text_fallback;

/// Font weight selector shared across Linux Pango and macOS CoreText.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontWeight {
    Regular,
    Medium,
    SemiBold,
    Bold,
}

/// Visual text styling in logical DIP coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    pub size_px: f32,
    pub weight: FontWeight,
    pub color: Color,
    pub mono_digits: bool,
}

/// Measured logical text box dimensions (`DIP`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextSize {
    pub width: f32,
    pub height: f32,
}

/// Convenience constructor for [`TextStyle`].
#[inline]
pub const fn text_style(size_px: f32, weight: FontWeight, color: Color) -> TextStyle {
    TextStyle {
        size_px,
        weight,
        color,
        mono_digits: false,
    }
}

/// Measures a single line of UTF-8 text in logical DIP units.
pub fn measure_line(text: &str, style: TextStyle) -> TextSize {
    if text.is_empty() {
        return TextSize {
            width: 0.0,
            height: (style.size_px * 1.35).ceil(),
        };
    }
    #[cfg(target_os = "linux")]
    if let Some(sz) = crate::text_pango::measure_line(text, style) {
        return sz;
    }
    #[cfg(target_os = "macos")]
    if let Some(sz) = crate::text_coretext::measure_line(text, style) {
        return sz;
    }
    text_fallback::measure_line(text, style)
}

/// Runs `f` with a frame-scoped native text context bound to `canvas` so
/// multiple [`draw_line`] calls share one Cairo surface/context/PangoLayout
/// on Linux (no-op passthrough on macOS and fallback backends).
pub fn with_text_frame<R>(canvas: &mut Canvas, f: impl FnOnce(&mut Canvas) -> R) -> R {
    #[cfg(target_os = "linux")]
    {
        crate::text_pango::with_text_frame(canvas, f)
    }
    #[cfg(not(target_os = "linux"))]
    {
        f(canvas)
    }
}

/// Renders a single line of UTF-8 text onto `canvas` at logical top-left `(x, y)`
/// and returns its measured logical size.
pub fn draw_line(canvas: &mut Canvas, x: f32, y: f32, text: &str, style: TextStyle) -> TextSize {
    if text.is_empty() || style.color.a <= 0.0002 {
        return TextSize {
            width: 0.0,
            height: (style.size_px * 1.35).ceil(),
        };
    }
    #[cfg(target_os = "linux")]
    if let Some(sz) = crate::text_pango::draw_line(canvas, x, y, text, style) {
        return sz;
    }
    #[cfg(target_os = "macos")]
    if let Some(sz) = crate::text_coretext::draw_line(canvas, x, y, text, style) {
        return sz;
    }
    text_fallback::draw_line(canvas, x, y, text, style)
}

/// True when the native crisp platform text backend is active on this host.
pub fn has_native_font_backend() -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::text_pango::is_available()
    }
    #[cfg(target_os = "macos")]
    {
        true
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

/// Releases thread-local text measurement, glyph alpha-mask, and scratch surface
/// caches so idle memory trims reclaim temporary text buffers cleanly.
pub fn clear_caches() {
    crate::text_glyph_cache::clear_text_caches();
    #[cfg(target_os = "linux")]
    crate::text_pango::clear_caches();
}

/// Collapses ASCII control characters and space runs into single spaces and trims ends.
pub fn normalize_inline_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut pending_space = false;
    for ch in input.chars() {
        if ch.is_ascii_control() || ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
    }
    out
}

/// Conservative East Asian display column width (0 combining, 2 CJK/fullwidth/emoji, 1 narrow).
pub fn char_display_cols(ch: char) -> usize {
    let cp = ch as u32;
    if (0x0300..=0x036F).contains(&cp)
        || (0x200B..=0x200F).contains(&cp)
        || (0xFE00..=0xFE0F).contains(&cp)
        || cp == 0xFEFF
    {
        return 0;
    }
    if (0x1100..=0x115F).contains(&cp)
        || cp == 0x2014
        || cp == 0x2026
        || (0x2E80..=0x303E).contains(&cp)
        || (0x3040..=0xA4CF).contains(&cp)
        || (0xAC00..=0xD7A3).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFE10..=0xFE6F).contains(&cp)
        || (0xFF00..=0xFF60).contains(&cp)
        || (0xFFE0..=0xFFE6).contains(&cp)
        || (0x1F300..=0x1FAFF).contains(&cp)
        || (0x20000..=0x3FFFD).contains(&cp)
    {
        return 2;
    }
    1
}

/// Total East Asian half-width display columns of `text`.
pub fn text_display_cols(text: &str) -> usize {
    text.chars().map(char_display_cols).sum()
}

fn is_ascii_word(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '\'')
}

fn is_closing_punct(ch: char) -> bool {
    matches!(
        ch,
        ',' | '.'
            | '!'
            | '?'
            | ';'
            | ':'
            | ')'
            | ']'
            | '}'
            | '’'
            | '”'
            | '、'
            | '。'
            | '〉'
            | '》'
            | '」'
            | '』'
            | '】'
            | '！'
            | '）'
            | '，'
            | '：'
            | '；'
            | '？'
    )
}

fn trim_front_to_cols(s: &str, budget_cols: usize) -> String {
    let mut cols = text_display_cols(s);
    let mut byte_idx = 0usize;
    for (idx, ch) in s.char_indices() {
        if cols <= budget_cols {
            byte_idx = idx;
            break;
        }
        cols = cols.saturating_sub(char_display_cols(ch));
        byte_idx = idx + ch.len_utf8();
    }
    s[byte_idx..].trim_start_matches(' ').to_string()
}

fn trim_back_to_cols(s: &str, budget_cols: usize) -> String {
    let mut cols = 0usize;
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        let w = char_display_cols(ch);
        if cols + w > budget_cols {
            break;
        }
        cols += w;
        end = idx + ch.len_utf8();
    }
    s[..end].trim_end_matches(' ').to_string()
}

/// Wraps UTF-8 text into display lines capped by `max_cols` half-width columns
/// and `max_lines`. When `keep_tail` is true, drops leading overflow with `"…"`
/// so live voice dictation always shows the latest spoken words; otherwise
/// truncates trailing overflow with `"…"` (for errors).
pub fn wrap_text_lines(
    text: &str,
    max_cols: usize,
    first_prefix_cols: usize,
    max_lines: usize,
    keep_tail: bool,
) -> Vec<String> {
    let clean = normalize_inline_text(text);
    if clean.is_empty() || max_lines == 0 {
        return Vec::new();
    }
    let safe_max = max_cols.max(6);
    let mut lines: Vec<String> = Vec::new();
    let bytes = clean.as_bytes();
    let mut pos = 0usize;

    while pos < clean.len() {
        while pos < clean.len() && bytes[pos] == b' ' {
            pos += 1;
        }
        if pos >= clean.len() {
            break;
        }
        let prefix = if lines.is_empty() {
            first_prefix_cols
        } else {
            0
        };
        let limit = safe_max.saturating_sub(prefix).max(4);
        let line_start = pos;
        let mut cols = 0usize;
        let mut last_space: Option<(usize, usize)> = None;

        while pos < clean.len() {
            let ch = clean[pos..].chars().next().expect("valid utf8");
            let w = char_display_cols(ch);
            if cols > 0 && cols + w > limit {
                if is_closing_punct(ch) && cols + w <= limit + 2 {
                    pos += ch.len_utf8();
                } else if is_ascii_word(ch) {
                    if let Some((sp_pos, sp_cols)) = last_space {
                        if sp_cols * 2 >= limit {
                            pos = sp_pos;
                        }
                    }
                }
                break;
            }
            if ch == ' ' {
                last_space = Some((pos, cols));
            }
            cols += w;
            pos += ch.len_utf8();
        }
        if pos == line_start {
            let ch = clean[pos..].chars().next().expect("valid utf8");
            pos += ch.len_utf8();
        }
        lines.push(clean[line_start..pos].trim_matches(' ').to_string());
    }

    if lines.len() > max_lines {
        const ELLIPSIS_COLS: usize = 2;
        if keep_tail {
            let drop_n = lines.len() - max_lines;
            lines.drain(..drop_n);
            let budget = safe_max
                .saturating_sub(first_prefix_cols)
                .saturating_sub(ELLIPSIS_COLS);
            let trimmed = trim_front_to_cols(&lines[0], budget);
            lines[0] = format!("…{trimmed}");
        } else {
            lines.truncate(max_lines);
            let last_prefix = if max_lines == 1 { first_prefix_cols } else { 0 };
            let budget = safe_max
                .saturating_sub(last_prefix)
                .saturating_sub(ELLIPSIS_COLS);
            let last = lines.last_mut().expect("non-empty");
            *last = format!("{}…", trim_back_to_cols(last, budget));
        }
    }
    lines
}

/// Truncates `text` from the end with `"…"` if its measured width exceeds `max_w`.
pub fn ellipsize_end_px(text: &str, style: TextStyle, max_w: f32) -> (String, TextSize) {
    let full = measure_line(text, style);
    if full.width <= max_w || text.is_empty() {
        return (text.to_string(), full);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    let mut best = ("…".to_string(), measure_line("…", style));
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand: String = chars[..mid].iter().collect::<String>() + "…";
        let sz = measure_line(&cand, style);
        if sz.width <= max_w {
            best = (cand, sz);
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    best
}

/// Truncates `text` from the front with `"…"` so the active typing tail remains visible.
pub fn ellipsize_start_px(text: &str, style: TextStyle, max_w: f32) -> (String, TextSize) {
    let full = measure_line(text, style);
    if full.width <= max_w || text.is_empty() {
        return (text.to_string(), full);
    }
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut lo = 0usize;
    let mut hi = n;
    let mut best = ("…".to_string(), measure_line("…", style));
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand = format!("…{}", chars[n - mid..].iter().collect::<String>());
        let sz = measure_line(&cand, style);
        if sz.width <= max_w {
            best = (cand, sz);
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    best
}
