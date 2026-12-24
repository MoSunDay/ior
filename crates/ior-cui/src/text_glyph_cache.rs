//! Bounded thread-local alpha-mask cache for short UTF-8 text runs.
//!
//! Stores tightly trimmed 8-bit coverage masks keyed by `(GlyphFontKey, text)`
//! so repeated candidate digits, mode tags, and frequent phrases blit directly
//! into [`Canvas`] with arbitrary [`Color`] via integer [`blend_premul_u8`],
//! bypassing Cairo/Pango surface setup and HarfBuzz shaping.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::canvas::Canvas;
use crate::color::{blend_premul_u8, Color};
use crate::text::{FontWeight, TextSize, TextStyle};

/// Maximum UTF-8 byte length eligible for alpha-mask caching.
pub const MAX_CACHED_TEXT_BYTES: usize = 48;
/// Maximum number of cached text runs per thread.
pub const MAX_CACHE_ENTRIES: usize = 256;
/// Maximum aggregate alpha-mask payload bytes per thread (`512 KiB`).
pub const MAX_CACHE_MASK_BYTES: usize = 512 * 1024;
/// Reject unusually huge single masks so one glyph never evicts the whole cache.
const MAX_SINGLE_MASK_BYTES: usize = 64 * 1024;

/// Unified font + scale key shared by the glyph cache and Pango font cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlyphFontKey {
    pub weight_code: u8,
    pub size_q: u16,
    pub mono: bool,
    pub scale_q: u16,
}

/// Tightly trimmed 8-bit coverage mask for one rasterized text line.
#[derive(Debug, Clone)]
pub struct GlyphRunMask {
    pub size: TextSize,
    pub off_x: i16,
    pub off_y: i16,
    pub width: u16,
    pub height: u16,
    pub alpha: Vec<u8>,
}

/// Snapshot of current thread-local glyph-run cache occupancy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GlyphCacheStats {
    pub entries: usize,
    pub mask_bytes: usize,
}

struct CachedEntry {
    mask: GlyphRunMask,
    last_used: u64,
}

struct GlyphRunCache {
    buckets: HashMap<GlyphFontKey, HashMap<String, CachedEntry>>,
    entry_count: usize,
    total_mask_bytes: usize,
    clock: u64,
}

thread_local! {
    static GLYPH_CACHE: RefCell<GlyphRunCache> = RefCell::new(GlyphRunCache {
        buckets: HashMap::new(),
        entry_count: 0,
        total_mask_bytes: 0,
        clock: 0,
    });
}

/// Maps `FontWeight` onto the unified 2-weight CJK/Mono family code:
/// `Regular | Medium => 0` (`400`), `SemiBold | Bold => 1` (`700`).
#[inline]
pub const fn unified_weight_code(w: FontWeight) -> u8 {
    match w {
        FontWeight::Regular | FontWeight::Medium => 0,
        FontWeight::SemiBold | FontWeight::Bold => 1,
    }
}

/// Quantizes `style` and canvas `scale` into a cache lookup key.
#[inline]
pub fn glyph_font_key(style: TextStyle, scale: f32) -> GlyphFontKey {
    GlyphFontKey {
        weight_code: unified_weight_code(style.weight),
        size_q: (style.size_px.clamp(6.0, 72.0) * 10.0).round() as u16,
        mono: style.mono_digits,
        scale_q: (scale.clamp(0.75, 3.0) * 100.0).round() as u16,
    }
}

/// True when `text` contains a symbol/emoji codepoint that may carry multi-color
/// glyph layers and should bypass monochrome alpha-mask caching.
#[inline]
fn has_color_emoji_char(text: &str) -> bool {
    text.chars().any(|ch| {
        let cp = ch as u32;
        (0x1F000..=0x1FAFF).contains(&cp)
            || (0x2600..=0x27BF).contains(&cp)
            || cp == 0xFE0F
            || cp == 0x200D
    })
}

/// True when `text` is short and monochrome-safe for the alpha-mask cache.
#[inline]
pub fn is_cacheable_text(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_CACHED_TEXT_BYTES && !has_color_emoji_char(text)
}

/// Crops transparent outer padding from an A8 scratch surface into a compact
/// [`GlyphRunMask`].
pub fn trim_alpha_mask(
    raw: &[u8],
    stride: usize,
    width: usize,
    height: usize,
    pad_px: i16,
    size: TextSize,
) -> GlyphRunMask {
    let mut min_x = width;
    let mut min_y = height;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut found = false;

    for y in 0..height {
        let row = &raw[y * stride..y * stride + width];
        for (x, &a) in row.iter().enumerate() {
            if a != 0 {
                found = true;
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
    }

    if !found {
        return GlyphRunMask {
            size,
            off_x: 0,
            off_y: 0,
            width: 0,
            height: 0,
            alpha: Vec::new(),
        };
    }

    let tw = max_x - min_x + 1;
    let th = max_y - min_y + 1;
    let mut alpha = Vec::with_capacity(tw * th);
    for y in min_y..=max_y {
        let start = y * stride + min_x;
        alpha.extend_from_slice(&raw[start..start + tw]);
    }
    GlyphRunMask {
        size,
        off_x: (min_x as i32 - i32::from(pad_px)).clamp(i32::from(i16::MIN), i32::from(i16::MAX))
            as i16,
        off_y: (min_y as i32 - i32::from(pad_px)).clamp(i32::from(i16::MIN), i32::from(i16::MAX))
            as i16,
        width: tw.min(usize::from(u16::MAX)) as u16,
        height: th.min(usize::from(u16::MAX)) as u16,
        alpha,
    }
}

/// Blits `mask` onto `canvas` at logical `(x, y)` tinted with `color` using
/// integer premultiplied `SrcOver` compositing (`blend_premul_u8`).
pub fn blit_alpha_mask(canvas: &mut Canvas, x: f32, y: f32, color: Color, mask: &GlyphRunMask) {
    if mask.width == 0 || mask.height == 0 || color.a <= 0.0002 {
        return;
    }
    let ca = (color.a.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    if ca == 0 {
        return;
    }
    let cr = (color.r.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let cg = (color.g.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let cb = (color.b.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let opaque_px = (255u32 << 24) | (cr << 16) | (cg << 8) | cb;

    let dst_x0 = (x * canvas.scale).round() as i32 + i32::from(mask.off_x);
    let dst_y0 = (y * canvas.scale).round() as i32 + i32::from(mask.off_y);
    let mw = i32::from(mask.width);
    let mh = i32::from(mask.height);
    let cw = canvas.width as i32;
    let ch = canvas.height as i32;
    let clip_x0 = dst_x0.max(0);
    let clip_y0 = dst_y0.max(0);
    let clip_x1 = (dst_x0 + mw).min(cw);
    let clip_y1 = (dst_y0 + mh).min(ch);
    if clip_x0 >= clip_x1 || clip_y0 >= clip_y1 {
        return;
    }

    let sx0 = (clip_x0 - dst_x0) as usize;
    let sy0 = (clip_y0 - dst_y0) as usize;
    let span = (clip_x1 - clip_x0) as usize;
    let mask_stride = usize::from(mask.width);
    let canvas_stride = canvas.width as usize;
    let dx0 = clip_x0 as usize;

    for row in 0..(clip_y1 - clip_y0) as usize {
        let src_off = (sy0 + row) * mask_stride + sx0;
        let dst_off = (clip_y0 as usize + row) * canvas_stride + dx0;
        let src_row = &mask.alpha[src_off..src_off + span];
        let dst_row = &mut canvas.pixels[dst_off..dst_off + span];
        if ca == 255 {
            for (dst, &m) in dst_row.iter_mut().zip(src_row.iter()) {
                if m == 0 {
                    continue;
                }
                if m == 255 {
                    *dst = opaque_px;
                } else {
                    let sa8 = u32::from(m);
                    let sr8 = (cr * sa8 + 127) / 255;
                    let sg8 = (cg * sa8 + 127) / 255;
                    let sb8 = (cb * sa8 + 127) / 255;
                    *dst = blend_premul_u8(*dst, sr8, sg8, sb8, sa8);
                }
            }
        } else {
            for (dst, &m) in dst_row.iter_mut().zip(src_row.iter()) {
                if m == 0 {
                    continue;
                }
                let sa8 = (u32::from(m) * ca + 127) / 255;
                if sa8 == 0 {
                    continue;
                }
                let sr8 = (cr * sa8 + 127) / 255;
                let sg8 = (cg * sa8 + 127) / 255;
                let sb8 = (cb * sa8 + 127) / 255;
                *dst = blend_premul_u8(*dst, sr8, sg8, sb8, sa8);
            }
        }
    }
}

/// Zero-allocation cache lookup & blit for `(style, canvas.scale, text)`.
pub fn try_blit_cached(
    canvas: &mut Canvas,
    x: f32,
    y: f32,
    text: &str,
    style: TextStyle,
) -> Option<TextSize> {
    if !is_cacheable_text(text) {
        return None;
    }
    let key = glyph_font_key(style, canvas.scale);
    GLYPH_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.clock = cache.clock.wrapping_add(1);
        let tick = cache.clock;
        let entry = cache.buckets.get_mut(&key)?.get_mut(text)?;
        entry.last_used = tick;
        let sz = entry.mask.size;
        blit_alpha_mask(canvas, x, y, style.color, &entry.mask);
        Some(sz)
    })
}

/// Blits `mask` onto `canvas` and inserts it into the bounded thread-local
/// cache when within size limits.
pub fn insert_and_blit(
    canvas: &mut Canvas,
    x: f32,
    y: f32,
    text: &str,
    style: TextStyle,
    mask: GlyphRunMask,
) -> TextSize {
    let sz = mask.size;
    blit_alpha_mask(canvas, x, y, style.color, &mask);
    let mask_bytes = mask.alpha.len();
    if !is_cacheable_text(text) || mask_bytes > MAX_SINGLE_MASK_BYTES {
        return sz;
    }
    let key = glyph_font_key(style, canvas.scale);
    GLYPH_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        insert_entry(&mut cache, key, text, mask);
    });
    sz
}

fn insert_entry(cache: &mut GlyphRunCache, key: GlyphFontKey, text: &str, mask: GlyphRunMask) {
    cache.clock = cache.clock.wrapping_add(1);
    let tick = cache.clock;
    let new_bytes = mask.alpha.len();

    if let Some(bucket) = cache.buckets.get_mut(&key) {
        if let Some(existing) = bucket.get_mut(text) {
            cache.total_mask_bytes = cache
                .total_mask_bytes
                .saturating_sub(existing.mask.alpha.len())
                .saturating_add(new_bytes);
            existing.mask = mask;
            existing.last_used = tick;
            return;
        }
    }

    if cache.entry_count >= MAX_CACHE_ENTRIES
        || cache.total_mask_bytes.saturating_add(new_bytes) > MAX_CACHE_MASK_BYTES
    {
        evict_lru(cache, new_bytes);
    }

    let bucket = cache.buckets.entry(key).or_default();
    bucket.insert(
        text.to_string(),
        CachedEntry {
            mask,
            last_used: tick,
        },
    );
    cache.entry_count += 1;
    cache.total_mask_bytes += new_bytes;
}

fn evict_lru(cache: &mut GlyphRunCache, incoming_bytes: usize) {
    let mut order: Vec<(u64, GlyphFontKey, String)> = Vec::with_capacity(cache.entry_count);
    for (&fk, bucket) in &cache.buckets {
        for (text, entry) in bucket {
            order.push((entry.last_used, fk, text.clone()));
        }
    }
    order.sort_unstable_by_key(|(ts, _, _)| *ts);

    let target_entries = (MAX_CACHE_ENTRIES * 3) / 4;
    let byte_limit = MAX_CACHE_MASK_BYTES.saturating_sub(incoming_bytes);
    for (_, fk, text) in order {
        if cache.entry_count <= target_entries && cache.total_mask_bytes <= byte_limit {
            break;
        }
        if let Some(bucket) = cache.buckets.get_mut(&fk) {
            if let Some(removed) = bucket.remove(&text) {
                cache.entry_count = cache.entry_count.saturating_sub(1);
                cache.total_mask_bytes = cache
                    .total_mask_bytes
                    .saturating_sub(removed.mask.alpha.len());
            }
            if bucket.is_empty() {
                cache.buckets.remove(&fk);
            }
        }
    }
}

/// Releases all cached glyph alpha masks on the current thread (for idle memory trim).
pub fn clear_text_caches() {
    GLYPH_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.buckets.clear();
        cache.buckets.shrink_to_fit();
        cache.entry_count = 0;
        cache.total_mask_bytes = 0;
    });
}

/// Returns current thread-local glyph-run cache entry count and alpha byte total.
pub fn cache_stats() -> GlyphCacheStats {
    GLYPH_CACHE.with(|cell| {
        let cache = cell.borrow();
        GlyphCacheStats {
            entries: cache.entry_count,
            mask_bytes: cache.total_mask_bytes,
        }
    })
}
