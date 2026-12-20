//! Premultiplied ARGB8888/BGRA8888 color arithmetic, Porter-Duff SrcOver,
//! additive bloom blending, and 4x4 Bayer dithering.
//!
//! Native pixel word layout is `0xAARRGGBB` (little-endian bytes `[B, G, R, A]`),
//! natively shared with Wayland `WL_SHM_FORMAT_ARGB8888`, Cairo `ARGB32`, X11
//! 32-bit TrueColor visuals, and macOS `CGBitmapInfo(byteOrder32Little | premultipliedFirst)`.

/// Straight (non-premultiplied) sRGB color with components in `0.0..=1.0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// Construct a straight color from `0..=255` integer channels.
#[inline]
pub const fn rgba8(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a: (a as f32) / 255.0,
    }
}

/// Construct an opaque straight color from `0..=255` RGB channels.
#[inline]
pub const fn rgb8(r: u8, g: u8, b: u8) -> Color {
    rgba8(r, g, b, 255)
}

/// Construct a straight color from `0.0..=1.0` floats.
#[inline]
pub const fn rgba_f(r: f32, g: f32, b: f32, a: f32) -> Color {
    Color { r, g, b, a }
}

/// Multiplies `c.a` by `factor` (clamped to `0.0..=1.0`).
#[inline]
pub fn with_alpha(c: Color, factor: f32) -> Color {
    Color {
        r: c.r,
        g: c.g,
        b: c.b,
        a: (c.a * factor).clamp(0.0, 1.0),
    }
}

/// Linearly interpolates between two straight colors (`t` clamped `0..=1`).
#[inline]
pub fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// 4x4 Bayer ordered dither offset in `[-0.5/255, +0.5/255]` to eliminate
/// subtle banding on translucent dark liquid-glass gradients.
#[inline]
pub fn bayer_dither(x: u32, y: u32) -> f32 {
    const MATRIX: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    let idx = (((y & 3) << 2) | (x & 3)) as usize;
    ((MATRIX[idx] as f32 + 0.5) / 16.0 - 0.5) / 255.0
}

#[inline]
fn to_u8_dither(v: f32, dither: f32) -> u32 {
    ((v + dither).clamp(0.0, 1.0) * 255.0 + 0.5) as u32
}

/// Packs straight `Color` into a premultiplied `0xAARRGGBB` word with dithering.
#[inline]
pub fn pack_premul_dither(c: Color, x: u32, y: u32) -> u32 {
    let a = c.a.clamp(0.0, 1.0);
    if a <= 0.0001 {
        return 0;
    }
    let d = bayer_dither(x, y);
    let aa = to_u8_dither(a, 0.0);
    let rr = to_u8_dither(c.r * a, d).min(aa);
    let gg = to_u8_dither(c.g * a, d).min(aa);
    let bb = to_u8_dither(c.b * a, d).min(aa);
    (aa << 24) | (rr << 16) | (gg << 8) | bb
}

/// Packs straight `Color` into a premultiplied `0xAARRGGBB` word.
#[inline]
pub fn pack_premul(c: Color) -> u32 {
    let a = c.a.clamp(0.0, 1.0);
    if a <= 0.0001 {
        return 0;
    }
    let aa = (a * 255.0 + 0.5) as u32;
    let rr = ((c.r.clamp(0.0, 1.0) * a) * 255.0 + 0.5) as u32;
    let gg = ((c.g.clamp(0.0, 1.0) * a) * 255.0 + 0.5) as u32;
    let bb = ((c.b.clamp(0.0, 1.0) * a) * 255.0 + 0.5) as u32;
    (aa << 24) | (rr.min(aa) << 16) | (gg.min(aa) << 8) | bb.min(aa)
}

/// Unpacks a premultiplied `0xAARRGGBB` pixel into `(pr, pg, pb, a)` in `0..=1`.
#[inline]
pub fn unpack_premul(px: u32) -> (f32, f32, f32, f32) {
    let inv = 1.0 / 255.0;
    let a = ((px >> 24) & 0xFF) as f32 * inv;
    let r = ((px >> 16) & 0xFF) as f32 * inv;
    let g = ((px >> 8) & 0xFF) as f32 * inv;
    let b = (px & 0xFF) as f32 * inv;
    (r, g, b, a)
}

/// Porter-Duff `SrcOver` compositing of straight source `src` scaled by `cov`
/// over premultiplied destination pixel `dst`.
#[inline]
pub fn blend_src_over(dst: u32, src: Color, cov: f32, x: u32, y: u32) -> u32 {
    let sa = (src.a * cov).clamp(0.0, 1.0);
    if sa <= 0.0002 {
        return dst;
    }
    if sa >= 0.9995 {
        return pack_premul_dither(Color { a: 1.0, ..src }, x, y);
    }
    let sr = src.r.clamp(0.0, 1.0) * sa;
    let sg = src.g.clamp(0.0, 1.0) * sa;
    let sb = src.b.clamp(0.0, 1.0) * sa;

    let inv_sa = 1.0 - sa;
    let (dr, dg, db, da) = unpack_premul(dst);
    let oa = sa + da * inv_sa;
    let d = bayer_dither(x, y);
    let aa = to_u8_dither(oa, 0.0);
    let rr = to_u8_dither(sr + dr * inv_sa, d).min(aa);
    let gg = to_u8_dither(sg + dg * inv_sa, d).min(aa);
    let bb = to_u8_dither(sb + db * inv_sa, d).min(aa);
    (aa << 24) | (rr << 16) | (gg << 8) | bb
}

/// Luminous additive / screen-hybrid blend used by the Siri fluid orb and
/// silk audio waves so overlapping neon ribbons bloom richly without clipping
/// to flat white prematurely.
#[inline]
pub fn blend_luminous(dst: u32, r_add: f32, g_add: f32, b_add: f32, a_add: f32) -> u32 {
    if a_add <= 0.0002 && r_add <= 0.0002 && g_add <= 0.0002 && b_add <= 0.0002 {
        return dst;
    }
    let (dr, dg, db, da) = unpack_premul(dst);
    let oa = (da + a_add * (1.0 - da)).clamp(0.0, 1.0);
    // Soft shoulder rolloff preserves colorful highlights under intense blooms.
    let rr = soft_shoulder(dr + r_add, oa);
    let gg = soft_shoulder(dg + g_add, oa);
    let bb = soft_shoulder(db + b_add, oa);
    let aa = (oa * 255.0 + 0.5) as u32;
    let r8 = ((rr * 255.0 + 0.5) as u32).min(aa);
    let g8 = ((gg * 255.0 + 0.5) as u32).min(aa);
    let b8 = ((bb * 255.0 + 0.5) as u32).min(aa);
    (aa << 24) | (r8 << 16) | (g8 << 8) | b8
}

#[inline]
fn soft_shoulder(v: f32, max_a: f32) -> f32 {
    if max_a <= 0.0001 {
        return 0.0;
    }
    let n = (v / max_a).max(0.0);
    // Smooth Filmic-like knee: linear up to 0.75, softly approaches 1.0.
    let shaped = if n <= 0.75 {
        n
    } else {
        0.75 + 0.25 * (1.0 - (-4.0 * (n - 0.75)).exp())
    };
    (shaped * max_a).clamp(0.0, max_a)
}

/// Converts a premultiplied `0xAARRGGBB` word into straight `[R, G, B, A]`
/// bytes for standard PNG export.
#[inline]
pub fn premul_to_straight_rgba8(px: u32) -> [u8; 4] {
    let a = ((px >> 24) & 0xFF) as u8;
    if a == 0 {
        return [0, 0, 0, 0];
    }
    let pr = (px >> 16) & 0xFF;
    let pg = (px >> 8) & 0xFF;
    let pb = px & 0xFF;
    if a == 255 {
        return [pr as u8, pg as u8, pb as u8, 255];
    }
    let af = a as u32;
    let unpremul = |c: u32| -> u8 { ((c * 255 + af / 2) / af).min(255) as u8 };
    [unpremul(pr), unpremul(pg), unpremul(pb), a]
}
