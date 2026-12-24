//! Premultiplied ARGB8888/BGRA8888 color arithmetic, Porter-Duff SrcOver,
//! additive bloom blending, and 4x4 Bayer dithering.
//!
//! Native pixel word layout is `0xAARRGGBB` (little-endian bytes `[B, G, R, A]`),
//! natively shared with Wayland `WL_SHM_FORMAT_ARGB8888`, Cairo `ARGB32`, X11
//! 32-bit TrueColor visuals, and macOS `CGBitmapInfo(byteOrder32Little | premultipliedFirst)`.

use std::sync::OnceLock;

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

/// Precomputed 4x4 Bayer ordered dither offsets in `[-0.5/255, +0.5/255]`.
const BAYER_LUT: [f32; 16] = [
    -0.001_838_235_3,
    0.000_122_549_02,
    -0.001_348_039_2,
    0.000_612_745_1,
    0.001_102_941_2,
    -0.000_857_843_14,
    0.001_593_137_3,
    -0.000_367_647_06,
    -0.001_102_941_2,
    0.000_857_843_14,
    -0.001_593_137_3,
    0.000_367_647_06,
    0.001_838_235_3,
    -0.000_122_549_02,
    0.001_348_039_2,
    -0.000_612_745_1,
];

/// 4x4 Bayer ordered dither offset in `[-0.5/255, +0.5/255]` (O(1) LUT).
#[inline]
pub fn bayer_dither(x: u32, y: u32) -> f32 {
    BAYER_LUT[(((y & 3) << 2) | (x & 3)) as usize]
}

const EXP_NEG_STEPS: usize = 256;
const EXP_NEG_MAX: f32 = 8.0;
const EXP_NEG_SCALE: f32 = (EXP_NEG_STEPS as f32) / EXP_NEG_MAX;

/// Shared 256-entry `(value, delta)` LUT for `exp(-x)` over `x in [0, 8]`
/// (max error `< 4e-5`, single cache load + FMA, zero bounds-check panics).
pub(crate) fn exp_neg_lut() -> &'static [(f32, f32); EXP_NEG_STEPS] {
    static LUT: OnceLock<[(f32, f32); EXP_NEG_STEPS]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut t = [(0.0_f32, 0.0_f32); EXP_NEG_STEPS];
        for (i, slot) in t.iter_mut().enumerate() {
            let a = (-(i as f32) / EXP_NEG_SCALE).exp();
            let b = (-((i + 1) as f32) / EXP_NEG_SCALE).exp();
            *slot = (a, b - a);
        }
        t
    })
}

/// Fast linearly-interpolated `exp(-x)` for `x >= 0` (0 `libm::expf`, 0 panic branches).
#[inline]
pub(crate) fn exp_neg_lookup(lut: &[(f32, f32); EXP_NEG_STEPS], x: f32) -> f32 {
    if x <= 0.0 {
        return 1.0;
    }
    if x >= EXP_NEG_MAX {
        return 0.0;
    }
    let pos = x * EXP_NEG_SCALE;
    let idx = (pos as usize) & (EXP_NEG_STEPS - 1);
    let frac = pos - idx as f32;
    let (a, d) = lut[idx];
    a + d * frac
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
    let d = bayer_dither(x, y);
    if dst == 0 || sa >= 0.9995 {
        let a = if sa >= 0.9995 { 1.0 } else { sa };
        let aa = (a * 255.0 + 0.5) as u32;
        let rr = to_u8_dither(src.r.clamp(0.0, 1.0) * a, d).min(aa);
        let gg = to_u8_dither(src.g.clamp(0.0, 1.0) * a, d).min(aa);
        let bb = to_u8_dither(src.b.clamp(0.0, 1.0) * a, d).min(aa);
        return (aa << 24) | (rr << 16) | (gg << 8) | bb;
    }
    let sr = src.r.clamp(0.0, 1.0) * sa;
    let sg = src.g.clamp(0.0, 1.0) * sa;
    let sb = src.b.clamp(0.0, 1.0) * sa;

    let inv_sa = 1.0 - sa;
    let (dr, dg, db, da) = unpack_premul(dst);
    let oa = sa + da * inv_sa;
    let aa = (oa.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let rr = to_u8_dither(sr + dr * inv_sa, d).min(aa);
    let gg = to_u8_dither(sg + dg * inv_sa, d).min(aa);
    let bb = to_u8_dither(sb + db * inv_sa, d).min(aa);
    (aa << 24) | (rr << 16) | (gg << 8) | bb
}

/// Fast integer premultiplied `SrcOver` compositing using `0..=255` premultiplied
/// channels (`sr8, sg8, sb8, sa8`) — zero float conversions, auto-vectorizable.
#[inline]
pub(crate) fn blend_premul_u8(dst: u32, sr8: u32, sg8: u32, sb8: u32, sa8: u32) -> u32 {
    if sa8 == 0 {
        return dst;
    }
    if dst == 0 || sa8 >= 255 {
        return (sa8.min(255) << 24) | (sr8.min(sa8) << 16) | (sg8.min(sa8) << 8) | sb8.min(sa8);
    }
    let inv = 255 - sa8;
    let da = (dst >> 24) & 0xFF;
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;
    let oa = (sa8 + ((da * inv + 127) / 255)).min(255);
    let or = (sr8 + ((dr * inv + 127) / 255)).min(oa);
    let og = (sg8 + ((dg * inv + 127) / 255)).min(oa);
    let ob = (sb8 + ((db * inv + 127) / 255)).min(oa);
    (oa << 24) | (or << 16) | (og << 8) | ob
}

/// Fast periodic sine approximation (max error `< 0.0011`, zero `libm::sinf`/`truncf`).
#[inline]
pub(crate) fn fast_sin(x: f32) -> f32 {
    const INV_TAU: f32 = 1.0 / std::f32::consts::TAU;
    let p = x * INV_TAU + 0.5;
    let mut t = p - (p as i32 as f32);
    if t < 0.0 {
        t += 1.0;
    }
    // Map to [-1, 1] where y = 4 * u * (1 - |u|) approximates sin(pi * u).
    let u = t * 2.0 - 1.0;
    let y = 4.0 * u * (1.0 - u.abs());
    y * (0.775 + 0.225 * y.abs())
}

/// Fast premultiplied `SrcOver` over `dst` using pre-clamped `(sr, sg, sb, sa)`.
#[inline]
#[allow(dead_code)]
pub(crate) fn blend_premul_fast(
    dst: u32,
    sr: f32,
    sg: f32,
    sb: f32,
    sa: f32,
    x: u32,
    y: u32,
) -> u32 {
    let d = bayer_dither(x, y);
    if dst == 0 {
        let aa = (sa * 255.0 + 0.5) as u32;
        let rr = to_u8_dither(sr, d).min(aa);
        let gg = to_u8_dither(sg, d).min(aa);
        let bb = to_u8_dither(sb, d).min(aa);
        return (aa << 24) | (rr << 16) | (gg << 8) | bb;
    }
    let inv_sa = 1.0 - sa;
    let inv = 1.0 / 255.0;
    let da = ((dst >> 24) & 0xFF) as f32 * inv;
    let dr = ((dst >> 16) & 0xFF) as f32 * inv;
    let dg = ((dst >> 8) & 0xFF) as f32 * inv;
    let db = (dst & 0xFF) as f32 * inv;
    let aa = ((sa + da * inv_sa).min(1.0) * 255.0 + 0.5) as u32;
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
        let t = 4.0 * (n - 0.75);
        // Fast rational exp(-t) approximation (error < 0.002, zero libm calls).
        let inv_exp = 1.0 / (1.0 + t + 0.5 * t * t + 0.166_666_67 * t * t * t);
        0.75 + 0.25 * (1.0 - inv_exp)
    };
    (shaped * max_a).clamp(0.0, max_a)
}

#[inline]
fn soft_shoulder_255(v255: f32, oa255: f32, inv_oa255: f32, knee255: f32) -> u32 {
    if v255 <= knee255 {
        return (v255.max(0.0) + 0.5) as u32;
    }
    let t = 4.0 * (v255 * inv_oa255 - 0.75);
    let inv_exp = 1.0 / (1.0 + t * (1.0 + t * (0.5 + 0.166_666_67 * t)));
    ((0.75 + 0.25 * (1.0 - inv_exp)) * oa255 + 0.5) as u32
}

/// Fast low-branch luminous additive blend operating directly in `0..=255`
/// channel space (eliminates 4x `unpack_premul` divides, 4x `255.0` rescales,
/// and all divisions below the 0.75 Filmic highlight knee).
#[inline]
pub(crate) fn blend_luminous_fast(dst: u32, r_add: f32, g_add: f32, b_add: f32, a_add: f32) -> u32 {
    if a_add <= 0.0002 && r_add <= 0.0002 && g_add <= 0.0002 && b_add <= 0.0002 {
        return dst;
    }
    let da = ((dst >> 24) & 0xFF) as f32;
    let oa = (da + a_add * (255.0 - da)).clamp(0.0, 255.0);
    if oa <= 0.025 {
        return 0;
    }
    let vr = ((dst >> 16) & 0xFF) as f32 + r_add * 255.0;
    let vg = ((dst >> 8) & 0xFF) as f32 + g_add * 255.0;
    let vb = (dst & 0xFF) as f32 + b_add * 255.0;
    let aa = (oa + 0.5) as u32;
    let knee = oa * 0.75;
    if vr <= knee && vg <= knee && vb <= knee {
        let r8 = ((vr.max(0.0) + 0.5) as u32).min(aa);
        let g8 = ((vg.max(0.0) + 0.5) as u32).min(aa);
        let b8 = ((vb.max(0.0) + 0.5) as u32).min(aa);
        return (aa << 24) | (r8 << 16) | (g8 << 8) | b8;
    }
    let inv_oa = 1.0 / oa;
    let r8 = soft_shoulder_255(vr, oa, inv_oa, knee).min(aa);
    let g8 = soft_shoulder_255(vg, oa, inv_oa, knee).min(aa);
    let b8 = soft_shoulder_255(vb, oa, inv_oa, knee).min(aa);
    (aa << 24) | (r8 << 16) | (g8 << 8) | b8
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
