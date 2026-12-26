//! Flagship Apple-inspired Liquid Glass optical primitives (pure Rust, zero
//! external crates, zero `unsafe`, 0 `class`).
//!
//! Layers micro-frost glass texture, curved skylight sheen, bottom ambient
//! bounce, dual-rim specular caustics, levitating luminous candidate capsules,
//! tactile keycap hint badges, and 60fps animated top-bevel aurora shimmer.

use crate::canvas::{blend_px, rect_inset, Canvas, RectF};
use crate::color::{
    blend_luminous_fast, blend_premul_u8, exp_neg_lookup, exp_neg_lut, lerp_color, rgba_f,
    with_alpha, Color,
};
use crate::sdf::{
    draw_drop_shadow, fill_rounded_rect, sd_rounded_box, sdf_cov, stroke_rounded_rect_vgrad,
    GlassCardStyle,
};

#[inline]
fn micro_frost_noise(px: u32, py: u32) -> f32 {
    let mut h = px.wrapping_mul(374_761_393) ^ py.wrapping_mul(668_265_263);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    ((h & 0xFF) as f32) * (1.0 / 255.0) - 0.5
}

fn phys_bounds(canvas: &Canvas, r: RectF, pad: f32) -> (u32, u32, u32, u32) {
    let s = canvas.scale;
    let x0 = ((r.x - pad) * s).floor().max(0.0) as u32;
    let y0 = ((r.y - pad) * s).floor().max(0.0) as u32;
    let x1 = ((r.x + r.w + pad) * s)
        .ceil()
        .clamp(0.0, canvas.width as f32) as u32;
    let y1 = ((r.y + r.h + pad) * s)
        .ceil()
        .clamp(0.0, canvas.height as f32) as u32;
    (x0, y0, x1, y1)
}

/// Renders a high-craft Liquid Glass card: dual elevation shadows, optional
/// phase aura, micro-frosted body with skylight sheen and bottom bounce light,
/// crisp 1px outer bevel, and a refractive inner top/bottom caustic highlight.
pub fn draw_liquid_glass_card(
    canvas: &mut Canvas,
    r: RectF,
    style: &GlassCardStyle,
    dark: bool,
    bounce_tint: Color,
) {
    let has_outer_margin = r.x >= 2.0
        && r.y >= 2.0
        && r.x + r.w + 2.0 <= canvas.logical_w as f32
        && r.y + r.h + 2.0 <= canvas.logical_h as f32;
    if has_outer_margin && style.shadow_color.a > 0.001 && style.shadow_blur > 0.0 {
        draw_drop_shadow(
            canvas,
            r,
            style.radius,
            style.shadow_offset_y,
            style.shadow_blur,
            style.shadow_color,
        );
        draw_drop_shadow(
            canvas,
            r,
            style.radius,
            (style.shadow_offset_y * 0.35).max(1.5),
            (style.shadow_blur * 0.32).max(3.0),
            with_alpha(style.shadow_color, 0.78),
        );
        if let Some(glow) = style.ambient_glow.filter(|g| g.a > 0.002) {
            draw_drop_shadow(canvas, r, style.radius + 2.5, 1.0, 16.0, glow);
        }
    }

    fill_liquid_glass_body(canvas, r, style, dark, bounce_tint);

    // Outer 1px refractive bevel stroke.
    stroke_rounded_rect_vgrad(
        canvas,
        r,
        style.radius,
        1.0,
        style.border_top,
        style.border_bottom,
    );

    // Inner 1px specular caustic arc (signature thick-glass depth).
    draw_inner_caustic_rim(canvas, r, style.radius, dark, bounce_tint);
}

fn fill_liquid_glass_body(
    canvas: &mut Canvas,
    r: RectF,
    style: &GlassCardStyle,
    dark: bool,
    bounce_tint: Color,
) {
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let s = canvas.scale;
    let cx = (r.x + r.w * 0.5) * s;
    let cy = (r.y + r.h * 0.5) * s;
    let hx = r.w * 0.5 * s;
    let hy = r.h * 0.5 * s;
    let rp = style.radius * s;
    let left_x = r.x * s;
    let top_y = r.y * s;
    let inv_w = 1.0 / (r.w * s).max(1.0);
    let inv_h = 1.0 / (r.h * s).max(1.0);
    let grain_amp = if dark { 0.015 } else { 0.008 };
    let bounce_strength = if dark { 0.11 } else { 0.06 };
    let (x0, y0, x1, y1) = phys_bounds(canvas, r, 1.5);
    let col_n = (x1.saturating_sub(x0)) as usize;
    if col_n == 0 {
        return;
    }
    let mut stack_sin = [0.0_f32; 2048];
    let mut heap_sin: Vec<f32> = Vec::new();
    let sin_x: &mut [f32] = if col_n <= stack_sin.len() {
        &mut stack_sin[..col_n]
    } else {
        heap_sin.resize(col_n, 0.0);
        &mut heap_sin
    };
    for (i, slot) in sin_x.iter_mut().enumerate() {
        let tx = ((x0 as f32 + i as f32 + 0.5 - left_x) * inv_w).clamp(0.0, 1.0);
        *slot = (tx * std::f32::consts::PI).sin();
    }
    let inner_x0 = (cx - (hx - rp - 1.5).max(0.0)).ceil().max(x0 as f32) as u32;
    let inner_x1 = (cx + (hx - rp - 1.5).max(0.0)).floor().min(x1 as f32) as u32;
    let inner_y = (hy - rp - 1.5).max(0.0);
    let cw = canvas.width as usize;

    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        let ty = ((fy - top_y) * inv_h).clamp(0.0, 1.0);
        let base_row = lerp_color(style.fill_top, style.fill_bottom, ty);
        let dy = fy - cy;
        let flat_row = dy.abs() < inner_y;
        let top_sheen_t = if ty < 0.44 {
            (1.0 - ty / 0.44).powi(2) * style.sheen_top.a
        } else {
            0.0
        };
        let bot_bounce_t = if ty > 0.72 {
            ((ty - 0.72) / 0.28).powi(2) * bounce_strength
        } else {
            0.0
        };
        let row_off = (py as usize) * cw;
        let row = &mut canvas.pixels[row_off..row_off + cw];
        let has_sheen = top_sheen_t > 0.0005;
        let has_bounce = bot_bounce_t > 0.0005;
        let base_a = base_row.a.clamp(0.0, 1.0);
        let sa_scale = base_a * 255.0;
        let sa8_full = (sa_scale + 0.5) as u32;
        let sheen_dr = style.sheen_top.r - base_row.r;
        let sheen_dg = style.sheen_top.g - base_row.g;
        let sheen_db = style.sheen_top.b - base_row.b;
        let bounce_dr = bounce_tint.r - base_row.r;
        let bounce_dg = bounce_tint.g - base_row.g;
        let bounce_db = bounce_tint.b - base_row.b;

        let blend_edge = |row: &mut [u32], px: u32| {
            let cov = sdf_cov(sd_rounded_box(px as f32 + 0.5 - cx, dy, hx, hy, rp));
            if cov <= 0.0002 {
                return;
            }
            let sx = sin_x[(px - x0) as usize];
            let mut cr = base_row.r;
            let mut cg = base_row.g;
            let mut cb = base_row.b;
            if has_sheen {
                let k = (top_sheen_t * (0.65 + 0.35 * sx)).clamp(0.0, 1.0);
                cr += sheen_dr * k;
                cg += sheen_dg * k;
                cb += sheen_db * k;
            }
            if has_bounce {
                let k = (bot_bounce_t * (0.45 + 0.55 * sx)).clamp(0.0, 1.0);
                cr += bounce_dr * k;
                cg += bounce_dg * k;
                cb += bounce_db * k;
            }
            let g = micro_frost_noise(px, py) * grain_amp;
            let cscale = sa_scale * cov;
            let sa8 = (cscale + 0.5) as u32;
            let sr8 = ((cr + g).clamp(0.0, 1.0) * cscale + 0.5) as u32;
            let sg8 = ((cg + g).clamp(0.0, 1.0) * cscale + 0.5) as u32;
            let sb8 = ((cb + g).clamp(0.0, 1.0) * cscale + 0.5) as u32;
            row[px as usize] = blend_premul_u8(row[px as usize], sr8, sg8, sb8, sa8);
        };

        if flat_row && inner_x1 > inner_x0 {
            for px in x0..inner_x0 {
                blend_edge(row, px);
            }
            let base_r255 = base_row.r * sa_scale;
            let base_g255 = base_row.g * sa_scale;
            let base_b255 = base_row.b * sa_scale;
            let grain_255 = grain_amp * sa_scale;
            if !has_sheen && !has_bounce {
                for (i, dst) in row[inner_x0 as usize..inner_x1 as usize]
                    .iter_mut()
                    .enumerate()
                {
                    let px = inner_x0 + i as u32;
                    let g255 = micro_frost_noise(px, py) * grain_255;
                    let sr8 = (base_r255 + g255).clamp(0.0, sa_scale) as u32;
                    let sg8 = (base_g255 + g255).clamp(0.0, sa_scale) as u32;
                    let sb8 = (base_b255 + g255).clamp(0.0, sa_scale) as u32;
                    *dst = blend_premul_u8(*dst, sr8, sg8, sb8, sa8_full);
                }
            } else {
                let sin_slice = &sin_x[(inner_x0 - x0) as usize..(inner_x1 - x0) as usize];
                for (i, (dst, &sx)) in row[inner_x0 as usize..inner_x1 as usize]
                    .iter_mut()
                    .zip(sin_slice.iter())
                    .enumerate()
                {
                    let px = inner_x0 + i as u32;
                    let mut cr = base_row.r;
                    let mut cg = base_row.g;
                    let mut cb = base_row.b;
                    if has_sheen {
                        let k = (top_sheen_t * (0.65 + 0.35 * sx)).clamp(0.0, 1.0);
                        cr += sheen_dr * k;
                        cg += sheen_dg * k;
                        cb += sheen_db * k;
                    }
                    if has_bounce {
                        let k = (bot_bounce_t * (0.45 + 0.55 * sx)).clamp(0.0, 1.0);
                        cr += bounce_dr * k;
                        cg += bounce_dg * k;
                        cb += bounce_db * k;
                    }
                    let g = micro_frost_noise(px, py) * grain_amp;
                    let sr8 = ((cr + g).clamp(0.0, 1.0) * sa_scale + 0.5) as u32;
                    let sg8 = ((cg + g).clamp(0.0, 1.0) * sa_scale + 0.5) as u32;
                    let sb8 = ((cb + g).clamp(0.0, 1.0) * sa_scale + 0.5) as u32;
                    *dst = blend_premul_u8(*dst, sr8, sg8, sb8, sa8_full);
                }
            }
            for px in inner_x1..x1 {
                blend_edge(row, px);
            }
        } else {
            for px in x0..x1 {
                blend_edge(row, px);
            }
        }
    }
}

fn draw_inner_caustic_rim(
    canvas: &mut Canvas,
    r: RectF,
    radius: f32,
    dark: bool,
    bounce_tint: Color,
) {
    let inner = rect_inset(r, 1.0, 1.0);
    if inner.w <= 4.0 || inner.h <= 4.0 {
        return;
    }
    let s = canvas.scale;
    let cx = (inner.x + inner.w * 0.5) * s;
    let cy = (inner.y + inner.h * 0.5) * s;
    let hx = inner.w * 0.5 * s;
    let hy = inner.h * 0.5 * s;
    let rp = (radius - 1.0).max(0.0) * s;
    let left_x = inner.x * s;
    let top_y = inner.y * s;
    let inv_w = 1.0 / (inner.w * s).max(1.0);
    let inv_h = 1.0 / (inner.h * s).max(1.0);
    let half_w = (0.48 * s).max(0.45);
    let top_alpha = if dark { 0.24 } else { 0.65 };
    let bot_alpha = if dark { 0.14 } else { 0.18 };
    let (x0, y0, x1, y1) = phys_bounds(canvas, inner, 1.5);
    let col_n = (x1.saturating_sub(x0)) as usize;
    if col_n == 0 {
        return;
    }
    let mut stack_arch = [0.0_f32; 2048];
    let mut heap_arch: Vec<f32> = Vec::new();
    let arch_x: &mut [f32] = if col_n <= stack_arch.len() {
        &mut stack_arch[..col_n]
    } else {
        heap_arch.resize(col_n, 0.0);
        &mut heap_arch
    };
    for (i, slot) in arch_x.iter_mut().enumerate() {
        let tx = ((x0 as f32 + i as f32 + 0.5 - left_x) * inv_w).clamp(0.0, 1.0);
        *slot = (tx * std::f32::consts::PI).sin().powf(0.75);
    }
    let skip_inner_y = hy - rp - half_w - 2.0;
    let skip_x0 = (cx - (hx - half_w - 2.0)).ceil().max(x0 as f32) as u32;
    let skip_x1 = (cx + (hx - half_w - 2.0)).floor().min(x1 as f32) as u32;
    let cw = canvas.width as usize;
    let br = bounce_tint.r.clamp(0.0, 1.0);
    let bg = bounce_tint.g.clamp(0.0, 1.0);
    let bb = bounce_tint.b.clamp(0.0, 1.0);
    let ba = bounce_tint.a.clamp(0.0, 1.0);

    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        let ty = ((fy - top_y) * inv_h).clamp(0.0, 1.0);
        if ty > 0.26 && ty < 0.78 {
            continue;
        }
        let dy = fy - cy;
        let mid_row = dy.abs() < skip_inner_y && skip_x1 > skip_x0;
        let row_off = (py as usize) * cw;
        let row = &mut canvas.pixels[row_off..row_off + cw];
        let is_top = ty <= 0.26;
        let top_fall = if is_top {
            top_alpha * (1.0 - ty / 0.26).powi(2)
        } else {
            0.0
        };
        let bot_fall = if !is_top {
            ba * bot_alpha * ((ty - 0.78) / 0.22).powi(2)
        } else {
            0.0
        };
        let mut px = x0;
        while px < x1 {
            if mid_row && px == skip_x0 {
                px = skip_x1;
                continue;
            }
            let d = sd_rounded_box(px as f32 + 0.5 - cx, dy, hx, hy, rp).abs() - half_w;
            let cov = sdf_cov(d);
            if cov > 0.001 {
                let arch = arch_x[(px - x0) as usize];
                if is_top {
                    let sa = (top_fall * (0.35 + 0.65 * arch) * cov).clamp(0.0, 1.0);
                    let sa8 = (sa * 255.0 + 0.5) as u32;
                    row[px as usize] = blend_premul_u8(row[px as usize], sa8, sa8, sa8, sa8);
                } else {
                    let sa = (bot_fall * (0.25 + 0.75 * arch) * cov).clamp(0.0, 1.0);
                    let s255 = sa * 255.0;
                    let sa8 = (s255 + 0.5) as u32;
                    let sr8 = (br * s255 + 0.5) as u32;
                    let sg8 = (bg * s255 + 0.5) as u32;
                    let sb8 = (bb * s255 + 0.5) as u32;
                    row[px as usize] = blend_premul_u8(row[px as usize], sr8, sg8, sb8, sa8);
                }
            }
            px += 1;
        }
    }
}

/// Renders a levitating gradient pill with soft tinted drop glow, glossy top
/// liquid dome highlight, and crisp luminous rim (active candidate capsule).
pub fn draw_luminous_pill(
    canvas: &mut Canvas,
    r: RectF,
    radius: f32,
    tl: Color,
    br: Color,
    rim: Color,
    dark: bool,
) {
    let glow_a = if dark { 0.36 } else { 0.26 };
    let glow_col = with_alpha(lerp_color(tl, br, 0.45), glow_a);
    draw_drop_shadow(canvas, r, radius, 2.5, 6.5, glow_col);

    let s = canvas.scale;
    let (cx, cy) = ((r.x + r.w * 0.5) * s, (r.y + r.h * 0.5) * s);
    let (hx, hy, rp) = (r.w * 0.5 * s, r.h * 0.5 * s, radius * s);
    let (left_x, top_y) = (r.x * s, r.y * s);
    let inv_span = 1.0 / ((r.w + r.h) * s).max(1.0);
    let inv_h = 1.0 / (r.h * s).max(1.0);
    let (x0, y0, x1, y1) = phys_bounds(canvas, r, 1.5);
    let inner_x0 = (cx - (hx - rp - 1.5).max(0.0)).ceil().max(x0 as f32) as u32;
    let inner_x1 = (cx + (hx - rp - 1.5).max(0.0)).floor().min(x1 as f32) as u32;
    let inner_y = (hy - rp - 1.5).max(0.0);
    let cw = canvas.width as usize;
    let (dr, dg, db, da) = (br.r - tl.r, br.g - tl.g, br.b - tl.b, br.a - tl.a);

    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        let dy = fy - cy;
        let y_part = fy - top_y;
        let ty = (y_part * inv_h).clamp(0.0, 1.0);
        let dome = if ty < 0.46 {
            (1.0 - ty / 0.46).powi(2) * 0.22
        } else {
            0.0
        };
        let one_m_dome = 1.0 - dome;
        let flat_row = dy.abs() < inner_y && inner_x1 > inner_x0;
        let row_off = (py as usize) * cw;
        let row = &mut canvas.pixels[row_off..row_off + cw];

        let blend_pill_px = |row: &mut [u32], px: u32, cov: f32| {
            let t = ((px as f32 + 0.5 - left_x + y_part) * inv_span).clamp(0.0, 1.0);
            let mut cr = tl.r + dr * t;
            let mut cg = tl.g + dg * t;
            let mut cb = tl.b + db * t;
            let ca = (tl.a + da * t).clamp(0.0, 1.0);
            if dome > 0.001 {
                cr = cr * one_m_dome + dome;
                cg = cg * one_m_dome + dome;
                cb = cb * one_m_dome + dome;
            }
            let s255 = ca * cov * 255.0;
            let sa8 = (s255 + 0.5) as u32;
            let sr8 = (cr.clamp(0.0, 1.0) * s255 + 0.5) as u32;
            let sg8 = (cg.clamp(0.0, 1.0) * s255 + 0.5) as u32;
            let sb8 = (cb.clamp(0.0, 1.0) * s255 + 0.5) as u32;
            row[px as usize] = blend_premul_u8(row[px as usize], sr8, sg8, sb8, sa8);
        };

        if flat_row {
            for px in x0..inner_x0 {
                let cov = sdf_cov(sd_rounded_box(px as f32 + 0.5 - cx, dy, hx, hy, rp));
                if cov > 0.0002 {
                    blend_pill_px(row, px, cov);
                }
            }
            let mut t = (inner_x0 as f32 + 0.5 - left_x + y_part) * inv_span;
            for dst in &mut row[inner_x0 as usize..inner_x1 as usize] {
                let tc = t.clamp(0.0, 1.0);
                t += inv_span;
                let mut cr = tl.r + dr * tc;
                let mut cg = tl.g + dg * tc;
                let mut cb = tl.b + db * tc;
                let ca = (tl.a + da * tc).clamp(0.0, 1.0);
                if dome > 0.001 {
                    cr = cr * one_m_dome + dome;
                    cg = cg * one_m_dome + dome;
                    cb = cb * one_m_dome + dome;
                }
                let s255 = ca * 255.0;
                let sa8 = (s255 + 0.5) as u32;
                let sr8 = (cr.clamp(0.0, 1.0) * s255 + 0.5) as u32;
                let sg8 = (cg.clamp(0.0, 1.0) * s255 + 0.5) as u32;
                let sb8 = (cb.clamp(0.0, 1.0) * s255 + 0.5) as u32;
                *dst = blend_premul_u8(*dst, sr8, sg8, sb8, sa8);
            }
            for px in inner_x1..x1 {
                let cov = sdf_cov(sd_rounded_box(px as f32 + 0.5 - cx, dy, hx, hy, rp));
                if cov > 0.0002 {
                    blend_pill_px(row, px, cov);
                }
            }
        } else {
            for px in x0..x1 {
                let cov = sdf_cov(sd_rounded_box(px as f32 + 0.5 - cx, dy, hx, hy, rp));
                if cov > 0.0002 {
                    blend_pill_px(row, px, cov);
                }
            }
        }
    }

    stroke_rounded_rect_vgrad(canvas, r, radius, 0.9, rim, with_alpha(rim, 0.16));
}

/// Renders a sleek preedit underline with diagonal gradient and trailing feather.
pub fn draw_faded_accent_bar(canvas: &mut Canvas, r: RectF, tl: Color, br: Color) {
    if r.w <= 1.0 || r.h <= 0.5 {
        return;
    }
    let s = canvas.scale;
    let (cx, cy) = ((r.x + r.w * 0.5) * s, (r.y + r.h * 0.5) * s);
    let (hx, hy, rp) = (r.w * 0.5 * s, r.h * 0.5 * s, (r.h * 0.5) * s);
    let left_x = r.x * s;
    let inv_w = 1.0 / (r.w * s).max(1.0);
    let (x0, y0, x1, y1) = phys_bounds(canvas, r, 1.5);
    for py in y0..y1 {
        let dy = py as f32 + 0.5 - cy;
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            let cov = sdf_cov(sd_rounded_box(fx - cx, dy, hx, hy, rp));
            if cov > 0.0002 {
                let tx = ((fx - left_x) * inv_w).clamp(0.0, 1.0);
                let tail = if tx > 0.80 {
                    1.0 - ((tx - 0.80) / 0.20) * 0.65
                } else {
                    1.0
                };
                let col = with_alpha(lerp_color(tl, br, tx), tail);
                blend_px(canvas, px, py, col, cov);
            }
        }
    }
}

/// Renders a miniature tactile 3D keycap box (top sheen + recessed bottom lip).
pub fn draw_mini_keycap(
    canvas: &mut Canvas,
    r: RectF,
    bg: Color,
    border_top: Color,
    border_bottom: Color,
    dark: bool,
) {
    let lip = RectF { y: r.y + 1.0, ..r };
    let shadow = if dark {
        rgba_f(0.0, 0.0, 0.0, 0.42)
    } else {
        rgba_f(0.06, 0.09, 0.16, 0.16)
    };
    fill_rounded_rect(canvas, lip, 4.5, shadow);
    fill_rounded_rect(canvas, r, 4.5, bg);
    stroke_rounded_rect_vgrad(canvas, r, 4.5, 0.8, border_top, border_bottom);
}

/// Renders a whisper-fast (<0.05ms) 60fps aurora shimmer gliding along the top
/// bevel of a voice/OpenCoder Liquid Glass card.
pub fn draw_animated_top_shimmer(
    canvas: &mut Canvas,
    card: RectF,
    radius: f32,
    time_sec: f32,
    colors: (Color, Color),
    energy_rms: f32,
    dark: bool,
) {
    let (c0, c1) = colors;
    if card.w <= 20.0 {
        return;
    }
    let s = canvas.scale;
    let cx = (card.x + card.w * 0.5) * s;
    let cy = (card.y + card.h * 0.5) * s;
    let hx = (card.w * 0.5 - 0.5) * s;
    let hy = (card.h * 0.5 - 0.5) * s;
    let rp = (radius - 0.5).max(0.0) * s;
    let left_x = card.x * s;
    let inv_w = 1.0 / (card.w * s).max(1.0);
    let y0 = ((card.y - 1.0) * s).floor().max(0.0) as u32;
    let y1 = ((card.y + 6.0) * s).ceil().min(canvas.height as f32) as u32;
    let x0 = ((card.x + 2.0) * s).floor().max(0.0) as u32;
    let x1 = ((card.x + card.w - 2.0) * s)
        .ceil()
        .min(canvas.width as f32) as u32;
    let half_w = (0.75 * s).max(0.6);
    let center_t = 0.5 + 0.42 * (time_sec * 1.15).sin();
    let boost = (0.45 + 0.45 * energy_rms.clamp(0.0, 1.0)) * if dark { 1.0 } else { 0.65 };
    let exp_lut = exp_neg_lut();
    let cw = canvas.width as usize;

    for py in y0..y1 {
        let dy = py as f32 + 0.5 - cy;
        let row_off = (py as usize) * cw;
        let row = &mut canvas.pixels[row_off..row_off + cw];
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            let d = sd_rounded_box(fx - cx, dy, hx, hy, rp).abs() - half_w;
            let cov = sdf_cov(d);
            if cov <= 0.01 {
                continue;
            }
            let tx = ((fx - left_x) * inv_w).clamp(0.0, 1.0);
            let dist = (tx - center_t) * 4.4;
            let wave = exp_neg_lookup(exp_lut, dist * dist) * (tx * std::f32::consts::PI).sin();
            let intensity = wave * cov * boost;
            if intensity <= 0.008 {
                continue;
            }
            let col = lerp_color(c0, c1, tx);
            if dark {
                row[px as usize] = blend_luminous_fast(
                    row[px as usize],
                    (col.r * 0.72 + 0.28) * intensity,
                    (col.g * 0.72 + 0.28) * intensity,
                    (col.b * 0.72 + 0.28) * intensity,
                    intensity * 0.25,
                );
            } else {
                let sa = (col.a * intensity * 0.78).clamp(0.0, 1.0);
                let s255 = sa * 255.0;
                let sa8 = (s255 + 0.5) as u32;
                row[px as usize] = blend_premul_u8(
                    row[px as usize],
                    (col.r.clamp(0.0, 1.0) * s255 + 0.5) as u32,
                    (col.g.clamp(0.0, 1.0) * s255 + 0.5) as u32,
                    (col.b.clamp(0.0, 1.0) * s255 + 0.5) as u32,
                    sa8,
                );
            }
        }
    }
}
